#!/usr/bin/env bash
# Opt-in: temporarily trust a test registry CA in the logged-in Mac user's keychain.
set -euo pipefail
engine=${1:?usage: ENGINE DOCKER_FIXTURE_CONTEXT}
fixture_context=${2:?Docker context for the registry fixture}
[[ $(uname -s) == Darwin && $(id -u) != 0 ]]
tmp=$(mktemp -d)
fixture_config=${DOCKER_CONFIG:-$HOME/.docker}
fixture() { docker --config "$fixture_config" --context "$fixture_context" "$@"; }
reg=
advertiser=
fingerprint=
keychain=$(security default-keychain -d user | sed -E 's/^[[:space:]]*"//; s/"$//')
listed() { security find-certificate -a -Z "$keychain" >"$tmp/keychain" && grep -Fqi "SHA-256 hash: $fingerprint" "$tmp/keychain"; }
cleanup() {
    result=$?
    set +e
    if [[ -n $fingerprint ]] && listed; then
        security delete-certificate -t -Z "$fingerprint" "$keychain" || result=1
    fi
    "$engine" shutdown >/dev/null 2>&1
    if [[ -n $advertiser ]]; then kill "$advertiser"; fi
    if [[ -n $reg ]]; then fixture rm -fv "$reg" >/dev/null; fi
    rm -rf "$tmp"
    exit "$result"
}
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock" DOCKER_CONFIG="$tmp/docker"
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY SSL_CERT_FILE SSL_CERT_DIR CURL_CA_BUNDLE
trap cleanup EXIT
mkdir -p "$DOCKER_CONFIG" "$tmp/context"
echo '{"auths":{"example.invalid":{}}}' >"$DOCKER_CONFIG/config.json"
marker=$(uuidgen | tr '[:upper:]' '[:lower:]')
host="cy-${marker}.local"
export NO_PROXY="$host,127.0.0.1,localhost" no_proxy="$host,127.0.0.1,localhost"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=Codeyard registry $marker" \
    -addext basicConstraints=critical,CA:TRUE -addext "nameConstraints=critical,permitted;DNS:$host" \
    -keyout "$tmp/root.key" -out "$tmp/root.crt" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=$host" -keyout "$tmp/tls.key" -out "$tmp/server.csr" 2>/dev/null
printf 'subjectAltName=DNS:%s\nextendedKeyUsage=serverAuth\n' "$host" >"$tmp/extensions"
openssl x509 -req -in "$tmp/server.csr" -CA "$tmp/root.crt" -CAkey "$tmp/root.key" -set_serial 1 \
    -days 1 -extfile "$tmp/extensions" -out "$tmp/tls.crt" 2>/dev/null
openssl rand -hex 24 >"$tmp/password"
htpasswd -inB fixture <"$tmp/password" >"$tmp/htpasswd"
reg=$(fixture create -p 127.0.0.1::5000 -e REGISTRY_HTTP_TLS_CERTIFICATE=/tls.crt \
    -e REGISTRY_HTTP_TLS_KEY=/tls.key -e REGISTRY_AUTH=htpasswd -e REGISTRY_AUTH_HTPASSWD_REALM=fixture \
    -e REGISTRY_AUTH_HTPASSWD_PATH=/htpasswd registry:2)
for file in tls.crt tls.key htpasswd; do fixture cp "$tmp/$file" "$reg:/$file"; done
fixture start "$reg" >/dev/null
address=$(fixture port "$reg" 5000/tcp)
port=${address##*:}
dns-sd -lo -P "$marker" _https._tcp local "$port" "$host" 127.0.0.1 >"$tmp/dns" 2>&1 &
advertiser=$!
registry="$host:$port"
tag="$registry/test/enterprise:fixture"
for attempt in {1..20}; do
    if [[ $(curl -q -4 --noproxy '*' --cacert "$tmp/root.crt" --max-time 2 -s -o /dev/null -w '%{http_code}' "https://$registry/v2/") == 401 ]]; then break; fi
    if [[ $attempt == 20 ]]; then echo "registry did not return an authentication challenge" >&2; exit 1; fi
    sleep .25
done
login() { docker login -u fixture --password-stdin "$registry" <"$tmp/password"; }
reject_tls() {
    if "$@" >"$tmp/error" 2>&1; then echo "unexpected TLS success" >&2; return 1; fi
    grep -Ei 'unknown authority|not trusted' "$tmp/error" || { cat "$tmp/error" >&2; return 1; }
}
"$engine" start
reject_tls login
fingerprint=$(openssl x509 -in "$tmp/root.crt" -fingerprint -sha256 -noout | cut -d= -f2 | tr -d :)
echo "Test registry CA SHA-256 $fingerprint"
security add-trusted-cert -r trustRoot -p ssl -k "$keychain" "$tmp/root.crt"
listed
login
printf 'FROM scratch\nCOPY marker /marker\n' >"$tmp/context/Dockerfile"
echo "$marker" >"$tmp/context/marker"
"$engine" build --builder native --iidfile "$tmp/id" -t "$tag" "$tmp/context"
docker push "$tag"
docker rmi "$tag"
docker pull "$tag"
test "$(docker image inspect -f '{{.Id}}' "$tag")" = "$(cat "$tmp/id")"
docker rmi "$tag"
security remove-trusted-cert "$tmp/root.crt"
"$engine" shutdown
"$engine" start
reject_tls login
reject_tls docker pull "$tag"
security delete-certificate -t -Z "$fingerprint" "$keychain"
if listed; then echo 'fixture CA remained in keychain' >&2; exit 1; fi
test ! -e "$CODEYARD_RUNTIME_STORE/daemon.json"
echo 'Keychain trust enabled registry login, push and pull. Removing trust restored TLS rejection; test CA removed.'
