# Testing

`cargo test --workspace` runs the app's workbench/service tests and the other crates (host, schema, spell,
agent, proto, buffer, syntax, state, theme). Runtime depends on installed integration tools and machine load;
the 2026-10-27 local run passed 1,516 tests, with three documented manual/data-dependent tests ignored.

## Layers

- **Unit tests** next to the code (`#[cfg(test)] mod tests`): pure logic such as the buffer, parsers, schema walker,
  SSH config editing, transfers, `.http` parsing, tokenizers.
- **Workbench tests** (`crates/app/src/tests.rs`, `qa_*_tests.rs`, `features_tests.rs`, `hardening_tests.rs`,
  `error_ui_tests.rs`, `ssh_error_tests.rs`): `gpui::TestAppContext` drives the real workbench, commands, key
  strokes and overlays without drawing frames. State is read through `*_for_test` accessors only.
  `qa_*` files hold end-to-end scenarios; `features_tests.rs` has one or more tests per larger feature
  (follow, SSH management, transfers, schemas, spell, merge, pull requests, `.http`, key login).
- **Integration tests with real processes.** `test_sshd.rs` starts a real `sshd` on a free port with throw-away keys
  (a mutex serialises users of it); `crates/app/tests/ssh_askpass.rs` runs the whole askpass chain against it.
  Git tests use real repositories (including a local bare "remote" for pull requests); `.http` tests use a tiny TCP
  server inside the test. A feature that runs git or reads files through the `Host` has a test over this `sshd` too (squash
  and reorder, image and binary diffs, the commit hover card, Local History, continuing or aborting a cherry-pick, line staging
  and the reset questions); each skips loudly without `sshd` and fails with `CODEYARD_REQUIRE_SSHD=1`. A failure test of a
  history rewrite compares refs, index bytes, files and the worktree list with their state before, and asserts that no temporary
  worktree is left: copy that pattern for any operation that promises "all or nothing".
- **Fake language server.** `test_lsp.rs` writes a small Python server driven by a JSON scenario (capabilities, an answer
  per method or none at all, messages to send when a file opens or after a given message) and records every message it receives, so a test can
  assert on what Codeyard sent: `FakeServer::received("initialize")`, `replies()`, `starts()`. Tests using it skip with a
  message when Python 3 is missing.
- **Fuzz and hostile-input tests** (`schema/src/fuzz_tests.rs`, colour round-trips, spell tokenizer, Emmet,
  EditorConfig, semantic tokens): random and adversarial input must produce a bounded, panic-free result.
  `fuzz_parsers_tests.rs` covers everything a cloned repository, a program or a server can hand the app:
  - project files: `.http`, launch, tasks, test files;
  - program output: test runners, compilers, git, port scanners, GitHub;
  - language-server and debug-adapter replies of random shape, and their framing in any chunking;
  - the terminal stream in random chunks.
  `feeding_a_tui_stream_in_one_piece_or_in_chunks_gives_the_same_screen` (terminal tests) feeds 11 MB of a Claude-like screen
  redraw (long coloured rows, cursor moves) and checks that chunked and whole feeding give the same screen. Tests do not assert
  durations: for the cost of the terminal's output path or of a frame, run the app with a program that redraws in place and take
  a CPU sample (`sample <pid> 6`).
  The protocol crate decodes mutated frames in both directions. Two tests drive the terminal with hostile output while
  scrolled back.
  The extension crates (`crates/ext-*`, `fuzz_tests.rs`) parse what strangers publish, so they also run longer:
  `.github/workflows/fuzz.yml` keeps their fuzz tests going for 10 minutes on every pull request that touches them and
  4 hours every night, with a new seed each run (`CODEYARD_FUZZ_SECS`, `CODEYARD_FUZZ_SEED`).
- **Random sessions**: `CODEYARD_QA_SEEDS=N cargo test … qa_random_new_commands_many_seeds` types random keys and
  commands, then undoes everything and checks the original text, then redoes and checks the edited text.
  The default sessions are short (a step draws a whole workbench frame); `CODEYARD_QA_STEPS=3000` runs long ones.
- **Scheduler orders**: a test marked `#[gpui::test(iterations = N)]` runs N scheduler seeds. The defaults are small
  (each iteration builds a workbench); `ITERATIONS=100` runs more seeds, and `SEED=n` replays one.

## Rules

1. **Hermetic.** Tests never touch the real home directory, config, state or cache and never use the network.
   Use `setup_with_config(cx, &fresh(...))` or `CODEYARD_CONFIG_DIR` / `CODEYARD_STATE_DIR`; services that download
   (schemas, dictionaries) are disabled under `cfg!(test)`; `lsp.enabled` defaults to off under `cfg!(test)`, and
   LSP integration tests turn it on explicitly.
2. **No real external tools by accident.** A test that would start `clangd`, `gh` or a browser sets the feature off or
   uses a fake `Runner`.
3. **Failure paths are tested as hard as success paths.** Every message that tells the user what to do has a test
   asserting the text (`explain_checkout`, `explain_curl`, SSH key setup, transfer failures).
4. **Fault injection.** Transfers are tested with unreadable sources, dropped connections, cancel at every stage,
   type conflicts, odd file names and symlinks; config editors with symlinks, CRLF, read-only and missing files.
5. **Bug first.** A bug found in use or review gets a failing test before the fix. Flaky tests are root-caused:
   the upload cleanup race was found that way (a half-copied folder survived when `tar` failed mid-stream).
6. **Time.** Tests wait on conditions (`wait_ticking`, `wait_secs`), never on fixed sleeps, and have an upper bound.

## Quarantined tests

A test that is ignored without being a manual or data-dependent one is listed here, with why and when it comes back.

| Test | Since | Why | Back when |
| --- | --- | --- | --- |
| `tests::an_automatic_forward_goes_when_its_server_port_closes` | 2026-11-25 | On the Linux CI shard that holds it, after the server's port closes the forward leaves the app's state but its local ssh listener stays open (`ss` shows the ssh master and `sshd-session` busy and a full accept queue on `[::1]`), so the test's wait times out after 30 s. It passes alone and in the same shard on macOS, and passed on `develop` before the pull request that quarantined it; which tests share its process decides whether it fails (one bisect: red, green, green, red). The cancel is now retried and logged, requests to the shared connection time out, and the test no longer floods the connection with scans; none of it changed the result. | Someone has found what keeps the listener open on Linux (what connects to the forward's `[::1]` port, and why the master spins) and the test passes in the CI shard. Run it with `cargo test -p app --bin codeyard an_automatic_forward -- --ignored`. |

## Documentation is tested

- `scripts/docs-check.sh` compares documents with files: memory and size budgets (`docs/architecture.md` against
  `scripts/memcheck.sh` and CI), the protocol version and daemon timings (`docs/remote.md`), the size limits of
  `scripts/arch-check.sh`, every `CODEYARD_*` variable (`docs/environment.md`), relative links, the document index,
  the changelog (a section for the current version and for every git tag, link references) and the CLI flags in the README.
- `cargo test -p app --bin codeyard i18n` checks the translation tables against the code: every palette label and every `t("…")`
  call has an entry (palette coverage must be 100 %), no entry is dead, placeholders match, `auto` resolves from an injected locale
  (the tests never read the machine's language; `Settings::default().ui_language` is `en` under `cfg(test)`, the language is per test thread).
- `cargo test -p app docs_` checks `docs/settings.md` against the settings catalog (it is generated:
  `UPDATE_DOCS=1 cargo test -p app docs_reference`), that every setting the parser reads is documented, that the Keys table
  of the user guide only lists shortcuts that are really bound (macOS), and that the built-in theme list and counts match.

## Gates

On Windows, `scripts/check-windows.ps1` requires Python 3 for the scripted Rust debugger fixture and runs every test of
the workspace (see "Windows" below). It also validates agent inputs and checks that the release EXE contains both Linux
agents after copying it alone to an empty directory. The check also requires the Windows GUI subsystem and native
application icon resource, preventing extra console windows and generic EXE icons. `scripts/build-windows.ps1` performs that standalone check for
local builds too. Build-script validation tests run with
`cargo test -p app --test agent_build` (and with every other test of the workspace).

`scripts/check.sh` runs all of these in order (`--quick` skips `cargo test`, `--strict` turns a missing `cargo-deny` or
`cargo-audit` into a failure instead of a skip, `--budgets` adds `scripts/memcheck.sh` on macOS). Run them before every
release (see `releasing.md`) and before a pull request:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
scripts/audit.sh           # cargo audit --deny warnings; exceptions with reasons in .cargo/audit.toml
scripts/arch-check.sh        # also runs scripts/check-gpui-patches.sh (vendor patches still present)
scripts/docs-check.sh
scripts/licenses.sh        # the licence files that releases ship exist; also checks THIRD_PARTY_CRATES.md (scripts/crate-licenses.py --check)
cargo test --workspace
scripts/memcheck.sh        # rerun once if the first Rust-file row spikes (GPU texture noise ±5–8 MB)
scripts/perf/run.sh --baseline <tag> && scripts/perf/compare.py target/perf/baseline.json target/perf/candidate.json
```

CI runs fmt, clippy, arch-check, docs-check, tests, `cargo deny` and the audit. `scripts/memcheck.sh` also runs on the macOS CI
runner as a blocking step, but that runner has a 1x display and measures lower, so it only catches gross regressions; the
authoritative numbers come from a Retina Mac. GitHub tag releases sign and notarize using Apple credentials in Actions
Secrets. The signed dry run and six mocked notarization/credential-cleanup tests are described in `releasing.md`.

`scripts/memcheck.sh` starts the release app in a scripted window, lets it settle and measures `footprint`; see
`architecture.md` for the budgets.
Each scene uses a fresh isolated profile, so recent folders, tabs, terminals and window geometry cannot carry over
from a previous scene. The measured window stays above normal windows, as in the performance gate, so it keeps drawing
and a covering window cannot add a retained compositor surface to its footprint.
Normal editor scenes use `update.check: manual`, so the first-run update question's
extra native window does not contaminate them. The undecided profile is measured separately as
`first-run update question` (95 MB); all existing scene budgets are unchanged.

### Windows

The Windows job runs `cargo test --release --workspace` with no name filter: libraries, binaries (the app, `cyx`,
`codeyard-exthost`) and integration tests. A test is never kept off Windows by leaving its name out of a list, because
such a list silently drops every new test (until 2026-10 it ran 322 of the app's 1,833 tests). The rule:

- Code that exists only on Unix (a POSIX shell script as a fixture, Unix permissions, the SSH daemon's sockets) is
  tested under `#[cfg(unix)]`, next to the code it tests.
- Terminal tests run in `/bin/sh` on Unix and in cmd on Windows, through a real ConPTY. What cmd cannot do itself
  (`stty size`, `printf '\033[?1000h'; cat -v`) is done by `qa_integration_tests::terminal_fixture`, which starts the
  test binary in the terminal as a console program reading VT input. ConPTY's console host asks the terminal for SGR
  mouse reports and focus events on its own, so a program that set mode 1000 gets `ESC [ < …` reports there.
- A test that needs something this machine lacks checks for it first and returns after printing a `SKIPPED` line
  with the reason: `test_sshd::start` for `sshd`, `test_sshd::skip_missing` for an external tool (python3, clangd, …)
  and `ext_runtime::code_runs_for_test` for code extensions, which run only in `codeyard-exthost` inside its OS
  sandbox (on Windows the AppContainer sandbox is off until its hardware check passes, `crates/ext-proto/src/appcontainer.rs`).
  Tests whose extension never runs load it with `ext_runtime::load_without_exthost_for_test` and run everywhere.
- Where the tool must be there, a skip is a failure: `CODEYARD_REQUIRE_SSHD=1`, `CODEYARD_REQUIRE_TOOLS` (a list, or `1`
  for all) and `CODEYARD_REQUIRE_WASM`. The macOS and Linux app jobs require `codeyard-exthost`, so its tests cannot
  pass there by skipping.
- Expected paths are built with `crate::ui::local_path` (Windows paths can carry the `\\?\` prefix after
  `canonicalize`), and expected text does not assume `\n` where a file or a process may give `\r\n`.

The job prints every test's output (`--nocapture`), so the `SKIPPED` lines are in its log.

## CI build scheduling and caches

What a pull request has to wait for is short, about three minutes: `fast-checks` (formatting, the architecture and documentation
checks) and `clippy-linux` (clippy for the libraries and binaries of the workspace), both behind the `lint` check, `windows-check`
(`cargo clippy --workspace --lib --bins` on Windows, which fails on anything that no longer compiles there; behind the `windows`
check) and `licenses`, `deny` and `audit`. All of them run on plentiful Linux and Windows runners: the macOS ones are few, and a
pull request that waited for one queued behind every other run. clippy on macOS (`macos-lint`, test code included) runs on every push.
The tests run on every pull request too, but they are advisory there: a red one shows in the pull request, it does not hold it up.

- `linux-shard`: the app crate's tests, which are nearly all of them, in three parallel jobs on Linux (plentiful four-core runners;
  macOS runners are few, and a pull request that needs several of them queues behind every other run). `scripts/ci-shard.sh` lists
  the tests, deals them out one by one so every module is spread over all shards, and runs each shard by exact name. The test
  binary is built incrementally: `linux-incremental` (a push to `develop` or `main`) saves the incremental build state under the
  commit and the shards restore the newest one, so a pull request recompiles what it changed and not the whole app crate.
  The same tests run on macOS (`macos-tests`) on every push.
- `linux-tests`: the crates without GPUI, the extension SDKs and examples.

Where the tests are the gate is `develop`. A push to `develop` or `main` also runs `macos-tests` (every test of the workspace),
`macos-budgets` (the memory and size budgets, a release build) and `linux-tests`, about twenty minutes. A pull request from
`develop` into `main` runs none of them again: `release-ready` passes when that run of `develop` succeeded for the same commit (it
waits for the run if it is still going) and fails when it failed. A pull request into `main` from any other branch has to pass the
shards and `linux-tests` itself. The nightly run and a manual run (`workflow_dispatch`) add the slowest checks: every test natively
on Windows (`windows-tests`), the standalone Windows build (`windows-standalone`) and the full Linux app run (`linux-app`,
which also runs the registry rehearsal). A release goes out from sources whose full run did not fail (`scripts/find-prebuilt.sh`).

The checks branch protection asks for on `main` are `licenses`, `deny`, `audit`, `lint`, `windows` and `release-ready`.

CI uses separate Rust dependency caches for macOS tests, macOS lint, Windows, Linux library tests, the Linux app and
coverage. macOS memory/size checks use the production release dependency cache (`app-macos`) and the same macOS deployment
target as the release bundle. Workspace crates are rebuilt normally; Cargo invalidates changed dependencies, manifests,
features, compiler versions and flags. Cache writes happen on `develop`, `main` and explicit manual runs; pull request jobs
restore the cache of their base branch (`develop`) without saving a separate copy, so a pull request that does not touch
`Cargo.lock` starts from a warm build. Coverage artifacts use a separate key.

The Windows native tests and `windows-check` use the same `ci-windows` cache: the first thing `check-windows.ps1` runs is the
clippy command of `windows-check`. The standalone job reuses the production `app-windows` cache and invokes
`build-windows.ps1 -Profile Release`, including GUI/icon/embedded-agent verification. Only CI calls
`check-windows.ps1 -SkipStandalone`; the default local command still runs every check.

`cargo-audit` and optional `cargo-llvm-cov` are installed from prebuilt tools rather than compiled on each runner.
RustSec advisories are still fetched and checked on every audit run. Metal's compiler is downloaded only if missing;
CI still fails before compilation if it cannot be invoked. GitHub checkout/artifact/cache actions run on Node.js 24.
A normal manual CI run does not start coverage; select the `coverage` input to request the instrumented report.
The Linux app job was promoted from experimental status after four consecutive successful full workspace test runs;
its errors now fail CI. The completed one-off Linux-to-Windows benchmark workflow is retired; its archived data remains
in `docs/benchmarks/windows-msvc-2026-10-26.json`.

### CI timings on 2026-10-26

The [previous main run](https://github.com/doancan/codeyard/actions/runs/40315596123) and the
[optimized manual run](https://github.com/doancan/codeyard/actions/runs/40322097282) used identical app/vendor source
and Cargo profiles. Both passed every executed check. The optimized run restored dependency caches; an earlier
[cache-seeding run](https://github.com/doancan/codeyard/actions/runs/40318390579) still had sequential Windows checks.

| Measurement | Previous CI | Optimized CI, cache hits |
| --- | ---: | ---: |
| Active workflow span, excluding initial queue | 27:14 | 13:34 |
| Windows test + standalone check family | 27:14 | 9:57 |
| macOS test + budget check family | 12:17 | 13:34 |
| Linux app workspace test job | 12:40 | 8:18 |
| RustSec audit job | 3:05 | 0:21 |

The active span was 50.2% shorter. The previous run also waited 12:26 before its first job, due to the existing
main-branch concurrency policy; that wait is excluded from the claimed improvement. The optimized run took 13:38
including startup. macOS did not get faster in these samples and became the final critical path. These are single
samples on different hosted machines; timings vary with runner hardware, load and cache availability. Native tests,
release optimization settings, budget thresholds and standalone checks were retained. Optional coverage was not run.

Raw run/job durations, source-tree hashes, cache-hit evidence and limits are in
[ci-2026-10-26.json](benchmarks/ci-2026-10-26.json). The final Linux policy was tightened after four actual workspace
test successes, not merely four green job summaries. The successful commands also cover that stricter policy; only
failure handling and the old label changed afterwards. New CI-specific keys must be populated by the first main run
before subsequent PRs can restore those main-branch caches.

## Coverage

`scripts/coverage.sh` (cargo-llvm-cov; `cargo install cargo-llvm-cov --locked`, `rustup component add llvm-tools`) runs the
whole workspace under instrumentation and writes `coverage/lcov.info` and `coverage/summary.json` (git-ignored) plus a per-crate
table. `vendor/`, test files (`tests.rs`, `*_tests.rs`, `tests/`, `test_*.rs`), `testdata/` and generated grammars are
excluded, so the figures describe production code only. `COVERAGE_CLEAN=1` deletes `target/llvm-cov-target` afterwards (it is
several GB). The build runs with `CARGO_PROFILE_DEV_DEBUG=0`, and the instrumented test run is slower than a plain one
(`app` tests: 75 s measured here, but 190 s in the first attempt on a loaded machine). CI has an optional manually started
`coverage` job (workflow_dispatch with the `coverage` checkbox enabled) that uploads `coverage/` as an artifact;
coverage is a measurement, not a gate.

Measured on 2026-10-25 (Apple silicon, macOS, line/function/region coverage of covered over instrumented):

| crate | lines | functions | regions |
| --- | --- | --- | --- |
| agent | 90.7% | 85.8% | 89.9% |
| app | 85.0% | 80.7% | 84.4% |
| buffer | 96.3% | 97.0% | 96.9% |
| host | 90.0% | 81.9% | 90.2% |
| proto | 86.9% | 87.5% | 82.7% |
| schema | 94.3% | 89.7% | 94.2% |
| spell | 91.7% | 85.8% | 91.3% |
| state | 97.2% | 98.8% | 92.5% |
| syntax | 96.2% | 93.2% | 96.7% |
| theme | 96.5% | 92.6% | 92.6% |
| **workspace** | **86.6%** | **82.3%** | **86.1%** |

Caveats, stated plainly:

- `app` is 80% of the code and the lowest crate: the GPUI rendering paths (`ui.rs`, element code) are only exercised by
  `TestAppContext`, which does not draw frames, and the platform glue (window, menus, accessibility, SSH askpass) needs a real window.
- The numbers exclude one test, `qa_debug_real_cargo_project_without_config`: it builds and debugs a real cargo project and needs
  debug info, which the coverage build switches off. It runs in `cargo test --workspace`.
- That run also had one failing test, `settings_docs::tests::docs_reference_settings_is_up_to_date`, because `docs/settings.md`
  was being edited at the time (regenerate with `UPDATE_DOCS=1 cargo test -p app docs_reference`). A failing test still contributes
  its coverage. `qa_terminal_ctrl_c_interrupts` timed out once in an earlier instrumented run and passed on the rerun (timing under load).
- Line coverage says a line ran, not that its result was checked.

## Driving the real window

A hidden flag runs palette commands in a real window after start: `codeyard --do "Command Name;Other Command"`
(debug builds only, or a release build with `CODEYARD_DEV=1` set; `CODEYARD_DO_DELAY_MS` sets the delay, `shortcut:<Command>` goes through the shortcuts page). `--panel` and the
screenshot helpers are used for visual checks; use throw-away `CODEYARD_STATE_DIR` / `CODEYARD_CONFIG_DIR`
directories. `scripts/a11y-probe/` reads the live accessibility tree.

## Database Manager preview

To inspect the real window, run the sample workspace with a paired Codeyard package on macOS or Linux.
Use the executable next to `codeyard-database-driver`, or pass the macOS app bundle.

```bash
python3 scripts/demo-database-manager.py --app /path/to/Codeyard.app
```

The launcher opens Database Manager with a disposable SQLite file and starts each available local
PostgreSQL, Oracle MySQL, and MariaDB fixture on loopback with TLS. It needs Python 3 and Bash. The
server fixtures also need OpenSSL and matching [database tools](environment.md) on PATH. If you have
separate installations, pass `--postgres-bin`, `--mysql-bin`, and `--mariadb-bin` with their respective
`bin` directories. Unavailable engines are reported in the terminal and the remaining demo still opens.
Add `--check --require-all` to verify the package and read the same sample with all four engines
without opening a window.

Use **Open local SQLite…** for the printed file. For a server, use **Database connections…**, select
the engine, enter the printed address, select **Choose a PEM CA certificate…**, and use the printed
CA file and one-time password. Saved profiles appear first when available. Use the ad hoc connection without saving it.
With a connection open, use **Open database object…** or find a table in the catalog. Try the full name
`main.demo_orders` in SQLite or `public.demo_orders` in PostgreSQL. Open `demo_orders`,
add a **Filter…** on `status` containing `paid`, then open **New SQL tab**. Type
`SELECT id, amount_cents FROM demo_ord`, accept the table suggestion, and run the query. Return to
the data tab to check the saved filter. In SQLite, add a second filter on
`amount_cents` after the first and choose two columns in **Sort…**. Confirm both
filters apply, sort priority is shown, and the page keeps those settings when
you switch tabs. Export matching rows and compare their order with the grid.
Resize the window to repeat the exercise at a narrower width.
Drag a data column's right edge and check that its header and cells stay aligned.
Resize a SQL result column by focusing its edge and pressing Right. Check that
switching tabs and refreshing a compatible table or result preserve its widths.
Press Home on the focused edge to restore the default width.
Open a table or result with more columns than fit on screen. Toggle **Pin first
column**, scroll to the right, and check that the first header and its cells
stay aligned on the left. Check that the scrollable cells stay to the right of
the pinned column and that toggling the pin off restores ordinary scrolling.

Run the large-catalog object finder regression with
`cargo test --offline --locked -p app --bin codeyard --features gpui/runtime_shaders native_database_object_finder_opens_beyond_catalog_page`.
The default test creates an isolated SQLite database. To exercise a TLS server through the same desktop test,
place the matching `codeyard-database-driver` beside the Cargo test executable and set
`CODEYARD_TEST_OBJECT_LOOKUP_ENGINE` (`postgres`, `mysql`, `mariadb` or `sqlserver`),
`CODEYARD_TEST_OBJECT_LOOKUP_ADDRESS` (`user@host:port database`), `CODEYARD_TEST_OBJECT_LOOKUP_SCHEMA`,
`CODEYARD_TEST_OBJECT_LOOKUP_CA` (PEM file) and `CODEYARD_TEST_OBJECT_LOOKUP_PASSWORD`.
Use a disposable database with 1,000 readable tables named `a_0000` through `a_0999`,
a readable `zzz_lookup_target` table containing a single integer `42`, and a `zzz_lookup_hidden` table
in the same schema without metadata or read access for this login. The test checks exact lookup,
partial results, the 100-match limit, permission scope and stale responses.


To check SQL suggestions with a screen reader, open a new SQLite SQL tab and type
`SELECT id FROM demo_ord`. Press Control+Space followed by Down and Up. Check that
each arrow announces the active suggestion once and keeps keyboard input in the
editor. Opening or filtering the list should leave the explicit selection
announcement quiet. Press Escape to dismiss the list without changing the draft.
Open it again and press Tab to insert the active option at the caret.
Type a fragment that matches no object and press Control+Space. Check that
**No SQL suggestions here.** appears and is announced, then press Escape to dismiss it.
Repeat with VoiceOver on macOS and NVDA on Windows. Record the spoken phrases
separately from accessibility events.

For compact catalog sizing, keep a data tab open and vary the catalog search
between no matches, one match, and more than three matches. Check that the
results gain space when the list shortens, that the empty status stays next to
the search field, and that the scrollable list can reach its last item with
the keyboard. At 900 px repeat with the Explorer sidebar open and closed.

For PostgreSQL schema review, open the prefilled **Demo desired** profile, enter its demo password,
and compare its `public` schema with `public` in **Demo current**. Enter the second password when
prompted. The comparison proposes adding `reviewer_rank INTEGER NOT NULL DEFAULT 0` to
`demo_orders`. Open **Review changes…** to see the exact staging target and SQL, then back out
before confirmation. The prefilled profiles contain endpoint and CA metadata. Entered passwords
are used for that session. The demo policy limits reviewed writes to the disposable PostgreSQL
staging target. Any system-managed database policy still applies.

The launcher uses a temporary workspace, settings, and state. Quit the demo application to stop the
fixtures and remove the sample files. It uses generated sample data and local server credentials.

Build the Codeyard test executable and the native database companion. Put the companion next to the executable
printed by Cargo, then run the same workflow for each engine.

```bash
cargo test --locked -p app --bin codeyard --features gpui/runtime_shaders --no-run
scripts/build-database-driver.sh target/debug/deps
scripts/test-native-database-preview.sh sqlite path/to/codeyard-test-executable
scripts/test-native-database-preview.sh postgres path/to/codeyard-test-executable
scripts/test-native-database-preview.sh mysql path/to/codeyard-test-executable
scripts/test-native-database-preview.sh mariadb path/to/codeyard-test-executable
```

The SQLite and PostgreSQL runners also exercise **Check SQL** in the editor. They check the selected statement against the fixture schema and verify that the previous result and query history survive diagnosis.

Use the same app test executable and companion to check **Database connections → Session activity** on a disposable TLS server.
Choose the engine installed on the machine, or run all three commands to cover the supported servers.

```bash
python3 scripts/test-native-session-activity.py postgres path/to/codeyard-test-executable
python3 scripts/test-native-session-activity.py mysql path/to/codeyard-test-executable
python3 scripts/test-native-session-activity.py mariadb path/to/codeyard-test-executable
```

The runner checks the empty view and then keeps a second login session open in the fixture database. On PostgreSQL it also establishes two advisory-lock waits. It checks the blocking session ID for a same-login holder and an empty blocker field for a holder using a different login.
The 660 px GPUI test refreshes the report, simulates a connection failure, and checks that the last snapshot and SQL draft survive.
It runs a query, selects it from this connection’s local history, and checks that its estimated plan opens in a new tab with the previous query result preserved.
Use `CODEYARD_TEST_PG_BIN` or `CODEYARD_TEST_MYSQL_BIN` to select the matching server and client tools when they are outside PATH.

The runner uses a temporary SQLite file or a disposable TLS server. Choose the PostgreSQL, Oracle MySQL or MariaDB
installation using the corresponding [fixture settings](environment.md). The five simulated window sizes
(660×780, 900×600, 1280×800, 1920×1080 and 3840×2160) cover
opening a connection, finding a qualified table with the keyboard object finder, applying a filter, accepting a SQL
completion, running the query, and returning to the filtered table. At the two largest sizes the runner measures the
catalog, editor and result grid and checks that their bounds stay separate. At a narrow width, the runner verifies that
folding **Tables and views** increases the grid area. The SQLite test checks that opening the File Explorer can
trigger the compact layout inside a 900 px window. It uses Tab to move from the disclosure to the search field and
Shift+Tab followed by Enter to fold the list again. It sends both press and release events for Enter and Space to
verify that the catalog toggles once and confirming a filter keeps the picker closed. The server fixtures also add a
table through a separate database session and check that the schema refresh exposes it. A separate SQLite test renames a quoted table
outside Codeyard and verifies that switching files scopes the finder to the new catalog. The same runner tests
cancellation with a previous SQL result in view. For server fixtures it independently observes the slow query in the
database before clicking Cancel. It also switches SQLite files or saved server profiles and verifies that prior SQL
drafts return only for the matching connection and open without a result. The runner checks that **Cancel query**
is inside the SQL editor, including after switching to a second server SQL tab while the query is running.
Capture visual evidence separately from a real window using only sample data.

Script checks cover the pending state, the transition to execution after every
statement is prepared, and cancellation while a later statement is running.
A script with a rejected statement preserves the previous result and history.
Parameter discovery and validation errors leave the execution signal unset.
Driver tests also fail the whole preview if a clipped result stream reports a
read error while closing.

The SQLite completion regression verifies the SQL editor's link to the painted suggestions, selection changes,
and acceptance through an accessibility action. Arrow navigation updates one polite status with the exact active
label while the editor keeps keyboard focus. Accepting a suggestion or leaving the editor removes the status.
Reopening suggestions for a different token invalidates an action from the previous list. The PostgreSQL,
MySQL, and MariaDB preview runner checks suggestion exposure around its live column-completion flow.

The cancellation case uses a 260-row, 40-column query. It checks the 200-row and 32-column preview limits,
the eight-column overflow indicator, and the exact values at the first and last visible cells. At 660, 1280,
1920 and 3840 px, the runner checks that rendered body cells stay within the horizontal viewport and its small
adjacent buffer. It verifies both axes through keyboard navigation and compares the full previous preview
after cancelling a second query.

The same runner exercises **Run script** against all four engines. It checks
that each result is selected independently, export uses its exact SQL, a
script containing a write leaves the previous result in place, and cancelling
while a later statement is running discards all new results. The SQLite test
also checks result navigation in the accessibility tree at 660 px.

The live server workspace test submits an incorrect fixture password, then
connects with the correct one. It verifies separate accessible messages for
permission denial, syntax errors and successful zero-row results. The denied
query and the denied second statement of a script both preserve the previous
grid. The zero-row result keeps its columns and export statement. The native
companion fixture tests also check TLS trust failures and connection refusal.

For selected-row transfer, use the same paired application test executable and companion with
`scripts/test-native-mysql-transfer.sh mysql path/to/codeyard-test-executable` and
`scripts/test-native-mysql-transfer.sh mariadb path/to/codeyard-test-executable`. The runner verifies
the mixed insert, update and delete batch on Oracle MySQL and the insert and update batch on MariaDB.
On Oracle MySQL it adds a foreign key in a hidden schema after review, checks
that application rolls back the batch, and compares again to verify that target
deletion is unavailable. On MariaDB it checks the reason shown while preserving
target-only rows. Both fixtures check the target independently after applying.
The pinned MySQL and MariaDB CI matrix also runs the Go transfer test against disposable TLS servers.

Run `scripts/test-native-signed-defaults.sh postgres path/to/codeyard-test-executable` to exercise
the required-column migration preview on a disposable PostgreSQL server. Use `mysql` or `mariadb`
for the same check with the corresponding local fixture. The runner copies the reviewed SQL,
applies it to the fixture, checks existing and new rows with a separate client, and compares again.

Run `scripts/test-native-postgres-schema-apply.sh path/to/codeyard-test-executable` with the paired
native companion to exercise the PostgreSQL in-app review and apply flow. The runner provisions
disposable TLS schemas and independently checks the data after cancelling, after a change to a
reviewed table, and after policy revocation. It then verifies the confirmed changes, default
backfill and untouched manual difference before comparing the schemas again.

The live PostgreSQL companion suite also covers target lock contention and a lost commit reply.
The reply-loss test waits for PostgreSQL to acknowledge the commit, then closes the client connection
without forwarding that acknowledgement. The driver reports an unconfirmed outcome and sends no
second write. A separate TLS connection verifies the committed columns and backfill.

For the MySQL-family companion and desktop paths, use the disposable TLS runner
with the matching [vendor tools](environment.md). With no app test path it runs
the companion's live review and apply suite.

```bash
scripts/test-native-mysql-schema-apply.sh mysql
scripts/test-native-mysql-schema-apply.sh mariadb
scripts/test-native-mysql-schema-apply.sh mysql path/to/codeyard-tests \
  native_workspace_reviews_and_applies_mysql_family_schema_change --nocapture
scripts/test-native-mysql-schema-apply.sh mariadb path/to/codeyard-tests \
  native_workspace_reviews_and_applies_mysql_family_schema_change --nocapture
```

The desktop test compares two saved schemas, reads the exact reviewed SQL,
returns without changing the target, then applies and compares again. A separate
connection checks the new column, unchanged rows and remaining manual difference.
Place `--multi` before `mysql` or `mariadb` to exercise two ordered `INT` additions in one
instant `ALTER TABLE`. The desktop fixture checks both columns are absent after a stale
review and verifies both ordinals, NULL defaults and preserved rows after apply. The
companion's live cases also cover an unsupported second addition and lost acknowledgement
for the combined statement.

Use `--multi-table` before the engine name to exercise a three-table review.
The fixture changes the second target after review. It checks that the first
table commits, the second stops, and the third receives no change. Compare
again to read the latest target and review the remaining two tables. The
fixture verifies the applied and remaining columns, preserved source and
target rows, and prior progress independently of the result controls.

Run `scripts/test-native-large-data-compare.sh path/to/codeyard-tests` with the
paired companion to exercise the desktop comparison on two disposable TLS
PostgreSQL tables with over 10,000 rows each. Pass `mysql` or `mariadb` before
the binary path to run the same test with the corresponding vendor tools.
The test checks all four counts, sampled composite keys and return to the
original table. Add `--write` before the optional engine to review and apply
one insert and one update above the 10,000th key. The fixture verifies all
source and target rows independently, including the preserved target-only row.
The companion live
suite covers PostgreSQL, MySQL and MariaDB signed composite key scans, exact
scalar fingerprints, upper-key fencing, stale layouts, and indexed selected-row
transfer with conflicts and replay. The live driver test also checks exact
keys and revisions across ten 1,024-row pages and rejects a request for
1,025 rows.
Add `--unsigned-keys` before the optional mode and engine to run the MySQL
or MariaDB fixture with a mixed signed and unsigned composite key. It uses
zero and 4,294,967,295, verifies displayed and reviewed keys, and checks
insert, update, and reconciliation results through an independent connection.
Add `--uint64-keys` before the optional mode to exercise a mixed signed and
`BIGINT UNSIGNED` primary key on MySQL or MariaDB. The runner checks
`9223372036854775808` and the two highest unsigned values at tied key positions.
Write and recovery modes verify reviewed keys, complete destination and source
rows, and digest-only checkpoints.
Add `--uuid-keys` before the optional mode and `postgres` to run the PostgreSQL
fixture with a mixed `BIGINT` and `UUID` primary key. It checks tied integer
values at both UUID endpoints, reviewed keys and postimages, and durable
checkpoints that contain key digests. It supports the same recovery and resume modes.

Pass `--recover-applied` or `--recover-pending` before the optional engine
to run the desktop test twice against the same disposable state. The first
process leaves an unresolved record. The second observes either the complete
expected target rows or a pending result. The fixture checks every row
independently and verifies that the comparison itself makes zero writes.

Use `--multi-run` for a complete transfer job with 52 changes in two groups
on PostgreSQL, MySQL or MariaDB. Use `--multi-continue` to test resuming with
a saved checkpoint or `--multi-applied` and `--multi-pending` to test
reconciliation of an interrupted second group. The `--multi-source-drift`
and `--multi-schema-drift` cases change the remaining source row or target
layout between app processes and expect continuation to be unavailable.
`--multi-mixed` independently updates just one row in the interrupted group
and verifies that the other remains missing and the job stays pending.
Each fixture checks all rows and preserves an unrelated target-only row.
The continuation case also opens **Transfer jobs** from a disconnected
workspace, checks that a locked record cannot open or be removed, removes a
legacy test record, and opens the exact saved tables before explicitly
applying the remaining group.

For a desktop timing comparison, keep each app test binary beside its matching
companion. Run the default and `--multi-continue` scenarios with the same
database version and fixture. Compare the `finished in` times across repeated
runs. The default phase includes connecting, opening the table, comparing, and
returning to the data tab. In continuation mode, the second app phase includes
opening Transfer jobs, the authentication checks, revalidating the plan, and
explicit continuation. The independent lock subprocess reports its own time.

## Native database recovery support matrix

Build the Codeyard app test executable and use the DMG for the package under
review. Run the matrix on Apple Silicon with the four disposable recovery
fixtures. Use a new output directory.

```bash
python3 scripts/test-native-database-recovery-matrix.py \
  --dmg /path/to/Codeyard.dmg --app-tests /path/to/codeyard-tests \
  --output /path/to/new-recovery-report \
  --postgres-bin /path/to/postgresql/bin \
  --mysql-bin /path/to/mysql/bin --mariadb-bin /path/to/mariadb/bin
```

The runner mounts and verifies the DMG before copying its companion next to
the test executable. Use `--scratch /path/to/scratch` for disposable fixture
files and test binaries when the report and build are on different volumes.
The selected directory must already exist. Use `--postgres-tools-bin` to identify the driver-selected
client pair when its directory differs from the fixture server. If the test
vendor clients are outside the driver’s supported installation paths, use a
fixture companion via `--mysql-fixture-driver`. That override is marked in
both MySQL-family rows with its own digest. The environment guide lists the
[native recovery fixture settings](environment.md).

The output contains one log per engine and `recovery-matrix.json` after all
four cases pass. The receipt includes the platform, app version, native driver
protocol, package and executable digests, server versions and client tool
versions. It measures the verified backup’s age at confirmation and elapsed
time through the result notice and independent destination checks. Each time
describes the fixture in that row. The age describes the verified artifact.

The signed Windows release check also runs the installed companion against a
new PostgreSQL cluster bound to loopback with a disposable CA and SCRAM logins.
The test compares schema and data independently and checks occupied targets,
truncated archives, insufficient privileges, and repeat application. Use the
script with an installed companion and the PostgreSQL server tools for a local
run on Windows or macOS. When given the packaged app, it also requires mutual TLS
and verifies redacted rejection of an unrelated CA with the same subject and a
server name missing from the certificate. With `--exercise-cancellation`, the
fixture waits for a live COPY within the restore transaction and then sends cancellation.
It checks that the companion reported an unknown outcome and that the target
remains private and empty after the server rolls back.

```bash
python3 scripts/test-packaged-postgres-recovery.py \
  --driver /path/to/codeyard-database-driver --postgres-bin /path/to/postgresql/bin \
  --exercise-cancellation
```

Use the existing PostgreSQL and MySQL-family recovery runners for negative
cases. The PostgreSQL acknowledgement-loss case uses real `pg_restore` to
commit a restore before withholding its completion. A separate connection
checks the destination and retry must refuse the occupied name. The SQLite
recovery library tests cover cancellation and a file or WAL journal appearing
after staging has started. They check that the competing files are preserved.

## Managed database audit acceptance

Build the Codeyard test executable and place its paired database driver beside it.
Build the [audit collector](database-audit-delivery.md#collector-setup) separately, then run:

```bash
scripts/test-native-database-audit.py /path/to/codeyard-test-executable /path/to/codeyard-audit-receiver
```

The runner starts disposable loopback PostgreSQL and HTTPS collector processes. PostgreSQL and OpenSSL
must be available for the [PostgreSQL fixture](environment.md). The test goes through the application’s SQL
review and confirmation controls. An independent read-only connection checks the rows after an untrusted
collector CA, a successful write, an unavailable collector, a successful write after restart and live
token rotation, and a blocked write after offboarding. The runner creates a verified backup while the collector is live
and exports its independent checkpoint before the restart. It also captures a stopped collector
against the final checkpoint. The final ledger must extend the first checkpoint. The first backup
must fail against the newer checkpoint without publishing a checkpoint file.
The app's heartbeat must leave the audit sequence unchanged. The live collector reports the native test
installation before its first heartbeat, after contact and after its threshold expires.
The fixture also drops two replies over TLS after the real collector commits the matching events.
A lost `Started` reply must prevent SQL dispatch. A lost `Applied` reply must preserve the committed
write and show its successful result. In each case a fresh test process opens the audit history,
reconciles the exact saved receipt, and leaves no pending delivery. PostgreSQL statement logs
confirm three authorized SQL writes from the first installation. The ledger verifies eight events from
the native test installation for four reviewed attempts, including the attempt blocked by the
lost `Started` reply.

The second native installation uses a separate Codeyard process, config, state, and collector credential.
The collector rejects credentials presented for the other installation. The second installation confirms
a reviewed PostgreSQL write, exits, and relaunches with the same local history after the first installation
is revoked. The second confirmation advances its chain from sequence 2 to 4. PostgreSQL independently
confirms two dispatches to the second installation's fixture table. The final version 3 checkpoint
covers both histories. A copy of the final backup must verify independently against that
checkpoint and start a separate HTTPS collector. The restored collector must serve the active
peer's exact final head and reject both credentials from the revoked installation.

The fixture provides the collector trust and token
directly to the test binary. Separate macOS transport tests exercise scoped Keychain retrieval and real
ACL handling. A hosted team pilot still requires verification from the deployed user sessions with
their managed configuration, operating-system credentials and shared collector.
The macOS workspace test job runs this acceptance flow against PostgreSQL 17.

To rehearse the package gate, place the exact packaged companion beside the test executable and pass the
packaged app executable and a new report path.

```bash
scripts/test-native-database-audit.py /path/to/codeyard-test /path/to/codeyard-audit-receiver \
  --packaged-app /path/to/Codeyard.app/Contents/MacOS/codeyard --report /private/path/audit-verification.json
```

The runner checks that the two companion files have identical digests. The packaged app validates a
public enrollment document for the live test collector and rejects invalid documents. This uses stdin
and disposable app state. The live write scenarios run in the same-source test executable with the
packaged companion. Fixed machine-path deployment and the production user credential still belong to
the managed device acceptance run.

## Native database TLS and SSH acceptance

The SQL Server companion acceptance lane uses a disposable SQL Server 2022
container on Linux x86-64. Database CI and signed release runs call the same workflow.
Release tags and signed rehearsals require a successful run for the candidate commit.
The workflow saves `sqlserver-database-verification.json` after checking the SQL Server
build, encrypted cancellation, saved desktop TLS rollover, and the managed desktop edit.
The receipt includes counts of matching and rejected range and pagination cases across
the preview, CSV and JSON Lines, including pagination within nullable and temporal
ranges. The writer fixture also rejects a previously reviewed row edit after an UPDATE
trigger is added. The reader checks that the row versions and the trigger's witness table
are unchanged.
The receipt records the source revision, companion protocol, and SHA-256 digests of the
Linux companion and desktop test executable. The signed release gate checks the revision
and protocol against the candidate and requires each recorded check to have passed.
It checks verified TLS, rejected credentials and
trust settings, catalog visibility, completion metadata, and two pages of
table data. Structure checks cover column types, an identity and primary key,
defaults, a computed column, an index, a foreign key, and a view definition.
The ER diagram checks inbound, outbound, self-referencing and composite keys,
including relationships across schemas and the omission of unreadable peers.
The desktop column comparison refreshes both tables and checks a type and
nullability change, a source-only column, and a target-only column. It accepts
complete column metadata with a hidden foreign key and refuses a target with
incomplete column metadata.
The mocked desktop trust update checks a rejected CA, a verified replacement,
and a switch to the system trust store. It checks the exact saved profile and
credential identity after each attempt. The real-server fixture restarts the
same disposable SQL Server with a certificate from an independent CA, tests
both trust sources, and confirms the original table data is still present.
Two desktop test processes share a private profile store across the restart.
The second process verifies that the old CA fails, updates the saved profile
through Database Connections, and opens the same table through that profile.
The test checks that the restricted SELECT path returns exact typed values,
honors comparisons, text patterns, NULL checks and ordering, caps results, and
rejects writes and unsupported statement forms. Shared cases check that SELECT, CSV and JSON
Lines select the same rows with mixed AND/OR precedence, explicit groups, and bound NULLs.
TOP checks exercise zero results, exact bounds, the
200-row preview limit, and export of results beyond the grid limit. The desktop
test checks completion after TOP, saving and reopening a parameterized draft,
the parameter form for preview and export, and preservation of the last result
after rejection or cancellation. The hosted Linux fixture observes blocked
previews and CSV and JSON Lines exports on SQL Server before cancelling them.
The server must report `encrypt_option=TRUE` for each exact blocked connection.
Each request must disappear while the independent transaction still holds its
lock. Parameter checks cover
first-use discovery, repeated names, exact typed bindings, and rejection of
missing, extra or incompatible values. Export checks exercise full values beyond
the grid preview, query and table filters, decimal, binary and NULL encoding,
and refusal of an oversized value without a success receipt.
Pattern tests compare ordered preview, CSV, and JSON Lines rows for Unicode
patterns, SQL Server wildcards, bound values, and both matching operators.
For temporal predicate acceptance, compare the selected rows across preview, CSV,
and JSON Lines. Exercise equality, inequality, and ordered comparisons against
`DATE` and `DATETIME2` columns using both quoted literals and **Text** parameters.
Check a calendar boundary and all seven fractional digits for `DATETIME2`,
rejection of invalid dates, excess precision and offset-bearing values, and the
existing behavior of bound SQL NULL in equality and inequality conditions.
For `IN` and `NOT IN`, compare the ordered rows from preview, CSV, and JSON
Lines with literal and named values, repeated names, and both literal and
bound NULL. Include a nonmatching row with NULL in the list, a nullable
column, and an `OR` branch that keeps a row when the membership test is
unknown. Exercise lists of one and sixteen values and refusal of empty
lists, seventeen values, trailing commas, incompatible types, expressions,
and subqueries.
For global counts, compare preview, CSV, and JSON Lines for the same filtered
rows. Exercise `COUNT(*)`, NULL-skipping counts on a readable column,
`COUNT_BIG`, and output aliases. Check zero counts on an empty match and zero
result rows with `TOP 0`. Cover the 16-expression limit and rejection of
duplicate output names, `DISTINCT`, and `ORDER BY` on a global count.
For grouped counts, compare preview, CSV, and JSON Lines with one and three
keys, `COUNT(*)`, and `COUNT_BIG(column)`. Check NULL grouping, zero groups
when no rows match, and `TOP` limits on groups including zero. Verify default
ascending key order and ties when sorting by a count alias or a subset of
the keys. Use long text keys that share a preview prefix but have different
suffixes to verify distinct groups, ordering on full values, and complete
exported keys. Exercise reordered keys in `GROUP BY` and reject missing or
extra keys, four keys, XML keys, `HAVING`, `ROLLUP`, `CUBE`, and `GROUPING SETS`.
Pass the same-revision application test executable as `--app-tests` to exercise
the connection picker, table pagination, and Structure tab with this container
and companion.

The hosted Linux x64 job adds `--machine-policy-namespace` to exercise reviewed
integer, bounded `nvarchar(n)`, and exact decimal and numeric cell updates
under an administrator-owned machine policy. The fixture installs this policy
in a private mount namespace and launches the companion
as an unprivileged user. An independent SQL Server connection checks the applied
value, stale row versions and replay rejection. The text fixture verifies raw
UTF-16 bytes for Unicode, trailing spaces, empty text and NULL, and rejects
values over the UTF-16 storage limit or NULL for a required column. The decimal
fixture compares exact fixed-scale SQL readbacks for 38-digit precision,
negative and fractional values, trailing zeros, and NULL. It also checks that
wrong precision, scale, encoding, and stale approvals leave both the values
and rowversion unchanged.

The same fixture reviews mixed integer, text, and decimal changes on a single
row and confirms a single update for batches of two, three, and eight cells.
Independent SQL readback checks the exact values and one rowversion advance per
batch. It also verifies that a stale review, changed values or order, replay,
duplicate or excess columns, or a column without UPDATE permission leaves the
whole row unchanged.

With both options, the job also starts a fresh desktop session for each
single-cell type and the mixed batch, using the same companion under the
protected policy. Each test opens its own table, stages the values, cancels
the first confirmation, then reviews and applies the changes. The test checks
the refreshed row and local audit receipt. Independent SQL readback checks the exact values,
unchanged neighboring row, and one rowversion advance in each session.

The signed Windows package gate separately exercises the installed companion's
Win32 cancellation event for CSV and JSON Lines SQL Server exports. A private
loopback listener waits for the companion's TDS PRELOGIN packet and keeps the
negotiation pending. The test signals the event after observing the packet
and requires the companion to exit with status 1, emitting only the native
banner and cancellation acknowledgement. Both formats exercise table exports
and exports of a bound SELECT. The Windows `sqlserver_export_cancellation`
receipt records both pass results and the hashes of the installed companion
and the same-source test executable.

The signed macOS DMG and portable archive each exercise connection cancellation
in the packaged desktop. A disposable loopback listener records the SQL Server
companion's encrypted TDS PRELOGIN request and sends no response. The desktop
must report cancellation, close the socket before sending login data, and start
a fresh connection when the user retries. The package receipt binds these
checks to the application and companion hashes and the native protocol.

```bash
scripts/build-database-driver.sh /tmp/codeyard-sqlserver-companion
python3 -I -B scripts/test-native-sqlserver.py --driver /tmp/codeyard-sqlserver-companion/codeyard-database-driver
```

The live driver matrix checks PostgreSQL, Oracle MySQL, and MariaDB with a trusted TLS root, a
missing root, a different root with the same common name, and a mismatched host name. It verifies
that the original trust configuration still connects. PostgreSQL also distinguishes a wrong password
from a server rule that rejects a correct password because a client certificate is required.
Each matrix row also verifies reviewed SQL writes with bound Unicode text and an integer against
PostgreSQL and the selected MySQL-family engine. The runner requires the expected target and
independent reader checks to execute and pass.

The PostgreSQL and MySQL-family desktop regression retains the scheduled job
and checks that it resolves through the same profile after verified CA rotation.
Use the disposable recovery fixtures to test that same job against a real CA
change and restore the resulting backup into a new database. Supply the
same-revision application test executable with its sibling database driver.

```bash
python3 -I -B scripts/test-native-database-scheduled-tls.py postgres path/to/codeyard-test
python3 -I -B scripts/test-native-database-scheduled-tls.py mysql path/to/codeyard-test
python3 -I -B scripts/test-native-database-scheduled-tls.py mariadb path/to/codeyard-test
```

The test runs the scheduler before and after the server changes its CA.
It verifies a failed attempt with the old trust, updates the saved profile in
the Connections picker, and checks the successful backup and original history
under the same job ID. Independent queries check the restored data.
The desktop and background workers also check that a held profile transaction
leaves the due time and recovery history untouched. A companion fixture verifies
the profile can be updated again after the request is sent and during archive
streaming.
The Windows standard-user release probe also holds the profile lock across a
separate packaged backup process. It requires unchanged recovery state and an
empty backup directory, then runs and independently restores the backup after
releasing the lock.

The saved-login regression opens a password prompt, replaces the saved CA,
and submits the old prompt. It checks that the prompt closes and no companion
request starts. An unchanged profile is tested through the same picker.

Run the OpenSSH tunnel case with PostgreSQL tools, OpenSSH, and Python on a disposable test host.
Set `CODEYARD_TEST_PG_BIN` to the PostgreSQL bin directory as needed.

```bash
scripts/test-native-database-ssh.py bash -ec '
  cd extensions/database/driver
  go test -mod=readonly -tags sqlite_dbstat -race -run "^TestLiveSSHBastion" -count=1 -v .
'
```

The runner starts a private loopback PostgreSQL cluster and OpenSSH server. The tests reject
unknown and changed SSH host keys, retain TLS host verification through SSH, and cut the connection
after PostgreSQL starts executing a read. The interrupted read must return a connection failure
without a result grid. A new read must reconnect through the same strict SSH alias.
The same fixture can run the app test
`native_workspace_connects_to_tls_databases_via_trusted_ssh_bastion` with the
paired companion beside the test executable. It checks that the connection
header exposes the SSH alias and the TLS trust source at 660 px and after
reconnecting a saved profile. A saved profile with a mismatched server name
shows a TLS error without reopening the password prompt.

Test the headless client-certificate check with the paired application and driver:

```bash
scripts/test-native-database-client-connection.py /path/to/codeyard
scripts/test-native-database-client-connection.py --engine mysql /path/to/codeyard
scripts/test-native-database-client-connection.py --engine mariadb /path/to/codeyard
```

The PostgreSQL case also accepts a mounted macOS app bundle. Each fixture
requires the disposable client certificate for its test account. It checks
a successful connection, a replacement CA with the same name, the wrong
server name, a mismatched key, an incorrect password, and a missing key.
The process must return only the expected versioned status. A final
connection confirms that the valid identity still works.

Use the same disposable fixture with the application test binary to exercise
the desktop certificate picker and read a real table without enabling writes:

```bash
scripts/test-native-database-client-connection.py --command /path/to/codeyard-test \
  native_workspace_reads_with_a_tls_client_certificate --nocapture --test-threads=1
```

On macOS, the ignored `client_identity_vault_round_trips_in_scoped_macos_keychain`
test uses a private temporary Keychain. It confirms that the production
credential reader accepts the complete identity and rejects incomplete,
modified, or different-account credential entries. It also verifies that cleanup
is repeatable and preserves credentials belonging to a different account.
Run the profile interruption regression with the same test binary.

```bash
/path/to/codeyard-test saved_profile_credential_recovery_survives_process_interruption --test-threads=1
```

The test terminates a writer process at fixed points during save and removal.
A second process verifies that the writer holds the catalog lock before
termination. A fresh process then cleans the interrupted operation and preserves
committed profiles and unrelated entries in a temporary file-backed vault. The
signed Windows package gate runs this test and a separate Credential Manager test.

The desktop fixture also opens a saved profile whose vault entry is absent
and verifies that it stays disconnected without a password-only retry.
The driver suite forces a second physical connection without a client
certificate request and checks that it fails before executing SQL. It runs
this case for PostgreSQL and MySQL with TLS 1.2 and TLS 1.3. Native protocol
23 ensures that the app and companion both implement this requirement.

## Opt-in live SSH/container acceptance

`live_ssh_container_acceptance` is ignored in ordinary runs. It uses the real Workbench,
SSH bootstrap, remote agent, monitor, editor save and terminal against a disposable
Linux Docker container. It checks two resource samples, inspect/mount data, logs,
return to the original SSH workspace, container restart and persistence after reattach.
GPUI input/rendering is driven by the test harness; this is not a physical desktop visual check.

Provision a dedicated container and an empty `/tmp/codeyard-smoke-<token>` directory on
an explicitly authorized SSH host. Use a random 32-character hexadecimal token, label
the container `codeyard.smoke=<token>`, name it `codeyard-smoke-<token>`, and give it a
`/workspace` volume containing `hello.txt` with `initial content\n`. Its long-running
command must emit `codeyard-live-log` at startup. A shell, tar and the normal agent
bootstrap prerequisites must be available. Prefer a cached image with networking off
and CPU, memory and process limits. Do not use an application service as the fixture.

Write the following machine-local configuration to the ignored
`target/live-container-test.json`: `host` (SSH alias), `id` (full container ID), `name`,
`root` (the dedicated host directory), and `token`. The test validates the name, ID,
directory shape and inspected label before restarting the container. Run:

```sh
cargo test --release --locked -p app --bin codeyard live_ssh_container_acceptance -- --ignored --nocapture --test-threads=1
```

The Linux agents must be bundled or discoverable. The test modifies only the fixture's
file and restarts only its validated container. After success or failure, remove that
container and its anonymous volumes and the dedicated empty host directory. Never use
global Docker prune or cleanup commands. Remove the local fixture configuration too.
