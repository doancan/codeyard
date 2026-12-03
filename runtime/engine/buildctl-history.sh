#!/bin/sh
# buildctl-daemonless invokes BUILDCTL both for readiness and for the solve.
set -eu
if [ "$2" != build ]; then
    exec buildctl "$@"
fi
ref_file=$(mktemp)
trap 'rm -f "$ref_file"' EXIT
if [ -f /codeyard-input/index-contexts ]; then
    while IFS= read -r context; do
        set -- "$@" --opt "$context"
    done </codeyard-input/index-contexts
fi
buildctl "$@" --ref-file "$ref_file"

# History is optional. Select this solve while its daemon is still running.
ref=$(cat "$ref_file")
case "$ref" in ''|*[!a-zA-Z0-9]*) exit 0 ;; esac
template=$(cat <<TEMPLATE
{{if eq .Record.Ref "$ref"}}{{with .Record.ExporterResponse}}
  {{with or (index . "containerimage.base.config") (index . "containerimage.base.config/$CODEYARD_BUILD_PLATFORM")}}
    {"base":{{.}}}
  {{else}}{{with or (index . "containerimage.config") (index . "containerimage.config/$CODEYARD_BUILD_PLATFORM")}}
    {"frontend":{{.}}}
  {{end}}{{end}}
{{end}}{{end}}
TEMPLATE
)
buildctl "$1" debug histories --format "$template" >/codeyard-output/base.json || rm -f /codeyard-output/base.json
