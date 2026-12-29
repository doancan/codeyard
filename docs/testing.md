# Testing

`cargo test --workspace` runs the app's workbench/service tests and the other crates (host, schema, spell,
agent, proto, buffer, syntax, state, theme). Runtime depends on installed integration tools and machine load;
the 2026-10-27 local run passed 1,516 tests, with three documented manual/data-dependent tests ignored.

## No test touches your home folder

A login shell reads your start files and rewrites your history file, so a test never starts one with your home. Every test binary
says `test_home::isolate!()` (`crates/test-home`): before its first thread the process gets an empty home of its own in `/tmp`
(Windows: the temporary folder), `HISTFILE=/dev/null` and no `XDG_*` folders, and everything it starts inherits that. Only
`CARGO_HOME` and `RUSTUP_HOME` still point at yours, for the toolchain and downloaded crates. `sshd` takes the home from the user
database, so a fixture with an `sshd` also uses `test_home::sshd_config()` and `test_home::authorized_key()`.
`scripts/arch-check.sh` fails when the root file of any test binary or an `sshd` fixture lacks its part, and the agent of a debug
build starts no program for a test binary that has no scratch home. Scripts that measure the app start it with
`scripts/scratch-home.sh`.

Two consequences for the ignored tests: a Docker context of yours is not seen (set `DOCKER_HOST`), and the Keychain test links your
keychains into the scratch home, because changing them is what it is for.

**Not covered on Windows.** The system itself looks up some folders, without asking `USERPROFILE`, `APPDATA` or `LOCALAPPDATA`, so a
test there still gets yours:

- in Codeyard, everything the `dirs` crate returns: the home (`.ssh`), the caches, `Downloads`, and the settings of
  other editors, which are only read. Its own settings and state are moved with `CODEYARD_CONFIG_DIR` and `CODEYARD_STATE_DIR`;
- in PowerShell, the profiles in `Documents`, and possibly the history of PSReadLine.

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

CI runs fmt, clippy, arch-check, docs-check, tests, `cargo deny` and the audit. It does not run `scripts/memcheck.sh`: a hosted
macOS runner has a 1x display and measures lower, so the numbers come from a Retina Mac. GitHub tag releases sign and notarize using Apple credentials in Actions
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

The Windows job runs `cargo test --profile release-test --workspace` with no name filter: libraries, binaries (the app,
`cyx`, `codeyard-exthost`) and integration tests. A test is never kept off Windows by leaving its name out of a list, because
such a list silently drops every new test (until 2026-10 it ran 322 of the app's 1,833 tests). The rule:

- Code that exists only on Unix (a POSIX shell script as a fixture, Unix permissions, the SSH daemon's sockets) is
  tested under `#[cfg(unix)]`, next to the code it tests.
- Terminal tests run in `/bin/sh` on Unix and in cmd on Windows, through a real ConPTY. `scripts/check-windows.ps1` puts the
  console host a release ships on `PATH` for them; plain `cargo test` uses the system's, and before Windows 11 24H2 the
  PowerShell marks test fails there. What cmd cannot do itself
  (`stty size`, `printf '\033[?1000h'; cat -v`) is done by `qa_integration_tests::terminal_fixture`, which starts the
  test binary in the terminal as a console program reading VT input. ConPTY's console host asks the terminal for SGR
  mouse reports and focus events on its own, so a program that set mode 1000 gets `ESC [ < …` reports there.
- A test that needs something this machine lacks checks for it first and returns after printing a `SKIPPED` line
  with the reason: `test_sshd::start` for `sshd`, `test_sshd::skip_missing` for an external tool (python3, clangd, …)
  and `ext_runtime::code_runs_for_test` for code extensions, which run only in `codeyard-exthost` inside its OS
  sandbox (on Windows the AppContainer sandbox is off until its hardware check passes, `crates/ext-proto/src/appcontainer.rs`).
  Tests whose extension never runs load it with `ext_runtime::load_without_exthost_for_test` and run everywhere.
- Where the tool must be there, a skip is a failure: `CODEYARD_REQUIRE_SSHD=1`, `CODEYARD_REQUIRE_TOOLS` (a list, or `1`
  for all) and `CODEYARD_REQUIRE_WASM`. The macOS and Linux app jobs require `codeyard-exthost`, and the Linux ones
  `zsh` and `fish`, so their tests cannot pass there by skipping.
- Expected paths are built with `crate::ui::local_path` (Windows paths can carry the `\\?\` prefix after
  `canonicalize`), and expected text does not assume `\n` where a file or a process may give `\r\n`.

The job prints every test's output (`--nocapture`), so the `SKIPPED` lines are in its log.

## CI: when a commit may be merged

One run of `ci.yml` answers it. The check **`merge-ready`** is green when the commit passed everything on Linux, macOS and Windows, and
its summary lists what was not run and why. No second, manual run is needed. `scripts/ci-gate.py` holds the rules (tests:
`scripts/test-ci-gate.py`, which also compares `ci.yml` with them); the job `plan` picks one of five plans:

| Plan | When | What runs |
| --- | --- | --- |
| full | a pull request that is ready for review; the nightly run; a push or a manual run of a tree without a result | everything |
| quick | a draft pull request | Linux tests, clippy, Windows build check. The check is called `draft, not ready to merge`; `merge-ready` stays open. *Ready for review* starts the full plan |
| docs | a pull request that changes only documentation no test reads | no tests. A page that the code names (`user-guide.md`, `settings.md`, `CHANGELOG.md`, `docs/extensions/reference/`) is tested like code. The push of the merge runs the full plan: `main` and a release need a full run of their exact tree |
| reuse | a full run of this repository passed for exactly this git tree in the last seven days | no tests; the summary links that run |
| wait | a pull request from `develop` into `main` | waits for the run of `develop`'s commit |

`fast-checks`, `licenses`, `deny` and `audit` run every time: they take a minute, and advisories appear without a commit.

**The same tree is not tested twice.** A pull request's run tests the merge of its branch into the base, so the push of that merge to
`develop` has the same tree, unless another pull request was merged in between: then the tree is new and everything runs. A full run
leaves the artifact `tested-tree-<tree>`, whether it passed or not; before it counts, GitHub is asked whether that run belongs to `ci.yml`
and to this repository (never to a fork), and checked out a commit with that tree. **The newest full run of a tree decides**: when the
nightly run of a tree fails, the pull request run that passed before no longer counts, for a push or for a release. A run that was
cancelled decides nothing. The nightly run always tests, because the compiler and
the runner images change without a commit; **Actions → ci → Run workflow** with *fresh* does the same by hand. A tag needs such a result
too (at most 35 days old, `release.yml`): a failed or missing run stops the release. An error of
GitHub's API is tried again, also while waiting, and is reported as such, not as a missing run.

**The tests run in parts** (`scripts/ci-tests.py`, tests: `scripts/test-ci-tests.py`), the same way on every system: `1/N` to `N/N` share
the app crate's own tests, dealt out one by one, and `rest` is every other crate and the integration tests. A part fails when a test it
was given or a test binary it started reported no result, when an ignored test is not named in `scripts/ci-ignored.txt`, and when a test returned early (a `SKIPPED` line) for a reason `scripts/ci-skips.txt` does not list for that
system. Those two files are therefore the list of what CI does not test; every part repeats it with counts in its summary. A test that
returns early must print `SKIPPED` and the reason. Nothing is retried: a flaky test fails the run, and
`gh run rerun <id> --failed` repeats only the failed jobs.

The Linux parts start from the incremental build state that `linux-incremental` saves on every push to `develop`; only the newest is
kept. `linux-tests` (the crates without GPUI, the extension SDKs and examples, the agent's size) and `clippy-linux` run on the
self-hosted runner `ci05`, one job at a time: with several runs at once they queue there. A pull request from a fork uses a hosted runner for
them. GitHub runs at most five macOS jobs of an account at once; a full run has four.

The tests on macOS and Windows start when `fast-checks` and `windows-check` are green (about three minutes): a push that does not build
or is not formatted does not occupy those runners.

A newer commit cancels the run of an older one of the same branch, also on `develop`. On `main` runs always finish.

The checks branch protection asks for on `main` are `licenses`, `deny`, `audit`, `lint`, `windows` and `release-ready`; the last one is
`merge-ready` under a second name, for every base, and red for a draft. `develop` asks for none, so there a person has to look at
`merge-ready`.

A pull request whose base is changed keeps its checks, also the red ones, but they tell about the merge into the old base: close and
reopen it, or push, to test the merge into the new one. `ci.yml` does not start by itself then, because GitHub reports a new base and a
new title as the same event, and it counts the skipped jobs of a run that has nothing to do as passed.

### Caches

CI uses separate Rust dependency caches for macOS tests, macOS lint, Windows, Linux library tests, the Linux app and
coverage. Workspace crates are rebuilt normally; Cargo invalidates changed dependencies, manifests,
features, compiler versions and flags. Cache writes happen on `develop` and `main` only: no other branch can read what a branch saves,
and GitHub keeps 10 GB in all. Pull request jobs restore the newest cache of `develop` or `main` without saving a copy. A push whose
tree its pull request already tested (plan *reuse*) builds nothing and so saves nothing: the macOS and Windows caches come from the
full runs on `develop` (a merge after another one, or of documentation) and from the nightly run on `main`. After a change of
`Cargo.lock` the next builds therefore start from the older cache and compile the changed dependencies until such a run has saved a new
one. Only `linux-incremental` runs on every push to `develop`. Coverage artifacts use a separate key.

`windows-check` keeps the `ci-windows` cache; the Windows native tests keep `ci-windows-tests` (their `release-test`
dependencies), saved even when a test fails. The standalone job reuses
the production `app-windows` cache and invokes `build-windows.ps1 -Profile Release`, including GUI/icon/embedded-agent
verification. Only CI calls `check-windows.ps1 -SkipStandalone -SkipLint -Part …`; the default local command still runs every check.

`cargo-audit` and optional `cargo-llvm-cov` are installed from prebuilt tools rather than compiled on each runner.
RustSec advisories are still fetched and checked on every audit run. Metal's compiler is downloaded only if missing;
CI still fails before compilation if it cannot be invoked. GitHub checkout/artifact/cache actions run on Node.js 24.
A normal manual CI run does not start coverage; select the `coverage` input to request the instrumented report.
The completed one-off Linux-to-Windows benchmark workflow is retired; its archived data remains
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
