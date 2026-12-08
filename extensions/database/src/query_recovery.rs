//! Opt-in recovery of editable SQL drafts, scoped to the connection.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::num::NonZeroU64;
use std::time::SystemTime;

use codeyard_extension::prelude::{Context, Error, Result};
use serde::{Deserialize, Serialize};

use crate::driver::Source;
use crate::profiles;
use crate::query_tabs::DraftSnapshot;
use crate::saved_file_scope::FileScope;

const SQLITE_KEY: &str = "sqlite-query-draft-recovery";
const CATALOG_VERSION: u8 = 1;
const CATALOG_BYTES: usize = 2 * 1024 * 1024;
const ATTEMPTS: usize = 8;

#[derive(Clone, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Recovery {
    revision: NonZeroU64,
    pub(crate) snapshot: DraftSnapshot,
}

impl fmt::Debug for Recovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recovery").field("revision", &self.revision).finish_non_exhaustive()
    }
}

impl Recovery {
    pub(crate) fn new(snapshot: DraftSnapshot, previous: Option<&Self>) -> Self {
        let random = RandomState::new();
        let now = SystemTime::now();
        let mut counter = 0u64;
        loop {
            if let Some(revision) = NonZeroU64::new(random.hash_one((now, counter)))
                && previous.is_none_or(|previous| previous.revision != revision)
            {
                return Self { revision, snapshot };
            }
            counter = counter.wrapping_add(1);
        }
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct ServerLibrary(BTreeMap<String, Recovery>);

impl ServerLibrary {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn get(&self, profile_id: u64) -> Option<&Recovery> {
        self.0.get(&profile_id.to_string())
    }

    pub(crate) fn set(&mut self, profile_id: u64, recovery: Option<Recovery>) {
        if let Some(recovery) = recovery {
            self.0.insert(profile_id.to_string(), recovery);
        } else {
            self.forget_profile(profile_id);
        }
    }

    pub(crate) fn forget_profile(&mut self, profile_id: u64) {
        self.0.remove(&profile_id.to_string());
    }

    pub(crate) fn validate(&self) -> Result<()> {
        for (id, recovery) in &self.0 {
            if !id.parse::<NonZeroU64>().is_ok_and(|number| number.to_string() == *id) {
                return Err(invalid_catalog());
            }
            recovery.snapshot.validate()?;
        }
        serialize_bounded(self).map(|_| ())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SqliteCatalog {
    version: u8,
    files: Vec<StoredRecovery>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredRecovery {
    root: String,
    uri: String,
    host_id: Option<String>,
    recovery: Recovery,
}

impl StoredRecovery {
    fn scope(&self) -> FileScope<'_> {
        FileScope { root: &self.root, uri: &self.uri, host_id: self.host_id.as_deref() }
    }
}

impl SqliteCatalog {
    fn decode(bytes: Option<&[u8]>) -> Result<Self> {
        let Some(bytes) = bytes else { return Ok(Self { version: CATALOG_VERSION, files: Vec::new() }) };
        if bytes.len() > CATALOG_BYTES {
            return Err(storage_full());
        }
        let catalog: Self = serde_json::from_slice(bytes).map_err(|_| invalid_catalog())?;
        if catalog.version != CATALOG_VERSION {
            return Err(Error::Invalid("Saved SQLite drafts use an unsupported format.".into()));
        }
        let mut scopes = HashSet::new();
        for entry in &catalog.files {
            let scope = entry.scope();
            scope.validate()?;
            entry.recovery.snapshot.validate()?;
            if !scopes.insert((scope.root, scope.uri, scope.host_id)) {
                return Err(invalid_catalog());
            }
        }
        Ok(catalog)
    }

    fn replace(ctx: &Context, scope: FileScope<'_>, expected: Option<&Recovery>, replacement: Option<&Recovery>) -> Result<bool> {
        let storage = ctx.storage();
        for _ in 0..ATTEMPTS {
            scope.check_current(ctx)?;
            let bytes = storage.get(SQLITE_KEY);
            let mut catalog = Self::decode(bytes.as_deref())?;
            let index = catalog.files.iter().position(|entry| entry.scope() == scope);
            let current = index.map(|index| &catalog.files[index].recovery);
            if current != expected {
                return Ok(false);
            }
            if current == replacement {
                return Ok(true);
            }
            match (index, replacement) {
                (Some(index), Some(recovery)) => catalog.files[index].recovery = recovery.clone(),
                (Some(index), None) => {
                    catalog.files.remove(index);
                }
                (None, Some(recovery)) => catalog.files.push(StoredRecovery {
                    root: scope.root.into(),
                    uri: scope.uri.into(),
                    host_id: scope.host_id.map(str::to_owned),
                    recovery: recovery.clone(),
                }),
                (None, None) => return Ok(true),
            }
            let replacement = if catalog.files.is_empty() { None } else { Some(serialize_bounded(&catalog)?) };
            scope.check_current(ctx)?;
            if storage.compare_and_set(SQLITE_KEY, bytes.as_deref(), replacement.as_deref())? {
                return Ok(true);
            }
        }
        Err(Error::Invalid("Saved SQLite drafts changed in another window. Try again.".into()))
    }
}

pub(crate) fn available(ctx: &Context, source: &Source) -> bool {
    matches!(source, Source::Server(_)) || FileScope::from_source(ctx, source).is_some()
}

pub(crate) fn read(ctx: &Context, source: &Source) -> Result<Option<Recovery>> {
    match source {
        Source::Server(profile) => profiles::read_query_recovery(ctx, profile),
        Source::File { .. } => {
            let scope = current_scope(ctx, source)?;
            let catalog = SqliteCatalog::decode(ctx.storage().get(SQLITE_KEY).as_deref())?;
            Ok(catalog.files.into_iter().find(|entry| entry.scope() == scope).map(|entry| entry.recovery))
        }
    }
}

pub(crate) fn replace(ctx: &Context, source: &Source, expected: Option<&Recovery>, replacement: Option<&Recovery>) -> Result<bool> {
    if let Some(recovery) = replacement {
        recovery.snapshot.validate()?;
    }
    match source {
        Source::Server(profile) => profiles::replace_query_recovery(ctx, profile, expected, replacement),
        Source::File { .. } => SqliteCatalog::replace(ctx, current_scope(ctx, source)?, expected, replacement),
    }
}

fn current_scope<'a>(ctx: &Context, source: &'a Source) -> Result<FileScope<'a>> {
    FileScope::from_source(ctx, source).ok_or_else(|| Error::Invalid("Draft recovery requires the SQLite file's original workspace folder and host.".into()))
}

fn serialize_bounded(value: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > CATALOG_BYTES { Err(storage_full()) } else { Ok(bytes) }
}

fn invalid_catalog() -> Error {
    Error::Invalid("The saved SQL drafts are invalid.".into())
}

fn storage_full() -> Error {
    Error::Invalid("Draft recovery storage is full. Turn off recovery for an unused connection to clear its saved drafts.".into())
}
