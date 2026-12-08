#!/usr/bin/env bash
# Prints the id of the prebuild run (.github/workflows/prebuild.yml: a pull request into develop or a push to develop) that built the same sources as HEAD, or
# nothing when there is none. A run that is still going is waited for (up to --wait-minutes, default 45): its files are
# nearly always finished sooner than a new build would be. "The same sources" is the same git tree, whatever the commit: the
# merge of develop into main has the tree of develop's last commit. For signed candidates, --exact-revision accepts only
# builds of HEAD because the application embeds the build commit. Successful runs without all live release artifacts are skipped.
# --signed accepts only a signed rehearsal: a run that signed and notarized the macOS files and kept every piece of release
# evidence, so a tag can publish its files without building or verifying anything again.
#   scripts/find-prebuilt.sh [--exact-revision] [--signed] [--wait-minutes N]
# Exit status 3: a build of these sources exists but its full CI run failed (the release must stop).
# Needs `gh` signed in (GH_TOKEN), `jq`, and the recent history of develop (`git fetch --depth 100 origin develop`): the head of a
# pull request that was merged is in it as a parent of the merge.
set -euo pipefail
cd "$(dirname "$0")/.."

wait_minutes=45
exact_revision=false
signed=false
while [ "$#" -gt 0 ]; do
  case "$1" in
    --exact-revision) exact_revision=true; shift ;;
    --signed) signed=true; shift ;;
    --wait-minutes)
      [[ ${2:-} =~ ^[0-9]{1,4}$ ]] || { echo 'Expected --wait-minutes N.' >&2; exit 2; }
      wait_minutes=$((10#$2))
      shift 2 ;;
    *) echo 'Usage: find-prebuilt.sh [--exact-revision] [--signed] [--wait-minutes N]' >&2; exit 2 ;;
  esac
done
revision=$(git rev-parse HEAD)
tree=$(git rev-parse 'HEAD^{tree}')
deadline=$(( $(date +%s) + wait_minutes * 60 ))
list_args=()
# A pull-request run can report the branch head while its checkout uses a synthetic merge commit.
if [ "$exact_revision" = true ]; then list_args+=(--event push); fi

required_artifacts='["prebuilt-macos", "agents-linux", "agents-macos", "release-windows"]'
if [ "$signed" = true ]; then
  # What publishing takes from the rehearsal: the signed and notarized macOS files, the agents, the Windows packages,
  # the release notes and every verification report the release binds to the archives.
  required_artifacts='["release-macos", "release-ssh-agents", "release-windows", "release-notes", "macos-database-verification",
    "macos-machine-audit-verification", "macos-database-upgrade-verification", "sqlserver-database-verification"]'
fi

has_release_artifacts() {
  gh api --paginate --slurp "repos/{owner}/{repo}/actions/runs/$1/artifacts?per_page=100" |
    jq -e --argjson required "$required_artifacts" '
      [.[] | .artifacts[]] as $artifacts
      | now as $now
      | all($required[];
          . as $name
          | [$artifacts[] | select(.name == $name)]
          | length == 1 and .[0].expired == false and ((.[0].expires_at | fromdateiso8601? // 0) > $now))
    ' >/dev/null
}

while :; do
  pending=0
  runs=$(gh run list --workflow prebuild.yml --limit 60 ${list_args[@]+"${list_args[@]}"} --json databaseId,headSha,status,conclusion \
    -q '.[] | [.databaseId, .headSha, .status, .conclusion] | @tsv')
  while IFS=$'\t' read -r id sha status conclusion; do
    [ -n "${id:-}" ] || continue
    if [ "$exact_revision" = true ] && [ "$sha" != "$revision" ]; then continue; fi
    git cat-file -e "$sha^{commit}" 2>/dev/null || continue
    [ "$(git rev-parse "$sha^{tree}")" = "$tree" ] || continue
    if [ "$status" = completed ]; then
      if [ "$conclusion" = success ]; then
        # The full test run (ci.yml) of the same commit must not have failed. One that is still going is not waited for: a
        # release should not sit behind the Windows tests; a failure of it is the signal not to release these sources.
        if gh run list --workflow ci.yml --commit "$sha" --json conclusion -q '.[].conclusion' | grep -qx failure; then
          echo "the full CI run of develop failed for the commit $sha (same sources): fix it and push again" >&2
          exit 3
        fi
        has_release_artifacts "$id" || continue
        echo "$id"
        exit 0
      fi
    else
      pending=1
    fi
  done <<< "$runs"
  if [ "$pending" = 1 ] && [ "$(date +%s)" -lt "$deadline" ]; then sleep 30; else break; fi
done
