#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?supply the runtime engine path}
distro=${2:?specify debian or ubuntu}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store"
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
machine=("$runtime" machine)
export DOCKER_HOST="unix://$store/docker.sock"
"${machine[@]}" create dev --distro "$distro" --init systemd
"${machine[@]}" exec dev sh -ec '
    test -c /dev/full
    test "$(cat /proc/1/comm)" = systemd
    test "$(cat /proc/self/comm)" = cat
    test "$(cat /proc/sys/kernel/hostname)" = dev
    systemctl is-active multi-user.target
    cat >/etc/systemd/system/test-echo.service
    systemctl daemon-reload
    systemctl enable --now test-echo.service' <<'UNIT'
[Unit]
Description=Echo test
[Service]
ExecStart=/usr/bin/systemd-socket-activate --accept --inetd --listen=127.0.0.1:18080 /bin/cat
ExecStopPost=/bin/sh -c "cat /proc/sys/kernel/random/boot_id >>/var/tmp/test-echo.stopped"
[Install]
WantedBy=multi-user.target
UNIT
echo_request() {
    "${machine[@]}" exec dev bash -ec '
        exec 3<>/dev/tcp/127.0.0.1/18080
        echo probe >&3
        read -r -t 3 line <&3
        test "$line" = probe'
}
wait_for_echo() {
    # A simple unit enters active state as soon as systemd forks its process.
    local deadline=$((SECONDS + 10))
    until echo_request; do
        if ((SECONDS >= deadline)); then return 1; fi
        sleep 0.2
    done
}
wait_for_echo
processes=$(docker top codeyard-machine-dev)
grep -Eq '^[[:space:]]*1[[:space:]]+systemd[[:space:]]*$' <<<"$processes"
grep -q systemd-socket <<<"$processes"
services=$(docker top codeyard-machine-dev -o pid,comm,args)
grep -Eq '^[[:space:]]*1[[:space:]]+systemd[[:space:]]' <<<"$services"
grep -Fq '127.0.0.1:18080' <<<"$services"
boot=$("${machine[@]}" exec dev cat /proc/sys/kernel/random/boot_id)
"${machine[@]}" stop dev
[[ $(docker inspect -f '{{.State.ExitCode}}' codeyard-machine-dev) == 0 ]]
"${machine[@]}" start dev
[[ $("${machine[@]}" exec dev cat /var/tmp/test-echo.stopped) == "$boot" ]]
"${machine[@]}" exec dev systemctl is-active test-echo.service
wait_for_echo
"${machine[@]}" exec dev systemctl stop test-echo.service
if echo_request; then exit 1; fi
"${machine[@]}" delete dev
echo "$distro systemd PID 1, service traffic, shutdown hook and boot enablement verified"
