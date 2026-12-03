#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-untagged-transfer.sh ENGINE [PEER_CONTEXT]}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
tag=transfer-test:current
cid=$(docker run -d --network none --label io.codeyard.runtime=shared alpine sleep 300)
docker exec "$cid" sh -c 'echo first >/version'
old=$(docker commit "$cid" "$tag")
docker exec "$cid" sh -c 'echo second >/version'
current=$(docker commit "$cid" "$tag")
docker rm -f "$cid" >/dev/null
docker save -o "$tmp/both.tar" "$old" "$tag"
docker save -o "$tmp/old.tar" "$old"
python3 - "$tmp" "$old" "$current" <<'PY'
import hashlib, json, sys, tarfile
from pathlib import Path
root, old, current = sys.argv[1:]
for name, expected in [("both", {old, current}), ("old", {old})]:
    with tarfile.open(Path(root) / (name + ".tar")) as src:
        manifest = json.load(src.extractfile("manifest.json"))
        tags = {"sha256:" + hashlib.sha256(src.extractfile(entry["Config"]).read()).hexdigest():
                entry.get("RepoTags") or [] for entry in manifest}
    assert set(tags) == expected and not tags[old], tags
    if current in tags:
        assert len(tags[current]) == 1 and tags[current][0].endswith("transfer-test:current"), tags
PY
docker image rm "$old" >/dev/null
docker load -i "$tmp/old.tar" | grep -F "Loaded image ID: $old"
test "$(docker image inspect -f '{{.Id}}' "$tag")" = "$current"
docker image rm "$tag" "$old" >/dev/null
docker load -i "$tmp/both.tar" >/dev/null
test "$(docker image inspect -f '{{len .RepoTags}}' "$old")" = 0
test "$(docker image inspect -f '{{.Id}}' "$tag")" = "$current"
test "$(docker run --rm --network none "$old" cat /version)" = first
test "$(docker run --rm --network none "$tag" cat /version)" = second
echo "Untagged ID and moved tag restored together with separate runnable contents"
if [[ -n ${2:-} ]]; then
    peer=(docker --context "$2")
    # Containerd-backed stores can report the manifest digest as the image ID.
    loaded=$("${peer[@]}" load -i "$tmp/old.tar")
    peer_id=${loaded##*Loaded image ID: }
    [[ $peer_id =~ ^sha256:[0-9a-f]{64}$ ]]
    trap '"${peer[@]}" image rm "$peer_id" >/dev/null 2>&1 || true; "$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
    test "$("${peer[@]}" run --rm --pull never --network none "$peer_id" cat /version)" = first
    "${peer[@]}" save -o "$tmp/peer.tar" "$peer_id"
    docker image rm "$old" >/dev/null
    docker load -i "$tmp/peer.tar" >/dev/null
    test "$(docker run --rm --network none "$old" cat /version)" = first
    test "$(docker image inspect -f '{{.Id}}' "$tag")" = "$current"
    echo "Image ID round trip verified with $2"
fi
