#!/usr/bin/env bash
# Measure startup, typing latency, extension scenarios and memory of a Codeyard build, optionally side by side with a baseline (macOS only).
#   scripts/perf/run.sh                          the working tree, written to target/perf/candidate.json
#   scripts/perf/run.sh --baseline v0.5.0        also build v0.5.0 and run both builds interleaved
#   scripts/perf/run.sh --aa                     A/A: the working tree against itself, to see the noise
#   scripts/perf/run.sh --runs 20 --mem-runs 5   runs per timing scenario / per memory scene (defaults 20 / 5)
# Then: scripts/perf/compare.py target/perf/baseline.json target/perf/candidate.json
# A baseline without the CODEYARD_PERF hooks (crates/app/src/perf.rs) gives memory rows only.
set -euo pipefail
cd "$(dirname "$0")/../.."
[ "$(uname)" = Darwin ] || { echo "perf: macOS only (needs footprint)" >&2; exit 2; }
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

runs=20 mem_runs=5 baseline="" aa=0
while [ $# -gt 0 ]; do
  case "$1" in
    --baseline) baseline=$2; shift 2 ;;
    --runs) runs=$2; shift 2 ;;
    --mem-runs) mem_runs=$2; shift 2 ;;
    --aa) aa=1; shift ;;
    -h|--help) sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "perf: unknown option '$1' (try --help)" >&2; exit 2 ;;
  esac
done
case "$runs$mem_runs" in *[!0-9]*) echo "perf: --runs and --mem-runs take a number" >&2; exit 2 ;; esac
[ "$runs" -ge 1 ] && [ "$mem_runs" -ge 1 ] || { echo "perf: --runs and --mem-runs must be at least 1" >&2; exit 2; }

OUT=target/perf
mkdir -p "$OUT"
TMP=$(mktemp -d)
pid=""
server=""
# Stop a running app too: an interrupted run must not leave Codeyard open on a deleted profile.
trap '[ -n "$pid" ] && kill "$pid" 2>/dev/null; [ -n "$server" ] && kill "$server" 2>/dev/null; rm -rf "$TMP"' EXIT
trap 'exit 130' INT TERM
. scripts/perf/footprint.sh
. scripts/scratch-home.sh
make_scratch_home "$TMP/home"

cargo build --release -q -p app -p cyx -p ext-host
# New files, not the old ones overwritten: macOS kills a binary rewritten in place (its cached code signature).
rm -f "$OUT/codeyard-candidate" "$OUT/codeyard-exthost" "$OUT/codeyard-baseline" "$OUT/codeyard-exthost-baseline"
cp target/release/codeyard "$OUT/codeyard-candidate"
# Code extensions run in codeyard-exthost beside the app. A baseline that has one runs with its own (launch, below):
# the app and the exthost of different commits need not agree on every call.
cp target/release/codeyard-exthost "$OUT/codeyard-exthost"
names=(candidate)
commits=("$(git rev-parse HEAD)")
versions=("$(git describe --tags --always --dirty)")
if [ -n "$baseline" ]; then
  rev=$(git rev-parse --verify "$baseline^{commit}")
  wt="$OUT/worktree-$rev"
  # Kept between runs so the baseline is built once; `prune` forgets one whose folder was deleted (cargo clean).
  git worktree prune
  [ -d "$wt" ] || git worktree add -q --detach "$wt" "$rev"
  # Its own target directory: sharing one would rebuild both revisions on every run.
  packages=(-p app)
  git cat-file -e "$rev:crates/ext-host/Cargo.toml" 2>/dev/null && packages+=(-p ext-host)
  (cd "$wt" && CARGO_TARGET_DIR="$PWD/../target-$rev" cargo build --release -q "${packages[@]}")
  cp "$OUT/target-$rev/release/codeyard" "$OUT/codeyard-baseline"
  [ ${#packages[@]} = 4 ] && cp "$OUT/target-$rev/release/codeyard-exthost" "$OUT/codeyard-exthost-baseline"
  names+=(baseline)
  commits+=("$rev")
  versions+=("$(git describe --tags --always "$rev")")
elif [ "$aa" = 1 ]; then
  cp "$OUT/codeyard-candidate" "$OUT/codeyard-baseline"
  names+=(baseline)
  commits+=("${commits[0]}")
  versions+=("${versions[0]}")
fi

# A fresh profile per start: no recent folders, no restored tabs, no first-run question, no Dock icon. With PROFILE_FROM
# set, a copy of that prepared profile instead.
fresh_profile() {
  rm -rf "$TMP/state" "$TMP/config"
  if [ -n "${PROFILE_FROM:-}" ]; then
    cp -R "$PROFILE_FROM/state" "$TMP/state"
    cp -R "$PROFILE_FROM/config" "$TMP/config"
    return
  fi
  mkdir -p "$TMP/config"
  # No trust question: on a fresh profile it opens as a modal card and takes the keys the typing scenarios send.
  printf '{"update.check":"manual","security.workspaceTrust.startupPrompt":"never"}\n' > "$TMP/config/settings.jsonc"
}

# A profile with 100 installed, inactive extensions, built once per run with the candidate: 50 themes made by `cyx new`
# and 50 code extensions (a command each, the test component of ext-pkg, packaged without a toolchain). Loading them
# must start no process: no extension host, and no sandbox check.
EXT_PROFILE="$TMP/ext-profile"
mkdir -p "$EXT_PROFILE/config" "$EXT_PROFILE/state" "$TMP/gen"
printf '{"update.check":"manual"}\n' > "$EXT_PROFILE/config/settings.jsonc"
CYX="$PWD/target/release/cyx"
for n in $(seq 1 50); do
  (cd "$TMP/gen" && "$CYX" new theme "t$n" --publisher perf >/dev/null)
  "$CYX" package "$TMP/gen/t$n" -o "$TMP/gen/t$n.cyx" >/dev/null
  mkdir -p "$TMP/gen/c$n"
  printf '[extension]\nid = "perf.c%s"\nversion = "0.1.0"\nname = "Code %s"\nlicense = "MIT"\n\n[code]\nentry = "Cargo.toml"\n\n[[commands]]\nid = "go"\ntitle = "Code %s: Go"\n' "$n" "$n" "$n" > "$TMP/gen/c$n/codeyard-extension.toml"
  : > "$TMP/gen/c$n/Cargo.toml"
  cp crates/ext-pkg/testdata/guest.wasm "$TMP/gen/c$n/extension.wasm"
  "$CYX" package "$TMP/gen/c$n" --no-build -o "$TMP/gen/c$n.cyx" >/dev/null
done
install_args=()
for f in "$TMP"/gen/*.cyx; do install_args+=(--install-extension "$f"); done
CODEYARD_CONFIG_DIR="$EXT_PROFILE/config" CODEYARD_STATE_DIR="$EXT_PROFILE/state" "$OUT/codeyard-candidate" "${install_args[@]}" >/dev/null
installed=$(grep -c '"digest"' "$EXT_PROFILE/config/extensions.lock.jsonc" 2>/dev/null || echo 0)
[ "$installed" = 100 ] || { echo "perf: the extension profile has $installed extensions, not 100" >&2; exit 1; }
# Installing makes each extension's (empty) data folder; without them, one made at startup shows below.
rm -rf "$EXT_PROFILE/state/extensions/data"
# A registry of 10 000 made-up extensions (`cyx yard fixture`) served on this machine, and a profile that lists it.
# Each run starts without its cached index, so the Market fetches it once (not measured) before the typing.
MARKET_PROFILE="$TMP/market-profile"
mkdir -p "$MARKET_PROFILE/config" "$MARKET_PROFILE/state"
port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
setting=$("$CYX" yard fixture "$TMP/market-yard" --extensions 10000 --url "http://127.0.0.1:$port")
printf '{"update.check":"manual","extensions.registries":[%s]}\n' "$setting" > "$MARKET_PROFILE/config/settings.jsonc"
python3 -I -m http.server --bind 127.0.0.1 --directory "$TMP/market-yard" "$port" >/dev/null 2>&1 &
server=$!
# Two decoration providers (crates/ext-host/testdata/decorator.wasm under two ids, code with no permissions), installed
# from folders: for typing with decorations and for the provider overhead.
DECO_PROFILE="$TMP/deco-profile"
mkdir -p "$DECO_PROFILE/config" "$DECO_PROFILE/state"
printf '{"update.check":"manual"}\n' > "$DECO_PROFILE/config/settings.jsonc"
deco_args=()
for n in a b; do
  d="$TMP/gen/decorations-$n"
  mkdir -p "$d"
  cp crates/ext-host/testdata/decorator.wasm "$d/extension.wasm"
  : > "$d/Cargo.toml"
  printf '[extension]\nid = "perf.decorations-%s"\nversion = "1.0.0"\nname = "Decorations %s"\nlicense = "MIT"\n\n[code]\nentry = "Cargo.toml"\n\n[[commands]]\nid = "decorate"\ntitle = "Perf: Decorate"\n\n[[decorations]]\nid = "lines"\nlanguages = ["rust"]\n\n[[tasks]]\nid = "noop"\n' "$n" "$n" > "$d/codeyard-extension.toml"
  deco_args+=(--install-extension "$d")
done
CODEYARD_CONFIG_DIR="$DECO_PROFILE/config" CODEYARD_STATE_DIR="$DECO_PROFILE/state" "$OUT/codeyard-candidate" "${deco_args[@]}" >/dev/null
# One completion provider (the same component, answering 50 items at once), installed from a folder: for typing with
# completion.
COMP_PROFILE="$TMP/comp-profile"
mkdir -p "$COMP_PROFILE/config" "$COMP_PROFILE/state" "$TMP/gen/completion"
printf '{"update.check":"manual"}\n' > "$COMP_PROFILE/config/settings.jsonc"
cp crates/ext-host/testdata/decorator.wasm "$TMP/gen/completion/extension.wasm"
: > "$TMP/gen/completion/Cargo.toml"
printf '[extension]\nid = "perf.completion"\nversion = "1.0.0"\nname = "Completion"\nlicense = "MIT"\n\n[code]\nentry = "Cargo.toml"\n\n[[completion]]\nlanguages = ["rust"]\n' > "$TMP/gen/completion/codeyard-extension.toml"
CODEYARD_CONFIG_DIR="$COMP_PROFILE/config" CODEYARD_STATE_DIR="$COMP_PROFILE/state" "$OUT/codeyard-candidate" --install-extension "$TMP/gen/completion" >/dev/null
# One extension giving code lenses and inlay hints for Rust (decorator.wasm again), installed from a folder: for typing
# with lenses and hints.
LENS_PROFILE="$TMP/lens-profile"
mkdir -p "$LENS_PROFILE/config" "$LENS_PROFILE/state" "$TMP/gen/lenses"
printf '{"update.check":"manual"}\n' > "$LENS_PROFILE/config/settings.jsonc"
cp crates/ext-host/testdata/decorator.wasm "$TMP/gen/lenses/extension.wasm"
: > "$TMP/gen/lenses/Cargo.toml"
printf '[extension]\nid = "perf.lenses"\nversion = "1.0.0"\nname = "Lenses"\nlicense = "MIT"\n\n[code]\nentry = "Cargo.toml"\n\n[[commands]]\nid = "decorate"\ntitle = "Perf: Decorate"\n\n[[code-lens]]\nlanguages = ["rust"]\n\n[[inlay-hints]]\nlanguages = ["rust"]\n' > "$TMP/gen/lenses/codeyard-extension.toml"
CODEYARD_CONFIG_DIR="$LENS_PROFILE/config" CODEYARD_STATE_DIR="$LENS_PROFILE/state" "$OUT/codeyard-candidate" --install-extension "$TMP/gen/lenses" >/dev/null
# A sidebar view with a list of 10 000 rows (crates/ext-host/testdata/viewlist.wasm, code with no permissions), installed
# from a folder: PageDown in the view.
VIEW_PROFILE="$TMP/view-profile"
mkdir -p "$VIEW_PROFILE/config" "$VIEW_PROFILE/state" "$TMP/gen/viewlist"
printf '{"update.check":"manual"}\n' > "$VIEW_PROFILE/config/settings.jsonc"
cp crates/ext-host/testdata/viewlist.wasm "$TMP/gen/viewlist/extension.wasm"
: > "$TMP/gen/viewlist/Cargo.toml"
printf '[extension]\nid = "perf.viewlist"\nversion = "1.0.0"\nname = "View List"\nlicense = "MIT"\n\n[code]\nentry = "Cargo.toml"\n\n[[views]]\nid = "rows"\ntitle = "Perf: Rows"\nlocation = "sidebar"\n' > "$TMP/gen/viewlist/codeyard-extension.toml"
CODEYARD_CONFIG_DIR="$VIEW_PROFILE/config" CODEYARD_STATE_DIR="$VIEW_PROFILE/state" "$OUT/codeyard-candidate" --install-extension "$TMP/gen/viewlist" >/dev/null
# An extension in development (`--extension-dev`, as `cyx dev` starts it): a 2 MB Rust component and a second build of
# it that differs in one constant (crates/ext-host/testdata/reload-a.wasm and reload-b.wasm), swapped in place by turns.
RELOAD_DIR="$TMP/gen/reload"
mkdir -p "$RELOAD_DIR/ext"
cp crates/ext-host/testdata/reload-a.wasm "$RELOAD_DIR/a.wasm"
cp crates/ext-host/testdata/reload-b.wasm "$RELOAD_DIR/b.wasm"
: > "$RELOAD_DIR/ext/Cargo.toml"
printf '[extension]\nid = "perf.reload"\nversion = "1.0.0"\nname = "Reload"\nlicense = "MIT"\n\n[code]\nentry = "Cargo.toml"\n\n[[commands]]\nid = "count"\ntitle = "Perf: Count"\n' > "$RELOAD_DIR/ext/codeyard-extension.toml"
launch() { # app args... (background; $! is the pid)
  local app=$1; shift
  local exthost="$OUT/codeyard-exthost"
  [ "$app" = "$OUT/codeyard-baseline" ] && [ -f "$OUT/codeyard-exthost-baseline" ] && exthost="$OUT/codeyard-exthost-baseline"
  # On top: a measured window is never activated, and one that other windows cover draws nothing (perf.rs, keep_drawn).
  CODEYARD_STATE_DIR="$TMP/state" CODEYARD_CONFIG_DIR="$TMP/config" CODEYARD_NO_DOCK_ICON=1 CODEYARD_PERF_ON_TOP=1 CODEYARD_EXTHOST="$exthost" \
    env "${scratch_home[@]}" "$app" "$@" >/dev/null 2>&1 &
}
# A scripted run quits by itself (CODEYARD_PERF_EXIT); a build without the hooks never does, so stop it after 30 s.
run_scripted() { # app args...
  fresh_profile
  launch "$@"
  pid=$!
  local i
  for i in $(seq 1 300); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  pid=""
}
count() { grep -c "\"$1\"" "$2" || true; } # metric file
# Whether build k has a scenario's hook (its environment variable in perf.rs): a baseline from before the scenario
# has no samples for it and is not compared; every build that has it must give all its samples, or the run stops.
has_hook() { # k VARIABLE
  [ "${names[$1]}" = candidate ] || [ "$aa" = 1 ] || git grep -q "$2" "${commits[$1]}" -- crates/app/src/perf.rs
}
# Builds before CODEYARD_PERF_ON_TOP open their measured window behind the other windows: covered, it draws nothing.
for k in "${!names[@]}"; do
  if has_hook "$k" CODEYARD_PERF_EXIT && ! has_hook "$k" CODEYARD_PERF_ON_TOP; then
    echo "perf: ${names[$k]} (${versions[$k]}) does not keep its window on top: no other window may cover it" >&2
  fi
done

for n in "${names[@]}"; do : > "$TMP/$n.jsonl"; done
# A 10 MB Rust file (the 10k-line one twenty times over) for the Find scenario: Find searches a file over 1 MB in the background.
for _ in $(seq 20); do cat crates/app/testdata/big.rs; done > "$TMP/big-find.rs"

# Timing scenarios, interleaved so that thermal state and background load hit every build alike; the order alternates
# so that neither build always runs first. A build without the hooks (a release before them) is timed once only.
export CODEYARD_PERF_EXIT=1
untimed=" "
for i in $(seq 1 "$runs"); do
  order=("${!names[@]}")
  [ $((i % 2)) = 0 ] && [ ${#order[@]} = 2 ] && order=(1 0)
  for k in "${order[@]}"; do
    case "$untimed" in *" $k "*) continue ;; esac
    export CODEYARD_PERF="$TMP/${names[$k]}.jsonl"
    # The welcome screen with nothing installed: its startup marks, not the (empty) extension load.
    : > "$TMP/welcome.jsonl"
    CODEYARD_PERF="$TMP/welcome.jsonl" run_scripted "$OUT/codeyard-${names[$k]}"
    grep -v '"startup.extensions_ms"' "$TMP/welcome.jsonl" >> "$CODEYARD_PERF" || true
    if [ "$(count startup.first_frame_ms "$TMP/welcome.jsonl")" != 1 ]; then
      if ! has_hook "$k" CODEYARD_PERF_EXIT; then
        echo "perf: the baseline has no CODEYARD_PERF hooks; it is compared on memory only" >&2
        untimed="$untimed$k "
        continue
      fi
      echo "perf: no first frame from ${names[$k]}: the window must be visible (display awake, not covered, same Space)" >&2
      exit 1
    fi
    cp crates/app/testdata/big.rs "$TMP/big.rs"
    # Only its typing samples count: its startup opens a file, a different scenario from the welcome screen above.
    : > "$TMP/typing.jsonl"
    CODEYARD_PERF="$TMP/typing.jsonl" CODEYARD_PERF_TYPING=40 run_scripted "$OUT/codeyard-${names[$k]}" "$TMP/big.rs"
    # The scenario saves after typing: if the keys did not reach the editor, the samples measure nothing.
    if [ "$(count typing.keystroke_frame_ms "$TMP/typing.jsonl")" != 40 ] || ! grep -q "^a\{40\}" "$TMP/big.rs"; then
      echo "perf: the typing run of ${names[$k]} did not type and draw 40 keys; the window must be visible and nothing else may type into it" >&2
      exit 1
    fi
    grep '"typing\.' "$TMP/typing.jsonl" >> "$CODEYARD_PERF" || true
    # The completion scenario's keys (a new word every third key) with no extension: the completion row's reference.
    cp crates/app/testdata/big.rs "$TMP/big.rs"
    : > "$TMP/words.jsonl"
    CODEYARD_PERF="$TMP/words.jsonl" CODEYARD_PERF_WORDS=40 run_scripted "$OUT/codeyard-${names[$k]}" "$TMP/big.rs"
    if has_hook "$k" CODEYARD_PERF_WORDS && { [ "$(count typing.keystroke_frame_words_ms "$TMP/words.jsonl")" != 40 ] || ! grep -q "^\(ab \)\{13\}a" "$TMP/big.rs"; }; then
      echo "perf: the words run of ${names[$k]} did not type and draw 40 keys; the window must be visible and nothing else may type into it" >&2
      exit 1
    fi
    grep '"typing\.keystroke_frame_words_ms"' "$TMP/words.jsonl" >> "$CODEYARD_PERF" || true
    # Find in a 10 MB file: the search runs off the UI thread, so typing in the Find bar is as quick as typing in the editor.
    : > "$TMP/find.jsonl"
    CODEYARD_PERF="$TMP/find.jsonl" CODEYARD_PERF_FIND=40 run_scripted "$OUT/codeyard-${names[$k]}" "$TMP/big-find.rs"
    if has_hook "$k" CODEYARD_PERF_FIND && [ "$(count find.keystroke_frame_ms "$TMP/find.jsonl")" != 40 ]; then
      echo "perf: the Find run of ${names[$k]} did not draw 40 keys; the window must be visible" >&2
      exit 1
    fi
    grep '"find\.keystroke_frame_ms"' "$TMP/find.jsonl" >> "$CODEYARD_PERF" || true
    # 100 installed extensions: only the time to load them counts.
    : > "$TMP/ext.jsonl"
    CODEYARD_PERF="$TMP/ext.jsonl" PROFILE_FROM="$EXT_PROFILE" run_scripted "$OUT/codeyard-${names[$k]}"
    # Starting a code extension compiles it into the cache and makes its data folder first: neither may exist.
    if [ "${names[$k]}" = candidate ] && { [ -e "$TMP/state/extensions/compiled" ] || [ -e "$TMP/state/extensions/data" ]; }; then
      echo "perf: an installed, inactive code extension started at startup" >&2
      exit 1
    fi
    grep '"startup.extensions_ms"' "$TMP/ext.jsonl" >> "$CODEYARD_PERF" || true
    # The Market with 10 000 extensions: keystroke to the results, and to the frame that shows them; 40 keys.
    : > "$TMP/market.jsonl"
    CODEYARD_PERF="$TMP/market.jsonl" CODEYARD_PERF_MARKET=40 PROFILE_FROM="$MARKET_PROFILE" run_scripted "$OUT/codeyard-${names[$k]}"
    if has_hook "$k" market.catalog_size; then
      python3 -I scripts/perf/market.py --check "$TMP/market.jsonl"
    fi
    if has_hook "$k" CODEYARD_PERF_MARKET && [ "$(count market.search_ms "$TMP/market.jsonl")" != 40 ]; then
      echo "perf: the Market run of ${names[$k]} did not show results for 40 keys; is the window visible and the fixture served?" >&2
      exit 1
    fi
    grep '"market\.' "$TMP/market.jsonl" >> "$CODEYARD_PERF" || true
    # Two extensions decorate the 10k-line file: 40 keys, keystroke to frame; then 40 rounds of asking both for their
    # tasks, request to answer in the window.
    cp crates/app/testdata/big.rs "$TMP/big.rs"
    : > "$TMP/deco.jsonl"
    CODEYARD_PERF="$TMP/deco.jsonl" CODEYARD_PERF_DECORATIONS=40 CODEYARD_PERF_PROVIDERS=40 PROFILE_FROM="$DECO_PROFILE" \
      run_scripted "$OUT/codeyard-${names[$k]}" "$TMP/big.rs"
    if has_hook "$k" CODEYARD_PERF_DECORATIONS && { [ "$(count typing.keystroke_frame_decorations_ms "$TMP/deco.jsonl")" != 40 ] ||
      [ "$(count extensions.provider_overhead_ms "$TMP/deco.jsonl")" -lt 40 ]; }; then
      echo "perf: the decorations run of ${names[$k]} did not type 40 keys and ask the providers 40 times; is codeyard-exthost built and the window visible?" >&2
      exit 1
    fi
    grep -e '"typing\.keystroke_frame_decorations_ms"' -e '"extensions\.provider_overhead_ms"' "$TMP/deco.jsonl" >> "$CODEYARD_PERF" || true
    # The first start of each extension in a profile compiles its component into the cache, which later starts read. Those
    # compile starts are their own metric: mixed in, they decide the p95 of the start the row is about (0.12.9: 351 ms
    # against 20 to 60 ms for the rest).
    if [ "$i" = 1 ]; then
      grep '"extensions\.activation_ms"' "$TMP/deco.jsonl" | sed 's/extensions\.activation_ms/extensions.activation_compile_ms/' >> "$CODEYARD_PERF" || true
    else
      grep '"extensions\.activation_ms"' "$TMP/deco.jsonl" >> "$CODEYARD_PERF" || true
    fi
    # One extension completes Rust: 40 keys, a new word every third, keystroke to frame.
    cp crates/app/testdata/big.rs "$TMP/big.rs"
    : > "$TMP/comp.jsonl"
    CODEYARD_PERF="$TMP/comp.jsonl" CODEYARD_PERF_COMPLETION=40 PROFILE_FROM="$COMP_PROFILE" run_scripted "$OUT/codeyard-${names[$k]}" "$TMP/big.rs"
    if has_hook "$k" CODEYARD_PERF_COMPLETION && [ "$(count typing.keystroke_frame_completion_ms "$TMP/comp.jsonl")" != 40 ]; then
      echo "perf: the completion run of ${names[$k]} did not type 40 keys; is codeyard-exthost built and the window visible?" >&2
      exit 1
    fi
    grep '"typing\.keystroke_frame_completion_ms"' "$TMP/comp.jsonl" >> "$CODEYARD_PERF" || true
    # One extension gives code lenses and inlay hints for the lines in view of the 10k-line file: 40 keys, keystroke
    # to frame.
    cp crates/app/testdata/big.rs "$TMP/big.rs"
    : > "$TMP/lens.jsonl"
    CODEYARD_PERF="$TMP/lens.jsonl" CODEYARD_PERF_LENSES=40 PROFILE_FROM="$LENS_PROFILE" run_scripted "$OUT/codeyard-${names[$k]}" "$TMP/big.rs"
    if has_hook "$k" CODEYARD_PERF_LENSES && [ "$(count typing.keystroke_frame_lenses_ms "$TMP/lens.jsonl")" != 40 ]; then
      echo "perf: the lenses run of ${names[$k]} did not type 40 keys; is codeyard-exthost built and the window visible?" >&2
      exit 1
    fi
    grep '"typing\.keystroke_frame_lenses_ms"' "$TMP/lens.jsonl" >> "$CODEYARD_PERF" || true
    # The view with 10 000 rows: 40 PageDown keys, keystroke to frame.
    : > "$TMP/views.jsonl"
    CODEYARD_PERF="$TMP/views.jsonl" CODEYARD_PERF_VIEWS=40 PROFILE_FROM="$VIEW_PROFILE" run_scripted "$OUT/codeyard-${names[$k]}"
    if has_hook "$k" CODEYARD_PERF_VIEWS && [ "$(count views.keystroke_frame_ms "$TMP/views.jsonl")" != 40 ]; then
      echo "perf: the view run of ${names[$k]} did not press 40 keys in the extension view; is codeyard-exthost built and the window visible?" >&2
      exit 1
    fi
    grep '"views\.keystroke_frame_ms"' "$TMP/views.jsonl" >> "$CODEYARD_PERF" || true
    # Hot reload: 10 new builds swapped in, each to its first answer, after an unrecorded one that fills the
    # incremental cache.
    cp "$RELOAD_DIR/a.wasm" "$RELOAD_DIR/ext/extension.wasm"
    : > "$TMP/reload.jsonl"
    CODEYARD_PERF="$TMP/reload.jsonl" CODEYARD_PERF_RELOAD=10 run_scripted "$OUT/codeyard-${names[$k]}" --extension-dev "$RELOAD_DIR/ext"
    if has_hook "$k" CODEYARD_PERF_RELOAD && [ "$(count extensions.hot_reload_ms "$TMP/reload.jsonl")" != 10 ]; then
      echo "perf: the hot reload run of ${names[$k]} did not swap in 10 builds; is codeyard-exthost built?" >&2
      exit 1
    fi
    grep '"extensions\.hot_reload_ms"' "$TMP/reload.jsonl" >> "$CODEYARD_PERF" || true
  done
  printf '\rperf: timing run %s/%s' "$i" "$runs" >&2
done
echo >&2
unset CODEYARD_PERF CODEYARD_PERF_EXIT

# Memory scenes: the method of scripts/memcheck.sh, a few samples each (a scene takes 20-50 s).
scenes=("memory.empty_window_mb|" "memory.syntax_10k_mb|crates/app/testdata/big.rs" "memory.terminal_mb|--terminal crates/app")
for i in $(seq 1 "$mem_runs"); do
  for k in "${!names[@]}"; do
    for s in "${scenes[@]}"; do
      metric=${s%%|*} args=${s#*|}
      fresh_profile
      # shellcheck disable=SC2086 # the scene's arguments are split on purpose
      launch "$OUT/codeyard-${names[$k]}" $args
      pid=$!
      v=$(settled_mb "$pid")
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
      pid=""
      case "$v" in ''|*[!0-9]*) echo "perf: no measurement for $metric (${names[$k]})" >&2; exit 1 ;;
        *) printf '{"metric":"%s","value":%s}\n' "$metric" "$v" >> "$TMP/${names[$k]}.jsonl" ;;
      esac
    done
  done
  printf '\rperf: memory run %s/%s' "$i" "$mem_runs" >&2
done
echo >&2

for k in "${!names[@]}"; do
  c=${commits[$k]}
  python3 -I scripts/perf/collect.py "$TMP/${names[$k]}.jsonl" "$c" "${versions[$k]}" > "$OUT/${names[$k]}.json"
  echo "perf: wrote $OUT/${names[$k]}.json"
done
