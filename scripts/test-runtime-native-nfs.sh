#!/usr/bin/env bash
# Supply a writable test export reachable from the engine's network.
set -euo pipefail
engine=${1:?supply the Linux runtime engine}
server=${2:?supply the NFS server address}
export_path=${3:?supply the test export path}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
docker network create --internal private >/dev/null
for version in 4.1 4.0 3; do
    opts="addr=$server,nfsvers=$version,soft,timeo=20,retrans=2,noatime"
    if [[ -n ${4:-} ]]; then opts+=",$4"; fi
    if [[ $version == 3 ]]; then opts+=,nolock,mountproto=tcp; fi
    for access in rw ro; do
        docker volume create --opt type=nfs --opt "device=:$export_path" --opt "o=$opts,$access" "$access-$version" >/dev/null
    done
    flags=(--label io.codeyard.runtime=native)
    sub="test-${tmp##*/}-$version"
    docker run --rm "${flags[@]}" --network none -v "rw-$version:/data" alpine sh -ec 'mkdir "/data/$1"; echo "$1" >"/data/$1/value"' sh "$sub"
    reader=$(docker create "${flags[@]}" --network private --mount "type=volume,src=ro-$version,dst=/view,volume-subpath=$sub" alpine sleep 90)
    docker cp "$reader:/view/value" "$tmp/before"
    grep -Fxq "$sub" "$tmp/before"
    docker start "$reader" >/dev/null
    docker exec "$reader" sh -ec 'test "$(cat /view/value)" = "$1"; ! touch /view/forbidden' sh "$sub"
    docker stop -t 0 "$reader" >/dev/null
    docker cp "$reader:/view/value" "$tmp/after"
    cmp "$tmp/before" "$tmp/after"
    if docker cp "$tmp/before" "$reader:/view/forbidden"; then exit 1; fi
    docker rm "$reader" >/dev/null
    docker run --rm "${flags[@]}" -v "rw-$version:/data" alpine sh -ec 'rm "/data/$1/value"; rmdir "/data/$1"' sh "$sub"
    echo "Native NFS $version verified on none, internal and default bridge networks"
done
cat >"$tmp/compose.yaml" <<'YAML'
services:
  reader:
    image: alpine:3.22.8
    labels:
      io.codeyard.runtime: native
    command: ["sh", "-ec", "grep -q ' nfs4 ' /proc/mounts && test -d /data"]
    volumes: ["remote:/data"]
volumes:
  remote:
    external: true
    name: ro-4.1
YAML
compose=("$engine" compose -p nfsnative -f "$tmp/compose.yaml")
"${compose[@]}" up --exit-code-from reader
"${compose[@]}" down
