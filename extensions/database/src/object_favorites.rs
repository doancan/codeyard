//! Persistent catalog object shortcuts scoped to a saved connection or SQLite file.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::num::NonZeroU64;

use codeyard_extension::prelude::{Context, Error, Result};
use serde::{Deserialize, Serialize};

use crate::driver::{Object, Source};
use crate::profiles;
use crate::saved_file_scope::FileScope;

const SQLITE_KEY: &str = "sqlite-object-favorites";
const CATALOG_VERSION: u8 = 1;
const CATALOG_BYTES: usize = 2 * 1024 * 1024;
const ATTEMPTS: usize = 8;
const MAX_FAVORITES: usize = 64;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct ServerLibrary(BTreeMap<String, Vec<Object>>);

impl ServerLibrary {
    pub(crate) fn get(&self, profile_id: u64) -> &[Object] {
        self.0.get(&profile_id.to_string()).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn set(&mut self, profile_id: u64, favorites: Vec<Object>) {
        if favorites.is_empty() {
            self.forget_profile(profile_id);
        } else {
            self.0.insert(profile_id.to_string(), favorites);
        }
    }

    pub(crate) fn forget_profile(&mut self, profile_id: u64) {
        self.0.remove(&profile_id.to_string());
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<()> {
        for (id, favorites) in &self.0 {
            if !id.parse::<NonZeroU64>().is_ok_and(|number| number.to_string() == *id) || favorites.is_empty() {
                return Err(invalid_catalog());
            }
            validate(favorites)?;
        }
        serialize_bounded(self).map(|_| ())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SqliteCatalog {
    version: u8,
    files: Vec<StoredFavorites>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredFavorites {
    root: String,
    uri: String,
    host_id: Option<String>,
    favorites: Vec<Object>,
}

impl StoredFavorites {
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
            return Err(Error::Invalid("Saved SQLite favorites use an unsupported format.".into()));
        }
        let mut scopes = HashSet::new();
        for entry in &catalog.files {
            let scope = entry.scope();
            scope.validate()?;
            if entry.favorites.is_empty() || !scopes.insert((scope.root, scope.uri, scope.host_id)) {
                return Err(invalid_catalog());
            }
            validate(&entry.favorites)?;
        }
        Ok(catalog)
    }

    fn set(&mut self, scope: FileScope<'_>, index: Option<usize>, favorites: Vec<Object>) {
        match (index, favorites.is_empty()) {
            (Some(index), true) => {
                self.files.remove(index);
            }
            (Some(index), false) => self.files[index].favorites = favorites,
            (None, false) => {
                self.files.push(StoredFavorites { root: scope.root.into(), uri: scope.uri.into(), host_id: scope.host_id.map(str::to_owned), favorites })
            }
            (None, true) => {}
        }
    }
}

pub(crate) fn available(ctx: &Context, source: &Source) -> bool {
    matches!(source, Source::Server(_)) || FileScope::from_source(ctx, source).is_some()
}

pub(crate) fn read(ctx: &Context, source: &Source) -> Result<Vec<Object>> {
    match source {
        Source::Server(profile) => profiles::read_object_favorites(ctx, profile),
        Source::File { .. } => {
            let scope = current_scope(ctx, source)?;
            let catalog = SqliteCatalog::decode(ctx.storage().get(SQLITE_KEY).as_deref())?;
            Ok(catalog.files.into_iter().find(|entry| entry.scope() == scope).map_or_else(Vec::new, |entry| entry.favorites))
        }
    }
}

pub(crate) fn add(ctx: &Context, source: &Source, object: &Object) -> Result<()> {
    update(ctx, source, |favorites| {
        if !favorites.contains(object) {
            favorites.push(object.clone());
            validate(favorites)?;
            favorites.sort();
        }
        Ok(())
    })
}

pub(crate) fn remove(ctx: &Context, source: &Source, object: &Object) -> Result<()> {
    update(ctx, source, |favorites| {
        favorites.retain(|favorite| favorite != object);
        Ok(())
    })
}

fn update(ctx: &Context, source: &Source, mut change: impl FnMut(&mut Vec<Object>) -> Result<()>) -> Result<()> {
    let scope = match source {
        Source::Server(profile) => return profiles::update_object_favorites(ctx, profile, change),
        Source::File { .. } => current_scope(ctx, source)?,
    };
    let storage = ctx.storage();
    for _ in 0..ATTEMPTS {
        scope.check_current(ctx)?;
        let bytes = storage.get(SQLITE_KEY);
        let mut catalog = SqliteCatalog::decode(bytes.as_deref())?;
        let index = catalog.files.iter().position(|entry| entry.scope() == scope);
        let current = index.map_or(&[][..], |index| catalog.files[index].favorites.as_slice());
        let mut favorites = current.to_vec();
        change(&mut favorites)?;
        if favorites == current {
            return Ok(());
        }
        catalog.set(scope, index, favorites);
        let replacement = if catalog.files.is_empty() { None } else { Some(serialize_bounded(&catalog)?) };
        scope.check_current(ctx)?;
        if storage.compare_and_set(SQLITE_KEY, bytes.as_deref(), replacement.as_deref())? {
            return Ok(());
        }
    }
    Err(Error::Invalid("Saved SQLite favorites changed in another window. Try again.".into()))
}

pub(crate) fn validate(favorites: &[Object]) -> Result<()> {
    if favorites.len() > MAX_FAVORITES {
        return Err(Error::Invalid(format!("A connection can keep up to {MAX_FAVORITES} object favorites.")));
    }
    let mut identities = BTreeSet::new();
    for object in favorites {
        if object.name.is_empty()
            || object.name.contains('\0')
            || object.schema.contains('\0')
            || !matches!(object.kind.as_str(), "table" | "view" | "materialized view" | "foreign table")
            || !identities.insert(object)
        {
            return Err(invalid_catalog());
        }
    }
    Ok(())
}

fn current_scope<'a>(ctx: &Context, source: &'a Source) -> Result<FileScope<'a>> {
    FileScope::from_source(ctx, source).ok_or_else(|| Error::Invalid("Favorites require a trusted SQLite workspace with a known host identity.".into()))
}

fn invalid_catalog() -> Error {
    Error::Invalid("Saved object favorites contain an invalid catalog entry.".into())
}

fn storage_full() -> Error {
    Error::Invalid("The saved object favorites catalog is full. Remove some favorites and try again.".into())
}

fn serialize_bounded(value: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value).map_err(|_| invalid_catalog())?;
    if bytes.len() > CATALOG_BYTES {
        return Err(storage_full());
    }
    Ok(bytes)
}
