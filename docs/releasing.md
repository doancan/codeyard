# Releasing

**A release publishes a signed rehearsal.** Every push to `develop` runs `prebuild.yml`, which calls `release.yml` as a signed dry
run: it builds the agents, the macOS app and the Windows packages, signs and notarizes the macOS files, and runs every check a release
runs (the signed package and database checks, the in-place upgrade from the last release, managed audit, live SQL Server), then keeps
the files and the evidence as artifacts for 35 days. A newer push cancels the run still going. A tag looks for the green rehearsal of
its exact commit (`scripts/find-prebuilt.sh --exact-revision --signed`, waiting up to 45 minutes for one that is still running) and
only publishes it: it downloads the signed files and the evidence, checks the checksums and binds the evidence to these archives, this
commit and this version, signs `SHA256SUMS.txt` and creates the release. It needs no macOS or Windows runner and takes minutes.
Without such a run the tag stops at once and says why. Tag the commit whose rehearsal succeeded; when a job of it failed on a flake,
rerun only that job (`gh run rerun <id> --failed`) instead of pushing again. To check the tag path without publishing, run
**Actions → release → Run workflow** on `develop` with **publish_rehearsal**. To build on the tag as before, set the repository
variable `RELEASE_BUILD_ON_TAG` to `true`. A signed Windows release (`WINDOWS_AUTHENTICODE` not `false`) still builds and signs the
Windows packages on the tag.

So that the release day changes nothing a build reads, `develop` already carries the next version: right after a release, bump
`Cargo.toml` to the next version and open its `## [x.y.z] - Unreleased` section at the top of `CHANGELOG.md` (the app embeds the
changelog, so a heading edited on release day would be a new build). A release is then: wait for the rehearsal of `develop`'s head to
be green, tag that commit, merge `develop` into `main`. Choosing a different version than the one `develop` carries costs one rehearsal.

**Building on your own Mac.** The `macos` job of `release.yml` (the app build, signature and notarization, about twelve minutes on a hosted
runner) can run on a Mac of yours, which compiles the same sources in two to three minutes. Install a GitHub Actions runner on it
(Settings, Actions, Runners, New self-hosted runner; it needs Xcode with its Metal toolchain and `curl`), then set the repository
variable `MACOS_RUNNER` to a JSON list of its labels, for example `["self-hosted","macOS","ARM64"]`. Unset the variable and the job
is back on a hosted runner. Mind what it means: the job runs with the Apple signing secrets on a tag, so the Mac must be one you trust
and keep updated; and the prebuild of a pull request (from this repository only, never a fork) builds on it too, without any secret.

**What holds a release back.** A pull request from `develop` into `main` passes `release-ready` as soon as `clippy-linux`, `fast-checks`
and `linux-tests` of `develop`'s run for the same commit succeeded. The macOS tests of that run are advisory (they take the longest and
a macOS failure shows in the run), the memory and size budgets are not run in CI at all (`scripts/check.sh --budgets` on a Retina Mac
is where they count), and `linux-tests` runs on the self-hosted runner `ci05`, whose build directory survives between runs; it never
runs for a pull request from a fork. `clippy-linux` runs there too for this repository's own branches. While `ci05` is offline those two
jobs wait in the queue and so does every pull request: set the repository variable `CI_LINUX_RUNNER` to `["ubuntu-latest"]` (Settings → Secrets and
variables → Actions → Variables, or `gh variable set CI_LINUX_RUNNER --body '["ubuntu-latest"]'`) to run them on GitHub's runners (slower: no
surviving build directory), and delete the variable when `ci05` is back. Without a matching run (a commit made straight on `main`, a run older than 14 days, a failed prebuild)
the workflow builds everything as described below. To rehearse in **Actions → release → Run workflow**, select a branch.
Select `main` or `develop` for a signed rehearsal. Enable **rebuild** to build everything from that branch's revision.

The `release.yml` workflow publishes only from a push event for a `vX.Y.Z` tag. It builds the agents separately and then runs the platform builds in parallel:

1. `verify` checks that the tag, the Cargo version and the changelog agree, then runs `arch-check`, `docs-check`, `licenses.sh`,
   the signing self-test and a probe of the `UPDATE_SIGNING_KEY` secret (see [Signing](#signing-and-the-update-key)).
2. `agents-linux` and `agent-macos` build the SSH agents independently. `macos` and `windows` wait for these and `verify`, then start in parallel.
3. `macos` builds the app, DMG and tar.gz and uploads them with the release notes as artifacts.
4. `windows` builds and tests the Windows packages. For tags, `windows_sign` signs the tested executable payload and Setup,
   and `windows_signed` runs installation and signature verification on the signed packages.
5. `live_sqlserver` runs for release tags and signed rehearsals. It tests the candidate source revision against
   SQL Server 2022 on a hosted Linux x64 runner and reports the verified commit.
6. `publish` merges the checksums, adds `RELEASE_NOTES.md` and verifies every file. For a release tag push it requires both
   platforms' signed Database Manager verification reports to match the release archives. A signed rehearsal
   checks the platforms it signed. Both paths require the successful SQL Server test to report the same commit
   as the release run. The job signs `SHA256SUMS.txt` and checks the signature before creating the release.

Both platform builds place the Database Manager companion beside Codeyard and include its license notices.
The macOS job signs the nested helper and checks it in the DMG and portable archive. For notarized
builds the package verifier also validates the DMG ticket, assesses the mounted app with Gatekeeper,
and verifies that the DMG, mounted app and driver, and both extracted executables share the same
Apple Developer ID signing team. [Apple code signing requirements](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/)

The signed macOS job runs live PostgreSQL 17 backup, restore, cancellation and client-certificate
checks with the executables from both the mounted DMG and the portable archive. The same packaged
companions use the supported MySQL 8.4 and MariaDB 11.8 recovery clients to restore into fresh
databases. Independent connections compare schema and rows, check that source and adjacent
databases are intact, and verify rejection of occupied targets, truncated archives, revoked
write approval and replay.

GitHub-hosted runners install Homebrew `postgresql@17`, `mysql@8.4` and `mariadb@11.8` when needed.
An administrator provisions these versioned kegs on self-hosted runners. The tests start temporary
loopback clusters without Brew services. The job also runs the process-interruption regression and
the scoped macOS Keychain test before uploading release files. A separate saved-profile regression
checks that a password prompt opened before a CA change sends no request to the companion.
The `macos-database-verification`
artifact records the source revision, archive and executable digests, notarization status,
database engine versions and live outcomes for both archives.

The same macOS artifact includes `macos-managed-audit-verification.json`. The packaged app validates
the device enrollment document, and the same-source test executable uses the exact packaged companion
to run reviewed writes against PostgreSQL and the real HTTPS collector. The receipt covers untrusted
collector CA, outage, token rotation, offboarding, lost acknowledgements and rollback detection.
The release gate requires a second native test installation, with separate state and credentials.
After the first is revoked, the second must relaunch and complete a reviewed PostgreSQL write.
A verified checkpoint must preserve both histories.

Signed macOS publication also requires `macos-machine-audit-verification` from a separate GitHub-hosted
Apple Silicon runner. It checks the notarized DMG and its app digest against the package receipt.
The hosted runner uses the same collector executable as the managed audit test. It validates the
collector's SHA-256 before starting it, and the publication job requires the two receipts to agree.
The production installer publishes the enrollment document at the fixed machine path. The package
then verifies enrollment from the unprivileged runner account using a temporary file-backed Keychain
and a real loopback HTTPS collector. The test checks inaccessible configuration, missing credentials,
the wrong account and token, collector outage and restart, and offboarding. It verifies an unchanged
local state and collector ledger, restores the user's Keychain search list, and removes its own
machine fixture. The test refuses an existing Codeyard directory and never runs on a self-hosted Mac.

The hosted gate also installs the exact signed companion as the protected policy validator and deploys
a V2 write policy through the production installer. The package and companion both report the policy as
managed. Against a disposable PostgreSQL TLS server, the companion applies one approved update. A
stale SHA-256 cannot replace the policy. Removing the endpoint with the current SHA-256 blocks a
previously reviewed update, and an independent database connection verifies the final row and dispatch count.

To run the live package checks locally, set `CODEYARD_MACOS_PACKAGE_POSTGRES_BIN` to the PostgreSQL
server's `bin` directory and `CODEYARD_MACOS_PACKAGE_VERIFICATION_REPORT` to a new JSON output path,
then run `scripts/verify-macos-database-package.sh` with the DMG and portable archive. A local
development package can exercise the live fixtures and produces a receipt with
`notarization_verified` set to `false`. For notarized packages, also set
`CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION` to the candidate version. The package check
compares it with the version reported by each archive's own executable. To include MySQL or MariaDB, set
`CODEYARD_MACOS_PACKAGE_MYSQL_BIN` or `CODEYARD_MACOS_PACKAGE_MARIADB_BIN` to the matching versioned
Homebrew `bin` directory used by the packaged companion.

The Windows job runs the helper from the extracted ZIP and a disposable installer run. Both platform
verifiers wait for the installed companion's native protocol banner before sending a SQLite query and
check that its result matches the legacy invocation. They also check app-to-driver compatibility and
run a scheduled SQLite backup.
Build the helper with the Go version pinned in the workflow. Manual Windows
bundling also needs MinGW-w64 GCC, Git Bash and Python.

To rehearse recovery-state continuity on macOS, pass the executable from a distinct earlier native
Database Manager build as the third argument to `scripts/verify-macos-database-package.sh`. The earlier
app publishes a backup using disposable state. Each candidate then reads the same active settings profile
and catalog, runs the existing job and verifies that the earlier history and backup are preserved.

For a local LaunchAgent continuity rehearsal, use two distinct native Codeyard app bundles
and an APFS temporary directory in an active GUI login. Set
`CODEYARD_TEST_MACOS_LAUNCHAGENT=1`, `CODEYARD_TEST_MACOS_SCHEDULER_PREDECESSOR` to the
earlier executable, and `CODEYARD_TEST_MACOS_CODEYARD` to the candidate executable. Then run:

```sh
cargo test --locked -p app --bin codeyard recovery_launchagent_survives_native_app_replacement \
  -- --ignored --nocapture --test-threads=1
```

The rehearsal creates one temporary registration and waits for two natural timer runs.
It exchanges the bundles at the installed path between runs, checks that the registration
and earlier backup are preserved, verifies both backups independently, and removes the fixture.
Distinct development builds can share an application version. The signed updater rehearsal
uses the hash-pinned official predecessor.

The macOS release workflow checks the product updater by installing a genuine, hash-pinned older bundle
in a private directory and replacing it with the candidate DMG. It verifies the installed versions,
retained configuration and the candidate companion. The live LaunchAgent test runs a timed backup
using the upgraded installation. It verifies the backup, then repairs and removes its disposable
registration before the upgrade test removes the installed fixture.
Signed rehearsals check the predecessor's pinned hash, stapled ticket and Developer ID signature
against the candidate's signing team before the upgrade fixture runs the predecessor.

Once a signed native predecessor is published, set `MACOS_PREVIOUS_SHA256` to the Apple Silicon
DMG digest for the same official version as `WINDOWS_PREVIOUS_VERSION`. Use the digest from the
verified release manifest. For an independent notarized macOS rehearsal, use inputs
`macos_previous_version` and `macos_previous_sha256`. The job validates the predecessor's
stapled ticket and prepares a native SQLite backup with the actual predecessor executable.
After the updater replaces the app at that same path, the candidate checks the retained catalog
and backup, runs the original job exactly once when due, and verifies the new backup independently.
The publication check binds this result to the exact predecessor DMG, candidate DMG, and both
installed app and companion identities.

The native upgrade also keeps one disposable LaunchAgent registration active across the production
updater's bundle replacement. Its timer runs the predecessor for the first SQLite WAL backup and the
candidate for the second backup at the same installed path. The fixture checks the unchanged
registration, verifies both backups independently, and checks that the first backup bytes and run
history survive. The `native_upgrade.scheduler` receipt records both timed backups and the predecessor
and candidate app and companion SHA-256 digests. The publication verifier checks those digests
against the native upgrade receipt. After this continuity check, the separate LaunchAgent lifecycle
test registers, runs, repairs, and removes a new test registration on the upgraded app. The first
signed and notarized native-to-native run still awaits an official signed native predecessor.

The macOS native upgrade also checks Saved SQL in both installed apps. It uses the app's
developer `--do` runner to open disposable SQLite files and drive the same Saved Queries
controls as the desktop. The runner reads the app's accessibility tree directly. This check uses
an active GUI session and requires no system Accessibility grant for a separate test process.
The predecessor saves one query and leaves a separate draft unsaved. The candidate reopens and
runs the saved query, verifies its result and scope, and preserves the library bytes. The
`native_upgrade.saved_sql` receipt binds those checks to both installed app digests.

The notarized native upgrade also verifies a saved PostgreSQL connection on the fresh hosted
macOS runner. The test authorizes the two package identities on one disposable Keychain item.
The predecessor and candidate use that item to back up the same saved connection via TLS.
The fixture restores both dumps into empty databases and checks the rows, verifies that the
saved profile stayed unchanged, removes the item, and restores the original Keychain search list.
The `native_upgrade.saved_profile` receipt binds those results to both installed app digests.

**Verify signed database release evidence locally.**

Download the signed archives and reports from the same successful official Codeyard Actions run for
the expected revision. Use the run that verified the release team's Apple Developer ID and the configured
Windows publisher. The `macos-database-verification` artifact supplies `macos-database-verification.json`,
`macos-managed-audit-verification.json`, and `macos-sqlite-recovery-verification.json`. Add `macos-database-upgrade-verification.json` and
`macos-database-launchagent-verification.json` from `macos-database-upgrade-verification`.
Add `macos-machine-audit-verification.json` from
`macos-machine-audit-verification` to the same report directory. Use `windows-database-verification.json`
from `windows-database-verification` and `sqlserver-database-verification.json` from
`sqlserver-database-verification`.

```sh
candidate_native_protocol=$(python3 -I -B -c 'import runpy; print(runpy.run_path("extensions/database/scripts/verify-package.py")["NATIVE_PROTOCOL"])')
python3 -I -B scripts/verify-database-release-evidence.py \
  --dist ./dist --revision "$candidate_sha" --application-version "$candidate_version" \
  --native-protocol "$candidate_native_protocol" \
  --sqlserver-report ./sqlserver-database-verification.json \
  --macos-reports ./macos-reports \
  --windows-report ./windows-database-verification.json \
  --windows-expected-publisher "$windows_signing_publisher"
```

Use Python 3.9 or later and the candidate's full 40-character Git commit SHA. Set `candidate_version`
to the checked-out app's Cargo version. Supply both report options for a cross-platform candidate.
The verifier requires the macOS and Windows receipts to agree on the application version and native
companion protocol. The live SQL Server receipt identifies the candidate revision, the tested Linux
companion and desktop test executables, the companion protocol, and the SQL Server 2022 build.
The release gate requires server-observed read and export cancellation, independently verified
managed edits, refusal after a trigger is added, and minimum SQL range and pagination coverage
across preview, CSV and JSON Lines. For Windows, set `windows_signing_publisher` to the exact configured
`WINDOWS_SIGNING_PUBLISHER` certificate subject. For a one-platform rehearsal, supply the report
and arguments for that platform. The check matches the archive digests and packaged app and companion identities recorded
by the platform jobs. It checks the macOS enrollment lifecycle, machine policy narrowing, PostgreSQL
write outcomes, and cleanup. After policy narrowing, both platforms' signed companions must
reject a pending update on the removed endpoint, read its unchanged row over PostgreSQL TLS,
and complete a reviewed update on a separate endpoint that remains authorized. PostgreSQL
must record exactly one dispatched update for each endpoint. The macOS upgrade receipt
must match the released DMG and the installed app and companion that passed the upgrade from
the pinned official predecessor.
For a native macOS predecessor, also supply `--macos-previous-version` and
`--macos-previous-sha256` with the reviewed version and DMG digest. Use the corresponding
`--windows-previous-version` and `--windows-previous-sha256` for the Windows Setup pin.
Both macOS archive names must match the installed candidate version. The LaunchAgent report
must match the same installed app and companion and verify the timed backup and registration lifecycle.
On Windows the verifier checks the app and predecessor versions, installer digest, all four signed
payload digests, the installer and scheduler outcomes, PostgreSQL cancellation and client TLS,
and managed enrollment and policy results. It also requires the Windows
`sqlserver_export_cancellation` version 1 receipt with both `csv` and `jsonl` set to `true`.
The probe runs the signed installed companion, observes its TDS PRELOGIN packet on a private
loopback listener, and signals the Win32 event while negotiation is pending. The verifier compares
`driver_sha256` with the signed Setup and ZIP companion digest and `test_executable_sha256` with
the same-source Windows acceptance executable digest. The hosted Linux SQL Server report attests
cancellation of active requests after login on the database engine.
Keep the reports' Actions provenance with the archives.
For managed-device pilot acceptance, add `--pilot-device /private/pilot-a.json --pilot-device /private/pilot-b.json`
to the verifier command. It compares both installations' app and companion hashes, application version,
native protocol and source revision with the verified signed package for each device's platform.
[Capture the installed device receipts](database-audit-delivery.md#verify-the-deployed-pilot)

The release gate requires recovery measurements for SQLite, PostgreSQL, MySQL, and MariaDB.
The receipts record backup age at restore start, time to successful restore, and time through
independent destination verification. The server fixtures run the packaged companion. The SQLite
fixture verifies restore through the application test executable built from the same source as the
signed candidate, and the receipt binds both executable hashes. These measurements use small,
disposable datasets.
Server receipts include the version and SHA-256 digests of the dump and restore clients selected
by the packaged companion. The MySQL and MariaDB fixtures confirm that both client digests and
the server patch version match the companion's selection. They also verify that restoring at a
different session offset preserves `TIMESTAMP(6)` instants, `DATETIME(6)` wall times and temporal
NULLs. The PostgreSQL receipt identifies the selected clients separately from the fixture server
version.
Both macOS packages must report verified PostgreSQL cancellation and client certificate
authentication for PostgreSQL, MySQL, and MariaDB. For each MySQL-family server, the exact packaged
app and companion must accept the authorized certificate and reject the wrong CA, server name,
password, private key, and a missing private key without writing settings or state. For the
portable archive, the accepted Apple submission ID and both submitted executable hashes must
also match the tested portable payload.
Before signing the release manifest, the publication job reads the executable members of the
macOS portable archive and the Windows ZIP directly and checks their hashes against the receipts.
The pull request gate runs the receipt validator and notarization orchestration tests with
disposable inputs. Signed rehearsals run these tests again before producing packages.
A pass verifies the release candidate's evidence. Pilot acceptance also requires deployment checks in
the intended environment and a redacted history verdict. [Verify the deployed pilot](database-audit-delivery.md#verify-the-deployed-pilot)
The Windows machine report separates the hosted runner's administrative session from a disposable
standard local account.

**Build caches.** Every build job restores a `rust-cache` of the dependencies, so a release compiles only Codeyard's own crates (a few
minutes) instead of GPUI and everything under it (about 10). A tag can read the caches of `main` but its own run is the first to see
a changed `Cargo.lock`, so the workflow also runs as a dry run on every push to `main` that changes `Cargo.lock`, `vendor/` or the
workflow itself, and saves the caches there. After such a change, wait for that run to finish before you tag; if you tag sooner the
release is just as correct, only slower.

A manual branch run builds and verifies the packages, keeps the files as artifacts, and exercises manifest signing with an
ephemeral key. Run this rehearsal before the first release of a new platform or after changes to a release script.

Nothing is published before all of them succeed, so a failed Windows build leaves no half release: fix it and push the tag
again (delete the tag first with `git push origin :refs/tags/vX.Y.Z`; no release exists yet to remove). The steps below also
cover local package preparation and verification.

## Windows cross-compilation benchmark

The one-off comparison of native Windows MSVC compilation with Linux `cargo-xwin` is complete. Its standalone
benchmark workflow and timing helper have been retired; normal CI/release jobs do not depend on them. The measured
source/configuration can be inspected at commit `3dd4b71`, and the results, input hashes and run links remain below.

The experiment used cargo-xwin 0.23.1 and LLVM 19 on Linux, the same release profile and x64 MSVC target on both hosts,
identical embedded Linux agents and FXC-generated shader bytes, and cold plus dependency-cached app builds. SDK/tool
installation was outside the compiler timer. Both executables passed native Windows GUI/icon/embedded-agent checks.
GPUI's `GPUI_PRECOMPILED_SHADERS` support remains available for future cross builds; the production Windows ZIP/installer
continues to be packaged natively. Interactive rendering was not tested by the benchmark.

### Measured on 2026-10-26

Both hosted runners had 4 CPUs and Rust 1.99.1. The measured commits differ only in benchmark/workflow setup; the
Cargo manifests/lockfile, crates and vendor source trees have the same SHA-256, and both embedded agents and shader bytes
were verified identical. Raw results and hashes: [windows-msvc-2026-10-26.json](benchmarks/windows-msvc-2026-10-26.json).

| Compilation | Native Windows 2022 | Linux → Windows MSVC | Linux time reduction |
| --- | ---: | ---: | ---: |
| Cold Rust target directory | 674.359 s (11:14) | 375.218 s (6:15) | 44.4% |
| Dependencies retained, app rebuilt | 297.110 s (4:57) | 149.485 s (2:29) | 49.7% |

The [native Windows job](https://github.com/doancan/codeyard/actions/runs/40294887424/job/121478806732) passed; that overall
run failed in its initial Linux arm, so only its successful native job supplies the Windows measurements. The final
[Linux run](https://github.com/doancan/codeyard/actions/runs/40301532106) passed both builds and validated the cross-built
EXE on real Windows (GUI subsystem, application icon, embedded agents). Interactive rendering was not tested.

These compiler times exclude downloads and tool installation. The first SDK download took 12:04; the successful Linux
run restored the SDK cache and installed tools in 28 seconds. Its build job, including both compilations, took 9:48 plus
18 seconds for native Windows verification; the native Windows build job took 17:28 including its standalone check.
Neither compiler benchmark includes ZIP/installer packaging. These single samples compare hosted runners, not identical
hardware, and do not guarantee a fixed speedup on other runs.

The production release continues to package on Windows while macOS and Windows run in parallel. A full
[Node.js 24 release dry run](https://github.com/doancan/codeyard/actions/runs/40299040677) passed in 9:44 with dependency
caches, including DMG, Windows ZIP/setup, merged checksums and throw-away-key signature verification. No release was
published. The [preparation check](https://github.com/doancan/codeyard/actions/runs/40299036873) passed with zero Node.js 20
warnings in `shaders` and `agents`; all release jobs also had zero such warnings.

## Steps

1. Run all gates (`scripts/check.sh --strict --budgets`, see `testing.md`), including `scripts/docs-check.sh` (it fails if the changelog has no section for the new version).
   On the reference Mac, compare with the previous release: `scripts/perf/run.sh --baseline vPREVIOUS`, then
   `scripts/perf/compare.py target/perf/baseline.json target/perf/candidate.json`. Commit `target/perf/candidate.json` as
   `docs/benchmarks/perf-x.y.z.json`. A regression that is accepted is written as one line in the release notes.
2. Bump the version: `version` in the root `Cargo.toml` and every path dependency's `version = "x.y.z"` in
   `crates/*/Cargo.toml` (`cargo-deny` rejects wildcard dependencies):
   `sed -i '' 's/version = "OLD", path/version = "NEW", path/' crates/*/Cargo.toml` (macOS `sed`; GNU `sed` takes `-i` without
   the `''`). Refresh the workspace, Database Manager extension, and Rust example lockfiles by running
   `cargo metadata --offline --format-version 1 >/dev/null` from the repository root, `extensions/database/`, and each
   `examples/extensions/*/` with a `Cargo.lock`. Update `codeyard-extension`'s version in
   `crates/ext-host/tests/guests/reload/Cargo.lock` by hand. Rebuild `codeyard-exthost` (`cargo build -p ext-host`)
   before running the `cyx` tests locally, which require a matching extension host version.
3. The version and its `## [x.y.z] - Unreleased` changelog section are on `develop` already (above). Wait for the signed rehearsal
   of `develop`'s head to succeed.
4. Tag that commit `vX.Y.Z` (annotated) and push the tag, then merge `develop` into `main` through a pull request. After the release,
   in one commit on `develop`: date the released section, bump to the next version and open its `Unreleased` section. Then pin the publish action that new extensions get to the
   release: in `PUBLISH_WORKFLOW` (`crates/cyx/src/scaffold.rs`) and in every `examples/extensions/*/.github/workflows/publish.yml`,
   replace the commit after `doancan/codeyard/actions/publish@` (the previous release's) with the tag's
   commit (`git rev-parse vX.Y.Z^{commit}`) and a `# vX.Y.Z` comment. The `cyx` of the release itself still writes the
   previous pin, since the tag's commit is not known when it is built. Extensions that already exist keep their pin until
   their authors move it.
5. Build the agents: `rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl`, then for each of the two targets
   `CARGO_TARGET_<TRIPLE>_LINKER="$(dirname "$(rustc --print target-libdir)")/bin/rust-lld" cargo build --locked --profile release-agent -p agent --target <triple>`
   (the variable name is the triple in capitals with `_` for `-`; no zig needed), plus
   `cargo build --profile release-agent -p agent` for macOS; copy them to `agents/codeyard-agent-<triple>`.
   On Windows, `./scripts/build-windows.ps1` builds the two static Linux agents using Rust's musl targets and bundled
   linker (no WSL or Docker needed), then records their SHA-256 in the application. Use `-Profile Release` for an optimized build.
6. `AGENTS_DIR="$PWD/agents" scripts/bundle-macos.sh` builds the app, the bundle and the DMG; the app records the agents'
   SHA-256 (they are not put into the bundle). `target/release/codeyard --check-agent-bundle` must exit 0.
   A beta build for testers is `BETA=1 scripts/bundle-macos.sh`: *Codeyard Beta.app* with its own bundle id `com.codeyard.app.beta`, a black tile with the white logo and a BETA badge, and `Codeyard-Beta.dmg`; it does not take over the `codeyard://` links of the release app, and it does not update itself. It keeps its own settings and state (`~/.config/codeyard-beta`, `~/Library/Application Support/codeyard-beta`, set through `LSEnvironment`, so only when started by Finder, `open` or the Dock; the paths are the builder's). `scripts/install-beta-macos.sh` builds it, signs it with your Developer ID or Apple Development identity (a stable signature keeps the macOS folder permissions across builds; ad-hoc signing asks again each time), replaces `/Applications/Codeyard Beta.app` and opens it; the first run copies settings, keybindings, snippets and themes from the release app.
7. Collect `dist/`: `Codeyard-X.Y.Z-macos-arm64.dmg`, `codeyard-X.Y.Z-macos-arm64.tar.gz` (app, database companion and `licenses/`), and the
   agents themselves, `cp agents/codeyard-agent-* dist/` (the apps download them from the release: see below).
   The release workflow exercises the database companion and the headless SQLite backup command from the mounted macOS
   DMG and extracted tarball. The Windows job runs the same backup fixture from the portable ZIP and a clean installer run.
8. Release notes: the CHANGELOG section of the version (Added, Changed and Fixed become Features, Improvements and Fixes; no install text, no commit links). Use the GitHub workflow
   for Developer ID signing and notarization; an ad-hoc local build still requires user approval in Privacy & Security.
   Save the notes as `dist/RELEASE_NOTES.md`: the same file is the release body
   and the signed notes the app shows.
9. Checksums and signature: `(cd dist && sha256sum * > ../SHA256SUMS.txt && mv ../SHA256SUMS.txt .)` (every asset except
   `SHA256SUMS.txt` and its `.sig`; add the Windows files first if you have them), then
   `UPDATE_SIGNING_KEY="$(cat ~/.codeyard-release-key/update-signing-key.pem)" scripts/sign-release.sh dist` and
   `scripts/verify-release.sh --dir dist`. Use Homebrew OpenSSL 3 or newer (`/opt/homebrew/bin`) on macOS: the system LibreSSL cannot sign.
10. `gh release create vX.Y.Z dist/* --title "vX.Y.Z" --notes-file dist/RELEASE_NOTES.md --verify-tag`. The title style is `vX.Y.Z`.
11. Delete the untracked `agents/` and `dist/`.
12. **Windows files.** The Windows ZIP and setup EXE are only built by the `windows` job of `release.yml`, which needs a Windows
    machine. The macOS steps above publish **no** Windows assets, so without the workflow the README's Windows download
    links point at an older release or at nothing. Either run the job's steps on a Windows PC
    (copy `agents/` there, `$env:AGENTS_DIR = (Resolve-Path agents).Path; ./scripts/bundle-windows.ps1`, then copy the ZIP and
    the setup EXE into `dist/` before step 9, so they are in the signed `SHA256SUMS.txt`), or say in the
    release notes that this version has no Windows build.

The Windows packaging script builds both Linux agents automatically unless `AGENTS_DIR` supplies a prebuilt bundle
(release CI supplies the macOS agents too). It validates their ELF architecture and records only their SHA-256 in the EXE;
the agents are **not** inside the Windows app, and since the same change not inside the macOS app either
(`bundle-macos.sh` records the hashes of `AGENTS_DIR` the same way). Like VS Code's server, they are fetched on first connect from the release of
the app's own version, `releases/download/vX.Y.Z/codeyard-agent-<triple>`:

1. the server downloads the file with `curl` or `wget`;
2. if it cannot (no internet access, no downloader, a proxy in the way), the app downloads it on this computer (the system
   `curl.exe`), keeps it in the user cache folder (`codeyard/agents`) for the next server, and copies it over the ssh connection.

Either way the file is moved into place on the server only when its SHA-256 is the recorded one. The `publish` job of
`release.yml` therefore attaches the agents to every release (and lists them in the signed `SHA256SUMS.txt`); a release
without them leaves users unable to connect. When preparing packages locally, retain the same `agents/` files the Windows and macOS
builds hashed. `CODEYARD_AGENT_BASE_URL` points the download at a mirror (see `environment.md`).
Windows release builds fail if either Linux agent is missing. Before packaging, a smoke test copies only the EXE to an
empty directory and runs `--check-agent-bundle` without starting the UI, reading user state or contacting a server.
A source build made with `scripts/build-windows.ps1` finds its own agents in `target/agents` (same hash) and uploads them
without downloading anything.

## Licence texts

Each release artifact ships the files listed in `scripts/licenses.sh` (the project licences, `THIRD_PARTY_NOTICES.md`,
`THIRD_PARTY_CRATES.md` and the licences of icons, grammars, dictionary and vendored crates): in `Contents/Resources/licenses/`
and the DMG's `Licenses/` on macOS, and in a `licenses/` folder in the tar.gz, the Windows ZIP and the installer. The script
fails when a file is missing or the Windows script or installer lacks one. After a dependency change run
`scripts/crate-licenses.py` to refresh `THIRD_PARTY_CRATES.md`.

## Windows installer

`installer/windows/codeyard.iss` (Inno Setup) installs per user without admin rights, optionally adds PATH, a desktop
shortcut and "Open with Codeyard". `scripts/bundle-windows.ps1` builds the setup executable when Inno Setup is
installed. The standalone EXE check and ZIP/setup generation have been run natively on Windows; interactive installation
is a separate manual check.

The release bundle test upgrades a genuine older, hash-pinned per-user installer in the same directory.
It verifies the registered and executable versions, preserved user configuration, Database Manager behavior
and the packaged companion before uninstalling from the disposable runner. The pinned historical Codeyard
versions predate the native Database Manager. Recovery-state and connection-profile compatibility use
native-build fixtures separately.

The Windows release job also tests the production Task Scheduler registrar on a disposable Windows
account with an interactive session. A unique test task starts the packaged app through its time trigger
and checks the published SQLite backup and durable run before removing its own registration.

## Windows Authenticode on GitHub Actions

Until a code-signing certificate is set up, set the repository variable `WINDOWS_AUTHENTICODE` to `false`: a tag then ships
the Windows Setup and ZIP unsigned, as the prebuild of that commit made them (SmartScreen warns on first launch), while the Mac
packages are still signed and notarized and `SHA256SUMS.txt` is still signed. The in-app updater trusts only that signed
checksum file, so updates keep working. Delete the variable (or set `true`) once the steps below are in place.

Tag publication otherwise requires verified Authenticode signatures. The privileged `windows_sign` job signs
`Codeyard.exe`, `cyx.exe`, `codeyard-exthost.exe` and `codeyard-database-driver.exe` with SHA-256 and
RFC 3161 timestamps. It packages those same files and then signs Setup. A separate Windows job verifies
the expected publisher and timestamps, checks that the ZIP and each installer run contain identical
signed payload bytes, then exercises the actual Windows Task Scheduler against the installed signed
application before hashing both packages for publication. The scheduler test uses a test executable
built from the same source and waits for the operating system to trigger a real SQLite WAL backup.
The upgrade fixture checks the native predecessor Setup's Authenticode publisher before launch.
The two official pre-native installers can be used for bootstrap only with their built-in version
and SHA-256 pins.
The same test executable checks cooperative cancellation with the signed companion from Setup.
It also exercises the production client-identity reader and cleanup with real Windows
Credential Manager entries under the disposable runner account. A separate test interrupts
profile saves and removals in child processes and verifies cleanup on restart. The packaged
PostgreSQL test cancels an active restore and checks the destination on a separate connection.
It also makes the installed signed application connect to an account that requires a TLS
client certificate and records the app digest and redacted failure results. Inno generates
`unins000.exe` during installation. The verification job checks its captured hash before
running cleanup.

The clean signed installation also runs the Saved SQL desktop fixture in two processes.
The first saves a named query to a disposable SQLite workspace. The second reopens and
runs it, checks its result, and verifies query isolation across two database files. Setup
acceptance requires the `installed_saved_sql` receipt's application digest to match the
signed ZIP and installed application. The first native release runs this check with the
historical bootstrap predecessor. The fixture needs an interactive Windows desktop.

The signed Windows check also runs the exact Setup in a disposable standard-user
profile. It verifies the per-user installation registration and all four signed
payload hashes, then runs the generated uninstaller under the same account. The
`standard_user_setup` receipt covers installation, removal, and cleanup of the
temporary user and its profile. Publication checks the receipt against the Setup
and portable package hashes.

The signed Windows gate runs MySQL 8.4 and MariaDB 11.8 backup and restore with the driver installed
by Setup. It uses the hosted image's MySQL and provisions the checksum-pinned MariaDB ZIP under
the production Program Files path. The MariaDB download has a four-minute deadline and writes at most
the pinned archive size. Extraction starts after the complete download matches the SHA-256 pin.
Each fixture starts a separate loopback TLS server in a private
data directory. An independent client verifies restored rows and constraints, preserved source and
adjacent databases, and rejection of occupied targets, truncated archives, revoked policy and replay.
The publication job requires both recovery receipts with the same companion digest and protocol as
the Windows PostgreSQL receipt.

On the same hosted runner, the release verifier uses the real ProgramData enrollment and policy
installers, a disposable Credential Manager entry, and a loopback HTTPS audit receiver. It checks
missing and incorrect credentials, collector outage and restart, offboarding, and cleanup. With
the endpoint initially listed in the managed V2 policy, the signed companion applies an approved
update against disposable PostgreSQL over TLS. The production installer refuses a stale policy
digest. Removing the endpoint blocks a previously reviewed update. The verification report binds
these results to the installed app, driver and disposable receiver digests. The hosted runner's
administrative session performs machine setup, the actual signed per-user installation and upgrade,
and the reviewed PostgreSQL write tests. While the machine policy still allows the Staging endpoint,
the same-source app test executable uses Review and Confirm with the verified installed companion
and the real ProgramData enrollment and Credential Manager token. With the collector stopped,
confirmation leaves the row and ledger untouched. With it running, PostgreSQL records exactly one
update and the collector records one Started and one terminal event. The report binds both test phases
to the same-source test executable and companion digests.

The signed gate also requires a separate standard local account to run protected, byte-identical
copies of the signed app and driver installed by Setup. From that account, it checks that enrollment
reports a missing credential, verifies with the account's own Credential Manager entry, and reports
the credential missing again after removal. The account must read the machine policy while attempts
to modify the protected machine files are denied. The same account runs a due PostgreSQL backup
using a saved TLS profile and its own session credential. The test confirms the expected job
completed, removes its database credential, and independently restores the resulting archive
to check the fixture rows. The receipt binds the archive and the test executable by SHA-256.
The gate also checks removal of the disposable account and its profile. The first native Windows
run of this gate remains pending.

Download `windows-database-verification` from the successful signing rehearsal or release run.
The JSON report records the source revision, publisher, package and payload SHA-256 digests,
the digest of the test executable, the pinned predecessor, and the PostgreSQL recovery result.
The test runs the Task Scheduler lifecycle on both the clean install and the upgraded app.
The default upgrade in this report uses a release that predates the native module. Scheduler history
across upgrades between native-module releases requires a separate run with a signed predecessor.
When an official signed native predecessor is available, set `windows_previous_version` and
`windows_previous_sha256` to its version and the Windows Setup digest from the verified release manifest
in an Authenticode rehearsal. The same inputs are available as `-PreviousVersion` and `-PreviousSha256`
in `scripts/verify-windows-release-package.ps1` with signed verification. The predecessor creates one
backup in disposable state, Setup replaces the installed app in place, and the candidate checks the
same catalog and backup bytes. The fixture makes the existing job due, then checks exactly one new
backup and the unchanged active profile. The receipt includes both app and companion digests.
The native-to-native upgrade also starts a worker that keeps one disposable Task Scheduler
registration through Setup. The one-minute timer runs the installed predecessor and produces a
verified SQLite WAL backup. After Setup replaces the executable and the package verifier checks
the signed candidate, the worker checks the unchanged task name, registered path, and XML
definition. It makes one occurrence due and waits for the original timer to start the candidate.
Independent SQLite checks verify the new backup, the prior backup bytes, and the retained job
history. The worker removes its disposable registration. The `native_upgrade.scheduler` receipt
records two completed timed backups and both installed app SHA-256 digests. The publication gate
checks those digests against the native upgrade receipt. The first signed Windows run awaits an
official signed native predecessor.

The native upgrade also tests a saved PostgreSQL connection. It keeps a private TLS cluster and
one temporary Windows Credential Manager entry active through Setup. Both installed apps load
the same saved connection and run its recovery job. The worker restores both PostgreSQL dumps
independently and checks their rows, verifies the saved connection remained unchanged, and deletes
its test credential. The publication gate requires `native_upgrade.saved_profile` to match both
installed app hashes and confirm those checks.

The Saved SQL check uses the installed Windows desktop before and after Setup. The predecessor
saves a named SQLite query and leaves a second draft unsaved. The candidate opens and runs the saved
query, verifies its result, and checks that another database has no access to that query. The
fixture compares the original library bytes and binds both app hashes to `native_upgrade.saved_sql`.
This test needs an unlocked interactive Windows desktop for UI Automation and keyboard input.

For a release tag, set the repository variables `WINDOWS_PREVIOUS_VERSION` and
`WINDOWS_PREVIOUS_SHA256` to the reviewed official native predecessor's stable version and its
Setup SHA-256 from the verified release manifest. The workflow resolves this pair before
building, uses it for the signed Windows verification, and requires the published evidence to
match both values. For the first native release, set `WINDOWS_NATIVE_BOOTSTRAP_VERSION` to that
exact stable candidate version and leave the predecessor variables empty. Only that tag can use
the built-in pre-native pin without a configured native predecessor. After publishing the first
native release, set the native predecessor pair for subsequent tags.

Configure the `windows-signing` GitHub environment with approval and deployment rules that allow release
tags and reviewed `main` or `develop` runs. Bind the Azure federated identity to that environment in this
repository. Use an Artifact Signing Public Trust certificate profile and scope the **Artifact Signing
Certificate Profile Signer** role to that profile. Configure these variables on the protected environment:

| Variable | Value |
| --- | --- |
| `WINDOWS_SIGNING_CLIENT_ID` | Federated Azure application client ID |
| `WINDOWS_SIGNING_TENANT_ID` | Microsoft Entra tenant ID |
| `WINDOWS_SIGNING_SUBSCRIPTION_ID` | Subscription containing the signing account |
| `WINDOWS_SIGNING_ENDPOINT` | Regional `https://<region>.codesigning.azure.net/` endpoint |
| `WINDOWS_SIGNING_ACCOUNT` | Artifact Signing account name |
| `WINDOWS_SIGNING_CERTIFICATE_PROFILE` | Verified Public Trust profile name |

Set the repository variable `WINDOWS_SIGNING_PUBLISHER` to the exact Windows `SignerCertificate.Subject`
distinguished name for that profile. The independent verification job uses this value as its publisher
pin across certificate rotations. The job also uses the signed database driver from a clean Setup
installation to validate a write policy under a disposable directory with the managed ACLs. The Windows package
checks verify that the app and driver can resolve ProgramData and read an additional policy on a clean runner.
Run **release** on `main` or `develop` with **authenticode** checked to
exercise signing and verification without creating a release. The **notarize** option controls Apple
signing separately. Ordinary dry runs and local Windows builds use unsigned payloads.
[Azure Artifact Signing integration](https://learn.microsoft.com/en-us/azure/artifact-signing/how-to-signing-integrations) · [GitHub OIDC in Azure](https://docs.github.com/en/actions/how-tos/security-for-github-actions/security-hardening-your-deployments/configuring-openid-connect-in-azure)

The workflow requests 35 days of retention for the Windows signing inputs and the macOS files
needed by publication. This covers GitHub's 30-day approval window when repository policy
permits that retention. The release job keeps its own copy of the SSH agents so publication can
use the same bytes after an older prebuild expires. [GitHub Actions limits](https://docs.github.com/en/actions/reference/limits)

## Apple signing on GitHub Actions

Tag releases require Developer ID signing and Apple notarization in the macOS job. A normal manual/main-branch dry run
stays ad-hoc signed and receives no Apple credentials. To test the real Apple path without publishing, run `release` on
`main` or `develop` with the **notarize** input enabled. A missing secret fails verification before the platform app builds.
The first [live signed dry run](https://github.com/doancan/codeyard/actions/runs/40308479338) passed on 2026-10-26
in 10:14. Apple returned `Accepted` for the DMG and portable ZIP; both Gatekeeper assessments reported
`source=Notarized Developer ID`. Temporary keychain cleanup, Windows packaging, checksums and the throw-away update
signature also passed. No GitHub release was published. The five Apple secrets are configured in GitHub Actions;
no certificate/private key was added to Git. Mocked notarization regression tests also run in CI and release verification.

Configure these under **GitHub repository Settings → Secrets and variables → Actions → New repository secret**:

| Secret | Value |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | Base64-encoded `.p12` containing only the Developer ID Application certificate and its private key |
| `MACOS_CERTIFICATE_PASSWORD` | Password protecting that `.p12` |
| `APPLE_ID` | Apple account email used for notarization |
| `APPLE_APP_SPECIFIC_PASSWORD` | An app-specific password for that account; not the account login password |
| `APPLE_TEAM_ID` | Team identifier matching the Developer ID Application certificate |

Export only the selected **Developer ID Application** identity from Keychain Access, including its private key, to a
password-protected `.p12` **outside the repository**. Use GitHub's Secrets UI, or stream the base64 value directly:

```sh
base64 -i /secure/path/DeveloperID.p12 | tr -d '\n' | gh secret set MACOS_CERTIFICATE_P12 --repo doancan/codeyard
```

Enter the remaining values using the Secrets UI or `gh secret set NAME --repo doancan/codeyard` interactively. Do not put
secret values in shell command arguments/history, chat, source files or workflow YAML. Do not export a whole keychain.
The local signing identity is not automatically exported or uploaded by these scripts.

`macos-signing-keychain.sh` creates a private directory under `RUNNER_TEMP` for each setup and exports its path before
importing credentials. It imports the identity into a temporary keychain with a random password, verifies that exactly
one Developer ID Application identity matches the Team ID, and stores notarization credentials in that keychain. The
setup removes the `.p12` even if it fails. The workflow's `always()` step deletes that keychain and its directory.
Deleting the keychain also removes its entry from the user's search list. Signing credentials stay in the private
directory. Subsequent steps receive the identity fingerprint and the paths needed for notarization and cleanup.
Credential-file extensions are ignored by Git; the existing update **public** key remains tracked.

The build signs nested macOS agents before the app, with hardened runtime and secure timestamps, and signs the DMG.
The portable CLI and database companion are signed separately. `notarize-macos.sh` submits the DMG and a temporary
ZIP of the exact portable directory. Both submissions must report `Accepted`, even if a rejected submission exits zero.
It saves submission IDs/logs under ignored `target/notary-logs` for diagnosis, staples and validates the DMG, and checks
the DMG and app with Gatekeeper. Raw executable tickets cannot be stapled and require Apple's online ticket lookup.
Only after success does the workflow create the portable tar.gz and calculate checksums. The separate Ed25519 update
signature is added by `publish` afterwards. A failed signing/notarization step prevents publication of every platform.

## Signing and the update key

Every release carries two extra assets next to the downloads:

- `SHA256SUMS.txt` lists the SHA-256 of every other asset, including `RELEASE_NOTES.md` (it does not list itself or its signature);
- `SHA256SUMS.txt.sig` is the raw 64-byte Ed25519 signature over the exact bytes of `SHA256SUMS.txt`.

The in-app updater trusts only that signature. It fetches `SHA256SUMS.txt` and its `.sig` from `releases/latest/download/`, checks
the signature against the public keys compiled into the app (`TRUSTED_KEYS`), then fetches `RELEASE_NOTES.md` and, when the user
agrees, the installer from `releases/download/v<version>/` (so the tag must be `v` plus the version in the file names) and checks the
hash of each.

The list has a strict format, checked by the app and by `scripts/verify-release.sh` alike: `<64 lowercase hex>`, two spaces, a name of
`A-Za-z0-9._-`, LF line ends, no name twice; the versions in the `Codeyard-<x.y.z>-…` names are one version; an installer (the `.dmg`
or the setup `.exe`) and `RELEASE_NOTES.md` are listed. A release that is published by hand (a Windows-only release, say) is fine as
long as its list follows these rules and is signed with `scripts/sign-release.sh`. `RELEASE_NOTES.md` is the file used as the release body, so the app shows what the release page
shows.

The public key is in the repo and the app: `scripts/update-public-key.pem`, raw 32 bytes in hex
`47bc1afc0c2c70a4a72ffd0b5ba535397bd9ca83551dfc30a12d64d7cf96d67c`. The private key is a PKCS#8 PEM in the repository secret
`UPDATE_SIGNING_KEY`. Only the signing step of `publish` (and the probe in `verify`) gets it, through that step's `env`, and only in a
run triggered by pushing a release tag. Files signed with the release key are accepted by every installed app, whichever branch built them.
`scripts/sign-release.sh` writes it to a mode 0600 temp file for one `openssl` call and deletes it on exit. Never print it, commit
it or put it in an artifact.

`scripts/sign-release.sh <dir>` signs and verifies with the repo public key, so a wrong secret fails the job before anything is
published. A tag build fails when the secret is empty or does not match the public key; the `verify` job checks that first, so the
failure comes in a minute and not after the builds. OpenSSL with Ed25519 and `pkeyutl -rawin` is required (OpenSSL 3 or newer); `ubuntu-latest` has it, macOS
`/usr/bin/openssl` is LibreSSL and does not.

### Verify a download

    scripts/verify-release.sh vX.Y.Z                 # downloads the assets with gh, checks signature and every hash
    scripts/verify-release.sh --dir ~/Downloads/rel  # the same for a folder you already have

It checks the signature with `scripts/update-public-key.pem` (`--key <pem>` trusts another key; the tests use it), then every hash,
and fails if the folder holds a file that `SHA256SUMS.txt` does not list. `scripts/verify-release.sh --self-test` runs in CI on every
push: it signs a made-up release with a throw-away key and checks that a good release passes and that a changed asset, a changed
`SHA256SUMS.txt`, another key's signature, a missing or truncated `.sig`, a missing or unlisted asset, a path outside the folder, a
list with mixed versions, a `*` marker, one or three spaces, upper-case hex, CRLF, a duplicate, a name with a space, no installer or
no release notes all fail. By hand, without the script:
`openssl pkeyutl -verify -pubin -inkey scripts/update-public-key.pem -rawin -in SHA256SUMS.txt -sigfile SHA256SUMS.txt.sig`.

### Where the key lives, and the backup

The maintainer's copy is `~/.codeyard-release-key/update-signing-key.pem` (mode 0600; the public key and its hex are next to it).
**Store a copy in a password manager now.** If the key is lost, no new release can be signed with a key the installed apps trust:
they stop updating and users must download and install a new version by hand. The GitHub secret cannot be read back, so it is not
a backup.

### Key rotation

1. Generate a new pair: `openssl genpkey -algorithm ed25519 -out new.pem`, `openssl pkey -in new.pem -pubout -out new-pub.pem`.
2. Add the new public key to `TRUSTED_KEYS` in the app and ship that in a normal release, still signed with the old key.
3. Wait until users have had time to update. Apps without the new key cannot follow the switch.
4. Replace the secret `UPDATE_SIGNING_KEY` with the new key and `scripts/update-public-key.pem` with the new public key (the
   workflow checks the signature against that file), and release again. Keep the old key in `TRUSTED_KEYS` for a transition.
5. In a later release remove the old key from `TRUSTED_KEYS` and destroy the old private key.

If the old key may be compromised, skip the wait: ship the new key and the switch together, say so in the release notes and in
`SECURITY.md`, and tell users to reinstall from a download they have verified.
