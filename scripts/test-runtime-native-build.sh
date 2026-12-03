#!/usr/bin/env bash
set -euo pipefail
bundle=$(cd "${1:?supply a runtime bundle directory}" && pwd)
runtime="$bundle/codeyard-runtime"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
mkdir "$tmp/context"
cat >"$tmp/context/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22.8
ENV NAME=yard
LABEL owner="$NAME"
HEALTHCHECK --start-interval=2s CMD true
USER 1001
CMD ["sh","-c","printf '%s:%s:' \"$NAME\" \"$(id -u)\"; cat /etc/alpine-release"]
DOCKERFILE
native() {
    "$runtime" build-native -t native-check:local "$tmp/context"
}
original=$(native)
echo 'RUN false' >>"$tmp/context/Dockerfile"
if native; then exit 1; fi
echo 'FROM native-check:local' >"$tmp/context/Child"
echo 'ENV NAME=child' >>"$tmp/context/Child"
child=$("$runtime" build-native -f Child "$tmp/context")
test "$original" != "$child"
cat >"$tmp/context/Args" <<'DOCKERFILE'
ARG REPOSITORY=native-check
ARG TAG=local
ARG BASE=$REPOSITORY:$TAG
ARG GLOBAL=global
FROM ${BASE}
LABEL before="$GLOBAL"
ENV GLOBAL=base-env
ARG GLOBAL
LABEL after="$GLOBAL"
ENV GLOBAL=stage-env
LABEL last="$GLOBAL"
ARG CLI=default
ARG FORWARDED
ARG BLANK=fallback
ARG DERIVED="${GLOBAL}/${CLI}"
ENV SUMMARY="${DERIVED}:${FORWARDED}:${BLANK}"
LABEL summary="$SUMMARY"
CMD ["printenv","SUMMARY"]
DOCKERFILE
defaults=$("$runtime" build-native -f Args "$tmp/context")
custom=$(FORWARDED=host "$runtime" build-native -f Args --build-arg 'CLI=with space' --build-arg FORWARDED --build-arg BLANK= "$tmp/context")
cat >"$tmp/context/Stages" <<'DOCKERFILE'
FROM native-check:local AS Base
ARG FLAVOR=common
ENV ROLE=base
CMD ["printenv","ROLE"]
FROM base AS development
ENV ROLE=debug-$FLAVOR
LABEL development=yes
FROM missing-local-stage:unused AS expensive
RUN false
FROM BASE AS release
ENV ROLE=release-$FLAVOR
DOCKERFILE
dev=$("$runtime" build-native -f Stages --target development --build-arg FLAVOR=custom "$tmp/context")
release=$("$runtime" build-native -f Stages "$tmp/context")
if "$runtime" build-native -t native-check:local -f Stages --target absent "$tmp/context"; then exit 1; fi
test ! -e "$tmp/store/docker.sock"
test ! -e "$tmp/store/builder"
test "$("$runtime" run --network none native-check:local)" = 'yard:1001:3.22.8'
test "$("$runtime" run --network none "$child")" = 'child:1001:3.22.8'
test "$("$runtime" run --network none "$defaults")" = 'stage-env/default::fallback'
test "$("$runtime" run --network none "$custom")" = 'stage-env/with space:host:'
test "$("$runtime" run --network none "$dev")" = 'debug-custom'
test "$("$runtime" run --network none "$release")" = 'release-common'
test "$("$runtime" run --network none "$release" cat /etc/alpine-release)" = '3.22.8'
test "$(docker image inspect -f '{{index .Config.Labels "development"}}' "$dev")" = yes
test -z "$(docker image inspect -f '{{index .Config.Labels "development"}}' "$release")"
docker image inspect "$custom" >"$tmp/args.json"
python3 - "$tmp/args.json" <<'PYARGS'
import json, sys
config = json.load(open(sys.argv[1]))[0]["Config"]
assert config["Labels"]["before"] == "" and config["Labels"]["after"] == "global" and config["Labels"]["last"] == "stage-env"
assert config["Labels"]["summary"] == "stage-env/with space:host:"
assert {e.split("=", 1)[0] for e in config["Env"]}.isdisjoint({"CLI", "FORWARDED", "BASE", "BLANK", "DERIVED"})
PYARGS
docker inspect --type=image "$original" "$child" >"$tmp/images.json"
python3 - "$tmp/images.json" <<'PY'
import json, sys
a,b = json.load(open(sys.argv[1]))
assert a["RootFS"]["Layers"] == b["RootFS"]["Layers"] and len(a["RootFS"]["Layers"]) == 1
for image in (a,b):
    assert image["Config"]["Healthcheck"]["StartInterval"] == 2000000000
    assert image["Config"]["Labels"]["owner"] == "yard"
PY
docker history --no-trunc --format '{{.CreatedBy}}' "$child" | grep -F 'ENV NAME=child'
echo 'Native build arguments, named targets, inherited filesystem and configuration, and failed retag verified'

cat >"$tmp/context/Platform" <<'DOCKERFILE'
ARG BASE=alpine:3.22.8
FROM --platform=$TARGETPLATFORM ${BASE} AS root
ARG TARGETOS
ARG TARGETARCH
ARG TARGETSTAGE
ENV EXPECTED=$TARGETOS/$TARGETARCH/$TARGETSTAGE
FROM root AS application
CMD ["sh","-c","echo \"$EXPECTED\"; od -An -tu1 -j18 -N2 /bin/busybox"]
DOCKERFILE
image=$(DOCKER_DEFAULT_PLATFORM=linux/amd64 "$runtime" build-native --platform linux/arm64/v8 --target application -f Platform "$tmp/context")
test "$(docker image inspect -f '{{.Architecture}}' "$image")" = arm64
output=$("$runtime" run --network none --platform linux/arm64 "$image")
test "$(echo "$output" | head -1)" = linux/arm64/application
test "$(echo "$output" | tail -1 | xargs)" = '183 0'
if DOCKER_DEFAULT_PLATFORM=linux/amd64 "$runtime" build-native -f Platform -t native-check:local "$tmp/context"; then exit 1; fi
cat >"$tmp/context/WrongPlatform" <<'DOCKERFILE'
FROM alpine:3.22.8 AS base
FROM --platform=linux/amd64 base
DOCKERFILE
if "$runtime" build-native -f WrongPlatform -t native-check:local "$tmp/context"; then exit 1; fi
test "$(docker image inspect -f '{{.Id}}' native-check:local)" = "$original"
if [[ ${2:-} == --cross-platform ]]; then
    docker pull --platform linux/amd64 busybox:1.37 >/dev/null
    image=$("$runtime" build-native --platform linux/amd64 --build-arg BASE=busybox:1.37 -f Platform "$tmp/context")
    test "$(docker image inspect -f '{{.Architecture}}' "$image")" = amd64
    output=$("$runtime" run --network none --platform linux/amd64 "$image")
    test "$(echo "$output" | head -1)" = linux/amd64/default
    test "$(echo "$output" | tail -1 | xargs)" = '62 0'
fi
echo 'Native build platform selection and executable architecture verified'

mkdir -p "$tmp/context/assets/nested"
printf 'offline\n' >"$tmp/context/assets/nested/message"
printf 'private\n' >"$tmp/context/assets/private"
printf 'assets/private\n' >"$tmp/context/Copy.dockerignore"
cat >"$tmp/context/Copy" <<'DOCKERFILE'
FROM alpine:3.22.8 AS base
ARG SRC=assets
COPY ${SRC} /srv/assets/
FROM base AS release
COPY --chmod=0750 assets/nested/message /etc/
CMD ["sh","-ec","test ! -e /srv/assets/private; test \"$(stat -c %a /etc/message)\" = 750; cmp /srv/assets/nested/message /etc/message; cat /etc/message"]
DOCKERFILE
copied=$("$runtime" build-native -f Copy -t native-copy:test "$tmp/context")
test "$("$runtime" run --network none "$copied")" = offline
test "$(docker image inspect -f '{{len .RootFS.Layers}}' "$copied")" = 3
echo 'COPY assets/private /private' >> "$tmp/context/Copy"
if "$runtime" build-native -f Copy -t native-copy:test "$tmp/context"; then exit 1; fi
test "$(docker image inspect -f '{{.Id}}' native-copy:test)" = "$copied"
echo 'Native COPY directory, exclusions, permissions and inherited OCI layers verified'

cat >"$tmp/context/Run" <<'DOCKERFILE'
FROM alpine:3.22.8
ARG VERSION=dev
ENV PRODUCT=codeyard
ENTRYPOINT ["/bin/false"]
COPY assets/nested/message /tmp/input
RUN --network=none mkdir /product && printf '%s-%s:' "$PRODUCT" "$VERSION" >/product/output && cat /tmp/input >>/product/output && rm /tmp/input
RUN ["sh","-ec","test ! -e /tmp/input && chmod 0444 /product/output"]
ENTRYPOINT ["sh","-ec"]
CMD ["test ! -e /tmp/input && test -z \"${VERSION:-}\" && test \"$(stat -c %a /product/output)\" = 444 && cat /product/output"]
DOCKERFILE
built=$("$runtime" build-native --build-arg VERSION=release -f Run -t native-run:test "$tmp/context")
test "$("$runtime" run --network none "$built")" = codeyard-release:offline
test "$(docker image inspect -f '{{len .RootFS.Layers}}' "$built")" = 4
echo 'RUN exit 23' >> "$tmp/context/Run"
if "$runtime" build-native -f Run -t native-run:test "$tmp/context"; then exit 1; fi
test "$(docker image inspect -f '{{.Id}}' native-run:test)" = "$built"
echo 'Native shell and exec RUN instructions, build arguments, deletions, permissions and failed retag verified'
if [[ ${2:-} == --cross-platform ]]; then
    cat > "$tmp/context/X86Run" <<'DOCKERFILE'
FROM busybox:1.37
RUN --network=none od -An -tu1 -j18 -N2 /bin/busybox >/machine
CMD ["cat","/machine"]
DOCKERFILE
    image=$("$runtime" build-native --platform linux/amd64 -f X86Run "$tmp/context")
    test "$("$runtime" run --platform linux/amd64 --network none "$image" | xargs)" = '62 0'
    echo 'Native builder executed an amd64 RUN step'
fi

cat > "$tmp/context/Artifact" <<'DOCKERFILE'
FROM alpine:3.22.8 AS compiler
ENV BUILDER_ONLY=1
RUN --network=none mkdir -p /out/bin && printf '#!/bin/sh\necho artifact\n' >/out/bin/tool && chmod 751 /out/bin/tool && chown 321:432 /out/bin/tool && ln /out/bin/tool /out/bin/twin && ln -s bin/tool /out/current && echo intermediate >/private
FROM scratch AS artifact
COPY --from=0 /out /bundle
FROM unused-local-image AS unused
RUN false
FROM alpine:3.22.8 AS release
COPY --from=artifact /bundle/ /app/
COPY --from=compiler --chmod=0555 /out/current /bin/built-tool
COPY --from=native-copy:test /etc/message /release-message
CMD ["sh","-ec","test -z \"${BUILDER_ONLY:-}\" && test ! -e /private && test ! -e /out && test -L /app/current && test /app/bin/tool -ef /app/bin/twin && test \"$(stat -c '%u:%g:%a' /app/bin/tool)\" = '321:432:751' && test \"$(stat -c %a /bin/built-tool)\" = 555 && /app/current && /bin/built-tool && cat /release-message"]
DOCKERFILE
artifact=$("$runtime" build-native -f Artifact -t native-artifact:test "$tmp/context")
test "$("$runtime" run --network none "$artifact")" = $'artifact\nartifact\noffline'
test "$(docker image inspect -f '{{len .RootFS.Layers}}' "$artifact")" = 4
echo 'COPY --from=compiler /missing /unexpected' >> "$tmp/context/Artifact"
if "$runtime" build-native -f Artifact -t native-artifact:test "$tmp/context"; then exit 1; fi
cat > "$tmp/context/Cycle" <<'DOCKERFILE'
FROM scratch AS left
COPY --from=right /data /data
FROM scratch AS right
COPY --from=left /data /data
DOCKERFILE
if "$runtime" build-native -f Cycle -t native-artifact:test "$tmp/context"; then exit 1; fi
test "$(docker image inspect -f '{{.Id}}' native-artifact:test)" = "$artifact"
echo 'Cross-stage artifacts, scratch stage, external local image, file ownership, links and failed retag verified'
if [[ ${2:-} == --cross-platform ]]; then
    cat > "$tmp/context/ForeignArtifact" <<'DOCKERFILE'
FROM --platform=linux/amd64 busybox:1.37 AS producer
RUN --network=none od -An -tu1 -j18 -N2 /bin/busybox >/producer-machine
FROM alpine:3.22.8
COPY --from=producer /producer-machine /producer-machine
CMD ["sh","-ec","cat /producer-machine; od -An -tu1 -j18 -N2 /bin/busybox"]
DOCKERFILE
    mixed=$("$runtime" build-native --platform linux/arm64 -f ForeignArtifact "$tmp/context")
    test "$("$runtime" run --platform linux/arm64 --network none "$mixed" | xargs)" = '62 0 183 0'
    echo 'Transferred an amd64 build artifact into an independently executed arm64 image'
fi
