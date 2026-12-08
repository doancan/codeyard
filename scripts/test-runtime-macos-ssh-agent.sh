#!/usr/bin/env bash
# Use only a fresh agent and key. The pinned Alpine ISO supplies guest OpenSSH.
set -euo pipefail
launcher=${1:?provide the macOS runtime launcher}
iso=${2:-$(dirname "$launcher")/cache/alpine-virt-3.22.8-aarch64.iso}
stage=$(mktemp -d /tmp/cy-ssh.XXXXXX)
export CODEYARD_RUNTIME_STORE="$stage/store" DOCKER_HOST="unix://$stage/store/docker.sock"
unset DOCKER_CONTEXT
export SSH_AUTH_SOCK="$stage/agent"
ssh-agent -D -a "$SSH_AUTH_SOCK" >"$stage/agent.log" 2>&1 &
agent_pid=$!
cleanup() {
    "$launcher" shutdown >/dev/null 2>&1 || true
    kill "$agent_pid" 2>/dev/null || true
    wait "$agent_pid" 2>/dev/null || true
    rm -rf "$stage"
}
trap cleanup EXIT
for ((i=0;i<100;i++)); do [[ -S $SSH_AUTH_SOCK ]] && break; sleep .05; done
ssh-keygen -q -t ed25519 -N '' -f "$stage/key"
ssh-add "$stage/key"
mkdir "$stage/tools"
cp "$stage/key.pub" "$stage/tools/key.pub"
printf 'probe %s\n' "$(cat "$stage/key.pub")" > "$stage/allowed"
for entry in 'openssh-client-common ssh-add' 'openssh-keygen ssh-keygen'; do
    read -r package binary <<< "$entry"
    tar -xOf "$iso" "apks/aarch64/$package-10.0_p1-r11.apk" |
        tar -xOzf - "usr/bin/$binary" > "$stage/tools/$binary"
    chmod +x "$stage/tools/$binary"
done
"$launcher" start
source_socket=/run/host-services/ssh-auth.sock
for mode in shared dedicated standalone; do
    backend=$mode
    if [[ $mode == standalone ]]; then backend=dedicated; fi
    run=(docker run --network none --label "io.codeyard.runtime=$backend")
    if [[ $mode == standalone ]]; then
        for ((i=0;i<17;i++)); do run+=(--tmpfs "/scratch$i"); done
    fi
    mount=(-v "$source_socket:/agent:ro")
    if [[ $mode == dedicated ]]; then mount=(--mount "type=bind,src=$source_socket,dst=/agent"); fi
    id=$("${run[@]}" -d "${mount[@]}" -e SSH_AUTH_SOCK=/agent -v "$stage/tools:/tools:ro" alpine sleep 180)
    if [[ $mode != standalone ]]; then docker run --rm --network "container:$id" alpine sh -ec 'test ! -e /agent && test ! -e /run/host-services/ssh-auth.sock'; fi
    for cycle in first restarted; do
        if [[ $cycle == restarted ]]; then docker restart "$id" >/dev/null; fi
        docker exec -u 65534 "$id" /tools/ssh-add -L | cmp - "$stage/key.pub"
        if docker exec "$id" /tools/ssh-add -D; then exit 1; fi
        challenge=$(openssl rand -hex 32)
        printf '%s' "$challenge" | docker exec -i -u 65534 "$id" /tools/ssh-keygen -Y sign -f /tools/key.pub -n codeyard >"$stage/signature"
        printf '%s' "$challenge" | ssh-keygen -Y verify -f "$stage/allowed" -I probe -n codeyard -s "$stage/signature"
    done
    docker rm -f "$id" >/dev/null
    echo "$mode: explicit agent mount, non-root signature, host verification and restart passed"
done
