#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?usage: test-runtime-build-cache-options.sh RUNTIME [DISPOSABLE_STORE]}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE=${2:-"$tmp/store"}
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT

mkdir "$tmp/context"
cp "$(dirname "$runtime")/guest/alpine.tar.gz" "$tmp/context/base.tar.gz"
cat >"$tmp/context/Custom" <<'DOCKERFILE'
FROM scratch
ADD base.tar.gz /
RUN test ! -e /sys/class/net/eth0 && cat /proc/sys/kernel/random/uuid > /token
DOCKERFILE
"$runtime" builder use native
build() {
    "$runtime" build "$@" --network none --label 'purpose=cache test' --label 'other=second' \
        -f Custom -t cache-options:local "$tmp/context" >"$tmp/build.log" 2>&1 || { cat "$tmp/build.log" >&2; return 1; }
}
token() { "$runtime" run --rm cache-options:local cat /token; }
build
first=$(token)
[[ "$first" =~ ^[[:xdigit:]]{8}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{12}$ ]]
build --no-cache=false
test "$(token)" = "$first"
grep -q CACHED "$tmp/build.log"
build --no-cache --pull
grep -Fx 'Using BuildKit: --no-cache' "$tmp/build.log"
second=$(token)
[[ "$second" =~ ^[[:xdigit:]]{8}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{12}$ ]]
test "$second" != "$first"
test "$("$runtime" inspect --format '{{index .Config.Labels "purpose"}}/{{index .Config.Labels "other"}}' cache-options:local)" = 'cache test/second'
test "$("$runtime" builder status)" = native

# An explicitly disabled option leaves an otherwise native build on its selected backend.
printf 'FROM scratch\nLABEL path=native\n' >"$tmp/context/Native"
"$runtime" build --no-cache=false --pull=false -f Native -t cache-options:native "$tmp/context"
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" http://localhost/codeyard/inventory | python3 -c '
import json,sys
builds=json.load(sys.stdin)["Builds"]
assert [(b["Builder"], b["State"]) for b in builds] == [("Native","succeeded")] + [("BuildKit","succeeded")]*3, builds
'
echo "Cache hit preserved $first; --no-cache produced $second"
