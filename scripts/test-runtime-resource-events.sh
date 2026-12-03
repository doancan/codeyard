#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-resource-events.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
since=$(date +%s)
for mode in shared dedicated; do
    primary="$mode-initial"; secondary="$mode-extra"; volume="$mode-data"
    docker network create --label events=test "$primary" >/dev/null
    docker network create --label events=test "$secondary" >/dev/null
    docker volume create --label events=test "$volume" >/dev/null
    docker volume create --label events=other "$volume" >/dev/null
    test "$(docker volume inspect -f '{{.Labels.events}}' "$volume")" = test
    run=(docker run -d --network "$primary" --label "io.codeyard.runtime=$mode")
    id=$("${run[@]}" -v "$volume:/data" -v "$mode-auto:/implicit" alpine sleep 120)
    docker exec "$id" sh -ec 'echo verified >/data/check && echo implicit >/implicit/check'
    docker network connect "$secondary" "$id"
    if docker network connect "$secondary" "$id"; then exit 1; fi
    docker network disconnect "$secondary" "$id"
    if docker volume rm "$volume"; then exit 1; fi
    docker rm -f "$id" >/dev/null
    docker network rm "$primary" >/dev/null
    docker network prune -f --filter label=events=test >/dev/null
    docker volume rm "$volume" "$mode-auto" >/dev/null
    until=$(python3 -c 'import time; print("%.9f"%time.time())')
    events=(docker events --since "$since" --until "$until")
    for network in "$primary" "$secondary"; do
        test "$("${events[@]}" --filter "network=$network" --filter label=events=test --format '{{.Action}}')" = $'create\nconnect\ndisconnect\ndestroy'
        test "$("${events[@]}" --filter "network=$network" --filter event=connect --format '{{.Actor.Attributes.container}}')" = "$id"
    done
    for name in "$volume" "$mode-auto"; do
        test "$("${events[@]}" --filter "volume=$name" --format '{{.Action}}')" = $'create\nmount\nunmount\ndestroy'
    done
    test "$("${events[@]}" --filter "volume=$volume" --filter event=mount --filter label=events=test --format '{{.Actor.Attributes.destination}}')" = /data
    echo "$mode network membership, prune, volume mounts and idempotent creation verified"
done

# Keep the registry optional so the default test also runs offline.
id=$(docker run -d --network none alpine sleep 120)
docker exec "$id" sh -c 'echo persisted >/payload'
docker commit "$id" resource-check:snapshot >/dev/null
docker rm -f "$id" >/dev/null
docker tag resource-check:snapshot resource-check:alias
docker save -o "$tmp/export.tar" resource-check:alias
docker rmi resource-check:alias resource-check:snapshot >/dev/null
docker load -i "$tmp/export.tar"
test "$(docker run --rm resource-check:alias cat /payload)" = persisted
until=$(python3 -c 'import time; print("%.9f"%time.time())')
events=(docker events --since "$since" --until "$until" --filter type=image)
test "$("${events[@]}" --filter image=resource-check:snapshot --format '{{.Action}}')" = $'tag\nuntag\ndelete'
test "$("${events[@]}" --filter image=resource-check:alias --format '{{.Action}}')" = $'tag\nsave\nuntag\nload'
echo 'Image tags, archive transfer, untag and content deletion verified'

if [[ -n ${EVENTS_TEST_REGISTRY:-} ]]; then
    tag="$EVENTS_TEST_REGISTRY/resource-check:registry"
    docker tag resource-check:alias "$tag"
    docker push "$tag"
    docker rmi "$tag" >/dev/null
    docker pull "$tag"
    test "$(docker run --rm "$tag" cat /payload)" = persisted
    until=$(python3 -c 'import time; print("%.9f"%time.time())')
    test "$(docker events --since "$since" --until "$until" --filter type=image --filter "image=$tag" --format '{{.Action}}')" = $'tag\npush\nuntag\npull'
    echo 'Registry push and pull events verified'
fi
