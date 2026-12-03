#!/usr/bin/env bash
set -euo pipefail
engine=${1:?pass the runtime engine binary}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
peer=$(docker run -d --label io.codeyard.runtime=shared alpine sleep 319)
for mode in shared dedicated; do
    id=$(docker run -d --label "io.codeyard.runtime=$mode" --user 123:456 alpine sh -c 'sleep 317 & wait')
    for ((i=0; i<80; i++)); do
        if docker top "$id" -eo pid,ppid,uid,gid,state,comm -o args=INVOCATION >"$tmp/top" 2>/dev/null && grep -Eq 'sleep +sleep 317$' "$tmp/top"; then break; fi
        sleep .25
    done
    cat "$tmp/top"
    awk '
        NR==1 {if ($1!="PID" || $2!="PPID" || $3!="UID" || $4!="GID" || $5!="S" || $6!="COMMAND" || $7!="INVOCATION") exit 1; next}
        $3!=123 || $4!=456 || $5=="" {exit 1}
        $6=="sh" {parent=$1}
        $6=="sleep" && $7=="sleep" && $8==317 {child_parent=$2}
        END {if (!parent || parent!=child_parent || NR!=3) exit 1}
    ' "$tmp/top"
    docker stats --no-stream --format '{{.PIDs}}' "$id" | grep -qx 2
    docker top "$id" | awk 'NR==1 {if (NF!=2 || $1!="PID" || $2!="COMMAND") exit 1} END {if(NR!=3) exit 1}'
    if docker top "$id" -o bogus >"$tmp/error" 2>&1; then exit 1; fi
    grep -q 'unsupported process column' "$tmp/error"
    docker rm -f "$id" >/dev/null
done
docker rm -f "$peer" >/dev/null
