#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?usage: test-runtime-build-tags.sh RUNTIME [DISPOSABLE_STORE]}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE=${2:-"$tmp/store"}
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
mkdir "$tmp/context"
ctx="$tmp/context"
printf 'FROM scratch\nARG VERSION\nLABEL version=$VERSION\n' >"$ctx/Dockerfile"
"$runtime" builder use native
a=multi-name:first
b=multi-name:second
id() { "$runtime" inspect --type image --format '{{.Id}}' "$1"; }
old=$("$runtime" build-native --build-arg VERSION=one -t "$a" --tag "$b" -t "$a" "$ctx")
test "$(id "$a")" = "$old"
test "$(id "$b")" = "$old"
printf 'FROM scratch\nCOPY missing /missing\n' >"$ctx/Bad"
if "$runtime" build -f Bad -t "$a" --tag "$b" "$ctx"; then exit 1; fi
if "$runtime" build -t "$a" -t alpine:3.22.8 -t "$b" "$ctx"; then exit 1; fi
test "$(id "$a")" = "$old"
test "$(id "$b")" = "$old"

"$runtime" build -t "$a" -t "$b" --build-arg VERSION=two "$ctx" >"$tmp/two" &
pid=$!
"$runtime" build --tag="$b" --tag="$a" --build-arg VERSION=three "$ctx" >"$tmp/three"
wait "$pid"
winner=$(id "$a")
test "$(id "$b")" = "$winner"
[[ "$winner" == "$(cat "$tmp/two")" || "$winner" == "$(cat "$tmp/three")" ]]
test "$winner" != "$old"

echo marker >"$ctx/marker"
printf 'FROM scratch\nADD marker /marker\n' >"$ctx/Other"
"$runtime" build -f Other -t "$a" --tag "$b" "$ctx"
fallback=$(id "$a")
test "$(id "$b")" = "$fallback"
test "$winner" != "$fallback"
# Either protected name, including an implicit :latest, must reject the
# entire request before a provisional name is created or an old name moves.
base=$(id alpine:3.22.8)
for protected in alpine alpine:3.22.8; do
    for position in first last; do
        tags=(-t "$a" -t multi-name:provisional)
        if [[ $position == first ]]; then tags=(-t "$protected" "${tags[@]}"); else tags+=(-t "$protected"); fi
        if "$runtime" build --builder buildkit "${tags[@]}" "$ctx" >"$tmp/invalid" 2>&1; then exit 1; fi
        grep -F 'cannot replace the bundled Alpine image' "$tmp/invalid"
        test "$(id "$a")" = "$fallback"
        test "$(id "$protected")" = "$base"
        if id multi-name:provisional; then exit 1; fi
    done
done

# Two queued workers publish the same pair, including a repeated tag.
"$runtime" build --builder buildkit --build-arg VERSION=four -t "$a" -t "$b" -t "$a" "$ctx" >"$tmp/four" 2>&1 &
pid=$!
"$runtime" build --builder buildkit --build-arg VERSION=five -t "$b" -t "$a" "$ctx"
wait "$pid"
"$runtime" shutdown
"$runtime" start
final=$(id "$a")
test "$(id "$b")" = "$final"
test "$fallback" != "$final"
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" http://localhost/codeyard/inventory | python3 -c '
import json,sys
builds=json.load(sys.stdin)["Builds"]
assert len(builds)==7, builds
for b in builds:
    assert len(b["Tags"])==2 and set(b["Tags"])=={"index.docker.io/library/multi-name:first","index.docker.io/library/multi-name:second"}, b
assert builds[0]["Builder"]=="BuildKit" and builds[0]["ImageID"]==sys.argv[1]
assert sum(b["Builder"]=="BuildKit" and b["State"]=="succeeded" for b in builds)==3
assert sum(b["Builder"]=="Native" and b["State"]=="succeeded" for b in builds)==3
assert sum(b["State"]=="failed" for b in builds)==1
' "$final"
echo "Both native tags resolved to $winner and both BuildKit tags survived restart as $final"
