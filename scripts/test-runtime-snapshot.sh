#!/usr/bin/env bash
# Exercise live snapshots and volume boundaries with real Docker containers.
set -euo pipefail
engine="${1:?usage: test-runtime-snapshot.sh PATH_TO_ENGINE}"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
flags=(--label io.codeyard.runtime=dedicated --network none)
base=$(docker run -d "${flags[@]}" alpine sleep 180)
docker exec "$base" sh -ec 'mkdir /mountpoint; echo original >/mountpoint/lower; echo obsolete >/obsolete'
docker commit "$base" snapshot-base:test >/dev/null
docker rm -f "$base" >/dev/null
id=$(docker run -d "${flags[@]}" -v snapshot-data:/mountpoint -e SNAPSHOT_VALUE=retained snapshot-base:test sleep 180)
docker exec "$id" sh -ec 'echo private >/mountpoint/volume-only; echo persisted >/change; chmod 750 /change; ln -s /change /link; rm /obsolete'
docker export -o "$tmp/export.tar" "$id"
python3 - "$tmp/export.tar" <<'PY'
import sys, tarfile
with tarfile.open(sys.argv[1]) as archive:
    assert archive.extractfile("change").read() == b"persisted\n"
    assert archive.getmember("change").mode == 0o750
    assert archive.getmember("link").linkname == "/change"
    assert archive.extractfile("mountpoint/lower").read() == b"original\n"
    assert "mountpoint/volume-only" not in archive.getnames()
    assert "obsolete" not in archive.getnames()
    assert not any(n.startswith(("proc/", "sys/", "dev/pts/")) for n in archive.getnames())
PY
docker pause "$id" >/dev/null
docker commit "$id" snapshot-final:test >/dev/null
[[ $(docker inspect -f '{{.State.Paused}}' "$id") == true ]]
docker unpause "$id" >/dev/null
docker rm -f "$id" >/dev/null
docker run --rm "${flags[@]}" snapshot-final:test sh -ec '
    test "$SNAPSHOT_VALUE" = retained
    test "$(cat /link)" = persisted
    test "$(cat /mountpoint/lower)" = original
    test ! -e /mountpoint/volume-only && test ! -e /obsolete'
echo "Dedicated export and runnable commit preserve changes, image configuration and underlying volume directories"
