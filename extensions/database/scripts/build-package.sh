#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 2 ]; then
  echo 'Usage: build-package.sh TARGET OUTPUT_DIRECTORY' >&2
  exit 2
fi

db_target=$1
db_repo=$(cd "$(dirname "$0")/../../.." && pwd -P)
db_extension="$db_repo/extensions/database"
mkdir -p "$2"
db_output=$(cd "$2" && pwd -P)
db_work=$(mktemp -d "${TMPDIR:-${RUNNER_TEMP:-/tmp}}/codeyard-db-package.XXXXXXXX")
trap 'rm -rf -- "$db_work"' EXIT
db_binary="$db_extension/native/$db_target/bin/database-driver"
db_exe=''
db_python=python3
db_cc="${CC:-cc}"

cd "$db_extension/driver"
case "$db_target:$(uname -s):$(uname -m)" in
  aarch64-apple-darwin:Darwin:arm64|x86_64-apple-darwin:Darwin:x86_64)
    db_os=darwin
    export MACOSX_DEPLOYMENT_TARGET=13.0
    export CGO_CFLAGS="$(go env CGO_CFLAGS) -mmacosx-version-min=13.0"
    export CGO_LDFLAGS="$(go env CGO_LDFLAGS) -mmacosx-version-min=13.0"
    db_flags='-s -w -extldflags=-mmacosx-version-min=13.0'
    ;;
  x86_64-unknown-linux-musl:Linux:x86_64|aarch64-unknown-linux-musl:Linux:aarch64)
    db_os=linux
    db_cc=musl-gcc
    db_flags='-s -w -linkmode=external -extldflags=-static'
    ;;
  x86_64-pc-windows-msvc:*_NT-*:x86_64)
    db_os=windows
    db_exe=.exe
    db_python=python
    db_cc=gcc
    if [ "$(gcc -dumpmachine)" != x86_64-w64-mingw32 ]; then
      echo 'Windows AMD64 packaging requires a native MinGW-w64 GCC.' >&2
      exit 2
    fi
    db_flags='-s -w -linkmode=external -extldflags=-static'
    ;;
  *)
    echo "Unsupported native build target on this host: $db_target" >&2
    exit 2
    ;;
esac
case "$db_target" in
  aarch64-*) db_arch=arm64 ;;
  x86_64-*) db_arch=amd64 ;;
esac
db_binary="$db_binary$db_exe"
mkdir -p "$(dirname "$db_binary")"
CGO_ENABLED=1 GOOS="$db_os" GOARCH="$db_arch" CC="$db_cc" \
  go build -mod=readonly -tags sqlite_dbstat -trimpath -buildvcs=false -ldflags "$db_flags" -o "$db_binary" .

cd "$db_repo"
# The extension's Cargo workspace is separate. Keep both build output directories together.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$db_repo/target}"
if [ "$db_os" = windows ]; then
  export CARGO_TARGET_DIR="$(cygpath -m "$CARGO_TARGET_DIR")"
fi
cargo build --locked -p cyx -p ext-host --bins
cargo build --locked --release --target wasm32-wasip2 --manifest-path "$db_extension/Cargo.toml"
cp "$db_extension/Cargo.lock" "$db_work/Cargo.lock"

db_cyx="$CARGO_TARGET_DIR/debug/cyx$db_exe"
"$db_cyx" test "$db_extension"
cmp "$db_work/Cargo.lock" "$db_extension/Cargo.lock"
"$db_cyx" check "$db_extension"

# The same component and native binary should always yield the same archive.
mkdir -p "$db_work/first" "$db_work/repeat"
"$db_cyx" package "$db_extension" --no-build --target "$db_target" -o "$db_work/first/"
"$db_cyx" package "$db_extension" --no-build --target "$db_target" -o "$db_work/repeat/"
set -- "$db_work/first/"*.cyx
if [ "$#" -ne 1 ] || [ ! -f "$1" ]; then
  echo 'Expected a single installable .cyx archive.' >&2
  exit 1
fi
db_name=${1##*/}
cmp "$1" "$db_work/repeat/$db_name"
"$db_python" "$db_extension/scripts/verify-package.py" "$db_target" "$1" "$db_binary" "$db_output"
