//! File-backed storage shared by all hosts of one extension. Writers hold an OS lock while inspecting and changing
//! the store, and publish values by renaming a temporary file over the previous value.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ext_manifest::limits;

#[derive(Debug)]
pub struct Storage {
    dir: PathBuf,
}

/// File names are limited to 255 bytes and a key's hex doubles its length.
const KEY_BYTES: usize = 120;
const LOCK_NAME: &str = ".store.lock";
const TEMP_NAME: &str = ".write.tmp";
/// Storage calls run on the host's guest loop. A stalled peer must not block that loop indefinitely.
const LOCK_WAIT: Duration = Duration::from_millis(250);
const LOCK_RETRY: Duration = Duration::from_millis(5);

impl Storage {
    pub fn open(data_dir: &str) -> Storage {
        Storage { dir: PathBuf::from(data_dir).join("storage") }
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.key_path(key).ok()?;
        read_value(&path).ok().flatten()
    }

    pub fn set(&self, key: &str, value: &[u8]) -> Result<(), String> {
        let path = self.key_path(key)?;
        let _lock = self.write_lock()?;
        self.write_value(key, &path, value)
    }

    /// Compare exact persisted bytes and apply the replacement under one lock.
    ///
    /// An absent value and an existing empty value are different. An absent replacement removes the key.
    /// Returns false on a mismatch, with the current value unchanged.
    ///
    /// # Errors
    /// Returns an error if the key is invalid, the storage lock cannot be taken, or the filesystem or quota refuses the change.
    pub fn compare_and_set(&self, key: &str, expected: Option<&[u8]>, replacement: Option<&[u8]>) -> Result<bool, String> {
        let path = self.key_path(key)?;
        let _lock = self.write_lock()?;
        let current = read_value(&path).map_err(|error| error.to_string())?;
        if current.as_deref() != expected {
            return Ok(false);
        }
        if let Some(value) = replacement {
            self.write_value(key, &path, value)?;
        } else if current.is_some() {
            fs::remove_file(path).map_err(|error| error.to_string())?;
        }
        Ok(true)
    }

    pub fn delete(&self, key: &str) {
        let Ok(path) = self.key_path(key) else { return };
        let Ok(_lock) = self.write_lock() else { return };
        let _ = fs::remove_file(path);
    }

    pub fn keys(&self) -> Vec<String> {
        self.inventory().unwrap_or_default().into_keys().collect()
    }

    fn key_path(&self, key: &str) -> Result<PathBuf, String> {
        if key.is_empty() || key.len() > KEY_BYTES {
            return Err(format!("a storage key is 1 to {KEY_BYTES} bytes"));
        }
        Ok(self.dir.join(hex(key)))
    }

    fn write_lock(&self) -> Result<File, String> {
        fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
        // The file's identity must outlive every writer. Releasing a lock never removes the lock file.
        let file = private_options().write(true).create(true).truncate(false).open(self.dir.join(LOCK_NAME)).map_err(|error| error.to_string())?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => std::thread::sleep(LOCK_RETRY),
                Err(TryLockError::WouldBlock) => return Err("storage is busy in another extension host".into()),
                Err(TryLockError::Error(error)) => return Err(error.to_string()),
            }
        }
    }

    fn inventory(&self) -> io::Result<BTreeMap<String, u64>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(error) => return Err(error),
        };
        let mut sizes = BTreeMap::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(key) = name.to_str().and_then(unhex) else { continue };
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                // keys() can race with an atomic deletion by another host.
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if meta.is_file() {
                sizes.insert(key, meta.len());
            }
        }
        Ok(sizes)
    }

    /// Called while holding the storage write lock.
    fn write_value(&self, key: &str, path: &Path, value: &[u8]) -> Result<(), String> {
        let mut inventory = self.inventory().map_err(|error| error.to_string())?;
        inventory.remove(key);
        let total = inventory.into_values().fold(value.len() as u64, u64::saturating_add);
        if total > limits::DATA_DIR_BYTES {
            return Err(format!("storage is limited to {} MiB", limits::DATA_DIR_BYTES >> 20));
        }
        let temporary = self.dir.join(TEMP_NAME);
        // A crashed writer may leave its temporary file. It is never a key.
        match fs::remove_file(&temporary) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        let mut file = private_options().write(true).create_new(true).open(&temporary).map_err(|error| error.to_string())?;
        let written = file.write_all(value).and_then(|()| file.sync_data());
        drop(file);
        let result = written.and_then(|()| fs::rename(&temporary, path));
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result.map_err(|error| error.to_string())
    }
}

fn read_value(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.len() > limits::DATA_DIR_BYTES {
        return Err(io::Error::new(ErrorKind::InvalidData, "invalid storage value on disk"));
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limits::DATA_DIR_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limits::DATA_DIR_BYTES {
        return Err(io::Error::new(ErrorKind::InvalidData, "invalid storage value on disk"));
    }
    Ok(Some(bytes))
}

fn private_options() -> OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut options = OpenOptions::new();
        options.mode(0o600);
        options
    }
    #[cfg(not(unix))]
    OpenOptions::new()
}

fn hex(key: &str) -> String {
    key.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(name: &str) -> Option<String> {
    if name.is_empty() || name.len() > KEY_BYTES * 2 || !name.len().is_multiple_of(2) || !name.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..name.len()).step_by(2).map(|i| u8::from_str_radix(name.get(i..i + 2)?, 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("exthost-storage-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn storage(&self) -> Storage {
            Storage::open(self.0.to_str().unwrap())
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_value_is_kept_across_a_reopen_and_deleted_for_good() {
        let data = TestDir::new("persist");
        let store = data.storage();
        store.set("ünï/key", "değer ✓".as_bytes()).unwrap();
        store.set("other", b"2").unwrap();
        let reopened = data.storage();
        assert_eq!(reopened.get("ünï/key").as_deref(), Some("değer ✓".as_bytes()));
        assert_eq!(reopened.keys(), vec!["other".to_string(), "ünï/key".to_string()]);
        reopened.delete("other");
        assert_eq!(store.keys(), vec!["ünï/key".to_string()]);
        assert_eq!(store.get("other"), None);
    }

    #[test]
    fn the_store_stays_under_its_limit_across_open_handles() {
        let data = TestDir::new("cap");
        let first = data.storage();
        let second = data.storage();
        let limit = limits::DATA_DIR_BYTES as usize;
        first.set("big", &vec![1; limit - 10]).unwrap();
        second.set("small", &[2; 10]).unwrap();
        let refused = first.set("one-more", b"x").unwrap_err();
        assert_eq!(refused, "storage is limited to 50 MiB");
        assert_eq!(second.get("one-more"), None, "a refused value is not stored");
        assert!(second.compare_and_set("one-more", None, Some(b"x")).is_err());
        // Rewriting a key is measured without its old value.
        second.set("big", &vec![3; limit - 10]).unwrap();
        assert!(first.set("big", &vec![3; limit - 9]).is_err(), "one byte over, with the other key's 10 bytes");
        assert_eq!(first.get("big").map(|v| (v.len(), v[0])), Some((limit - 10, 3)));
        first.delete("small");
        assert!(second.compare_and_set("one-more", None, Some(b"x")).unwrap());
        assert_eq!(first.keys(), ["big", "one-more"]);
    }

    #[test]
    fn keys_are_bounded_and_stray_files_are_not_keys() {
        let data = TestDir::new("keys");
        let store = data.storage();
        assert!(store.set("", b"x").is_err(), "an empty key");
        assert!(store.set(&"k".repeat(KEY_BYTES + 1), b"x").is_err(), "a key too long for a file name");
        store.set(&"k".repeat(KEY_BYTES), b"x").unwrap();
        // A temporary file left by a crash, and a file that is not hex, are not keys.
        let dir = data.0.join("storage");
        fs::write(dir.join(".6b.tmp"), b"half").unwrap();
        fs::write(dir.join("not hex"), b"x").unwrap();
        fs::create_dir(dir.join(hex("directory"))).unwrap();
        assert_eq!(store.keys(), ["k".repeat(KEY_BYTES)]);
        assert_eq!(store.get("directory"), None);
    }

    #[test]
    fn compare_and_set_distinguishes_absence_empty_values_and_raw_bytes() {
        let data = TestDir::new("compare");
        let store = data.storage();
        assert!(store.compare_and_set("key", None, None).unwrap());
        assert!(store.compare_and_set("key", None, Some(&[])).unwrap());
        assert!(!store.compare_and_set("key", None, Some(b"stale")).unwrap());
        assert_eq!(store.get("key"), Some(Vec::new()));

        let bytes = [0xff, 0x00, 0x99];
        assert!(store.compare_and_set("key", Some(&[]), Some(&bytes)).unwrap());
        assert!(!store.compare_and_set("key", Some(&bytes[..2]), None).unwrap());
        assert_eq!(store.get("key"), Some(bytes.to_vec()));
        assert!(store.compare_and_set("key", Some(&bytes), None).unwrap());
        assert_eq!(store.get("key"), None);
    }

    #[test]
    fn a_writing_peer_times_out_as_busy_and_can_be_retried() {
        let data = TestDir::new("lock");
        let store = data.storage();
        store.set("key", b"old").unwrap();
        let lock = store.write_lock().unwrap();
        let err = store.compare_and_set("key", Some(b"old"), Some(b"new")).unwrap_err();
        assert!(err.contains("busy"));
        assert_eq!(store.get("key").as_deref(), Some(b"old".as_slice()));
        drop(lock);
        assert!(store.compare_and_set("key", Some(b"old"), Some(b"new")).unwrap());
    }

    #[test]
    fn a_crash_left_temporary_file_can_be_replaced() {
        let data = TestDir::new("crash");
        let store = data.storage();
        store.set("key", b"old").unwrap();
        fs::write(store.dir.join(TEMP_NAME), b"partial").unwrap();
        assert_eq!(store.keys(), ["key"]);
        assert!(store.compare_and_set("key", Some(b"old"), Some(b"new")).unwrap());
        assert_eq!(store.get("key").as_deref(), Some(b"new".as_slice()));
        assert!(!store.dir.join(TEMP_NAME).exists());
    }

    fn wait_for(path: &Path) {
        let start = Instant::now();
        while !path.is_file() {
            assert!(start.elapsed() < Duration::from_secs(10), "waiting for {}", path.display());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn compare_and_set_has_one_winner_across_processes() {
        let data = TestDir::new("race");
        let store = data.storage();
        store.set("shared", b"before").unwrap();
        let actors = ["first", "second"];
        let children = actors.map(|actor| {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "storage::tests::run_storage_contender"])
                .env("CODEYARD_STORAGE_TEST_DIR", &data.0)
                .env("CODEYARD_STORAGE_TEST_ACTOR", actor)
                .spawn()
                .unwrap()
        });
        for actor in actors {
            wait_for(&data.0.join(format!("{actor}.ready")));
        }
        fs::write(data.0.join("start"), b"").unwrap();
        for mut child in children {
            assert!(child.wait().unwrap().success());
        }
        let outcomes = actors.map(|actor| fs::read(data.0.join(format!("{actor}.result"))).unwrap());
        assert_ne!(outcomes[0], outcomes[1]);
        let winner = actors.iter().zip(outcomes).find(|(_, outcome)| outcome == b"1").unwrap().0;
        assert_eq!(store.get("shared").as_deref(), Some(winner.as_bytes()));
    }

    #[test]
    fn run_storage_contender() {
        let Ok(data) = std::env::var("CODEYARD_STORAGE_TEST_DIR") else { return };
        let actor = std::env::var("CODEYARD_STORAGE_TEST_ACTOR").unwrap();
        let dir = Path::new(&data);
        let store = Storage::open(&data);
        let before = store.get("shared").unwrap();
        assert_eq!(before, b"before");
        fs::write(dir.join(format!("{actor}.ready")), b"").unwrap();
        wait_for(&dir.join("start"));
        let won = store.compare_and_set("shared", Some(&before), Some(actor.as_bytes())).unwrap();
        fs::write(dir.join(format!("{actor}.result")), if won { b"1" } else { b"0" }).unwrap();
    }
}
