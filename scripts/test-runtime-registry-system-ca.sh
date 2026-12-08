#!/usr/bin/env bash
# Exercise OS trust in disposable ARM64 clients on an internal Docker network.
set -euo pipefail
engine=${1:?usage: test-runtime-registry-system-ca.sh LINUX_ENGINE LINUX_DOCKER_CLI}
cli=${2:?missing Linux Docker CLI}
tmp=$(mktemp -d)
network="cy-registry-ca-$(basename "$tmp" | tr A-Z a-z)"
containers=()
cleanup() {
    for cid in ${containers[@]+"${containers[@]}"}; do docker rm -f "$cid" >/dev/null; done
    docker network rm "$network" >/dev/null
    rm -rf "$tmp"
}
docker network create --internal "$network" >/dev/null
trap cleanup EXIT
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=Codeyard-Registry-Test-Root \
    -addext basicConstraints=critical,CA:TRUE -keyout "$tmp/root.key" -out "$tmp/root.crt" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=registry.test -keyout "$tmp/tls.key" -out "$tmp/server.csr" 2>/dev/null
printf '%s\n' 'subjectAltName=DNS:registry.test' 'extendedKeyUsage=serverAuth' > "$tmp/extensions"
openssl x509 -req -in "$tmp/server.csr" -CA "$tmp/root.crt" -CAkey "$tmp/root.key" -set_serial 1 \
    -days 1 -extfile "$tmp/extensions" -out "$tmp/tls.crt" 2>/dev/null
password=$(openssl rand -hex 16)
printf '%s\n' "$password" | htpasswd -inB fixture > "$tmp/htpasswd"
reg=$(docker create --network "$network" --network-alias registry.test --network-alias other.test \
    -e REGISTRY_HTTP_TLS_CERTIFICATE=/tls.crt -e REGISTRY_HTTP_TLS_KEY=/tls.key \
    -e REGISTRY_AUTH=htpasswd -e REGISTRY_AUTH_HTPASSWD_REALM=fixture -e REGISTRY_AUTH_HTPASSWD_PATH=/htpasswd registry:2)
containers+=("$reg")
for file in tls.crt tls.key htpasswd; do docker cp "$tmp/$file" "$reg:/$file"; done
docker start "$reg" >/dev/null
for image in python:3.12-slim fedora:44; do
    client=$(docker run -d --network "$network" -e CODEYARD_RUNTIME_STORE=/tmp/store \
        -e DOCKER_HOST=unix:///tmp/store/docker.sock -e DOCKER_CONFIG=/tmp/config "$image" sleep 600)
    containers+=("$client")
    docker cp "$engine" "$client:/tmp/engine"
    docker cp "$cli" "$client:/tmp/docker"
    docker cp "$tmp/root.crt" "$client:/tmp/root.crt"
    printf '%s\n' "$password" | docker exec -i "$client" sh -c 'umask 077; cat >/tmp/password'
    docker exec -i "$client" sh -eu <<'CLIENT'
unset SSL_CERT_FILE SSL_CERT_DIR CURL_CA_BUNDLE
registry=registry.test:5000
tag=$registry/test/enterprise:fixture
mkdir -p "$DOCKER_CONFIG" /tmp/context
printf '%s\n' '{"auths":{"example.invalid":{}}}' > "$DOCKER_CONFIG/config.json"
reject_tls() {
    if "$@" >/tmp/error 2>&1; then echo "unexpected TLS success" >&2; exit 1; fi
    grep -Ei 'unknown authority|certificate signed by unknown' /tmp/error || { cat /tmp/error >&2; exit 1; }
}
restart() { /tmp/engine shutdown; /tmp/engine start; }
/tmp/engine start
reject_tls /tmp/docker pull "$tag"
reject_tls /tmp/docker login -u fixture --password-stdin "$registry" </tmp/password
if command -v update-ca-certificates >/dev/null; then
    anchor=/usr/local/share/ca-certificates/codeyard-fixture.crt
    refresh() { update-ca-certificates --fresh >/dev/null 2>&1; }
else
    anchor=/etc/pki/ca-trust/source/anchors/codeyard-fixture.crt
    refresh() { update-ca-trust extract; }
fi
cp /tmp/root.crt "$anchor"
refresh
restart
if echo incorrect | /tmp/docker login -u fixture --password-stdin "$registry" >/tmp/error 2>&1; then exit 1; fi
grep -F 'registry authentication failed' /tmp/error
/tmp/docker login -u fixture --password-stdin "$registry" </tmp/password
if /tmp/docker login -u fixture --password-stdin other.test:5000 </tmp/password >/tmp/error 2>&1; then exit 1; fi
grep -E 'not other.test|not valid for|doesn.t match' /tmp/error
printf 'FROM scratch\nCOPY marker /marker\n' >/tmp/context/Dockerfile
cat /proc/sys/kernel/random/uuid >/tmp/context/marker
/tmp/engine build --builder native --iidfile /tmp/id -t "$tag" /tmp/context
/tmp/docker push "$tag"
/tmp/docker rmi "$tag"
/tmp/docker pull "$tag"
test "$(/tmp/docker image inspect -f '{{.Id}}' "$tag")" = "$(cat /tmp/id)"
/tmp/docker rmi "$tag"
rm "$anchor"
refresh
restart
reject_tls /tmp/docker pull "$tag"
test ! -e "$CODEYARD_RUNTIME_STORE/daemon.json"
/tmp/engine shutdown
CLIENT
    echo "$image: authenticated push and pull verified with system CA, hostname mismatch rejected, removal restored TLS rejection"
done
