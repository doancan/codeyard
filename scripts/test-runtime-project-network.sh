#!/usr/bin/env bash
# Test project name updates and Ethernet isolation through the Docker API.
set -euo pipefail
engine="${1:?usage: test-runtime-project-network.sh ENGINE [dedicated|shared]}"
backend=${2:-dedicated}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
docker network create --subnet 192.0.2.0/24 project >/dev/null
docker network create --subnet 198.51.100.0/24 separate >/dev/null
# The shared filesystem may take a moment to deliver a new network generation.
wait_for_name() {
    docker exec "$client" sh -ec '
        for i in 1 2 3 4 5; do
            grep -qw localhost /etc/hosts
            if grep -qw "$1" /etc/hosts; then exit 0; fi
            sleep 1
        done
        exit 1' sh "$1"
}
run=(docker run -d --label "io.codeyard.runtime=$backend")
client=$("${run[@]}" --network project alpine sleep 180)
docker exec "$client" true
site=$(docker create --label "io.codeyard.runtime=$backend" --network project --network-alias web --ip 192.0.2.42 --name site busybox:1.37 \
    sh -ec 'echo project-http >/tmp/index.html; exec httpd -f -p 8080 -h /tmp')
assert_unpublished() {
    docker exec "$client" sh -ec '
        for i in 1 2 3 4 5; do
            grep -qw localhost /etc/hosts
            if ! grep -Eq "(^|[[:space:]])(site|web)([[:space:]]|$)" /etc/hosts; then exit 0; fi
            sleep 1
        done
        exit 1'
}
assert_unpublished
docker start "$site" >/dev/null
docker exec "$site" true
docker exec "$site" sh -ec 'ip -4 addr show | grep -q "192.0.2.42/24"'
# Cross-check the Docker network endpoint against both container inspect and the guest.
member() {
    docker network inspect -f "{{range \$id, \$ep := .Containers}}{{if eq \$id \"$1\"}}{{.Name}} {{.EndpointID}} {{.MacAddress}} {{.IPv4Address}}{{end}}{{end}}" project
}
iface=eth1
if [[ $backend == shared ]]; then iface=eth0; fi
mac=$(docker exec "$site" cat "/sys/class/net/$iface/address")
endpoint=$(docker inspect -f '{{(index .NetworkSettings.Networks "project").EndpointID}}' "$site")
test "${#endpoint}" -eq 64
test "$(docker inspect -f '{{(index .NetworkSettings.Networks "project").MacAddress}}' "$site")" = "$mac"
test "$(member "$site")" = "site $endpoint $mac 192.0.2.42/24"
docker pause "$site" >/dev/null
test "$(member "$site")" = "site $endpoint $mac 192.0.2.42/24"
docker unpause "$site" >/dev/null
wait_for_name web
body=$(docker exec "$client" wget -T 5 -qO- http://web:8080/)
test "$body" = project-http
docker stop "$site" >/dev/null
assert_unpublished
docker start "$site" >/dev/null
docker exec "$site" true
wait_for_name web
test "$(docker exec "$client" wget -T 5 -qO- http://web:8080/)" = project-http
docker stop "$client" >/dev/null
test -z "$(member "$client")"
outsider=$("${run[@]}" --network separate alpine sleep 180)
test -z "$(member "$outsider")"
docker exec "$outsider" sh -ec 'grep -qw localhost /etc/hosts; if grep -qw web /etc/hosts; then exit 1; fi; if [ "$1" = dedicated ]; then ip route replace 192.0.2.42/32 dev eth1; fi; ! timeout 5 wget -T 2 -qO- http://192.0.2.42:8080/' sh "$backend"
docker rm -f "$outsider" >/dev/null
docker start "$client" >/dev/null
test -n "$(member "$client")"
body=$(docker exec "$client" wget -T 5 -qO- http://site:8080/)
test "$body" = project-http
# Keep reading inside the VM while the host atomically replaces its records.
docker exec "$client" sh -ec '
    touch /tmp/reader-ready
    while [ ! -e /tmp/reader-stop ]; do
        grep -qw localhost /etc/hosts
        grep -qw host.docker.internal /etc/hosts
        grep -qw "$1" /etc/hosts
        sleep 0.01
    done' sh "$(docker inspect -f '{{.Name}}' "$client" | cut -c2-)" &
reader=$!
docker exec "$client" sh -ec 'while [ ! -f /tmp/reader-ready ]; do sleep 0.01; done'
for n in 1 2 3 4 5; do
    docker rename "$site" "site-$n"
    wait_for_name "site-$n"
done
test "$(member "$site")" = "site-5 $endpoint $mac 192.0.2.42/24"
docker exec "$client" sh -ec '
    ! grep -Eq "(^|[[:space:]])(site|site-[1-4])([[:space:]]|$)" /etc/hosts || exit 1
    for name in site-5 web; do test "$(wget -T 5 -qO- "http://$name:8080/")" = project-http; done'
docker rm -f "$site" >/dev/null
test -z "$(member "$site")"
docker exec "$client" sh -ec '
    for i in 1 2 3 4 5; do
        grep -qw localhost /etc/hosts
        if ! grep -qw web /etc/hosts; then touch /tmp/reader-stop; exit 0; fi
        sleep 1
    done
    exit 1'
wait "$reader"
docker rm -f "$client" >/dev/null
docker network rm project separate >/dev/null
echo "$backend project alias, static IP, Ethernet isolation, restart and uninterrupted hosts reads during alias updates verified"
