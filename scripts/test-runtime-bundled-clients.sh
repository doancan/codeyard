#!/usr/bin/env bash
# Run against an installed Codeyard.app/Contents/MacOS or Linux runtime directory.
set -euo pipefail
bundle=$(cd "${1:?pass the runtime binary directory}" && pwd)
runtime="$bundle/codeyard-runtime"
tmp=$(mktemp -d /tmp/cy-cli-test.XXXXXX)
export HOME="$tmp/home" DOCKER_CONFIG="$tmp/config" CODEYARD_RUNTIME_STORE="$tmp/store"
export DOCKER_CONTEXT=missing-codeyard-test-context DOCKER_HOST=unix:///missing-codeyard-test.sock
mkdir -p "$HOME" "$DOCKER_CONFIG" "$tmp/bin"
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
# Fail immediately if the engine resolves an external client through PATH.
printf '#!/bin/sh\nexit 93\n' >"$tmp/bin/docker"
chmod +x "$tmp/bin/docker"
export PATH="$tmp/bin:$PATH"
client_version=$("$runtime" version --format '{{.Client.Version}}')
test "$client_version" = 29.9.3
"$runtime" context
endpoint=$("$bundle/docker" context inspect codeyard --format '{{.Endpoints.docker.Host}}')
test "$endpoint" = "unix://$CODEYARD_RUNTIME_STORE/docker.sock"
"$runtime" create --name bundled-client --network none alpine sh -c 'echo bundled-client-ok'
"$runtime" start bundled-client
test "$("$runtime" wait bundled-client)" = 0
test "$("$runtime" logs bundled-client)" = bundled-client-ok
test "$("$runtime" ps -a --filter name=bundled-client --format '{{.Names}}')" = bundled-client
"$runtime" rm bundled-client
echo "Bundled Docker CLI $client_version verified with an isolated context and real container logs"
