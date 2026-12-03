#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-offline-export.sh ENGINE}
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/store" DOCKER_HOST="unix://$stage/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    if (( $? != 0 )); then tail -50 "$stage/store/engine.log" >&2 || true; fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
"$engine" start
check_archive() {
    python3 - "$stage/export.tar" "$1" <<'PY'
import sys, tarfile

with tarfile.open(sys.argv[1]) as archive:
    names = set(archive.getnames())
    assert "etc/apk/repositories" in names, "missing underlying image file"
    assert "etc/apk/volume-only" not in names
    assert "host/bind-only" not in names
    if sys.argv[2] == "created":
        assert "marker" not in names and "etc/alpine-release" in names
    else:
        assert archive.extractfile("marker").read() == b"persisted\n"
        assert archive.getmember("marker").mode & 0o777 == 0o640
        assert "etc/alpine-release" not in names
PY
}
for backend in shared dedicated; do
    mkdir "$stage/$backend"
    echo host >"$stage/$backend/bind-only"
    id=$(docker create --network none -e SNAP_ENV=retained -w /tmp --label "io.codeyard.runtime=$backend" \
        -v "$backend-data:/etc/apk" -v "$stage/$backend:/host" alpine:3.22.8 sh -ec '
        test "$SNAP_ENV" = retained; test "$PWD" = /tmp
        if test -e /marker; then
            test "$(cat /marker)" = persisted; test "$(stat -c %a /marker)" = 640
            test ! -e /etc/alpine-release; test -s /etc/apk/repositories
            test ! -e /etc/apk/volume-only; test ! -e /host/bind-only
            echo restored
            exit
        fi
        echo persisted >/marker; chmod 640 /marker; rm /etc/alpine-release
        echo transient >/etc/apk/volume-only; test -s /host/bind-only')
    docker export -o "$stage/export.tar" "$id"
    check_archive created
    created=$(docker commit "$id" "$backend-created:test")
    docker run --rm --network none "$created" sh -ec 'test ! -e /marker; test -s /etc/alpine-release; test "$SNAP_ENV" = retained; test "$PWD" = /tmp'
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
    docker start -a "$id"
    test "$(docker inspect -f '{{.State.ExitCode}}' "$id")" = 0
    mv "$stage/$backend" "$stage/$backend-unavailable"
    "$engine" shutdown
    "$engine" start
    peer=$(docker run -d --network none --label io.codeyard.runtime=shared -v "$backend-data:/check" alpine:3.22.8 sleep 120)
    docker exec "$peer" sh -ec 'test -s /check/volume-only; rm /check/repositories'
    docker export -o "$stage/export.tar" "$id"
    check_archive exited
    committed="$backend-exited:test"
    docker commit --pause=false -a "Test author" -m "Exited snapshot" "$id" "$committed" >/dev/null
    test "$(docker image inspect -f '{{.Author}}' "$committed")" = "Test author"
    test "$(docker run --rm --network none "$committed")" = restored
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
    docker rm -f "$peer" "$id" >/dev/null
    echo "Verified created and exited $backend exports and runnable commits with detached storage"
done
