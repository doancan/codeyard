#!/usr/bin/env bash
# Exercise a Linux package upgrade in a fresh distro. Pass two ARM64 packages
# of the same format with increasing package versions.
set -euo pipefail
if [[ $# != 2 ]]; then echo "usage: $0 PREVIOUS_PACKAGE NEW_PACKAGE" >&2; exit 2; fi
previous=$(realpath "$1")
current=$(realpath "$2")
format=${current##*.}
[[ -f $previous && -f $current && ${previous##*.} == "$format" ]]
case $format in
    deb) image=ubuntu:24.04 ;;
    rpm) image=fedora:44 ;;
    *) echo 'expected DEB or RPM packages' >&2; exit 2 ;;
esac
docker run --rm --platform linux/arm64 \
    --mount "type=bind,src=$previous,dst=/tmp/previous.$format,readonly" \
    --mount "type=bind,src=$current,dst=/tmp/current.$format,readonly" "$image" bash -euc "$(cat <<'DISTRO'
format=$1
old=/tmp/previous.$format
new=/tmp/current.$format
if [[ $format == deb ]]; then
    export DEBIAN_FRONTEND=noninteractive
    for pkg in "$old" "$new"; do test "$(dpkg-deb -f "$pkg" Package)" = codeyard-runtime; done
    version() { dpkg-query -W -f='${Version}' codeyard-runtime; }
    expected=$(dpkg-deb -f "$new" Version)
    dpkg --compare-versions "$(dpkg-deb -f "$old" Version)" lt "$expected"
    apt-get update -qq
    install_package() { apt-get install -qy --no-install-recommends "$1"; }
    install_package "$old"
else
    for pkg in "$old" "$new"; do test "$(rpm -qp --qf '%{NAME}' "$pkg")" = codeyard-runtime; done
    version() { rpm -q --qf '%{VERSION}-%{RELEASE}' codeyard-runtime; }
    expected=$(rpm -qp --qf '%{VERSION}-%{RELEASE}' "$new")
    dnf install -qy --setopt=install_weak_deps=False "$old"
    install_package() { dnf upgrade -qy --setopt=install_weak_deps=False "$1"; }
fi
before=$(version)
test "$before" != "$expected"
useradd --create-home cyfixture
cd /home/cyfixture
cat >compose.yaml <<'YAML'
services:
  solo:
    image: alpine
    labels:
      io.codeyard.runtime: dedicated
    network_mode: none
    command: sleep 600
    volumes:
      - records:/records
  shared:
    image: alpine
    labels:
      io.codeyard.runtime: shared
    network_mode: none
    command: sleep 600
volumes:
  records: {}
YAML
chmod 644 compose.yaml
compose() { runuser -u cyfixture -- codeyard-runtime compose -p migration "$@"; }
shutdown() { runuser -u cyfixture -- codeyard-runtime shutdown; }
trap shutdown EXIT
compose up -d
token=$(cat /proc/sys/kernel/random/uuid)
for service in solo shared; do
    compose exec -T "$service" sh -ec 'printf %s "$1" >/root/proof' sh "$token-$service"
done
compose exec -T solo sh -ec 'printf %s "$1" >/records/proof' sh "$token"
ids=$(compose ps -q | sort)
test "$(wc -l <<<"$ids")" -eq 2
compose stop -t 1
shutdown
install_package "$new"
test "$(version)" = "$expected"
compose start
test "$(compose ps -q | sort)" = "$ids"
for service in solo shared; do
    test "$(compose exec -T "$service" cat /root/proof)" = "$token-$service"
done
test "$(compose exec -T solo cat /records/proof)" = "$token"
compose down -v -t 1
echo "$format ARM64 $before -> $expected: both container IDs, both roots and named-volume content survived."
DISTRO
)" -- "$format"
