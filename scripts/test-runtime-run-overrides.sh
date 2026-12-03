#!/usr/bin/env bash
set -euo pipefail
cli=${1:?pass the packaged runtime launcher}
stage=$(mktemp -d /tmp/cy-run.XXXXXX)
export CODEYARD_RUNTIME_STORE="$stage/store" DOCKER_HOST="unix://$stage/store/docker.sock"
unset DOCKER_CONTEXT CY_REMOVE
trap '"$cli" shutdown >/dev/null 2>&1 || true; rm -rf "$stage"' EXIT
"$cli" start
seed=$(docker create --network none --label io.codeyard.runtime=shared alpine true)
docker commit -c 'ENTRYPOINT ["/bin/echo"]' -c 'CMD ["image-default"]' \
    -c 'ENV CY_REMOVE=image' -c 'WORKDIR /tmp' "$seed" run-fixture:test >/dev/null
docker rm "$seed" >/dev/null
export CY_FORWARD='host value=kept'
for mode in shared dedicated; do
    flags=(run "--$mode" --network=none)
    test "$("$cli" "${flags[@]}" run-fixture:test)" = image-default
    test "$("$cli" "${flags[@]}" --entrypoint /bin/pwd run-fixture:test)" = /tmp
    output=$("$cli" "${flags[@]}" --entrypoint= --workdir='/project/with spaces' -u 123:456 \
        --hostname=runtime-worker --env CY_FORWARD -e CY_REMOVE --env=CY_EMPTY= \
        run-fixture:test sh -ec 'test "${CY_REMOVE+x}" != x; test "${CY_EMPTY+x}" = x; printf "%s|%s|%s:%s|%s|%s" "$CY_FORWARD" "$PWD" "$(id -u)" "$(id -g)" "$(hostname)" "$1"' sh --entrypoint=literal)
    test "$output" = 'host value=kept|/project/with spaces|123:456|runtime-worker|--entrypoint=literal'
    if "$cli" "${flags[@]}" --entrypoint= run-fixture:test >"$stage/out" 2>"$stage/err"; then exit 1; fi
    grep -q 'no command specified' "$stage/err"
    if "$cli" "${flags[@]}" -w relative alpine true >"$stage/out" 2>"$stage/err"; then exit 1; fi
    grep -q 'working directory must be absolute' "$stage/err"
    id=$("$cli" "${flags[@]}" -d --entrypoint=/bin/sleep run-fixture:test 180)
    test "$("$cli" exec "$id" printenv CY_REMOVE)" = image
    test "$("$cli" exec --workdir=/ --user=123:456 --env=CY_FORWARD -e CY_REMOVE "$id" sh -ec 'test "${CY_REMOVE+x}" != x; printf "%s|%s|%s:%s" "$CY_FORWARD" "$PWD" "$(id -u)" "$(id -g)"')" = 'host value=kept|/|123:456'
    test "$("$cli" exec "$id" printenv CY_REMOVE)" = image
    "$cli" rm -f "$id" >/dev/null
    echo "$mode command, environment, identity and workdir overrides verified"
done
