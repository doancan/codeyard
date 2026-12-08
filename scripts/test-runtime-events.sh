#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-events.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    if [[ -n ${watcher:-} ]]; then kill "$watcher" 2>/dev/null || true; wait "$watcher" 2>/dev/null || true; fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
wait_line() {
    for ((i=0;i<200;i++)); do
        if grep -Fxq "$1" "$tmp/live"; then return; fi
        sleep .1
    done
    cat "$tmp/live" >&2
    return 1
}
for mode in shared dedicated; do
    name="watched-$mode"
    since=$(date +%s)
    filters=(--filter type=container --filter "container=$name" --filter label=events=check)
    docker events --since "$since" "${filters[@]}" --format '{{.Action}}' >"$tmp/live" &
    watcher=$!
    id=$(docker run -d --network none --name "$name" --label "io.codeyard.runtime=$mode" --label events=check \
        --health-cmd 'test -f /ready' --health-interval 500ms --health-retries 3 alpine sh -c 'while test ! -f /quit; do sleep .2; done; exit 17')
    wait_line 'health_status: unhealthy'
    if docker exec "$id" sh -c 'exit 23'; then exit 1; else test "$?" = 23; fi
    docker exec "$id" touch /ready
    wait_line 'health_status: healthy'
    docker pause "$id" >/dev/null
    docker unpause "$id" >/dev/null
    docker exec "$id" touch /quit
    test "$(docker wait "$id")" = 17
    docker rm "$id" >/dev/null
    wait_line destroy
    kill "$watcher"; wait "$watcher" || true; unset watcher
    printf '%s\n' create start 'health_status: unhealthy' 'health_status: healthy' pause unpause die destroy >"$tmp/expected"
    grep -v '^exec_' "$tmp/live" >"$tmp/lifecycle"
    diff -u "$tmp/expected" "$tmp/lifecycle"
    until=$(python3 -c 'import time; print("%.9f"%time.time())')
    history=(docker events --since "$since" --until "$until" "${filters[@]}")
    "${history[@]}" --format '{{.Action}}' >"$tmp/history"
    diff -u "$tmp/live" "$tmp/history"
    grep '^exec_' "$tmp/live" >"$tmp/executions"
    : >"$tmp/expected-exec"
    for cmd in 'sh -c exit 23' 'touch /ready' 'touch /quit'; do
        printf '%s\n' "exec_create: $cmd" "exec_start: $cmd" exec_die >>"$tmp/expected-exec"
    done
    diff -u "$tmp/expected-exec" "$tmp/executions"
    for action in exec_create exec_start exec_die; do
        "${history[@]}" --filter "event=$action" --format '{{index .Actor.Attributes "execID"}}' >"$tmp/$action"
    done
    diff -u "$tmp/exec_create" "$tmp/exec_start"
    diff -u "$tmp/exec_create" "$tmp/exec_die"
    test "$(sort -u "$tmp/exec_die" | grep -Ec '^[0-9a-f]{64}$')" = 3
    test "$("${history[@]}" --filter event=exec_die --format '{{index .Actor.Attributes "exitCode"}}')" = $'23\n0\n0'
    test "$("${history[@]}" --filter event=die --format '{{index .Actor.Attributes "exitCode"}}')" = 17
    test "$("${history[@]}" --filter event=health_status --format '{{.Action}}')" = $'health_status: unhealthy\nhealth_status: healthy'
    test -z "$("${history[@]}" --filter label=missing --format '{{.Action}}')"
    echo "$mode live events, ordered history, health changes and exit code verified"
done

id=$(docker run -d --network none --name event-actions alpine sleep 180)
holder=$(docker create --name event-occupied alpine true)
rename_status() {
    curl --silent --show-error --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -o "$tmp/rename-response" -w '%{http_code}' \
        -X POST "http://localhost/containers/$id/rename?name=$1"
}
test "$(rename_status /event-actions)" = 400
test "$(rename_status //event-invalid)" = 400
test "$(rename_status event-occupied)" = 409
grep -Fq "$holder" "$tmp/rename-response"
test "$(docker inspect -f '{{.Name}}' "$id")" = /event-actions
docker rename "$id" /event-renamed
docker exec event-renamed true
docker rm "$holder" >/dev/null
docker update --restart=no "$id" >/dev/null
docker restart -t 0 "$id" >/dev/null
docker stop -t 0 "$id" >/dev/null
docker start "$id" >/dev/null
docker kill "$id" >/dev/null
docker rm "$id" >/dev/null
until=$(python3 -c 'import time; print("%.9f"%time.time())')
actions=(docker events --since "$since" --until "$until" --filter "container=$id")
for action in rename update restart stop kill; do
    test "$("${actions[@]}" --filter "event=$action" --format '{{.Actor.Attributes.name}}')" = event-renamed
done
test "$("${actions[@]}" --filter event=rename --format '{{index .Actor.Attributes "oldName"}}')" = /event-actions
test "$("${actions[@]}" --filter event=kill --format '{{index .Actor.Attributes "signal"}}')" = 9
echo 'Rename, update, restart, stop and signal events verified'
