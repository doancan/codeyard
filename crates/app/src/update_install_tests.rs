//! Tests for `update_install.rs`. The bundle swap runs against a fake `.app` in a temp folder and a real disk image
//! made with `hdiutil` (macOS; skipped visibly when the tools are missing, see `CODEYARD_REQUIRE_TOOLS`).

use std::cell::Cell;
use std::time::Duration;

use super::*;
use crate::update::tests::scratch;
use crate::update::{Asset, ErrorKind, Release, sha256_hex};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

// A release build (`cargo test --release`, the Windows job) is an installed kind of its own.
#[cfg(debug_assertions)]
#[test]
fn update_install_kind_is_manual_in_a_debug_build() {
    assert_eq!(install_kind(), InstallKind::Manual(ManualReason::DevelopmentBuild));
}

#[test]
fn update_install_kind_says_why_a_copy_cannot_replace_itself() {
    let yes = |_: &Path| true;
    let no = |_: &Path| false;
    let bundle = Path::new("/Applications/Codeyard.app/Contents/MacOS/codeyard");
    assert_eq!(kind_for(bundle, true, false, &yes), InstallKind::MacBundle { app: "/Applications/Codeyard.app".into() });
    assert_eq!(kind_for(bundle, true, false, &no), InstallKind::Manual(ManualReason::ReadOnlyFolder("/Applications".into())));
    assert_eq!(kind_for(Path::new("/work/target/release/codeyard"), true, false, &yes), InstallKind::Manual(ManualReason::NotInstalled));
    assert_eq!(kind_for(Path::new("/usr/bin/codeyard"), false, false, &yes), InstallKind::Manual(ManualReason::OtherSystem));
    let (dir, _g) = scratch("kind-windows");
    let exe = dir.join("codeyard.exe");
    assert_eq!(kind_for(&exe, false, true, &yes), InstallKind::Manual(ManualReason::Portable), "no uninstaller next to it: the ZIP");
    write(&dir.join("unins000.exe"), "");
    assert_eq!(kind_for(&exe, false, true, &yes), InstallKind::WindowsInstalled);
}

#[test]
fn update_mac_bundle_is_found_from_the_executable_path() {
    let bundle = |p: &str| mac_bundle(Path::new(p));
    assert_eq!(bundle("/Applications/Codeyard.app/Contents/MacOS/codeyard"), Some("/Applications/Codeyard.app".into()));
    assert_eq!(bundle("/Users/a b/Apps/My Editor.app/Contents/MacOS/x"), Some("/Users/a b/Apps/My Editor.app".into()));
    assert_eq!(bundle("/work/codeyard/target/release/codeyard"), None, "a bare binary");
    assert_eq!(bundle("/Applications/Codeyard.app/Contents/Resources/codeyard"), None);
    assert_eq!(bundle("/Applications/Codeyard/Contents/MacOS/codeyard"), None, "not a .app");
    assert_eq!(bundle("codeyard"), None);
}

#[test]
fn update_dir_writable_really_tries() {
    let (dir, _g) = scratch("writable");
    assert!(dir_writable(&dir));
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "the probe file is removed");
    assert!(!dir_writable(&dir.join("missing")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let denied = !dir_writable(&dir);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(denied, "a read-only folder (this test is meaningless as root)");
    }
}

#[test]
fn update_windows_setup_command_line_is_silent_and_never_reboots() {
    let c = installer_command(Path::new(r"C:\Users\a b\updates\Codeyard-0.2.0-windows-x64-setup.exe"));
    assert_eq!(c.get_program(), r"C:\Users\a b\updates\Codeyard-0.2.0-windows-x64-setup.exe");
    let args: Vec<_> = c.get_args().collect();
    assert_eq!(args, ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/NORESTARTAPPLICATIONS", "/relaunch=1"]);
}

#[test]
fn update_relaunch_passes_pid_and_path_as_arguments_not_script_text() {
    let app = Path::new("/Applications/My \"Code\"; rm -rf $HOME.app");
    let c = relaunch_with(4242, app, Path::new("/usr/bin/open"), &["--after-update", "x; $(y)"]);
    assert_eq!(c.get_program(), "/bin/sh");
    let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args[0], "-c");
    assert!(!args[1].contains("Applications") && !args[1].contains("4242"), "script text is constant");
    assert!(!args[1].contains("after-update"), "the app's arguments are not script text either");
    assert_eq!(args[3..], ["4242", app.to_str().unwrap(), "/usr/bin/open", "--after-update", "x; $(y)"]);
    let plan = InstallPlan::MacApp { app: "/Applications/Codeyard.app".into() };
    let args: Vec<_> = relaunch_command(&plan).unwrap().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!((args[4].as_str(), args[6..].to_vec()), ("/Applications/Codeyard.app", vec!["--after-update".to_string()]), "{args:?}");
    assert!(relaunch_command(&InstallPlan::WindowsInstaller).is_none());
}

#[cfg(unix)]
#[test]
fn update_relaunch_waits_for_the_process_to_exit_then_opens_the_app() {
    let (dir, _g) = scratch("relaunch");
    let marker = dir.join("opened");
    let opener = dir.join("fake-open");
    // printf, not echo: dash's echo would swallow the leading `-n` as its own option.
    write(&opener, &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" > '{}'\n", marker.display()));
    crate::test_files::make_executable(&opener);

    let mut target = Command::new("sleep").arg("0.6").spawn().unwrap();
    let mut helper = relaunch_with(target.id(), Path::new("/Apps/New Codeyard.app"), &opener, &["--after-update"]).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "still waiting for the old process");
    target.wait().unwrap();
    assert!(helper.wait().unwrap().success());
    assert_eq!(read(&marker).trim(), "-n /Apps/New Codeyard.app --args --after-update");
}

#[test]
fn update_swap_replaces_the_app_and_keeps_the_old_one_aside() {
    let (dir, _g) = scratch("swap-ok");
    let (app, staged, old) = (dir.join("A.app"), dir.join("staged"), dir.join("old"));
    write(&app.join("v"), "1");
    write(&staged.join("v"), "2");
    let previous = swap(&app, &staged, &old, &|a, b| std::fs::rename(a, b), &no_exchange).unwrap();
    assert_eq!((read(&app.join("v")), read(&old.join("v"))), ("2".into(), "1".into()));
    assert_eq!(previous, old, "the old copy is where the two renames left it");
    assert!(!staged.exists());
}

fn no_exchange(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The atomic path: one exchange, no rename at all, and the old app ends up at the staging path.
#[test]
fn update_swap_exchanges_the_two_apps_in_one_step_when_it_can() {
    let (dir, _g) = scratch("swap-exchange");
    let (app, staged, old) = (dir.join("A.app"), dir.join("staged"), dir.join("old"));
    write(&app.join("v"), "1");
    write(&staged.join("v"), "2");
    let no_rename = |_: &Path, _: &Path| -> io::Result<()> { panic!("an exchange needs no rename") };
    let swapped = |a: &Path, b: &Path| {
        let (tmp, a2) = (dir.join("tmp"), a.to_path_buf());
        std::fs::rename(a, &tmp)?;
        std::fs::rename(b, &a2)?;
        std::fs::rename(&tmp, b)
    };
    assert_eq!(swap(&app, &staged, &old, &no_rename, &swapped).unwrap(), staged);
    assert_eq!((read(&app.join("v")), read(&staged.join("v"))), ("2".into(), "1".into()));
    assert!(!old.exists());
}

/// The real system call on this machine's file system (a temp folder on APFS supports it).
#[cfg(target_os = "macos")]
#[test]
fn update_swap_uses_renamex_np_on_macos() {
    let (dir, _g) = scratch("swap-renamex");
    let (app, staged, old) = (dir.join("A.app"), dir.join("staged"), dir.join("old"));
    write(&app.join("v"), "1");
    write(&staged.join("v"), "2");
    let previous = swap(&app, &staged, &old, &|a, b| std::fs::rename(a, b), &exchange).unwrap();
    assert_eq!(previous, staged, "the exchange, not the two renames: no `old` copy was ever made");
    assert_eq!((read(&app.join("v")), read(&previous.join("v"))), ("2".into(), "1".into()));
    assert!(!old.exists());
}

#[test]
fn update_swap_falls_back_to_two_renames_when_the_exchange_is_not_possible() {
    let (dir, _g) = scratch("swap-fallback");
    let (app, staged, old) = (dir.join("A.app"), dir.join("staged"), dir.join("old"));
    write(&app.join("v"), "1");
    write(&staged.join("v"), "2");
    // EINVAL is what a file system without RENAME_SWAP answers.
    let einval = |_: &Path, _: &Path| -> io::Result<()> { Err(io::Error::from_raw_os_error(22)) };
    assert_eq!(swap(&app, &staged, &old, &|a, b| std::fs::rename(a, b), &einval).unwrap(), old);
    assert_eq!((read(&app.join("v")), read(&old.join("v"))), ("2".into(), "1".into()));
    // EINVAL and ENOTSUP are Unix error numbers; everywhere an `Unsupported` error counts.
    #[cfg(unix)]
    assert!(exchange_unsupported(&io::Error::from_raw_os_error(22)) && !exchange_unsupported(&io::Error::from_raw_os_error(13)));
    assert!(exchange_unsupported(&io::Error::from(io::ErrorKind::Unsupported)));
}

#[test]
fn update_swap_failure_rolls_back_and_leaves_the_old_app_intact() {
    let (dir, _g) = scratch("swap-rollback");
    let (app, old) = (dir.join("A.app"), dir.join("old"));
    write(&app.join("v"), "1");
    let e = swap(&app, &dir.join("no-such-staged"), &old, &|a, b| std::fs::rename(a, b), &no_exchange).unwrap_err();
    assert!(matches!(e, UpdateError::Io { what: "put the new app in place", .. }), "{e}");
    assert_eq!(read(&app.join("v")), "1");
    assert!(!old.exists(), "moved back");
}

#[test]
fn update_swap_failure_without_rollback_names_where_the_old_app_is() {
    let (dir, _g) = scratch("swap-lost");
    let (app, staged, old) = (dir.join("A.app"), dir.join("staged"), dir.join("old"));
    write(&app.join("v"), "1");
    write(&staged.join("v"), "2");
    let calls = Cell::new(0);
    let flaky = |a: &Path, b: &Path| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 { std::fs::rename(a, b) } else { Err(io::Error::other("injected")) }
    };
    let e = swap(&app, &staged, &old, &flaky, &no_exchange).unwrap_err();
    assert!(matches!(&e, UpdateError::RollbackFailed { backup, .. } if *backup == old), "{e}");
    assert_eq!(e.kind(), ErrorKind::Install);
    assert!(e.to_string().contains(old.to_str().unwrap()) && e.to_string().contains(app.to_str().unwrap()));
    assert_eq!(read(&old.join("v")), "1", "the previous version is still on disk");
}

fn downloaded(dir: &Path, bytes: &[u8], claimed: &[u8]) -> Downloaded {
    let path = dir.join("Codeyard-0.2.0-macos-arm64.dmg");
    std::fs::write(&path, bytes).unwrap();
    let asset = Asset { name: "Codeyard-0.2.0-macos-arm64.dmg".into(), url: String::new(), sha256: sha256_hex(claimed) };
    Downloaded { release: Release { version: "0.2.0".into(), notes: String::new(), asset: Some(asset) }, path }
}

#[test]
fn update_install_rechecks_the_hash_and_refuses_manual_installs() {
    let (dir, _g) = scratch("recheck");
    let swapped = downloaded(&dir, b"evil", b"good");
    let e = stage_and_install(&swapped, &InstallKind::MacBundle { app: dir.join("Codeyard.app") }).unwrap_err();
    assert!(matches!(e, UpdateError::HashMismatch(_)), "{e}");
    let fine = downloaded(&dir, b"good", b"good");
    let e = stage_and_install(&fine, &InstallKind::Manual(ManualReason::NotInstalled)).unwrap_err();
    assert!(matches!(e, UpdateError::ManualOnly), "{e}");
    let mut none = downloaded(&dir, b"good", b"good");
    none.release.asset = None;
    assert!(matches!(stage_and_install(&none, &InstallKind::Manual(ManualReason::NotInstalled)).unwrap_err(), UpdateError::NoInstaller));
}

// --- Leftovers ---

/// The id of a process that has just ended.
#[cfg(unix)]
fn dead_pid() -> u32 {
    let mut child = Command::new("/bin/sh").args(["-c", "exit 0"]).spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

#[cfg(unix)]
#[test]
fn update_a_process_is_alive_until_it_ends() {
    assert!(pid_alive(std::process::id()));
    assert!(!pid_alive(dead_pid()));
    assert!(pid_alive(1), "init exists even though we may not signal it");
    assert_eq!(pid_in_name(".Codeyard.update-123.app", STAGED_PREFIX), Some(123));
    assert_eq!(pid_in_name("codeyard-update-mnt-77-3", MOUNT_PREFIX), Some(77));
    assert_eq!(pid_in_name(".Codeyard.update-x.app", STAGED_PREFIX), None);
    assert_eq!(pid_in_name("Codeyard.app", STAGED_PREFIX), None);
}

#[cfg(unix)]
#[test]
fn update_leftovers_of_dead_processes_are_swept_and_live_ones_are_not() {
    let (dir, _g) = scratch("sweep");
    let (apps, temp) = (dir.join("apps"), dir.join("tmp"));
    let (dead, live) = (dead_pid(), std::process::id());
    let name = |prefix: &str, pid: u32| format!("{prefix}{pid}.app");
    let staged = |pid| apps.join(name(STAGED_PREFIX, pid));
    let backup = |pid| apps.join(name(OLD_PREFIX, pid));
    for pid in [dead, live] {
        write(&staged(pid).join("Contents/x"), "x");
        write(&backup(pid).join("Contents/x"), "x");
        write(&temp.join(format!("{MOUNT_PREFIX}{pid}-0/file")), "image content");
    }
    write(&apps.join("Codeyard.app/Contents/x"), "installed");
    write(&apps.join("Other.app/Contents/x"), "somebody else's app");
    // A mount point that was detached and is empty goes; one with something in it stays (it could be somebody's image).
    std::fs::create_dir_all(temp.join(format!("{MOUNT_PREFIX}{dead}-1"))).unwrap();
    sweep_dir(&apps, true, &temp);
    assert!(!staged(dead).exists() && !backup(dead).exists(), "what a dead process left");
    assert!(staged(live).exists() && backup(live).exists(), "what a running process is using");
    assert!(apps.join("Codeyard.app").exists() && apps.join("Other.app").exists(), "nothing else is touched");
    assert!(!temp.join(format!("{MOUNT_PREFIX}{dead}-1")).exists());
    assert!(temp.join(format!("{MOUNT_PREFIX}{dead}-0/file")).exists(), "a folder with content is never emptied by the sweep");
    assert!(temp.join(format!("{MOUNT_PREFIX}{live}-0")).exists());
}

/// After `RollbackFailed` the backup is the only copy of the app: it survives until the installed app is back.
#[cfg(unix)]
#[test]
fn update_the_backup_is_kept_while_the_installed_app_is_missing() {
    let (dir, _g) = scratch("sweep-backup");
    let temp = dir.join("tmp");
    let backup = dir.join(format!("{OLD_PREFIX}{}.app", dead_pid()));
    let staged = dir.join(format!("{STAGED_PREFIX}{}.app", dead_pid()));
    write(&backup.join("Contents/x"), "the only copy");
    write(&staged.join("Contents/x"), "half a copy");
    sweep_dir(&dir, false, &temp);
    assert!(backup.exists(), "no installed app: this is all the user has");
    assert!(!staged.exists(), "a staging copy is never the only one");
    sweep_dir(&dir, true, &temp);
    assert!(!backup.exists());
}

#[test]
fn update_an_old_download_folder_is_removed_and_a_recent_one_is_not() {
    let (dir, _g) = scratch("sweep-downloads");
    let downloads = dir.join("updates");
    write(&downloads.join("Codeyard-0.2.0-macos-arm64.dmg"), "partial");
    let modified = std::fs::metadata(&downloads).unwrap().modified().unwrap();
    sweep_downloads(&downloads, modified + Duration::from_secs(60));
    assert!(downloads.exists(), "an update may be downloading right now");
    sweep_downloads(&downloads, modified + STALE_DOWNLOADS);
    assert!(!downloads.exists());
    sweep_downloads(&downloads, modified + STALE_DOWNLOADS); // already gone: nothing to say
}

#[test]
fn update_the_start_up_sweep_only_looks_at_app_bundles() {
    let (dir, _g) = scratch("sweep-start");
    let downloads = dir.join("updates");
    write(&downloads.join("x"), "x");
    sweep_at_start(&InstallKind::Manual(ManualReason::NotInstalled), Some(downloads.clone()));
    sweep_at_start(&InstallKind::WindowsInstalled, Some(downloads.clone()));
    std::thread::sleep(Duration::from_millis(100));
    assert!(downloads.exists());
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    const ID: &str = "com.example.fake";

    /// `None` (with a visible SKIPPED line) when the tools are missing. The guard serialises the tests: concurrent
    /// `hdiutil attach` calls fail with EAGAIN.
    fn tools() -> Option<std::sync::MutexGuard<'static, ()>> {
        static HDIUTIL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let ok = ["hdiutil", "codesign", "ditto", "plutil"].iter().all(|t| Command::new("/usr/bin/which").arg(t).output().is_ok_and(|o| o.status.success()));
        if !ok {
            crate::test_sshd::skip_missing("hdiutil,codesign");
        }
        ok.then(|| HDIUTIL.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn sh(tool: &str, args: &[&dyn AsRef<std::ffi::OsStr>]) {
        let out = Command::new(tool).args(args.iter().map(|a| a.as_ref())).output().unwrap();
        assert!(out.status.success(), "{tool}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// `<dir>/<name>` as a minimal bundle; ad-hoc signed when `sign`.
    fn fake_app(dir: &Path, name: &str, id: &str, version: &str, sign: bool) -> PathBuf {
        let app = dir.join(name);
        write(
            &app.join("Contents/Info.plist"),
            &format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                 <key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>fake</string>\
                 <key>CFBundleShortVersionString</key><string>{version}</string><key>CFBundlePackageType</key><string>APPL</string>\
                 </dict></plist>"
            ),
        );
        let exe = app.join("Contents/MacOS/fake");
        write(&exe, "#!/bin/sh\nexit 0\n");
        crate::test_files::make_executable(&exe);
        if sign {
            sh("codesign", &[&"--force", &"-s", &"-", &app]);
        }
        app
    }

    /// A disk image whose root holds the contents of `src`: a blank HFS+ image filled with `ditto`. (`create -srcfolder`
    /// waits a fixed 4 s on current macOS versions, and `makehybrid` leaves Finder info that `codesign --strict` rejects.
    /// `-layout NONE` skips the partition map, which makes `create` itself 5 s faster.)
    fn dmg_of(src: &Path, out: &Path) {
        sh("hdiutil", &[&"create", &"-quiet", &"-size", &"2m", &"-layout", &"NONE", &"-fs", &"HFS+", &"-volname", &"Codeyard", &out]);
        let point = out.with_extension("mnt");
        std::fs::create_dir(&point).unwrap();
        sh("hdiutil", &[&"attach", &"-quiet", &"-nobrowse", &"-mountpoint", &point, &out]);
        for entry in std::fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            sh("ditto", &[&entry.path(), &point.join(entry.file_name())]);
        }
        sh("hdiutil", &[&"detach", &"-quiet", &point]);
    }

    struct Setup {
        app: PathBuf,
        dmg: PathBuf,
        _g: crate::update::RemoveOnDrop,
        dir: PathBuf,
    }

    /// An installed v0.1.0 in `<dir>/apps` and a disk image holding `Codeyard.app` with the given id/version/signing.
    fn setup(name: &str, id: &str, version: &str, sign: bool) -> Setup {
        let (dir, _g) = scratch(name);
        let app = fake_app(&dir.join("apps"), "Codeyard.app", ID, "0.1.0", true);
        fake_app(&dir.join("image"), "Codeyard.app", id, version, sign);
        let dmg = dir.join("Codeyard-0.2.0-macos-arm64.dmg");
        dmg_of(&dir.join("image"), &dmg);
        Setup { app, dmg, _g, dir }
    }

    fn version_of(app: &Path) -> String {
        plist_string(app, "CFBundleShortVersionString").unwrap().unwrap()
    }

    fn file_sha256(path: &Path) -> String {
        let result = run("shasum", Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(path)).unwrap();
        result.split_whitespace().next().unwrap().to_owned()
    }

    fn upgrade_script(name: &str) -> PathBuf {
        let directory = std::env::var_os("CODEYARD_TEST_MACOS_UPGRADE_SCRIPTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts"));
        assert!(directory.is_absolute() && directory.is_dir(), "Provide the checked-out release scripts.");
        directory.join(name)
    }

    fn native_upgrade_phase(script: &str, phase: &'static str, executable: &Path, fixture: &Path) -> serde_json::Value {
        let script = upgrade_script(script);
        let output =
            run(phase, Command::new("python3").args(["-I", "-B"]).arg(script).arg(phase).arg("--app").arg(executable).arg("--fixture").arg(fixture)).unwrap();
        serde_json::from_str(&output).expect("The native upgrade fixture must return a single JSON result.")
    }

    struct ProfileWorker {
        child: std::process::Child,
        control: PathBuf,
        log: PathBuf,
    }

    impl ProfileWorker {
        fn wait(&mut self, timeout: Duration) -> std::io::Result<Option<std::process::ExitStatus>> {
            let deadline = std::time::Instant::now() + timeout;
            while std::time::Instant::now() < deadline {
                if let Some(status) = self.child.try_wait()? {
                    return Ok(Some(status));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            self.child.try_wait()
        }

        fn marker(&self, name: &str) -> std::io::Result<()> {
            std::fs::OpenOptions::new().write(true).create_new(true).open(self.control.join(name)).map(|_| ())
        }
    }

    impl Drop for ProfileWorker {
        fn drop(&mut self) {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            let _ = self.marker("abort");
            if !matches!(self.wait(Duration::from_secs(15)), Ok(Some(_))) {
                let _ = Command::new("/bin/kill").args(["-TERM", &self.child.id().to_string()]).status();
                if !matches!(self.wait(Duration::from_secs(45)), Ok(Some(_))) {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                }
            }
        }
    }

    fn verify_saved_profile_across_upgrade(executable: &Path, fixture: &Path, replace: impl FnOnce()) -> Option<serde_json::Value> {
        use std::os::unix::fs::DirBuilderExt as _;

        let Some(helper) = std::env::var_os("CODEYARD_TEST_MACOS_PROFILE_UPGRADE_HELPER") else {
            replace();
            return None;
        };
        let candidate = std::env::var_os("CODEYARD_TEST_MACOS_PROFILE_UPGRADE_CANDIDATE").expect("Provide the notarized candidate executable.");
        let pg_bin = std::env::var_os("CODEYARD_TEST_MACOS_PROFILE_UPGRADE_PG_BIN").expect("Provide the PostgreSQL client and server directory.");
        let control = fixture.join("profile-upgrade");
        std::fs::DirBuilder::new().mode(0o700).create(&control).expect("Create a private saved-profile rendezvous directory.");
        let log = fixture.join("profile-upgrade.log");
        let output = std::fs::OpenOptions::new().write(true).create_new(true).open(&log).expect("Create a new saved-profile test log.");
        let child = Command::new("python3")
            .args(["-I", "-B"])
            .arg(upgrade_script("test-macos-database-profile-upgrade.py"))
            .arg("--app")
            .arg(executable)
            .arg("--control")
            .arg(&control)
            .arg("--postgres-bin")
            .arg(pg_bin)
            .arg("--seed-test")
            .arg(std::env::current_exe().unwrap())
            .arg("--keychain-helper")
            .arg(helper)
            .arg("--trusted-candidate")
            .arg(candidate)
            .stdout(output.try_clone().unwrap())
            .stderr(output)
            .spawn()
            .expect("Start the saved-profile upgrade worker.");
        let mut worker = ProfileWorker { child, control, log };
        let failed = |worker: &ProfileWorker| std::fs::read_to_string(&worker.log).unwrap_or_default();
        let deadline = std::time::Instant::now() + Duration::from_secs(180);
        loop {
            assert!(
                worker.child.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline,
                "The predecessor saved-profile backup did not finish: {}",
                failed(&worker)
            );
            match worker.control.join("ready").symlink_metadata() {
                Ok(metadata) => {
                    assert!(metadata.is_file() && metadata.len() == 0, "Invalid saved-profile readiness marker.");
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(100)),
                Err(error) => panic!("Could not inspect the saved-profile readiness marker: {error}"),
            }
        }
        replace();
        worker.marker("installed").expect("Signal the verified package replacement.");
        assert!(
            worker.wait(Duration::from_secs(180)).expect("Poll the saved-profile upgrade worker.").is_some_and(|status| status.success()),
            "The candidate saved-profile backup or Keychain cleanup failed: {}",
            failed(&worker)
        );
        let report = worker.control.join("receipt.json");
        let metadata = report.symlink_metadata().expect("The saved-profile regression must publish a receipt.");
        assert!(metadata.is_file() && (1..=4096).contains(&metadata.len()), "Invalid saved-profile upgrade receipt.");
        Some(serde_json::from_slice(&std::fs::read(&report).unwrap()).expect("Parse the saved-profile upgrade receipt."))
    }

    #[test]
    #[ignore = "requires a trusted published predecessor and the candidate Codeyard DMG"]
    fn update_mac_database_release_upgrade() {
        let assets = PathBuf::from(std::env::var_os("CODEYARD_TEST_MACOS_UPGRADE_ASSETS").expect("Set the disposable release asset fixture directory."));
        assert!(assets.is_absolute() && assets.is_dir(), "The asset fixture directory must be absolute.");
        let Some(child_root) = std::env::var_os("CODEYARD_TEST_MACOS_UPGRADE_CHILD").map(PathBuf::from) else {
            // The updater sweeps stale mounts below TMPDIR. Its real install path
            // must only see this test's private mount and installation directories.
            let temporary = tempfile::Builder::new().prefix("codeyard-macos-upgrade-").tempdir().unwrap();
            let (_, module) = module_path!().split_once("::").unwrap();
            let test = format!("{module}::update_mac_database_release_upgrade");
            let status = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", &test, "--nocapture"])
                .env("CODEYARD_TEST_MACOS_UPGRADE_CHILD", temporary.path())
                .env("TMPDIR", temporary.path())
                .status()
                .unwrap();
            assert!(status.success(), "The isolated macOS release upgrade failed.");
            return;
        };
        assert_eq!(std::env::temp_dir(), child_root);
        assert!(child_root.file_name().unwrap().to_string_lossy().starts_with("codeyard-macos-upgrade-"));
        assert!(std::fs::read_dir(&child_root).unwrap().next().is_none(), "The updater fixture must use an empty temporary directory.");

        let _hdiutil = tools().expect("macOS update tools must be available");
        let root = tempfile::tempdir().unwrap();
        let previous = assets.join("previous.dmg");
        let candidate = assets.join("candidate.dmg");
        let app = root.path().join(APP_NAME);
        let version = env!("CARGO_PKG_VERSION");
        let report = std::env::var_os("CODEYARD_TEST_MACOS_UPGRADE_REPORT").map(|path| {
            let path = PathBuf::from(path);
            assert!(path.is_absolute(), "The upgrade receipt path must be absolute.");
            let revision = std::env::var("GITHUB_SHA").expect("Set the source revision when writing an upgrade receipt.");
            assert!(
                revision.len() == 40 && revision.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
                "The upgrade receipt requires a full lowercase Git revision."
            );
            (path, revision)
        });
        let launchagent_report = std::env::var_os("CODEYARD_TEST_MACOS_LAUNCHAGENT_REPORT").map(PathBuf::from);
        if let Some(report) = launchagent_report.as_ref() {
            assert_eq!(std::env::var("CODEYARD_TEST_MACOS_LAUNCHAGENT").as_deref(), Ok("1"), "Explicitly enable the isolated LaunchAgent test.");
            assert!(report.is_absolute(), "The LaunchAgent receipt path must be absolute.");
            assert!(report.symlink_metadata().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound), "The LaunchAgent receipt must use a new path.");
        }
        let pinned_previous = read(&assets.join("previous.sha256"));
        verify_file(&previous, pinned_previous.trim(), "previous.dmg").unwrap();
        let previous_version = {
            let mounted = Mount::attach(&previous).unwrap();
            let source = mounted.point.join(APP_NAME);
            let previous_version = version_of(&source);
            assert!(crate::update::is_rollback(&previous_version, version), "{previous_version} must predate {version}");
            verify_staged(&source, "com.codeyard.app", &previous_version).unwrap();
            sh("ditto", &[&source, &app]);
            previous_version
        };
        let state = root.path().join("user state");
        let config = root.path().join("user config");
        let executable = app.join("Contents/MacOS/codeyard");
        let driver = executable.with_file_name("codeyard-database-driver");
        let command = || {
            let mut cmd = Command::new(&executable);
            cmd.current_dir(root.path()).env("CODEYARD_STATE_DIR", &state).env("CODEYARD_CONFIG_DIR", &config);
            cmd
        };
        assert_eq!(run("previous Codeyard", command().arg("--version")).unwrap(), format!("codeyard {previous_version}"));

        let native_fixture = root.path().join("native recovery");
        let saved_sql_fixture = root.path().join("native saved SQL");
        let recovery_script = "test-database-native-upgrade.py";
        let saved_sql_script = "test-database-saved-sql-upgrade.py";
        let native_predecessor = (std::env::var("CODEYARD_TEST_MACOS_NATIVE_UPGRADE").as_deref() == Ok("1")).then(|| {
            let previous = (file_sha256(&executable), file_sha256(&driver));
            let prepared = serde_json::json!({"version": 1, "status": "prepared"});
            assert_eq!(native_upgrade_phase(recovery_script, "prepare", &executable, &native_fixture), prepared);
            assert_eq!(native_upgrade_phase(saved_sql_script, "prepare", &executable, &saved_sql_fixture), prepared);
            previous
        });

        let settings = config.join("profiles/Work/settings.jsonc");
        let active = config.join("active-profile");
        let existing = "{\"editor.fontSize\":19,\"modules.database.enabled\":false}";
        write(&settings, existing);
        write(&active, "Work\n");
        let catalog = state.join("database-recovery/recovery.json");
        write(&catalog, "{"); // Serving due work would fail if the module gate were ignored.
        let archive_sha256 = file_sha256(&candidate);
        let asset = Asset { name: format!("Codeyard-{version}-macos-arm64.dmg"), url: String::new(), sha256: archive_sha256.clone() };
        let downloaded = Downloaded { release: Release { version: version.into(), notes: String::new(), asset: Some(asset) }, path: candidate };
        let install = || {
            assert_eq!(stage_and_install(&downloaded, &InstallKind::MacBundle { app: app.clone() }).unwrap(), InstallPlan::MacApp { app: app.clone() });
        };
        let native_upgrade = if let Some((previous_app_sha256, previous_driver_sha256)) = native_predecessor {
            let mut saved_profile = None;
            let scheduler = crate::workbench::launchagent_upgrade_continuity(&executable, || {
                saved_profile = verify_saved_profile_across_upgrade(&executable, root.path(), install);
            });
            let mut result = native_upgrade_phase(recovery_script, "verify", &executable, &native_fixture);
            let candidate_app_sha256 = file_sha256(&executable);
            let candidate_driver_sha256 = file_sha256(&driver);
            assert_ne!(previous_app_sha256, candidate_app_sha256, "The candidate must replace the predecessor executable.");
            assert_eq!(
                result,
                serde_json::json!({
                    "version": 1,
                    "previous_app_sha256": previous_app_sha256,
                    "previous_driver_sha256": previous_driver_sha256,
                    "candidate_app_sha256": candidate_app_sha256,
                    "candidate_driver_sha256": candidate_driver_sha256,
                    "prior_history_preserved": true,
                    "prior_backup_preserved": true,
                    "schedule_resumed_once": true,
                    "active_profile_unchanged": true,
                })
            );
            assert_eq!(
                scheduler,
                serde_json::json!({
                    "version": 1,
                    "previous_app_sha256": previous_app_sha256,
                    "previous_driver_sha256": previous_driver_sha256,
                    "candidate_app_sha256": candidate_app_sha256,
                    "candidate_driver_sha256": candidate_driver_sha256,
                    "registration_preserved": true,
                    "prior_backup_preserved": true,
                    "prior_history_preserved": true,
                    "timed_runs": 2,
                })
            );
            result["scheduler"] = scheduler;
            if let Some(profile) = saved_profile {
                assert_eq!(
                    profile,
                    serde_json::json!({
                        "version": 1,
                        "previous_app_sha256": previous_app_sha256,
                        "candidate_app_sha256": candidate_app_sha256,
                        "profile_preserved": true,
                        "same_credential_reused": true,
                        "verified_backups": 2,
                        "credential_removed": true,
                    })
                );
                result["saved_profile"] = profile;
            }
            let saved_sql = native_upgrade_phase(saved_sql_script, "verify", &executable, &saved_sql_fixture);
            assert_eq!(
                saved_sql,
                serde_json::json!({
                    "version": 1,
                    "previous_app_sha256": previous_app_sha256,
                    "candidate_app_sha256": candidate_app_sha256,
                    "library_preserved": true,
                    "query_reopened": true,
                    "query_executed": true,
                    "other_database_isolated": true,
                    "unsaved_draft_excluded": true,
                })
            );
            result["saved_sql"] = saved_sql;
            Some(result)
        } else {
            install();
            None
        };
        assert_eq!(version_of(&app), version);
        assert_eq!(run("upgraded Codeyard", command().arg("--version")).unwrap(), format!("codeyard {version}"));
        run("upgraded companion", command().arg("--check-database-driver")).unwrap();
        run("disabled Database Manager", command().arg("--run-database-backups")).unwrap();
        assert_eq!(read(&settings), existing);
        assert_eq!(read(&active), "Work\n");
        assert_eq!(read(&catalog), "{");
        write(&settings, "{\"modules.database.enabled\":true}");
        assert_eq!(command().arg("--run-database-backups").output().unwrap().status.code(), Some(1));
        if let Some(report) = launchagent_report {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "workbench::database_glue::recovery_service::platform::runtime_tests::recovery_launchagent_real_round_trip",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("CODEYARD_TEST_MACOS_CODEYARD", &executable)
                .output()
                .expect("Run the LaunchAgent fixture against the upgraded installation.");
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).lines().any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;")),
                "The installed upgrade must pass the live LaunchAgent test: {output:?}"
            );
            assert!(
                report.symlink_metadata().is_ok_and(|metadata| metadata.is_file() && metadata.len() != 0),
                "The LaunchAgent test did not produce a receipt."
            );
        }
        if let Some((report, revision)) = report {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;

            let previous_archive_sha256 = file_sha256(&previous);
            assert_eq!(previous_archive_sha256, pinned_previous.trim(), "The predecessor image changed during the upgrade.");
            assert_eq!(file_sha256(&downloaded.path), archive_sha256, "The candidate image changed during the upgrade.");
            let mut receipt = serde_json::json!({
                "version": 1,
                "source_revision": revision,
                "previous_version": previous_version,
                "previous_archive_sha256": previous_archive_sha256,
                "application_version": version,
                "archive_sha256": archive_sha256,
                "app_sha256": file_sha256(&executable),
                "driver_sha256": file_sha256(&driver),
                "checks": {
                    "profile_settings_preserved": true,
                    "active_profile_preserved": true,
                    "recovery_catalog_preserved": true,
                    "module_gate_verified": true,
                    "companion_verified": true,
                },
            });
            if let Some(native_upgrade) = native_upgrade {
                receipt["native_upgrade"] = native_upgrade;
            }
            let mut output = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(report).unwrap();
            serde_json::to_writer(&mut output, &receipt).unwrap();
            output.write_all(b"\n").unwrap();
            output.sync_all().unwrap();
        }
        eprintln!("Verified in-place Codeyard upgrade {previous_version} -> {version} with retained settings and working database companion.");
    }

    fn assert_untouched_and_unmounted(s: &Setup) {
        assert_eq!(version_of(&s.app), "0.1.0", "the installed app is untouched");
        let leftovers: Vec<_> = std::fs::read_dir(s.app.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers, ["Codeyard.app"], "no staged or backup copies left");
        let info = Command::new("hdiutil").arg("info").output().unwrap();
        assert!(!String::from_utf8_lossy(&info.stdout).contains(s.dir.to_str().unwrap()), "the image is still mounted");
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    #[ignore = "requires two local ARM64 DMGs with packaged runtimes and increasing app versions"]
    fn update_mac_runtime_data_survives_bundle_replacement() {
        use crate::update::{Asset, Downloaded, Release};

        let test_name = "update_install::tests::macos::update_mac_runtime_data_survives_bundle_replacement";
        let Some(dir) = std::env::var_os("CODEYARD_TEST_RUNTIME_UPGRADE_CHILD").map(PathBuf::from) else {
            // The updater sweeps stale mount points below TMPDIR. Give the child a private one.
            let temp = tempfile::Builder::new().prefix("cy-runtime-upgrade-").tempdir_in("/tmp").unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test_name, "--ignored", "--nocapture", "--test-threads=1"])
                .env("TMPDIR", temp.path())
                .env("CODEYARD_TEST_RUNTIME_UPGRADE_CHILD", temp.path())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        };
        assert_eq!(std::env::temp_dir(), dir);
        assert!(dir.file_name().unwrap().to_string_lossy().starts_with("cy-runtime-upgrade-"));
        assert!(dir.read_dir().unwrap().next().is_none());
        let _mounts = tools().unwrap();
        let previous = PathBuf::from(std::env::var_os("CODEYARD_TEST_PREVIOUS_DMG").expect("set CODEYARD_TEST_PREVIOUS_DMG"));
        let candidate = PathBuf::from(std::env::var_os("CODEYARD_TEST_CANDIDATE_DMG").expect("set CODEYARD_TEST_CANDIDATE_DMG"));
        let app = dir.join(APP_NAME);
        let before = {
            let mounted = Mount::attach(&previous).unwrap();
            let source = mounted.point.join(APP_NAME);
            let version = version_of(&source);
            verify_staged(&source, "com.codeyard.app", &version).unwrap();
            sh("ditto", &[&source, &app]);
            version
        };
        let (after, expected_engine) = {
            let mounted = Mount::attach(&candidate).unwrap();
            let source = mounted.point.join(APP_NAME);
            (version_of(&source), file_sha256(&source.join("Contents/MacOS/codeyard-runtime-engine")))
        };
        assert!(crate::update::is_rollback(&before, &after), "{before} must predate {after}");
        let bin = app.join("Contents/MacOS");
        let launcher = bin.join("codeyard-runtime");
        let engine = bin.join("codeyard-runtime-engine");
        let store = dir.join("store");
        let runtime = |args: &[&str]| {
            run(
                "bundled runtime",
                Command::new(&launcher)
                    .args(args)
                    .current_dir(&dir)
                    .env("CODEYARD_RUNTIME_STORE", &store)
                    .env("DOCKER_CONFIG", dir.join("docker-config"))
                    .env_remove("DOCKER_CONTEXT")
                    .env_remove("DOCKER_HOST"),
            )
            .unwrap()
        };
        let compose = |args: &[&str]| runtime(&[&["compose", "-p", "migration"], args].concat());
        // Clean up the fixture's VMs even if an assertion fails mid-upgrade.
        struct Shutdown<'a>(&'a Path, &'a Path);
        impl Drop for Shutdown<'_> {
            fn drop(&mut self) {
                let _ = Command::new(self.0).arg("shutdown").env("CODEYARD_RUNTIME_STORE", self.1).status();
            }
        }
        let _shutdown = Shutdown(&engine, &store);
        write(
            &dir.join("compose.yaml"),
            r#"services:
  solo:
    image: alpine
    labels: {io.codeyard.runtime: dedicated}
    network_mode: none
    command: sleep 600
    volumes: [records:/records]
  shared:
    image: alpine
    labels: {io.codeyard.runtime: shared}
    network_mode: none
    command: sleep 600
volumes: {records: {}}
"#,
        );
        compose(&["up", "-d"]);
        let services = ["solo", "shared"];
        let ids = services.map(|service| compose(&["ps", "-q", service]));
        assert!(ids.iter().all(|id| id.len() == 64));
        assert_ne!(ids[0], ids[1]);
        for (service, id) in services.iter().zip(&ids) {
            compose(&["exec", "-T", service, "sh", "-ec", r#"printf %s "$1" >/root/proof"#, "sh", id]);
        }
        compose(&["exec", "-T", "solo", "sh", "-ec", r#"printf %s "$1" >/records/proof"#, "sh", &ids[1]]);
        compose(&["stop", "-t", "1"]);
        runtime(&["shutdown"]);

        let asset = Asset { name: format!("Codeyard-{after}-macos-arm64.dmg"), url: String::new(), sha256: file_sha256(&candidate) };
        let dl = Downloaded { release: Release { version: after.clone(), notes: String::new(), asset: Some(asset) }, path: candidate };
        assert_eq!(stage_and_install(&dl, &InstallKind::MacBundle { app: app.clone() }).unwrap(), InstallPlan::MacApp { app: app.clone() });
        assert_eq!(version_of(&app), after);
        assert_eq!(file_sha256(&engine), expected_engine);
        compose(&["start"]);
        for (service, id) in services.iter().zip(&ids) {
            assert_eq!(&compose(&["ps", "-q", service]), id);
            assert_eq!(&compose(&["exec", "-T", service, "cat", "/root/proof"]), id);
        }
        assert_eq!(compose(&["exec", "-T", "solo", "cat", "/records/proof"]), ids[1]);
        compose(&["down", "-v", "-t", "1"]);
        println!("Apple Silicon {before} -> {after}: both container IDs, both roots and the named volume survived.");
    }

    #[test]
    fn update_mac_install_replaces_the_bundle_and_unmounts() {
        let Some(_hdiutil) = tools() else { return };
        let s = setup("mac-ok", ID, "0.2.0", true);
        let plan = install_mac(&s.dmg, "0.2.0", &s.app).unwrap();
        assert_eq!(plan, InstallPlan::MacApp { app: s.app.clone() });
        assert_eq!(version_of(&s.app), "0.2.0");
        let names: Vec<_> = std::fs::read_dir(s.app.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["Codeyard.app"], "the old copy and the staging copy are gone");
        sh("codesign", &[&"--verify", &"--deep", &"--strict", &s.app]);
        let info = Command::new("hdiutil").arg("info").output().unwrap();
        assert!(!String::from_utf8_lossy(&info.stdout).contains(s.dir.to_str().unwrap()), "still mounted");
    }

    #[test]
    fn update_mac_install_rejects_a_foreign_bundle_identifier() {
        let Some(_hdiutil) = tools() else { return };
        let s = setup("mac-id", "com.evil.app", "0.2.0", true);
        let e = install_mac(&s.dmg, "0.2.0", &s.app).unwrap_err();
        assert!(matches!(&e, UpdateError::BundleMismatch(m) if m.contains("com.evil.app")), "{e}");
        assert_untouched_and_unmounted(&s);
    }

    #[test]
    fn update_mac_install_rejects_a_version_the_signed_list_did_not_promise() {
        let Some(_hdiutil) = tools() else { return };
        let s = setup("mac-version", ID, "0.2.1", true);
        let e = install_mac(&s.dmg, "0.2.0", &s.app).unwrap_err();
        assert!(matches!(&e, UpdateError::BundleMismatch(m) if m.contains("0.2.1")), "{e}");
        assert_untouched_and_unmounted(&s);
    }

    #[test]
    fn update_mac_install_rejects_a_bundle_that_fails_codesign() {
        let Some(_hdiutil) = tools() else { return };
        let s = setup("mac-codesign", ID, "0.2.0", false);
        let e = install_mac(&s.dmg, "0.2.0", &s.app).unwrap_err();
        assert!(matches!(&e, UpdateError::CodesignFailed(m) if m.contains("not signed")), "{e}");
        assert_untouched_and_unmounted(&s);
    }

    #[test]
    fn update_mac_install_rejects_an_image_without_the_app_and_a_file_that_is_no_image() {
        let Some(_hdiutil) = tools() else { return };
        let (dir, _g) = scratch("mac-noapp");
        let app = fake_app(&dir.join("apps"), "Codeyard.app", ID, "0.1.0", true);
        fake_app(&dir.join("image"), "Other.app", ID, "0.2.0", true);
        let dmg = dir.join("x.dmg");
        dmg_of(&dir.join("image"), &dmg);
        let e = install_mac(&dmg, "0.2.0", &app).unwrap_err();
        assert!(matches!(e, UpdateError::BundleMismatch(_)), "{e}");

        write(&dir.join("junk.dmg"), "not a disk image");
        let e = install_mac(&dir.join("junk.dmg"), "0.2.0", &app).unwrap_err();
        assert!(matches!(e, UpdateError::MountFailed(_)), "{e}");
        assert_eq!(version_of(&app), "0.1.0");
    }

    #[test]
    fn update_mac_install_needs_a_writable_folder_and_does_not_mount_without_one() {
        let Some(_hdiutil) = tools() else { return };
        use std::os::unix::fs::PermissionsExt;
        let s = setup("mac-ro", ID, "0.2.0", true);
        let apps = s.app.parent().unwrap();
        std::fs::set_permissions(apps, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = install_mac(&s.dmg, "0.2.0", &s.app);
        std::fs::set_permissions(apps, std::fs::Permissions::from_mode(0o755)).unwrap();
        let e = r.unwrap_err();
        assert!(matches!(&e, UpdateError::NoWritePermission(d) if d == apps), "{e}");
        assert_untouched_and_unmounted(&s);
    }
}
