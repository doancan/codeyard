#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?supply the runtime engine path}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store"
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
machine=("$runtime" machine)
"${machine[@]}" create dev --init openrc
"${machine[@]}" exec dev sh -ec '
    grep -Fxq "127.0.1.1 dev" /etc/hosts
    grep -q " host.docker.internal$" /etc/hosts
    apk add --no-cache busybox-extras
    mkdir -p /srv/www
    echo served >/srv/www/index.html
    cat >/etc/init.d/test-http
    chmod 755 /etc/init.d/test-http
    rc-update add test-http default
    rc-service test-http start' <<'SERVICE'
#!/sbin/openrc-run
command=/usr/sbin/httpd
command_args="-f -p 127.0.0.1:8080 -h /srv/www"
command_background=yes
pidfile=/run/test-http.pid
stop_post() {
    cat /proc/sys/kernel/random/boot_id >>/srv/stopped
}
SERVICE
get_page() {
    "${machine[@]}" exec dev wget -qO- http://127.0.0.1:8080/
}
[[ $(get_page) == served ]]
boot=$("${machine[@]}" exec dev cat /proc/sys/kernel/random/boot_id)
"${machine[@]}" stop dev
"${machine[@]}" start dev
[[ $("${machine[@]}" exec dev cat /srv/stopped) == "$boot" ]]
[[ $(get_page) == served ]]
"${machine[@]}" exec dev rc-service test-http stop
if get_page; then exit 1; fi
"${machine[@]}" delete dev
echo "OpenRC HTTP service start, shutdown hook, boot enablement and manual stop verified"
