#!/usr/bin/env bash
# Validate real distro logins and persistent homes on a private runtime.
set -euo pipefail
runtime="${1:?usage: test-runtime-machine.sh RUNTIME [--sudo] DISTRO [DISTRO ...]}"
shift
with_sudo=false
login_options=(--user devuser)
if [[ ${1:-} == --sudo ]]; then
    login_options+=(--sudo)
    with_sudo=true
    shift
fi
for distro in "${@:?specify at least one distribution}"; do
    (
        tmp=$(mktemp -d)
        export CODEYARD_RUNTIME_STORE="$tmp/store"
        trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
        machine=("$runtime" machine)
        "${machine[@]}" create dev --distro "$distro" "${login_options[@]}"
        "${machine[@]}" exec dev sh -ec '
            . /etc/os-release
            test "$ID" = "$1"
            test "$(cat /proc/sys/kernel/hostname)" = dev
            test -c /dev/ptmx && test -c /dev/tty
            test "$(id -un)" = devuser && test "$(id -u)" -ge 1000
            test "$HOME" = /home/devuser && test "$PWD" = "$HOME"
            test "$USER" = devuser && test "$LOGNAME" = devuser
            test ! -w /etc/passwd
            echo from-machine > marker' sh "$distro"
        if "$with_sudo"; then
            "${machine[@]}" exec dev sudo -n sh -ec 'test "$(id -u)" = 0; echo admin >/root/machine-admin'
            "${machine[@]}" exec dev test ! -r /root/machine-admin
        fi
        "${machine[@]}" stop dev
        "${machine[@]}" start dev
        [[ $(printf 'cat "$HOME/marker"\n' | "${machine[@]}" shell dev) == from-machine ]]
        if "$with_sudo"; then
            [[ $("${machine[@]}" exec dev sudo -n cat /root/machine-admin) == admin ]]
        fi
        "${machine[@]}" delete dev
        [[ $("${machine[@]}" list --json) == '[]' ]]
        echo "$distro machine login, shell and persistent home verified"
    )
done
