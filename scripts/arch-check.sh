#!/usr/bin/env bash
# Architecture budget: files and the `Workbench` struct must not grow (limits only go down).
#   scripts/arch-check.sh
# Exit 1 when a limit is exceeded. For new state, add a field group in `workbench_state.rs`
# (see docs/architecture.md); split the file instead of raising the limit.
set -euo pipefail
cd "$(dirname "$0")/.."
fail=0
check() { # file limit
  local n; n=$(wc -l < "$1")
  if [ "$n" -gt "$2" ]; then echo "FAIL $1: $n lines (limit $2)"; fail=1; else echo "ok   $1: $n / $2"; fi
}
# Known large files: limits sit just above today's size; lower them as files get split.
check crates/app/src/workbench.rs 2600
check crates/app/src/editor.rs 1700
check crates/buffer/src/lib.rs 1800
# Every other source file (vendor and generated code excluded). New files that are not yet `git add`ed count too.
files=$(git ls-files --cached --others --exclude-standard 'crates/*.rs') || { echo "arch-check: git ls-files failed (not a git checkout?)" >&2; exit 2; }
files=$(printf '%s\n' "$files" | grep -v -e '/grammars/' -e '/testdata/' || true)
[ -n "$files" ] || { echo "arch-check: no crates/*.rs files found" >&2; exit 2; }
while IFS= read -r f; do
  [ -f "$f" ] || continue # in the index but deleted from the working tree
  case "$f" in
    crates/app/src/workbench.rs|crates/app/src/editor.rs|crates/buffer/src/lib.rs) continue ;; # checked above
    */tests.rs|*/qa_*_tests.rs) check "$f" 6000 ;;
    *_tests.rs|*/test_*.rs) check "$f" 2500 ;; # other tests and test helpers
    *) check "$f" 1500 ;;
  esac
done <<< "$files"
# Length of the `Workbench` struct (one line per field plus doc lines).
n=$(awk '/^pub struct Workbench( |<|\{)/{f=1} f{c++} f&&/^}/{print c; exit}' crates/app/src/workbench.rs)
case "$n" in ''|*[!0-9]*) echo "FAIL Workbench struct: 'pub struct Workbench {' ... '}' not found in crates/app/src/workbench.rs"; fail=1 ;; *)
  if [ "$n" -gt 80 ]; then echo "FAIL Workbench struct $n lines (limit 80): put the new field in a state group"; fail=1; else echo "ok   Workbench struct: $n / 80"; fi ;;
esac
# No test has the developer's own home (the test-home crate): every test binary that cargo builds says so in its root file, whether
# or not it starts programs today, and so does every fixture with an `sshd`, which would look the home up in the user database.
if roots=$(cargo metadata --no-deps --format-version 1 2>/dev/null | python3 -I -c '
import json, sys
for package in json.load(sys.stdin)["packages"]:
    for target in package["targets"]:
        if target["test"]:
            print(target["src_path"])') && [ -n "$roots" ]; then
  bare=""
  while IFS= read -r f; do
    grep -Eq '^(test_home::)?isolate!\(\);' "$f" || bare="$bare ${f#"$PWD"/}"
  done <<< "$roots"
else bare=" (cargo metadata failed)"; fi
for f in $(grep -rlF --include='*.rs' '\nHostKey ' crates); do
  { grep -q 'test_home::sshd_config()' "$f" && grep -q 'test_home::authorized_key(' "$f"; } || bare="$bare $f"
done
if [ -n "$bare" ]; then echo "FAIL a test could use the real home folder (add test_home::isolate!(), for sshd test_home::sshd_config() and authorized_key()):$bare"; fail=1
else echo "ok   tests have a scratch home"; fi
# No WebAssembly runtime or JIT in the app process (docs/plugin-architecture.md §2): wasmtime and Cranelift live only in
# codeyard-exthost.
if tree=$(cargo tree -p app -e normal --prefix none 2>/dev/null); then
  if bad=$(printf '%s\n' "$tree" | grep -E '^(wasmtime|cranelift|ext-host)[ -]' | sort -u) && [ -n "$bad" ]; then
    echo "FAIL the app depends on a WebAssembly runtime (move it to codeyard-exthost):"; echo "$bad"; fail=1
  else echo "ok   app has no wasmtime, cranelift or ext-host"; fi
else echo "FAIL cargo tree -p app failed"; fail=1; fi
# vendor/ patches still in place (vendor/gpui/PATCHES.md).
scripts/check-gpui-patches.sh || fail=1
exit $fail
