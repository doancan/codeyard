#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CODEYARD_RUNTIME_TARGET_OS=linux
export CODEYARD_RUNTIME_ARCH="${CODEYARD_RUNTIME_ARCH:-$(go env GOHOSTARCH)}"
if [[ $(uname -s) == Darwin ]]; then export BSDTAR="${BSDTAR:-tar}"; fi
exec scripts/build-macos-runtime.sh "${1:-target/codeyard-runtime-linux}"
