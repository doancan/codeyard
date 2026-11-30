#!/usr/bin/env bash
# Build the native database driver beside a Codeyard executable.
set -euo pipefail
cd "$(dirname "$0")/.."
db_output=${1:-target/debug}
mkdir -p "$db_output"
db_output=$(cd "$db_output" && pwd -P)
cd extensions/database/driver
db_name=codeyard-database-driver
db_ldflags=()
case "$(go env GOOS)" in
  darwin)
    # Go 1.27 supports macOS 13 and newer. Leave the app's target alone.
    export MACOSX_DEPLOYMENT_TARGET=13.0
    export CGO_CFLAGS="$(go env CGO_CFLAGS) -mmacosx-version-min=13.0"
    export CGO_LDFLAGS="$(go env CGO_LDFLAGS) -mmacosx-version-min=13.0"
    db_ldflags=(-ldflags '-extldflags=-mmacosx-version-min=13.0')
    ;;
  windows)
    db_name=$db_name.exe
    db_cc=${CC:-gcc}
    if [ "$(go env GOARCH)" != amd64 ] || [ "$("$db_cc" -dumpmachine)" != x86_64-w64-mingw32 ]; then
      echo "The Windows database driver requires x86_64 MinGW-w64 GCC." >&2
      exit 2
    fi
    export CC="$db_cc"
    db_ldflags=(-ldflags '-linkmode=external -extldflags=-static')
    ;;
esac
CGO_ENABLED=1 go build -mod=readonly -tags sqlite_dbstat -trimpath -buildvcs=false "${db_ldflags[@]}" -o "$db_output/$db_name" .
