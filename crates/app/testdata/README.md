# Test data

Real output of the tools Codeyard talks to, kept so parsers are tested against what the tools print and not against what we
expect them to print. Paths of the machine they were captured on are replaced by `/work/demo` (and `/toolchain`).

## Tools and versions

| Tool | Version |
| --- | --- |
| rust-analyzer | 0.3.3113-standalone (e5e7830640 2026-11-08), the official release binary |
| cargo-nextest | 0.9.151 (6b3f99457 2026-11-02) |
| rustc / cargo | 1.99.1 (58cf8f9c3 2026-10-13) / 1.99.1 (5f94df478 2026-08-27), Homebrew, aarch64-apple-darwin |

## The package

`demo`: `src/lib.rs` (`add`, `unsafe_read` with an `unsafe` block, `mod tests` with `adds_up`, `fails_on_purpose`, and
`ignored_one` marked `#[ignore = "slow"]`), `src/main.rs` (`main` and `tests::main_is_fine`) and `tests/integration.rs`
(`adds_from_outside`, and `panics_with_unicode`, which panics with `ğüşıöç 😀`). `tests::fails_on_purpose` compares 3 with 4.

## `matchers/`

Output of real compilers and interpreters for the per-task problem matchers (`task_matchers_tests.rs`): `clang-errors.txt`
(Apple clang 21.0.0, `clang -Wall -c şablon.c`: two errors and a warning in a file with a Turkish name), `cargo-errors.txt`
(`cargo build --color never` on a two-line program with two errors; the project path is replaced by `/work/t`) and
`python-traceback.txt` (Python 3.9.6 `ValueError`). The tests also feed them with CRLF line ends and in tiny chunks.
tsc and eslint were not installed on the capture machine, so their matchers are covered by the engine's synthetic tests only.

## `rust-analyzer/`

Captured by starting `rust-analyzer` on `demo` as a language server (stdio), initializing with the client capabilities
`window.workDoneProgress`, `workspace.configuration`, `experimental.serverStatusNotification` and
`textDocument.publishDiagnostics.codeDescriptionSupport`, opening both files, waiting for `experimental/serverStatus` to report
`quiescent: true`, then sending the requests below with a position inside the item. Answers to the server's own requests were
`null`.

| File | Request or notification |
| --- | --- |
| `runnables-lib.json`, `runnables-main.json` | `experimental/runnables` with `position: null` for `src/lib.rs` and `src/main.rs` |
| `view-hir.json`, `view-mir.json` | `rust-analyzer/viewHir`, `rust-analyzer/viewMir` at `add` |
| `syntax-tree.json`, `syntax-tree-source.rs` | `rust-analyzer/viewSyntaxTree` (`range: null`) for a file of 116 bytes, and that file |
| `external-docs.json` | `experimental/externalDocs` at `println!` |
| `semantic-tokens.json` | the server's token type and modifier tables and the first 200 numbers of `textDocument/semanticTokens/full` for `src/lib.rs` |
| `notifications.jsonl` | every `experimental/serverStatus` and flycheck `$/progress` (`rust-analyzer/flycheck/0`) notification of a session that ran `rust-analyzer/runFlycheck` twice and `rust-analyzer/reloadWorkspace` once |
| `related-tests.json` | `rust-analyzer/relatedTests` at `add` (0:8): wrapped `{ runnable }` rows for `adds_from_outside`, `tests::adds_up` and `tests::fails_on_purpose` |
| `hover-add.json` | `textDocument/hover` at `add` (0:8), client capabilities as below: markdown only, no `actions` (`add` is not runnable) |
| `hover-test.json` | `textDocument/hover` at `fn adds_up` (14:8): markdown plus `actions` with the `Run Test` and `Debug` commands (`rust-analyzer.runSingle`, `rust-analyzer.debugSingle`) |
| `hover-navigation.json` | `textDocument/hover` in a second, small library (`rust-analyzer/hover-navigation-source.rs`), same client capabilities as `hover-test.json`: `trait` (0:11, on `Shape`) has a `rust-analyzer.showReferences` action (`1 implementation`; arguments are the URI, the position and the locations), `local` (13:9, on `sq`) has a `Go to ` group with the `rust-analyzer.gotoLocation` command `Square` (its one argument is a `LocationLink`) |
| `code-lens-with-commands.json` | `textDocument/codeLens` for `src/lib.rs`: `with_commands` and `without_commands` (see below) |

`related-tests.json`, `hover-add.json`, `hover-test.json` and the `with_commands` lenses were captured with the extra client capabilities
`experimental.hoverActions: true` and `experimental.commands.commands: ["rust-analyzer.runSingle", "rust-analyzer.debugSingle",
"rust-analyzer.showReferences", "rust-analyzer.gotoLocation"]` and `textDocument.hover.contentFormat: [markdown, plaintext]`; `without_commands`
used the same session without those two `experimental` entries. This capture ran with rustc 1.100.1 (Homebrew); its toolchain folder is
replaced by `/toolchain` as in the other files.

**Code lenses:** with the commands advertised, rust-analyzer sends eight lenses, already resolved (no `data`, no `codeLens/resolve`
needed): `Run Tests` (`rust-analyzer.runSingle`) and `Debug` (`rust-analyzer.debugSingle`) on `mod tests` (10:4) and `Run Test` and
`Debug` on each of the three tests (14:7, 19:7, 25:7). Their arguments are the runnable, as in `runnables-lib.json`. No `showReferences`
or implementation lens appeared for `add` or `unsafe_read` with the default settings. Without the commands advertised the answer is
`[]`: no lens at all, so a client that wants Run and Debug lenses has to advertise them.

## `nextest/`

Run in `demo` with `cargo-nextest nextest run …` (stdout and stderr together, no terminal, so no colour) and
`cargo test …`:

| File | Command |
| --- | --- |
| `all.txt` | `cargo nextest run --no-fail-fast --run-ignored all` |
| `skip.txt` | `cargo nextest run --no-fail-fast --status-level skip` |
| `pass.txt` | `cargo nextest run --no-fail-fast adds_up` |
| `fail.txt` | `cargo nextest run` (stops at the first failure) |
| `libtest-all.txt` | `cargo test --no-fail-fast -- --include-ignored` |
| `libtest-default.txt` | `cargo test --no-fail-fast` |

`FLAKY`, `TIMEOUT` and signal lines are not in these files (nothing in `demo` retries or times out); the tests for them use
lines written by hand from nextest's documentation and say so.

## `refactor/`

A second package, `refactor/demo/src/`, with a symbol used in four files: `hesapla` in `util.rs`, called from `main.rs`,
`ayar.rs` (after Turkish letters and an emoji on the same line, so the UTF-16 columns matter) and `rapor.rs` (CRLF on disk;
the fixture here has LF so checkouts do not change it, and the tests put the CRLF back). Captured with rust-analyzer
0.3.2887-standalone (f04c372864 2026-05-03, the official release binary), client capabilities
`workspace.workspaceEdit.documentChanges` and `resourceOperations: [create, rename, delete]`, the files opened with version 1
and the answer waited for until the server was idle. The folder of the machine it was captured on is replaced by `/ws/demo`.

| File | Request |
| --- | --- |
| `rename_fn.json` | `textDocument/rename` of `hesapla` to `topla` at `util.rs` 0:7 (`util.rs` is open, so its edit has version 1; the others are `null`) |
| `rename_mod.json` | `textDocument/rename` of the module `util` to `araçlar` at `main.rs` 0:4: text edits in three files and a `rename` of `util.rs` to `araçlar.rs` |

Create and delete operations are not in these captures (rust-analyzer sent none for these requests); their tests use edits
written by hand, in the shape of the protocol.

## `coverage/`

Coverage reports for `coverage.rs`.

- `go-shop.out`: `go test -coverprofile=coverage.out ./...` (go 1.27.5) on a module `example.com/shop` with the packages
  `cart` and `price`; `go-mod.txt` is that module's `go.mod` (renamed so Go tools do not take this folder for a module).
- `lcov-node.info`: `node --test --experimental-test-coverage --test-reporter=lcov` (Node 26.15.0) on `src/şehir.js`.
- `lcov-absolute-crlf.info`: written by hand: absolute `SF` paths under `/work/proj` and outside it, a Windows separator
  and CRLF line ends, as reports made on another machine have them.

### `coverage/run/`

What the coverage tools print and write when Codeyard runs them (`coverage_run_tests.rs`), on a two-function crate `fx`
(`add` covered, `unused` not; `tests::adds`, `tests::fails_on_purpose`, `tests::ignored_one`), a Go module with `Add`
and `Unused`, and one-test Jest and Vitest projects. The project path is replaced by `/work/fx`.

| Tool | Version |
| --- | --- |
| cargo-llvm-cov | 0.9.4, nightly rustc 1.100 (rustup, with `llvm-tools`) |
| cargo-nextest | 0.9.154 |
| Go | 1.27.5 |
| Jest / Vitest | 29.7.0 / 2.1.9 (`@vitest/coverage-v8` 2.1.9), Node 26.15.1 |

- `llvm-cov-libtest.txt`, `llvm-cov-nextest.txt`: a run where every test passes; `*-failing.txt`: one test fails and one is
  ignored (`--ignore-run-fail`, without which no report is written when a test fails); `llvm-cov*.lcov`: the report.
- `llvm-cov-missing-tools.txt`: the same command on a toolchain without the `llvm-tools` component (Homebrew cargo, no
  rustup); `llvm-cov-not-installed.txt`: `cargo llvm-cov --version` where the tool is not installed.
- `go-cover.txt`, `go-cover-failing.txt`, `go-cover.profile`: `go test -v -coverprofile=coverage.out ./...`.
- `jest-coverage.txt`: `npx jest --coverage`; `vitest-missing-coverage.txt`: `npx vitest run --coverage` without the
  provider package (it exits 1 at once and does not wait for input; with `--coverage` alone Vitest writes no LCOV).

## `miri/`

Miri (`miri 0.1.0 (f80689d74e 2026-12-18)`, nightly rustc, rustup) on a crate `mi` with `add`, a `read_oob` that reads past
an array, and tests `adds` and `undefined` (`rust_miri_tests.rs`). The project path is replaced by `/work/mi`.

- `miri-test.out`: `cargo +nightly miri test adds`; `miri-ub.out`: `cargo +nightly miri test --lib`, where `undefined` stops
  with `error: Undefined Behavior` on the same line as `test tests::undefined ...`; `miri-run.out`: `cargo +nightly miri run`.
- `miri-version.out`: `cargo +nightly miri --version`. `miri-no-rustup.out` (`cargo +nightly miri --version`) and
  `miri-plain-no-rustup.out` (`cargo miri --version`) come from Homebrew's cargo, which has no rustup; `miri-stable.out` is
  `cargo +stable miri --version` with the component missing. All three are what the probe sees when Miri cannot run.

## `ps/`

The process list for "Debug: Attach to Process…", as `ps -A -ww -o pid= -o user= -o args=` (`*-users-args.txt`) and
`ps -A -ww -o pid= -o comm=` (`*-commands.txt`). Two commands, because a `comm=` column in the middle of a line is cut to
16 characters on macOS (a long path stops mid-name), while the last column is never cut.

- `macos-*`: macOS 27.3 (arm64), 13 of the processes running at the time, chosen for their shapes (a path with spaces, a
  relative `argv[0]`, arguments). The user name of the machine is `user`.
- `linux-*`: procps-ng 4.0.2 in the `golang:1.27.4-bookworm` container, with a program called `Web Content` (a space in its
  name) and one started as `exec -a renamed sleep`.
- The Windows `tasklist /fo csv /nh /v` sample is written by hand in the tests, from the columns Microsoft documents.
- `windows-tasklist-turkish.csv`: written by hand, not captured (no Windows machine was at hand): the columns Microsoft documents
  for `tasklist /fo csv /nh /v`, with Turkish names (`İ`, `ş`, `ğ`) in the user, image and window title columns, in UTF-8 as
  `chcp 65001` makes `tasklist` print them. The real thing is checked on a Windows runner by `a_real_tasklist_keeps_a_turkish_program_name`
  (it lists a copy of `ping.exe` named `Çalışma Günlüğü.exe`; without `chcp` the name comes back garbled), but that runner's output was
  not saved here.

## `cargo_audit/`

For `cargo_audit.rs`, from `cargo-audit` 0.23.0 with the advisory database that was on the machine (1662 advisories).

- `Cargo.lock`: written by hand (the tool's input, not its output): a package `audit-demo` that depends on `atty` 0.2.14,
  `chrono` 0.4.19 (which depends on `time` 0.1.43) and `smallvec` 1.6.0.
- `vulnerable.json`: `cargo audit --json --no-fetch --stale -f Cargo.lock` on that lock file (exit code 1): three
  vulnerabilities and three warnings (unmaintained and unsound). The tool printed "couldn't check if the package is yanked"
  on stderr, because no crates.io index was on the machine (the app now passes `--no-yanked`, so there are no yanked entries).
- `empty.json`: the same command on a lock file with one package without dependencies (exit code 0).
- `not-installed.txt`: stderr of `cargo audit` with no `cargo-audit` on the `PATH` (exit code 101).
- `no-database.txt`: stderr of the same command with `-d` naming a folder that does not exist (exit code 1).

## Other

`rustc-explain-E0382.md`: `rustc --explain E0382`. Output of `rustup target list --installed` was not captured: rustup was not
installed on the machine; the test for it uses a sample written by hand.

## `profile/`

samply 0.13.1 and cargo 1.100.1 on a crate `sp` that prints `fib(38)` (`rust_profile_tests.rs`, `workbench_rust_profile_tests.rs`):
`cargo build --release --config profile.release.debug=true --message-format=json` and the same with `test --no-run`
(`cargo-build-release.jsonl`, `cargo-test-build-release.jsonl`), `samply record --save-only --unstable-presymbolicate`
(`samply-record.txt`) and `samply load -n` (`samply-load.txt`; the port and the token in its URLs are replaced). The project path
is replaced by `/work/sp`.

