#!/usr/bin/env bash
# Supply an empty writable test export reachable from the guest network.
set -euo pipefail
engine=${1:?supply the engine binary}
server=${2:?supply the NFS server address}
export_path=${3:?supply the test export path}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
for version in 4.1 4.0 3; do
    options="addr=$server,nfsvers=$version,soft,timeo=20,retrans=2"
    if [[ -n ${4:-} ]]; then options+=",$4"; fi
    if [[ $version == 3 ]]; then options+=,nolock,mountproto=tcp; fi
    for access in rw ro; do
        docker volume create --opt type=nfs --opt "device=:$export_path" --opt "o=$options,$access,noatime" "$access-$version" >/dev/null
    done
    for backend in shared dedicated; do
        run=(docker run --rm --label "io.codeyard.runtime=$backend")
        token="nfs-$version-$backend-${tmp##*/}"
        "${run[@]}" -v "rw-$version:/data" alpine sh -ec 'mkdir "/data/$1"; echo "$1" >"/data/$1/value"' sh "$token"
        "${run[@]}" --mount "type=volume,source=ro-$version,target=/selected,volume-subpath=$token" alpine sh -ec \
            'test "$(cat /selected/value)" = "$1"; ! touch /selected/unwanted' sh "$token"
        if [[ $version == 4.1 ]]; then
            stopped=$(docker create --label "io.codeyard.runtime=$backend" -v "ro-$version:/data" alpine true)
            docker cp "$stopped:/data/$token/value" "$tmp/copied"
            test "$(cat "$tmp/copied")" = "$token"
            docker rm "$stopped" >/dev/null
        fi
        "${run[@]}" -v "rw-$version:/data" alpine sh -ec 'rm "/data/$1/value"; rmdir "/data/$1"' sh "$token"
        echo "NFS $version verified on $backend"
    done
done

cat >"$tmp/compose.yaml" <<YAML
services:
  reader:
    image: alpine
    command: ["sh", "-ec", "grep -q ' nfs4 ' /proc/mounts && test -d /data"]
    volumes: ["remote:/data:ro"]
volumes:
  remote:
    driver: local
    driver_opts:
      type: nfs
      device: ":$export_path"
      o: "addr=$server,nfsvers=4.1,soft,timeo=20,retrans=2${4:+,$4}"
YAML
compose=("$engine" compose -p nfscheck -f "$tmp/compose.yaml")
"${compose[@]}" up --exit-code-from reader
"${compose[@]}" down -v
