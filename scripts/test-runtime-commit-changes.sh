#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-commit-changes.sh ENGINE [REFERENCE_CONTEXT]}
stage=$(mktemp -d)
cli=(docker)
id=
image=
if [[ $# == 2 ]]; then
    cli=(docker --context "$2")
else
    export CODEYARD_RUNTIME_STORE="$stage/store" DOCKER_HOST="unix://$stage/store/docker.sock"
    unset DOCKER_CONTEXT
    "$engine" start
fi
cleanup() {
    if [[ $# == 0 ]]; then "$engine" shutdown >/dev/null 2>&1 || true
    else
        if [[ -n $id ]]; then "${cli[@]}" rm -f "$id" >/dev/null || true; fi
        if [[ -n $image ]]; then "${cli[@]}" image rm "$image" >/dev/null || true; fi
    fi
    rm -rf "$stage"
}
if [[ $# == 2 ]]; then trap 'cleanup reference' EXIT; else trap cleanup EXIT; fi
for backend in shared dedicated; do
    id=$("${cli[@]}" create --network none -e ORIGIN=old -w /tmp --label "io.codeyard.runtime=$backend" alpine:3.22.8 true)
    image=$("${cli[@]}" commit \
        -c 'ENV ORIGIN=new PREVIOUS="$ORIGIN"' \
        -c 'ENV MESSAGE="$PREVIOUS to $ORIGIN" PORT=8081' \
        -c 'LABEL summary="$MESSAGE"' -c 'WORKDIR session' \
        -c 'USER 123:456' -c 'EXPOSE $PORT/udp 8082-8083/tcp' \
        -c 'VOLUME ["/data"]' -c 'ONBUILD ENV CHILD=yes' \
        -c 'STOPSIGNAL SIGUSR1' -c 'HEALTHCHECK --start-interval=2s CMD true' \
        -c 'ENTRYPOINT ["/bin/sh","-c"]' \
        -c 'CMD ["echo \"$(id -u):$(id -g) $MESSAGE $PWD\""]' "$id")
    "${cli[@]}" image inspect "$image" >"$stage/image.json"
    python3 - "$stage/image.json" <<'PY'
import json, sys
c = json.load(open(sys.argv[1]))[0]["Config"]
assert c["Labels"]["summary"] == "old to new", c
assert c["WorkingDir"] == "/tmp/session" and c["User"] == "123:456", c
assert set(c["ExposedPorts"]) == {"8081/udp", "8082/tcp", "8083/tcp"}, c
assert "/data" in c["Volumes"] and c["OnBuild"] == ["ENV CHILD=yes"], c
assert c["StopSignal"] == "SIGUSR1", c
assert c["Healthcheck"]["Test"] == ["CMD-SHELL", "true"] and c["Healthcheck"]["StartInterval"] == 2000000000, c
PY
    test "$("${cli[@]}" run --rm --network none "$image")" = '123:456 old to new /tmp/session'
    test "$("${cli[@]}" inspect -f '{{.State.Status}}' "$id")" = created
    if "${cli[@]}" commit -c 'RUN echo invalid' "$id"; then exit 1; fi
    "${cli[@]}" image rm "$image" >/dev/null
    image=$("${cli[@]}" commit -c 'ENTRYPOINT echo "$ORIGIN"' "$id")
    test "$("${cli[@]}" run --rm --network none "$image")" = old
    test "$("${cli[@]}" image inspect -f '{{len .Config.Cmd}}' "$image")" = 0
    "${cli[@]}" image rm "$image" >/dev/null
    "${cli[@]}" rm "$id" >/dev/null
    id=
    image=
    echo "Verified ordered commit changes and executable $backend images"
done
