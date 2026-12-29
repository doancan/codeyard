# Environment variables

All variables are optional. `scripts/docs-check.sh` fails when the code reads a `CODEYARD_*` variable that is not listed here.

## For users

| Variable | Effect |
| --- | --- |
| `CODEYARD_STATE_DIR` | Folder for the local state database, the log file (`logs/`), crash reports and backups (default: `~/Library/Application Support/codeyard` on macOS, `~/.local/state/codeyard` elsewhere). Local managed language services also use this profile’s `language-services` subdirectory. Extension accounts and `secrets` stay in the system keychain, but under keys of this profile’s own, so a test profile neither reads nor replaces the user’s. |
| `CODEYARD_CONFIG_DIR` | Folder for `settings.jsonc`, `keybindings.jsonc`, `themes/`, `snippets/`, `projects.jsonc` (default `~/.config/codeyard`). |
| `CODEYARD_RUNTIME_STORE` | Absolute directory for the runtime socket and engine state. Defaults to `~/Library/Application Support/Codeyard/runtime` on macOS and `$XDG_DATA_HOME/Codeyard/runtime` (normally `~/.local/share/Codeyard/runtime`) on Linux. Tests use a disposable directory. |
| `CODEYARD_RUNTIME_TARGET_OS` | Runtime build target. The macOS build defaults to `darwin` and the Linux build script selects `linux`. |
| `CODEYARD_RUNTIME_ARCH` | Architecture of the host engine and Compose binary. The Linux build uses Go’s host architecture by default and accepts `arm64` or `amd64`. Both packages include the arm64 guest. The Linux amd64 package also includes an x86-64 guest for dedicated amd64 workloads. |
| `CODEYARD_RUNTIME_NATIVE_BUILDS` | How many native builds sharing one runtime store run at once. A positive integer; anything else uses the CPU count, at least 2 and at most 8. The first build after the store becomes idle sets the capacity for overlapping builds; the others wait. |
| `CODEYARD_VM_CPUS`, `CODEYARD_VM_MEMORY_MIB`, `CODEYARD_VM_SWAP_MIB`, `CODEYARD_VM_DISK_GIB` | Runtime engine: VM CPU count, memory and swap in MiB, and the minimum size of each persistent container root in GiB. In the engine's environment they take precedence over the store's `vm.json` (`codeyard-runtime vm-settings`). Defaults: 1 CPU, 1024 MiB on macOS or 768 MiB on Linux, no swap, 2 GiB root (`0` for the disk means the default). Values must be integers: CPUs from 1 to the host CPU count, memory at least 512 MiB, swap from 0 to 1048576 MiB, disk 0 or 2 to 1024 GiB; anything else is an error. |
| `CODEYARD_BRIDGE_HOST_LOOPBACK` | macOS runtime engine: `off` disables the relay that lets containers on a bridge with external connectivity reach services on Mac loopback through `host.docker.internal`. Any other value leaves it on. Set it in the engine's environment before it starts. |
| `CODEYARD_FINDER_DIR` | macOS runtime engine: absolute mount point of the read-only Finder view of running containers' files. Its parent must be a directory owned by you with no group or other permissions. Without it, only the standard runtime store mounts the view, at `~/Codeyard/Containers`. The container dashboard test expects the Reveal button only when it is set. |
| `CODEYARD_SSH_CONFIG` | Use this file instead of `~/.ssh/config` for host lists and connections. |
| `CODEYARD_AGENT_DIR` | Optional developer override for `codeyard-agent-<triple>` binaries. Windows and macOS releases download the agents of their release by default (the server fetches them, or the app does and copies them over ssh); source builds use `target/agents`, and other Unix packages `agents/` next to the executable. |
| `CODEYARD_AGENT_BASE_URL` | Windows and macOS: download the agents from this folder instead of `https://github.com/doancan/codeyard/releases/download/v<version>` (a mirror for networks that cannot reach GitHub). The files must be the release's own: their SHA-256 is checked. |
| `CODEYARD_REMOTE_DIR` | Where the agent is installed on the server (default `~/.cache/codeyard`). |
| `CODEYARD_NO_A11Y` | Set to disable the accessibility tree (macOS and Windows). |
| `CODEYARD_NO_DOCK_ICON` | Do not set the Dock icon at run time (bare binaries only). |
| `CODEYARD_DAP_TRACE` | Print the debug adapter protocol traffic to stderr. |
| `CODEYARD_LSP_TRACE` | Print language server messages to stderr. |
| `CODEYARD_JS_DEBUG` | Folder of an existing Microsoft js-debug installation. |
| `CODEYARD_RECONNECT_WINDOW_SECS` | How long the app keeps trying to reconnect after a dropped SSH connection (default 300). |

## For development and tests

| Variable | Effect |
| --- | --- |
| `CODEYARD_UPDATE_URL` | Replaces `<repository>/releases/latest/download` as the place update files are fetched from (a mirror, or a local `http://` server or `file://` folder to try the updater). Only the download location changes: the signature check with the built-in keys still applies. |
| `CODEYARD_DEV_UPDATE` | Developer builds: play a whole update with canned data instead of asking GitHub: `available`, `uptodate`, `offline`, `untrusted` or `install-fails`. The download crawls at 1 MB/s, nothing touches the disk, and quitting only prints a line. Also lets a debug build show the first-run question about update checks, which it never does otherwise. |
| `CODEYARD_DEV` | Enable developer commands in a release build (always on in debug builds). Without it, release builds ignore `--do`, because a command line another program put together could otherwise trust a folder and run its tasks. |
| `CODEYARD_MENU_FLAVOR` | `macos`, `windows` or `linux`: draw menus in that platform's style instead of the running one (to review the other platforms' look). |
| `CODEYARD_HEARTBEAT_MILLIS` | SSH: the interval in milliseconds between checks that a connected host still answers (default 15000); each check waits four thirds of it. Tests set it low to notice a dead connection quickly. |
| `CODEYARD_HANDSHAKE_TIMEOUT_SECS` | SSH: how many seconds the first exchange with a host's agent may take before the attempt is given up (default 30). Tests set it low. |
| `CODEYARD_OLD_AGENT` | Path of a `codeyard-agent` binary from an earlier release, for the ignored compatibility test `cargo test -p host --lib -- --ignored an_older_agent` (a newer app gives up on a command through an older agent). |
| `CODEYARD_REGISTRY` | The registry `cyx publish`, `yank`, `restore` and `deprecate` talk to (default: the public registry); `--registry` wins. |
| `CODEYARD_FULCIO_URL`, `CODEYARD_REKOR_URL`, `CODEYARD_OIDC_URL` | Where `cyx publish` gets its certificate, logs its signature and signs in (default: public-good Sigstore). For a private Sigstore; the registry must pin the same roots. |
| `CODEYARD_BIN` | The Codeyard binary `cyx dev` starts (default: `codeyard` on `PATH`, then the one beside `cyx`, then `/Applications/Codeyard.app` on macOS). |
| `CODEYARD_EXTHOST` | The `codeyard-exthost` binary that runs code extensions: Codeyard's (default: the one beside Codeyard) and `cyx test`'s (default: the one beside `cyx`, then on `PATH`). |
| `CODEYARD_CYX_CACHE` | Where `cyx` keeps what it installs and reuses: the TypeScript build tools (esbuild, ComponentizeJS, installed with `npm ci`), the TypeScript SDK it bundles, and the extension host's incremental compile cache (default: `~/Library/Caches/codeyard/cyx` on macOS, `$XDG_CACHE_HOME/codeyard/cyx` or `~/.cache/codeyard/cyx` on Linux, `%LOCALAPPDATA%\codeyard\cyx` on Windows). |
| `CODEYARD_BUILD_ID` | Build time: the id the app and `codeyard-exthost` compare when one starts the other (default: the crate version). A release build sets one per build so an app updated in place restarts its extension hosts. |
| `CODEYARD_PERF` | Append performance samples (one JSON line each) to this file; used by `scripts/perf/run.sh`. |
| `CODEYARD_PERF_TYPING` | With `CODEYARD_PERF`: after startup, type this many characters into the focused editor, record key press to drawn frame for each, then save. |
| `CODEYARD_PERF_MARKET` | With `CODEYARD_PERF`: after startup, open the Market, wait for its list, then press this many keys in its search (a word typed and erased), recording key press to the results in the view and to the frame that shows them. |
| `CODEYARD_PERF_DECORATIONS` | With `CODEYARD_PERF`: after startup, run `decorate` in every installed extension that decorates the open file's language, wait for the decorations, then type this many characters and record key press to drawn frame for each, then save. |
| `CODEYARD_PERF_PROVIDERS` | With `CODEYARD_PERF`: after startup (and the decorations scenario), ask the extensions' task providers for their tasks this many times, recording each request to a running extension to its answer. |
| `CODEYARD_PERF_COMPLETION` | With `CODEYARD_PERF`: after startup, wait until an installed extension completes the open file's language, then type this many keys (a new word every third key) and record key press to drawn frame for each, then save. |
| `CODEYARD_PERF_WORDS` | With `CODEYARD_PERF`: after startup, type this many keys of the completion scenario (a new word every third key) with no extension asked, record key press to drawn frame for each, then save. |
| `CODEYARD_PERF_FIND` | With `CODEYARD_PERF`: after startup, open Find in the open file and type this many keys into the Find bar (a short word, then erasing it, over and over), recording key press to drawn frame for each. |
| `CODEYARD_PERF_LENSES` | With `CODEYARD_PERF`: after startup, wait for the code lenses and inlay hints of the installed extension that gives them for the open file's language, then type this many characters and record key press to drawn frame for each, then save. |
| `CODEYARD_PERF_VIEWS` | With `CODEYARD_PERF`: after startup, open the first installed extension view, wait until it is drawn and has the keyboard, then press PageDown this many times, recording key press to drawn frame for each. |
| `CODEYARD_PERF_RELOAD` | With `CODEYARD_PERF` and `--extension-dev <folder>`: after startup, run the extension's first command, then put the other of two builds in place (`a.wasm` and `b.wasm` beside the folder) and run it again: once unrecorded (it fills the compile cache), then, after a pause, this many times, recording each new build's time to its first answer. |
| `CODEYARD_PERF_EXIT` | With `CODEYARD_PERF`: quit when the scripted scenario is done. |
| `CODEYARD_PERF_ON_TOP` | macOS: keep the first window above normal windows and on every Space, without activating the app, so a measured run is drawn while other windows would cover it; set by `scripts/perf/run.sh` and `scripts/memcheck.sh`. |
| `CODEYARD_DO_DELAY_MS` | Delay before `--do "Command;Command"` runs its commands. |
| `CODEYARD_DUMP_DOCK` | Print the Dock menu to stderr a few seconds after start; with a number, click that row. |
| `CODEYARD_DELETED_DIR` | Where deleted files are kept for a while (default `~/.cache/codeyard/deleted`): on a server, read by the agent, deletes with `files.enableTrash`; there and on this computer also new files and copies taken back by an undo. |
| `CODEYARD_DAEMON_GRACE`, `CODEYARD_DAEMON_IDLE` | Seconds the server-side agent daemon waits for a lost client and before exiting with no sessions (defaults 300 and 600). |
| `CODEYARD_REMOTE_BIN`, `CODEYARD_REMOTE_SOCKET`, `CODEYARD_REMOTE_TOKEN` | Internal: set in the terminals on a server, for the `codeyard` command there: its folder (the integration scripts put it first on `PATH` again), the agent daemon's socket and the terminal's secret. |
| `CODEYARD_SHELL_INTEGRATION`, `CODEYARD_USER_ZDOTDIR` | Internal: set in a terminal's shell when shell integration is on, and (for zsh) where the user's own startup files are, so the integration scripts read them first. A profile's `env` may set `CODEYARD_USER_ZDOTDIR`. |
| `CODEYARD_ASKPASS_ATTEMPT` | Internal: the attempt to reconnect an `ssh` was started for, so that a question counts for that attempt only. |
| `CODEYARD_ASKPASS_EXE`, `CODEYARD_ASKPASS_SOCK` | Internal: the executable `ssh` runs as `SSH_ASKPASS` and the socket it answers on. Tests point the first at a test binary. |
| `CODEYARD_FUZZ_FULL` | Set to any value to make `fuzz_parsers_tests.rs` try every opener and shape at 100,000 characters (by default the largest size is 40,000 and only the nesting openers reach it). |
| `CODEYARD_TEST_HOME` | Set by the tests themselves (`crates/test-home`) to their scratch home folder. A debug build of the agent that has it refuses to start a program with the home of the user database. |
| `CODEYARD_QA_DIR`, `CODEYARD_QA_TMP` | Base folders for test scratch files. |
| `CODEYARD_QA_SEEDS`, `CODEYARD_QA_SEED_BASE` | Number of random sessions and the first seed of `qa_random_new_commands_many_seeds`. |
| `CODEYARD_BUFFER_FUZZ_SEEDS` | Number of random editing sessions of the buffer's fuzz test (default 200); raise it for a long run. |
| `CODEYARD_QA_STEPS`, `CODEYARD_QA_PERF_LINES` | Steps of every `qa_random_*` session (the defaults are short; `3000` is a long run) and the number of lines of the big file in `qa_perf_work_per_key_does_not_grow_with_the_file` (default 10000). |
| `CODEYARD_QA_EXTENSIONS` | How many code extensions `many_installed_code_extensions_start_nothing` installs (default 12; `100` is the full case, and takes about ten seconds to set up in a debug build). |
| `CODEYARD_REQUIRE_SSHD` | Set to `1` to make the SSH integration tests fail instead of skipping when no usable `sshd` or agent binary is found. Without it a skipped test prints a `SKIPPED` line and passes. CI sets it on the jobs that ship `sshd`. |
| `CODEYARD_REQUIRE_WASM` | Set to `1` to make the tests that build code extensions (`cyx` tests of `examples/extensions/`, and the app's test that draws views made by `cyx new view`) fail instead of skipping when the `wasm32-wasip2` target, Node.js 22 or newer, a built `cyx` or a built `codeyard-exthost` is missing. CI sets it on the Linux job, the only one with that target and Node.js, and for the app's template view test on the Linux app job. |
| `CODEYARD_CYX` | Path of the `cyx` the app's template view test runs (`ext_template_views_tests.rs`); by default the one beside `codeyard-exthost` in `target/`. |
| `CODEYARD_UPDATE_VIEW_SCHEMA` | Set to `1` for `cargo test -p ext-ui` to rewrite the TypeScript SDK's copy of the view format (`sdk/typescript/src/view-schema.ts`) and its shared test cases (`sdk/typescript/test/view-cases.json`) instead of failing when they are out of date. |
| `CODEYARD_RELOAD_BENCH` | A folder for the ignored hot-reload measurement `cargo test -p app ext_dev_tests::reload_time -- --ignored`: `ext/` (an extension whose first command answers `ctx.state` "tally" + 1) and two builds of it, `a.wasm` and `b.wasm` (`crates/ext-host/testdata/reload-a.wasm` and `reload-b.wasm` are two such builds). `CODEYARD_RELOAD_BENCH_LOG=1` prints the extension's log after the runs. |
| `CODEYARD_REQUIRE_TOOLS` | Same for tests that need an external tool (python3, node, clang, lldb-dap, debugpy, go, dlv, clangd, zsh, fish; bash, the Git Bash that the file transfer tests use as the server on Windows): `1` for all of them, or a comma-separated list such as `python3,clang`. |
| `CODEYARD_FISH` | Path of a fish binary that is not on `PATH`, so the quoting and login-shell tests also run against fish. |
| `CODEYARD_FUZZ_SECS` | Make the hostile-input (`fuzz_tests.rs`) tests of the extension crates keep going for this many seconds instead of a fixed number of rounds; set by `.github/workflows/fuzz.yml`. |
| `CODEYARD_EXTHOST_SELFTEST` | Test hook: `1` lets `codeyard-exthost --sandbox-selftest` run, which enters the OS sandbox and tries to escape it (`crates/ext-host/tests/sandbox.rs`, `scripts/check-exthost-sandbox-windows.ps1`). |
| `CODEYARD_GUARD_TEST_OWNER` | Test hook: set by `crates/agent/tests/guard.rs` when it runs its own binary again as the owner that is killed; names that owner's scratch folder. Ordinary runs do not read it. |
| `CODEYARD_TEST_BACKEND` | Selects the source container backend in the bind-import tests. Defaults to `shared` and also accepts `dedicated`. |
| `CODEYARD_TEST_LARGE_VOLUME` | Set to `1` for the volume import test to transfer a volume containing a file larger than 2 GiB. |
| `CODEYARD_TEST_MMAP_PROBE` | Path to the optional guest executable built from `runtime/testdata/bind-mmap`. The file-bind import test runs it to check memory-mapped writes. |
| `CODEYARD_TEST_OLD_DAEMON` | Test hook: set by `crates/app/src/workbench_term_daemon_tests.rs` when it reruns its own binary as a stand-in for the terminal daemon of an earlier version; the socket path that stand-in listens on. Ordinary runs do not read it. |
| `CODEYARD_TEST_OLD_DAEMON_REFUSING` | Test hook: with `CODEYARD_TEST_OLD_DAEMON`, a second socket path on which the stand-in answers every hello with a protocol version mismatch. Ordinary runs do not read it. |
| `CODEYARD_TEST_LEADER_EXITS` | Test hook (Windows): set by `crates/agent/src/proc_windows_tests.rs` for its task-leader fixture, which then exits right after starting the grandchild. Ordinary runs do not read it. |
| `CODEYARD_TERMINAL_FIXTURE` | Test hook (Windows): set by the terminal tests in `crates/app/src/qa_integration_tests.rs` when they start the test binary in a terminal as `terminal_fixture_cat_v`, what `stty size` or `printf` and `cat -v` do in a POSIX shell: `size:<tag>` or a private mode such as `1000`. Ordinary runs do not read it. |
| `CODEYARD_FUZZ_SEED` | Change the seed of those tests to explore other inputs; a failure prints the seed and round to rerun. |
| `CODEYARD_TEST_TIMEOUT_SCALE` | Multiplier for the tests' wait timeouts (default 1). `scripts/coverage.sh` sets 4 because instrumented builds are slow. |
| `CODEYARD_TR_DICT_DIR` | Folder with a Turkish Hunspell dictionary for the manual `cargo test -p spell -- --ignored turkish` check. |
| `CODEYARD_LANGUAGE_SERVICE_FIXTURE` | Explicit disposable managed-service installation for the opt-in real local/SSH language-service acceptance test. Ordinary tests do not read it. |
| `CODEYARD_TEST_MANAGED_INSTALL` | With that opt-in test, `1` additionally installs packages/runtime under its owned SSH fixture; this can access the network. |
| `CODEYARD_STORAGE_TEST_DIR`, `CODEYARD_STORAGE_TEST_ACTOR` | Internal child-process inputs for the extension storage concurrency test. |
| `CODEYARD_TEST_PREVIOUS_DMG`, `CODEYARD_TEST_CANDIDATE_DMG` | Paths of two local ARM64 DMGs (an older version with the bundled runtime and a newer version using the installed Docker CLI) for the ignored macOS update test `update_mac_runtime_data_survives_bundle_replacement`. |
| `CODEYARD_TEST_RUNTIME_UPGRADE_CHILD` | Test hook: set by that test when it reruns itself in a child process with a private `TMPDIR`. |
| `CODEYARD_TEST_PULL_IMAGE` | Image reference on a paced test registry with Linux arm64 Alpine, for the ignored `registry_image_pull_can_be_cancelled_and_retried` test. |
| `CODEYARD_TEST_REGISTRY`, `CODEYARD_TEST_REGISTRY_PASSWORD`, `CODEYARD_TEST_REGISTRY_RULE` | Disposable TLS registry with an untrusted certificate and Basic auth (user `fixture`) for the ignored `images_panel_configures_private_registry` test: its host, its password, and the insecure-registry entry to apply (default: the host). `scripts/test-runtime-private-registry.sh` and `scripts/test-runtime-buildkit-system-ca.sh` require the password; the first uses the rule instead of the registry address when it is set, and then also expects a `--build` from that registry to fail on the certificate. |
| `CODEYARD_TEST_IMAGE_CACHE` | `scripts/test-runtime-buildkit-system-ca.sh`: a folder copied to the disposable store's `images` before the engine starts. |
| `CODEYARD_TEST_PANEL_KEYCHAIN` | In the macOS Networks panel test, use `1` for the localhost certificate or `codeyard.local` for the alias certificate. Leave unset to skip Keychain changes. |
| `CODEYARD_TEST_DOCKER_CONTEXT` | `scripts/test-runtime-domain-trust.py`: Docker context for the disposable Debian and Fedora containers (default: the current one). |
| `CODEYARD_TEST_USB_PORT` | Linux: the `/sys/bus/usb/devices` port of a disposable USB peripheral for the ignored `usb_page_attaches_and_releases_a_test_peripheral` test. |
| `CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION` | Verified release version that the app in the DMG and the portable `codeyard` executable must report. Required when verifying a notarized release. |
| `CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS` | Private output path shared by the notarization and package verification scripts. Required when verifying a notarized release. The witness contains the accepted Apple submission ID and hashes of the two submitted portable executables. |
