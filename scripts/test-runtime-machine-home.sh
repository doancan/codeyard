#!/usr/bin/env bash
# Exercise a disposable host home and keep runtime state outside the share.
set -euo pipefail
runtime="${1:?usage: test-runtime-machine-home.sh RUNTIME DISTRO}"
distro="${2:?specify a distro}"
tmp=$(mktemp -d)
# Keep the host-visible path (including spaces) identical on both sides.
host_home="$tmp/host home"
export CODEYARD_RUNTIME_STORE="$tmp/store"
mkdir -m 700 "$host_home"
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
echo from-host >"$host_home/input"
chmod 600 "$host_home/input"
ln -s input "$host_home/host-link"
machine=("$runtime" machine)
env HOME="$host_home" "${machine[@]}" create dev --distro "$distro" --user devuser --share-home
"${machine[@]}" exec dev sh -ec '
    test "$(id -un)" = devuser && test "$(id -u):$(id -g)" = "$2"
    test "$PWD" = "$1" && test "$HOME" = "$1"
    test "$(awk -F: -v u=devuser '\''$1 == u {print $6}'\'' /etc/passwd)" = "$1"
    test "$(cat host-link)" = from-host
    ln -s output guest-link
    umask 077; echo from-guest > output' sh "$host_home" "$(id -u):$(id -g)"
[[ $(readlink "$host_home/guest-link") == output && $(cat "$host_home/guest-link") == from-guest && -O "$host_home/output" ]]
"${machine[@]}" stop dev
echo after-stop >"$host_home/input"
"${machine[@]}" start dev
[[ $(printf 'cat "$HOME/input"\n' | "${machine[@]}" shell dev) == after-stop ]]
"${machine[@]}" delete dev
[[ $(cat "$host_home/input") == after-stop && $(cat "$host_home/output") == from-guest ]]
echo "$distro host home path, identity, read/write access and restart verified"
