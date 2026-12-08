#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-bind-volume.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
mkdir "$tmp/project"
echo project-data >"$tmp/project/input"
mkdir "$tmp/project/selected dir"
echo scoped >"$tmp/project/selected dir/entry"
docker volume create --driver local --opt type=none --opt o=bind --opt "device=$tmp/project" project >/dev/null
docker volume create --driver local --opt type=none --opt o=bind,ro --opt "device=$tmp/project" reader >/dev/null
"$engine" shutdown
"$engine" start
test "$(docker volume inspect -f '{{index .Options "device"}}' project)" = "$tmp/project"
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" http://localhost/codeyard/inventory | \
    python3 -c 'import sys,json; assert {v["Name"]:v["Detail"] for v in json.load(sys.stdin)["Volumes"]} == dict.fromkeys(("project","reader"),sys.argv[1])' "$tmp/project"
for mode in shared dedicated; do
    flags=(--network none --label "io.codeyard.runtime=$mode")
    mkdir "$tmp/seed-$mode" "$tmp/nocopy-$mode"
    docker volume create --opt type=none --opt o=bind --opt "device=$tmp/seed-$mode" "seed-$mode" >/dev/null
    docker volume create --opt type=none --opt o=bind --opt "device=$tmp/nocopy-$mode" "nocopy-$mode" >/dev/null
    seed=$(docker create "${flags[@]}" -v "seed-$mode:/etc:ro" alpine cat /etc/alpine-release)
    test -s "$tmp/seed-$mode/alpine-release"
    docker start -a "$seed" >"$tmp/version-$mode"
    cmp "$tmp/seed-$mode/alpine-release" "$tmp/version-$mode"
    docker rm "$seed" >/dev/null
    echo retained >"$tmp/seed-$mode/alpine-release"
    test "$(docker run --rm "${flags[@]}" -v "seed-$mode:/etc:ro" alpine cat /etc/alpine-release)" = retained
    docker run --rm "${flags[@]}" -v "nocopy-$mode:/etc:nocopy" alpine sh -ec 'test ! -e /etc/alpine-release'
    test -z "$(ls -A "$tmp/nocopy-$mode")"
    docker volume rm "seed-$mode" "nocopy-$mode" >/dev/null
    grep -Fxq retained "$tmp/seed-$mode/alpine-release"
    id=$(docker run -d "${flags[@]}" -v project:/project --mount source=reader,target=/reader \
        --mount "source=project,target=/selected,volume-subpath=selected dir" \
        --mount source=reader,target=/input-file,volume-subpath=input alpine sleep 180)
    docker exec "$id" sh -ec 'test "$(cat /project/input)" = project-data; echo "$1" > /project/output; ! touch /reader/unwanted' sh "$mode"
    docker exec "$id" sh -ec 'test "$(cat /selected/entry)" = scoped; test ! -e /selected/input; test "$(cat /input-file)" = project-data; echo "$1" >/selected/created; ! echo write >/input-file' sh "$mode"
    test "$(cat "$tmp/project/selected dir/created")" = "$mode"
    test "$(cat "$tmp/project/output")" = "$mode"
    test "$(docker inspect -f '{{range .Mounts}}{{if eq .Destination "/project"}}{{.Type}} {{.Name}}{{end}}{{end}}' "$id")" = "volume project"
    docker stop -t 0 "$id" >/dev/null
    docker cp "$id:/project/output" "$tmp/offline"
    test "$(cat "$tmp/offline")" = "$mode"
    docker cp "$id:/selected/created" "$tmp/copied-subpath"
    test "$(cat "$tmp/copied-subpath")" = "$mode"
    docker cp "$id:/input-file" "$tmp/copied-file"
    test "$(cat "$tmp/copied-file")" = project-data
    if docker volume rm project >/dev/null 2>&1; then exit 1; fi
    docker rm "$id" >/dev/null
    if docker run --rm "${flags[@]}" --mount source=project,target=/view,volume-subpath=missing alpine true; then
        echo "missing volume-subpath accepted by $mode" >&2
        exit 1
    fi
    test ! -e "$tmp/project/missing"
done
docker volume rm project reader >/dev/null
test "$(cat "$tmp/project/input")" = project-data
test ! -e "$tmp/project/unwanted"
cat >"$tmp/compose.yaml" <<YAML
services:
  writer:
    image: alpine:3.22.8
    command: ["sh", "-ec", "cat /data/input > /data/compose-output"]
    volumes: ["files:/data"]
volumes:
  files:
    driver: local
    driver_opts:
      type: none
      o: bind
      device: "$tmp/project"
YAML
compose=("$engine" compose -p bindvol -f "$tmp/compose.yaml")
"${compose[@]}" up --exit-code-from writer
"${compose[@]}" down -v
test "$(cat "$tmp/project/compose-output")" = project-data
echo 'Named bind volumes, both VM modes, read-only export, offline copy and host data retention verified'
