#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-copy-owner.sh ENGINE}
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/store" DOCKER_HOST="unix://$stage/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
python3 - "$stage/payload.tar" <<'PY'
import io, sys, tarfile

with tarfile.open(sys.argv[1], 'w') as out:
    for name, kind, uid, gid in [
        ('tree', tarfile.DIRTYPE, 1101, 1201),
        ('tree/file', tarfile.REGTYPE, 1102, 1202),
        ('tree/symlink', tarfile.SYMTYPE, 1103, 1203),
        ('tree/hardlink', tarfile.LNKTYPE, 1102, 1202),
    ]:
        entry = tarfile.TarInfo(name)
        entry.type, entry.uid, entry.gid = kind, uid, gid
        entry.mode = 0o755 if entry.isdir() else 0o644
        if entry.issym():
            entry.linkname = 'file'
        if entry.islnk():
            entry.linkname = 'tree/file'
        if entry.isfile():
            entry.size = 5
        out.addfile(entry, io.BytesIO(b'hello') if entry.isfile() else None)
PY
"$engine" start
verify() {
    docker exec "$1" sh -ec '
        cd "$1/tree"
        test "$(stat -c %u:%g .)" = 1101:1201
        test "$(stat -c %u:%g file)" = 1102:1202
        test "$(stat -c %u:%g symlink)" = 1103:1203
        test "$(stat -c %i file)" = "$(stat -c %i hardlink)"
        test "$(cat symlink)" = hello
    ' sh "$2"
}
for backend in shared dedicated; do
    id=$(docker create --network none --label "io.codeyard.runtime=$backend" alpine:3.22.8 sh -c 'echo start >>/entrypoint-runs; exec sleep 120')
    if [[ $backend == dedicated ]]; then
        # Existing installations can already have an archive queued for first boot.
        inbox="$CODEYARD_RUNTIME_STORE/containers/$id/inbox/0001"
        mkdir -p "$inbox"
        printf /var >"$inbox/path"
        cp "$stage/payload.tar" "$inbox/archive.tar"
        docker cp "$id:/var/tree/file" "$stage/queued"
        test "$(cat "$stage/queued")" = hello
    fi
    docker cp -a - "$id:/tmp" <"$stage/payload.tar"
    docker cp "$id:/tmp/tree/file" "$stage/before-start"
    test "$(cat "$stage/before-start")" = hello
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
    docker start "$id" >/dev/null
    docker exec "$id" mkdir /owned /ordinary
    docker cp -a - "$id:/owned" <"$stage/payload.tar"
    verify "$id" /owned
    docker cp - "$id:/ordinary" <"$stage/payload.tar"
    test "$(docker exec "$id" stat -c %u:%g /ordinary/tree/file)" = 0:0
    verify "$id" /tmp
    test "$(docker exec "$id" cat /entrypoint-runs)" = start
    docker exec "$id" sh -ec 'rm /etc/alpine-release; echo stopped >/var/record'
    docker stop -t 2 "$id" >/dev/null
    "$engine" shutdown
    "$engine" start
    if docker cp "$id:/etc/alpine-release" "$stage/deleted"; then exit 1; fi
    docker cp "$id:/var/record" "$stage/after-stop"
    test "$(cat "$stage/after-stop")" = stopped
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
    docker rm -f "$id" >/dev/null
    echo "Verified archive ownership on $backend"
done

id=$(docker create --rm --network none --label io.codeyard.runtime=shared alpine:3.22.8 cat /tmp/tree/file)
docker cp -a - "$id:/tmp" <"$stage/payload.tar"
test "$(docker start -a "$id")" = hello
for _ in {1..50}; do
    [[ -d $CODEYARD_RUNTIME_STORE/shared-roots/$id ]] || break
    sleep 0.1
done
test ! -d "$CODEYARD_RUNTIME_STORE/shared-roots/$id"
id=$(docker create --read-only --network none --label io.codeyard.runtime=shared alpine:3.22.8 true)
docker cp "$id:/etc/alpine-release" "$stage/version"
test "$(cat "$stage/version")" = 3.22.8
if docker cp -a - "$id:/tmp" <"$stage/payload.tar"; then exit 1; fi
test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
docker rm "$id" >/dev/null
echo "Verified pre-start copy with auto-removal and read-only root"
