#!/usr/bin/env bash
# Exercise context registration against a fresh Docker configuration on a host without system-wide plugins.
set -euo pipefail
bundle=$(cd "${1:?pass the packaged runtime binary directory}" && pwd -P)
runtime="$bundle/codeyard-runtime"
tmp=$(mktemp -d /tmp/cy-plugins.XXXXXX)
export HOME="$tmp/home" DOCKER_CONFIG="$tmp/docker" CODEYARD_RUNTIME_STORE="$tmp/store"
unset DOCKER_CONTEXT DOCKER_HOST DOCKER_TLS DOCKER_TLS_VERIFY DOCKER_CERT_PATH
plugins="$DOCKER_CONFIG/cli-plugins"
mkdir -p "$HOME" "$DOCKER_CONFIG"
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$runtime" context
"$runtime" context
[[ -L $plugins/docker-compose && $plugins/docker-compose -ef $bundle/codeyard-compose ]]
[[ -L $plugins/docker-buildx && $plugins/docker-buildx -ef $bundle/docker-buildx ]]
test "$("$bundle/docker" context show)" = default
for name in compose buildx; do
    "$bundle/docker" --context codeyard "$name" version
done
cat >"$tmp/compose.yaml" <<'YAML'
services:
  check:
    image: alpine
    network_mode: none
    command: ["echo", "plugin-works"]
YAML
test "$("$bundle/docker" --context codeyard compose -p plugins -f "$tmp/compose.yaml" run --rm -T --interactive=false check)" = plugin-works
"$bundle/docker" --context codeyard buildx create --name plugin-check --driver docker-container
"$bundle/docker" --context codeyard buildx inspect plugin-check | grep -F codeyard
"$bundle/docker" --context codeyard buildx rm plugin-check
"$runtime" context --unlink-plugins
"$runtime" context --unlink-plugins
[[ ! -L $plugins/docker-compose && ! -L $plugins/docker-buildx ]]
# A plugin in an extra directory and a dangling user link must both survive setup and removal.
mkdir -p "$tmp/extra" "$plugins"
ln -s "$bundle/codeyard-compose" "$tmp/extra/docker-compose"
ln -s "$tmp/absent" "$plugins/docker-buildx"
printf '{"cliPluginsExtraDirs":["%s"]}\n' "$tmp/extra" >"$DOCKER_CONFIG/config.json"
"$runtime" context
[[ ! -e $plugins/docker-compose && ! -L $plugins/docker-compose ]]
"$runtime" context --unlink-plugins
test "$(readlink "$plugins/docker-buildx")" = "$tmp/absent"
test "$(readlink "$tmp/extra/docker-compose")" = "$bundle/codeyard-compose"
echo 'Context registration, both Docker plugins, repeated setup and selective unlink verified'
