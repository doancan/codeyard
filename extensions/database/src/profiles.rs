use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use codeyard_extension::prelude::*;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::connection_template::Template;
use crate::driver::{self, ClientIdentity, Credential, Engine, MAX_CREDENTIAL_PARTS, Object, Profile};
use crate::object_favorites::ServerLibrary as FavoritesLibrary;
use crate::query_history::{History, ServerLibrary};
use crate::query_library::Library;
use crate::query_recovery::{Recovery, ServerLibrary as RecoveryLibrary};
use crate::table_views;

const PROFILES: &str = "saved-profiles";
const MAX_PROFILES: usize = 100;
const MAX_CA_BYTES: u64 = 32 * 1024;
const MAX_CLIENT_KEY_BYTES: u64 = 16 * 1024;
const CATALOG_VERSION: u8 = 1;
const QUERY_CATALOG_VERSION: u8 = 2;
const TABLE_VIEWS_CATALOG_VERSION: u8 = 3;
const CLIENT_CERTIFICATE_CATALOG_VERSION: u8 = 4;
const COLUMN_LAYOUT_CATALOG_VERSION: u8 = 5;
const QUERY_HISTORY_CATALOG_VERSION: u8 = 6;
const QUERY_RECOVERY_CATALOG_VERSION: u8 = 7;
const OBJECT_FAVORITES_CATALOG_VERSION: u8 = 8;
const ORGANIZATION_CATALOG_VERSION: u8 = 9;
const MAX_GROUP_CHARS: usize = 60;
const CATALOG_ATTEMPTS: usize = 8;
// A reservation survives a restart. During a keychain prompt, another window must leave it alone.
const RESERVATION_SECONDS: u64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Environment {
    Development,
    Staging,
    Production,
    #[default]
    Unclassified,
}

impl Environment {
    const OPTIONS: [Self; 4] = [Self::Development, Self::Staging, Self::Production, Self::Unclassified];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Development => "Development",
            Self::Staging => "Staging",
            Self::Production => "Production",
            Self::Unclassified => "Unclassified",
        }
    }

    const fn supports_reviewed_writes(self) -> bool {
        matches!(self, Self::Development | Self::Staging)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Access {
    #[default]
    ReadOnly,
    ReviewWrites,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Organization {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct OrganizedProfile {
    pub profile: Profile,
    pub organization: Organization,
}

impl OrganizedProfile {
    pub(crate) fn picker_label(&self) -> String {
        let mut label = String::new();
        if self.organization.pinned {
            label.push_str("Pinned · ");
        }
        if let Some(group) = &self.organization.group {
            label.push_str(group);
            label.push_str(" · ");
        }
        label.push_str(&self.profile.label_for_picker());
        label
    }
}

impl Profile {
    pub(crate) fn allows_writes(&self) -> bool {
        self.environment.supports_reviewed_writes() && self.access == Access::ReviewWrites
    }

    pub(crate) fn uses_loopback_plaintext(&self) -> bool {
        self.local_plaintext
            && !self.client_certificate
            && matches!(self.environment, Environment::Development | Environment::Unclassified)
            && self.ca_certificate_pem.is_none()
            && is_numeric_loopback(&self.host)
    }

    fn label_for_picker(&self) -> String {
        // The picker searches labels. Expose the environment directly for easy filtering.
        format!("{} · {}", self.environment.label(), self.name)
    }

    fn endpoint_changed(&self, other: &Self) -> bool {
        (self.engine, &self.host, self.port, &self.database, &self.user) != (other.engine, &other.host, other.port, &other.database, &other.user)
    }
}

/// The catalog commits metadata and credential cleanup work in the same storage write.
#[derive(Debug, Deserialize, Serialize)]
struct Catalog {
    version: u8,
    profiles: Vec<Profile>,
    #[serde(default)]
    retired: Vec<RetiredCredential>,
    #[serde(default, skip_serializing_if = "Library::is_default")]
    queries: Library,
    #[serde(default, skip_serializing_if = "table_views::Library::is_default")]
    table_views: table_views::Library,
    #[serde(default, skip_serializing_if = "ServerLibrary::is_empty")]
    query_history: ServerLibrary,
    #[serde(default, skip_serializing_if = "RecoveryLibrary::is_empty")]
    query_recovery: RecoveryLibrary,
    #[serde(default, skip_serializing_if = "FavoritesLibrary::is_empty")]
    object_favorites: FavoritesLibrary,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    organization: BTreeMap<String, Organization>,
}

#[derive(Debug, Deserialize, Serialize)]
struct RetiredCredential {
    key: String,
    retry_after: u64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredCatalog {
    Versioned(Catalog),
    Legacy(Vec<Profile>),
}

impl Catalog {
    fn load(ctx: &Context) -> Result<Self> {
        Self::decode(ctx.storage().get(PROFILES).as_deref())
    }

    fn decode(bytes: Option<&[u8]>) -> Result<Self> {
        let catalog = match bytes.map(serde_json::from_slice).transpose()? {
            Some(StoredCatalog::Versioned(catalog)) if (CATALOG_VERSION..=ORGANIZATION_CATALOG_VERSION).contains(&catalog.version) => catalog,
            Some(StoredCatalog::Versioned(_)) => return Err(Error::Invalid("Saved connections use a newer catalog format.".into())),
            Some(StoredCatalog::Legacy(profiles)) => Self::new(profiles),
            None => Self::new(Vec::new()),
        };
        if catalog.version < CLIENT_CERTIFICATE_CATALOG_VERSION && catalog.profiles.iter().any(|profile| profile.client_certificate) {
            return Err(Error::Invalid("The saved client certificate requires a newer profile catalog format.".into()));
        }
        if catalog.version < COLUMN_LAYOUT_CATALOG_VERSION && catalog.table_views.has_column_layouts() {
            return Err(Error::Invalid("The saved column layout requires a newer profile catalog format.".into()));
        }
        if catalog.version < QUERY_HISTORY_CATALOG_VERSION && !catalog.query_history.is_empty() {
            return Err(Error::Invalid("Persistent SQL history requires a newer profile catalog format.".into()));
        }
        if catalog.version < QUERY_RECOVERY_CATALOG_VERSION && !catalog.query_recovery.is_empty() {
            return Err(Error::Invalid("SQL draft recovery requires a newer profile catalog format.".into()));
        }
        if catalog.version < OBJECT_FAVORITES_CATALOG_VERSION && !catalog.object_favorites.is_empty() {
            return Err(Error::Invalid("Object favorites require a newer profile catalog format.".into()));
        }
        if catalog.version < ORGANIZATION_CATALOG_VERSION && !catalog.organization.is_empty() {
            return Err(Error::Invalid("Connection organization requires a newer profile catalog format.".into()));
        }
        catalog.table_views.validate_column_layouts()?;
        catalog.query_history.validate()?;
        catalog.query_recovery.validate()?;
        catalog.object_favorites.validate()?;
        catalog.validate_organization()?;
        if catalog
            .profiles
            .iter()
            .any(|profile| profile.client_certificate != (profile.credential_chunks > 0) || profile.credential_chunks > MAX_CREDENTIAL_PARTS)
        {
            return Err(Error::Invalid("A saved connection has invalid credential metadata.".into()));
        }
        Ok(catalog)
    }

    fn new(profiles: Vec<Profile>) -> Self {
        Self {
            version: CATALOG_VERSION,
            profiles,
            retired: Vec::new(),
            queries: Library::default(),
            table_views: table_views::Library::default(),
            query_history: ServerLibrary::default(),
            query_recovery: RecoveryLibrary::default(),
            object_favorites: FavoritesLibrary::default(),
            organization: BTreeMap::new(),
        }
    }

    fn validate_organization(&self) -> Result<()> {
        let mut groups = HashMap::new();
        for (key, organization) in &self.organization {
            let valid_profile = key.parse::<u64>().is_ok_and(|id| id.to_string() == *key && self.profiles.iter().any(|profile| profile.id == id));
            if !valid_profile || organization == &Organization::default() {
                return Err(invalid_organization());
            }
            if let Some(group) = &organization.group
                && (validate_group(group)? != group || groups.insert(group.to_lowercase(), group).is_some_and(|previous| previous != group))
            {
                return Err(invalid_organization());
            }
        }
        Ok(())
    }

    fn canonical_group(&self, group: &str) -> Option<&str> {
        let folded = group.to_lowercase();
        self.organization.values().filter_map(|entry| entry.group.as_deref()).find(|existing| existing.to_lowercase() == folded)
    }

    fn store_organization(&mut self, key: String, organization: Organization) {
        if organization == Organization::default() {
            self.organization.remove(&key);
        } else {
            self.organization.insert(key, organization);
        }
        self.version = self.version.max(ORGANIZATION_CATALOG_VERSION);
    }

    fn check_selected_groups(&self, selected: &[OrganizedProfile]) -> Result<HashSet<String>> {
        let mut keys = HashSet::with_capacity(selected.len());
        for entry in selected {
            self.require_current(&entry.profile)?;
            let key = entry.profile.id.to_string();
            let group = self.organization.get(&key).and_then(|organization| organization.group.as_ref());
            if group != entry.organization.group.as_ref() || !keys.insert(key) {
                return Err(group_membership_changed());
            }
        }
        Ok(keys)
    }

    fn check_group_members(&self, members: &[OrganizedProfile], group: &str) -> Result<HashSet<String>> {
        let keys = self.check_selected_groups(members)?;
        let current_count = self.organization.values().filter(|entry| entry.group.as_deref() == Some(group)).count();
        if keys.is_empty() || keys.len() != current_count || members.iter().any(|entry| entry.organization.group.as_deref() != Some(group)) {
            return Err(group_membership_changed());
        }
        Ok(keys)
    }

    fn set_groups(&mut self, keys: HashSet<String>, group: Option<&str>) -> bool {
        let mut changed = false;
        for key in keys {
            let mut organization = self.organization.get(&key).cloned().unwrap_or_default();
            if organization.group.as_deref() != group {
                organization.group = group.map(str::to_owned);
                self.store_organization(key, organization);
                changed = true;
            }
        }
        changed
    }

    /// Revalidate the operation against newer bytes after a concurrent window writes the catalog.
    fn update<T>(ctx: &Context, mut change: impl FnMut(&mut Self) -> Result<T>) -> Result<T> {
        Self::update_if_changed(ctx, |catalog| change(catalog).map(|result| (result, true)))
    }

    fn update_if_changed<T>(ctx: &Context, mut change: impl FnMut(&mut Self) -> Result<(T, bool)>) -> Result<T> {
        let storage = ctx.storage();
        for _ in 0..CATALOG_ATTEMPTS {
            let expected = storage.get(PROFILES);
            let mut catalog = Self::decode(expected.as_deref())?;
            let (result, changed) = change(&mut catalog)?;
            if !changed {
                return Ok(result);
            }
            let replacement = serde_json::to_vec(&catalog)?;
            if storage.compare_and_set(PROFILES, expected.as_deref(), Some(&replacement))? {
                return Ok(result);
            }
        }
        Err(Error::Invalid("Saved connections changed in another window. Reopen the profile and try again.".into()))
    }

    fn require_current(&self, profile: &Profile) -> Result<usize> {
        self.profiles
            .iter()
            .position(|existing| existing == profile)
            .ok_or_else(|| Error::Invalid("This connection profile changed or was removed. Reopen it from Saved connections.".into()))
    }

    fn require_profile_id(&self, profile_id: u64) -> Result<()> {
        if self.profiles.iter().any(|profile| profile.id == profile_id) {
            return Ok(());
        }
        Err(Error::Invalid("This connection profile was removed. Reopen Saved connections.".into()))
    }

    fn require_addition(&self, source: Option<&Profile>) -> Result<()> {
        if let Some(source) = source {
            self.require_current(source)?;
        }
        if self.profiles.len() >= MAX_PROFILES {
            return Err(Error::Invalid("Remove an unused profile before adding another.".into()));
        }
        Ok(())
    }

    fn require_reviewed_endpoint(&self, profile_id: u64, review: Option<EndpointReview<'_>>) -> Result<()> {
        if review.map(|review| review.views) != Some(self.table_views.revisions(profile_id).as_slice()) {
            return Err(Error::Invalid("Saved table views changed in another window. Reopen the profile and review the server change again.".into()));
        }
        if review.and_then(|review| review.history) != self.query_history.get(profile_id) {
            return Err(Error::Invalid("Persistent SQL history changed in another window. Reopen the profile and review the server change again.".into()));
        }
        if review.and_then(|review| review.recovery) != self.query_recovery.get(profile_id) {
            return Err(Error::Invalid("SQL draft recovery changed in another window. Reopen the profile and review the server change again.".into()));
        }
        if review.map(|review| review.favorites) != Some(self.object_favorites.get(profile_id)) {
            return Err(Error::Invalid("Object favorites changed in another window. Reopen the profile and review the server change again.".into()));
        }
        Ok(())
    }

    fn retire(&mut self, key: String) {
        match self.retired.iter_mut().find(|pending| pending.key == key) {
            Some(pending) => pending.retry_after = 0,
            None => self.retired.push(RetiredCredential { key, retry_after: 0 }),
        }
    }

    fn retire_credential(&mut self, profile: &Profile) {
        for key in profile.credential_keys() {
            self.retire(key);
        }
    }

    fn live_credential_keys(&self) -> HashSet<String> {
        self.profiles.iter().flat_map(Profile::credential_keys).collect()
    }
}

pub(crate) fn saved(ctx: &Context) -> Result<Vec<Profile>> {
    let mut profiles = Catalog::load(ctx)?.profiles;
    profiles.sort_by(|left, right| profile_order(left).cmp(&profile_order(right)));
    Ok(profiles)
}

fn profile_order(profile: &Profile) -> (Environment, &str, u64) {
    (profile.environment, &profile.name, profile.id)
}

pub(crate) fn organized(ctx: &Context) -> Result<Vec<OrganizedProfile>> {
    let Catalog { profiles, mut organization, .. } = Catalog::load(ctx)?;
    let mut entries: Vec<_> = profiles
        .into_iter()
        .map(|profile| OrganizedProfile { organization: organization.remove(&profile.id.to_string()).unwrap_or_default(), profile })
        .collect();
    entries.sort_by(|left, right| (!left.organization.pinned, profile_order(&left.profile)).cmp(&(!right.organization.pinned, profile_order(&right.profile))));
    Ok(entries)
}

pub(crate) fn organize_profile(ctx: &Context, profile: &Profile, mut change: impl FnMut(&mut Organization) -> Result<()>) -> Result<()> {
    Catalog::update_if_changed(ctx, |catalog| {
        catalog.require_current(profile)?;
        let key = profile.id.to_string();
        let current = catalog.organization.get(&key).cloned().unwrap_or_default();
        let mut next = current.clone();
        change(&mut next)?;
        if let Some(group) = &next.group {
            let group = validate_group(group)?;
            next.group = Some(catalog.canonical_group(group).unwrap_or(group).into());
        }
        if next == current {
            return Ok(((), false));
        }
        catalog.store_organization(key, next);
        Ok(((), true))
    })
}

pub(crate) fn move_profiles_to_group(ctx: &Context, selected: &[OrganizedProfile], destination: &str) -> Result<()> {
    let destination = validate_group(destination)?;
    Catalog::update_if_changed(ctx, |catalog| {
        let keys = catalog.check_selected_groups(selected)?;
        let group = catalog.canonical_group(destination).unwrap_or(destination).to_owned();
        Ok(((), catalog.set_groups(keys, Some(&group))))
    })
}

pub(crate) fn rename_profile_group(ctx: &Context, members: &[OrganizedProfile], old: &str, new: &str) -> Result<()> {
    let old = validate_group(old)?;
    let new = validate_group(new)?;
    Catalog::update_if_changed(ctx, |catalog| {
        let keys = catalog.check_group_members(members, old)?;
        if catalog.canonical_group(new).is_some_and(|existing| existing != old) {
            return Err(Error::Invalid("A connection group already uses that name.".into()));
        }
        Ok(((), catalog.set_groups(keys, Some(new))))
    })
}

pub(crate) fn clear_profile_group(ctx: &Context, members: &[OrganizedProfile], group: &str) -> Result<()> {
    let group = validate_group(group)?;
    Catalog::update_if_changed(ctx, |catalog| {
        let keys = catalog.check_group_members(members, group)?;
        Ok(((), catalog.set_groups(keys, None)))
    })
}

fn group_membership_changed() -> Error {
    Error::Invalid("Connection groups changed in another window. Reopen Manage connection groups and try again.".into())
}

fn invalid_organization() -> Error {
    Error::Invalid("Saved connections contain invalid organization settings.".into())
}

fn validate_group(group: &str) -> Result<&str> {
    let trimmed = group.trim_matches(' ');
    let unsafe_character = |ch: char| {
        ch.is_control()
            || (ch != ' ' && ch.is_whitespace())
            || matches!(
                ch,
                '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}'
                    | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
                    | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}' | '\u{e0000}'..='\u{e0fff}'
            )
    };
    if trimmed.is_empty() || trimmed.chars().count() > MAX_GROUP_CHARS || group.chars().any(unsafe_character) {
        return Err(Error::Invalid(format!("Enter a group name of 1–{MAX_GROUP_CHARS} visible characters.")));
    }
    Ok(trimmed)
}

/// Refuse a stale connection before consulting its credential or applying a staged operation.
pub(crate) fn ensure_current(ctx: &Context, profile: &Profile) -> Result<()> {
    Catalog::load(ctx)?.require_current(profile).map(|_| ())
}

pub(crate) fn read_queries(ctx: &Context, profile_id: u64) -> Result<Library> {
    let catalog = Catalog::load(ctx)?;
    catalog.require_profile_id(profile_id)?;
    Ok(catalog.queries)
}

pub(crate) fn update_queries<T>(ctx: &Context, profile_id: u64, mut change: impl FnMut(&mut Library) -> Result<T>) -> Result<T> {
    Catalog::update(ctx, |catalog| {
        catalog.require_profile_id(profile_id)?;
        let result = change(&mut catalog.queries)?;
        // Older extension versions must refuse to overwrite a catalog containing saved queries.
        catalog.version = catalog.version.max(QUERY_CATALOG_VERSION);
        Ok(result)
    })
}

pub(crate) fn read_table_views(ctx: &Context, profile: &Profile) -> Result<table_views::Library> {
    let catalog = Catalog::load(ctx)?;
    catalog.require_current(profile)?;
    Ok(catalog.table_views)
}

pub(crate) fn update_table_views<T>(ctx: &Context, profile: &Profile, mut change: impl FnMut(&mut table_views::Library) -> Result<T>) -> Result<T> {
    Catalog::update(ctx, |catalog| {
        catalog.require_current(profile)?;
        let result = change(&mut catalog.table_views)?;
        let version = if catalog.table_views.has_column_layouts() { COLUMN_LAYOUT_CATALOG_VERSION } else { TABLE_VIEWS_CATALOG_VERSION };
        catalog.version = catalog.version.max(version);
        Ok(result)
    })
}

pub(crate) fn read_query_history(ctx: &Context, profile: &Profile) -> Result<History> {
    let catalog = Catalog::load(ctx)?;
    catalog.require_current(profile)?;
    Ok(catalog.query_history.get(profile.id).cloned().unwrap_or_default())
}

pub(crate) fn update_query_history<T>(ctx: &Context, profile: &Profile, mut change: impl FnMut(&mut History) -> Result<T>) -> Result<T> {
    Catalog::update_if_changed(ctx, |catalog| {
        catalog.require_current(profile)?;
        let current = catalog.query_history.get(profile.id);
        let mut next = current.cloned().unwrap_or_default();
        let result = change(&mut next)?;
        let changed = match current {
            Some(current) => current != &next,
            None => next != History::default(),
        };
        if changed {
            catalog.query_history.set(profile.id, next);
            catalog.query_history.validate()?;
            if !catalog.query_history.is_empty() {
                catalog.version = catalog.version.max(QUERY_HISTORY_CATALOG_VERSION);
            }
        }
        Ok((result, changed))
    })
}

pub(crate) fn read_query_recovery(ctx: &Context, profile: &Profile) -> Result<Option<Recovery>> {
    let catalog = Catalog::load(ctx)?;
    catalog.require_current(profile)?;
    Ok(catalog.query_recovery.get(profile.id).cloned())
}

pub(crate) fn replace_query_recovery(ctx: &Context, profile: &Profile, expected: Option<&Recovery>, new: Option<&Recovery>) -> Result<bool> {
    Catalog::update_if_changed(ctx, |catalog| {
        catalog.require_current(profile)?;
        let current = catalog.query_recovery.get(profile.id);
        if current != expected {
            return Ok((false, false));
        }
        if current == new {
            return Ok((true, false));
        }
        catalog.query_recovery.set(profile.id, new.cloned());
        catalog.query_recovery.validate()?;
        if new.is_some() {
            catalog.version = catalog.version.max(QUERY_RECOVERY_CATALOG_VERSION);
        }
        Ok((true, true))
    })
}

pub(crate) fn read_object_favorites(ctx: &Context, profile: &Profile) -> Result<Vec<Object>> {
    let catalog = Catalog::load(ctx)?;
    catalog.require_current(profile)?;
    Ok(catalog.object_favorites.get(profile.id).to_vec())
}

pub(crate) fn update_object_favorites<T>(ctx: &Context, profile: &Profile, mut change: impl FnMut(&mut Vec<Object>) -> Result<T>) -> Result<T> {
    Catalog::update_if_changed(ctx, |catalog| {
        catalog.require_current(profile)?;
        let current = catalog.object_favorites.get(profile.id);
        let mut next = current.to_vec();
        let result = change(&mut next)?;
        if current == next {
            return Ok((result, false));
        }
        if !next.is_empty() {
            catalog.version = catalog.version.max(OBJECT_FAVORITES_CATALOG_VERSION);
        }
        catalog.object_favorites.set(profile.id, next);
        catalog.object_favorites.validate()?;
        Ok((result, true))
    })
}

pub(crate) async fn pick(ctx: &Context, title: &str) -> Result<Option<Profile>> {
    pick_organized(ctx, title, organized(ctx)?).await
}

pub(crate) async fn pick_organized(ctx: &Context, title: &str, entries: Vec<OrganizedProfile>) -> Result<Option<Profile>> {
    if entries.is_empty() {
        return Ok(None);
    }
    let has_groups = entries.iter().any(|entry| entry.organization.group.is_some());
    let placeholder = if has_groups { "Search names, groups, or environments" } else { "Search names or environments" };
    let items = entries.iter().map(|entry| PickItem { label: entry.picker_label(), detail: Some(entry.profile.detail()), picked: false });
    let options = PickOptions { title: Some(title.into()), placeholder: Some(placeholder.into()), ..Default::default() };
    let choice = ctx.quick_pick(items, options).await?;
    Ok(choice.and_then(|index| entries.into_iter().nth(index)).map(|entry| entry.profile))
}

pub(crate) async fn add(ctx: &Context) -> Result<Option<Profile>> {
    cleanup_credentials(ctx).await;
    let options = PickOptions { title: Some("Database engine".into()), ..Default::default() };
    let engine = match ctx.quick_pick(["PostgreSQL", "MySQL"], options).await? {
        Some(0) => Engine::Postgres,
        Some(1) => Engine::Mysql,
        _ => return Ok(None),
    };
    let Some(mut profile) = prompt_endpoint(ctx, engine, None).await? else {
        return Ok(None);
    };
    let Some(name) = prompt_name(ctx, &profile.name).await? else { return Ok(None) };
    profile.name = name;
    let Some(environment) = choose_environment(ctx, profile.environment).await? else {
        return Ok(None);
    };
    set_environment(&mut profile, environment);
    let Some(mode) = choose_transport(ctx, &profile, TransportPolicy::New).await? else { return Ok(None) };
    if !apply_transport(ctx, &mut profile, mode).await? {
        return Ok(None);
    }
    let Some(credential) = prompt_new_credential(ctx, &profile).await? else { return Ok(None) };
    persist_credential(ctx, profile, CredentialChange::New { source: None }, &credential).await.map(Some)
}

pub(crate) async fn duplicate(ctx: &Context) -> Result<Option<Profile>> {
    cleanup_credentials(ctx).await;
    let Some(source) = pick(ctx, "Duplicate a saved connection").await? else { return Ok(None) };
    Catalog::load(ctx)?.require_addition(Some(&source))?;
    let stem: String = source.name.chars().take(75).collect();
    let Some(name) = prompt_name(ctx, &format!("{stem} copy")).await? else { return Ok(None) };
    ensure_current(ctx, &source)?;
    let profile = Profile { name, ..source.clone() };
    let Some(credential) = prompt_new_credential(ctx, &profile).await? else { return Ok(None) };
    persist_credential(ctx, profile, CredentialChange::New { source: Some(&source) }, &credential).await.map(Some)
}

pub(crate) async fn import_template(ctx: &Context, template: &Template, check_scope: impl Fn() -> Result<()>) -> Result<Option<Profile>> {
    let mut profile = template.to_profile()?;
    check_scope()?;
    let host = if profile.host.contains(':') { format!("[{}]", profile.host) } else { profile.host.clone() };
    let endpoint = format!("{}@{host}:{} {}", profile.user.escape_debug(), profile.port, profile.database.escape_debug());
    let title = format!("Review connection template · {} · {} · {}", profile.name.escape_debug(), profile.engine.label(), profile.environment.label());
    let options = PickOptions { title: Some(title), ..Default::default() };
    let choices =
        [PickItem { label: "Cancel".into(), ..Default::default() }, PickItem { label: "Import connection".into(), detail: Some(endpoint), picked: false }];
    if ctx.quick_pick(choices, options).await? != Some(1) {
        return Ok(None);
    }
    check_scope()?;
    let Some(mode) = choose_transport(ctx, &profile, TransportPolicy::Template).await? else { return Ok(None) };
    check_scope()?;
    if !apply_transport(ctx, &mut profile, mode).await? {
        return Ok(None);
    }
    check_scope()?;
    let Some(credential) = prompt_new_credential(ctx, &profile).await? else { return Ok(None) };
    persist_credential_checked(ctx, profile, CredentialChange::New { source: None }, &credential, check_scope).await.map(Some)
}

#[cfg(test)]
pub(crate) async fn edit(ctx: &Context) -> Result<Option<Profile>> {
    edit_scoped(ctx, |_| true).await
}

pub(crate) async fn edit_scoped(ctx: &Context, is_available: impl Fn(&Profile) -> bool) -> Result<Option<Profile>> {
    let candidates = organized(ctx)?.into_iter().filter(|entry| is_available(&entry.profile)).collect();
    let Some(previous) = pick_organized(ctx, "Edit a saved connection", candidates).await? else { return Ok(None) };
    let check_scope = || {
        if is_available(&previous) {
            Ok(())
        } else {
            Err(Error::Invalid("This connection has an open workspace. Close it before changing its saved profile.".into()))
        }
    };
    check_scope()?;
    Catalog::load(ctx)?.require_current(&previous)?;
    cleanup_credentials(ctx).await;
    check_scope()?;
    let choices = [
        "Rename profile",
        "Change server or account",
        "Change environment",
        "Change row access",
        "Change TLS settings",
        "Replace password",
        "Change TLS and password",
        "Change client certificate…",
    ];
    let options = PickOptions { title: Some(format!("Connection settings · {}", previous.name)), ..Default::default() };
    let Some(action) = ctx.quick_pick(choices, options).await? else { return Ok(None) };
    check_scope()?;
    let mut profile = previous.clone();
    match action {
        0 => {
            let Some(name) = prompt_name(ctx, &profile.name).await? else { return Ok(None) };
            profile.name = name;
        }
        1 => {
            let Some(endpoint) = prompt_endpoint(ctx, profile.engine, Some(&profile)).await? else {
                return Ok(None);
            };
            if !profile.endpoint_changed(&endpoint) {
                return Ok(None);
            }
            check_scope()?;
            let host_changed = profile.host != endpoint.host;
            profile.host = endpoint.host;
            profile.port = endpoint.port;
            profile.database = endpoint.database;
            profile.user = endpoint.user;
            if host_changed && !configure_transport(ctx, &mut profile).await? {
                return Ok(None);
            }
            let (views, history, recovery, favorites) = {
                let catalog = Catalog::load(ctx)?;
                catalog.require_current(&previous)?;
                (
                    catalog.table_views.revisions(previous.id),
                    catalog.query_history.get(previous.id).cloned(),
                    catalog.query_recovery.get(previous.id).cloned(),
                    catalog.object_favorites.get(previous.id).to_vec(),
                )
            };
            let mut cleanup = Vec::new();
            if !views.is_empty() {
                cleanup.push("saved table views");
            }
            if history.is_some() {
                cleanup.push("persistent SQL history and its settings");
            }
            if recovery.is_some() {
                cleanup.push("SQL drafts and recovery settings");
            }
            if !favorites.is_empty() {
                cleanup.push("object favorites");
            }
            if !cleanup.is_empty() {
                let title = format!("Change the server or account for {} and clear its {}?", previous.name, cleanup.join(", "));
                if ctx.quick_pick(["Cancel", "Change connection"], PickOptions { title: Some(title), ..Default::default() }).await? != Some(1) {
                    return Ok(None);
                }
            }
            check_scope()?;
            let Some(credential) = prompt_new_credential(ctx, &profile).await? else { return Ok(None) };
            let reviewed = EndpointReview { views: &views, history: history.as_ref(), recovery: recovery.as_ref(), favorites: &favorites };
            let change = CredentialChange::Edit { previous: &previous, reviewed: Some(reviewed) };
            return persist_credential_checked(ctx, profile, change, &credential, check_scope).await.map(Some);
        }
        2 => {
            let Some(environment) = choose_environment(ctx, profile.environment).await? else { return Ok(None) };
            set_environment(&mut profile, environment);
            if profile.uses_loopback_plaintext() != previous.uses_loopback_plaintext()
                && !configure_verified_transport(ctx, &previous, &mut profile, &check_scope).await?
            {
                return Ok(None);
            }
        }
        3 => {
            if !profile.environment.supports_reviewed_writes() {
                return Err(Error::Invalid("Production and unclassified connections are read-only.".into()));
            }
            let options = PickOptions { title: Some("Row access".into()), ..Default::default() };
            profile.access = match ctx.quick_pick(["Read-only", "Allow reviewed row edits"], options).await? {
                Some(0) => Access::ReadOnly,
                Some(1) => Access::ReviewWrites,
                _ => return Ok(None),
            };
        }
        4 => {
            if !configure_verified_transport(ctx, &previous, &mut profile, &check_scope).await? || profile == previous {
                return Ok(None);
            }
        }
        5 | 6 => {
            if action == 6 && !configure_transport(ctx, &mut profile).await? {
                return Ok(None);
            }
            let Some(password) = prompt_password(ctx).await? else { return Ok(None) };
            check_scope()?;
            let mut credential = Credential::from(password);
            if previous.client_certificate {
                credential.client_identity = driver::load_credential(ctx, &previous).await?.client_identity;
            }
            let change = CredentialChange::Edit { previous: &previous, reviewed: None };
            return persist_credential_checked(ctx, profile, change, &credential, check_scope).await.map(Some);
        }
        7 => {
            let mut choices = vec!["Choose client certificate and private key…"];
            if previous.client_certificate {
                choices.push("Remove the client certificate");
            }
            let options = PickOptions { title: Some("Client TLS certificate".into()), ..Default::default() };
            profile.client_certificate = match ctx.quick_pick(choices.iter().copied(), options).await? {
                Some(0) => true,
                Some(1) if previous.client_certificate => false,
                _ => return Ok(None),
            };
            profile.local_plaintext = false;
            let Some(credential) = prompt_new_credential(ctx, &profile).await? else { return Ok(None) };
            let change = CredentialChange::Edit { previous: &previous, reviewed: None };
            return persist_credential_checked(ctx, profile, change, &credential, check_scope).await.map(Some);
        }
        _ => return Ok(None),
    }
    Catalog::update(ctx, |catalog| {
        check_scope()?;
        let index = catalog.require_current(&previous)?;
        catalog.profiles[index] = profile.clone();
        Ok(())
    })?;
    Ok(Some(profile))
}

pub(crate) async fn remove(ctx: &Context) -> Result<()> {
    cleanup_credentials(ctx).await;
    let Some(profile) = pick(ctx, "Forget a saved connection").await? else { return Ok(()) };
    let title = format!("Forget {} and remove its saved password, queries, table views, SQL history, recovery drafts, and object favorites?", profile.name);
    let options = PickOptions { title: Some(title), ..Default::default() };
    if ctx.quick_pick(["Cancel", "Forget connection"], options).await? != Some(1) {
        return Ok(());
    }
    forget_current(ctx, &profile)?;
    cleanup_credentials(ctx).await;
    Ok(())
}

fn forget_current(ctx: &Context, profile: &Profile) -> Result<()> {
    Catalog::update(ctx, |catalog| {
        let index = catalog.require_current(profile)?;
        catalog.profiles.remove(index);
        catalog.retire_credential(profile);
        catalog.queries.forget_profile(profile.id);
        catalog.table_views.forget_profile(profile.id);
        catalog.query_history.forget_profile(profile.id);
        catalog.query_recovery.forget_profile(profile.id);
        catalog.object_favorites.forget_profile(profile.id);
        catalog.organization.remove(&profile.id.to_string());
        Ok(())
    })
}

#[derive(Clone, Copy)]
enum CredentialChange<'a> {
    New { source: Option<&'a Profile> },
    Edit { previous: &'a Profile, reviewed: Option<EndpointReview<'a>> },
}

#[derive(Clone, Copy)]
struct EndpointReview<'a> {
    views: &'a [(u64, u64)],
    history: Option<&'a History>,
    recovery: Option<&'a Recovery>,
    favorites: &'a [Object],
}

impl CredentialChange<'_> {
    fn verify(self, catalog: &Catalog) -> Result<()> {
        match self {
            Self::New { source } => catalog.require_addition(source),
            Self::Edit { previous, reviewed } => {
                catalog.require_current(previous)?;
                if reviewed.is_some() {
                    catalog.require_reviewed_endpoint(previous.id, reviewed)?;
                }
                Ok(())
            }
        }
    }
}

async fn persist_credential(ctx: &Context, profile: Profile, change: CredentialChange<'_>, credential: &Credential) -> Result<Profile> {
    persist_credential_checked(ctx, profile, change, credential, || Ok(())).await
}

async fn persist_credential_checked(
    ctx: &Context,
    mut profile: Profile,
    change: CredentialChange<'_>,
    credential: &Credential,
    check_scope: impl Fn() -> Result<()>,
) -> Result<Profile> {
    check_scope()?;
    change.verify(&Catalog::load(ctx)?)?;
    let parts = credential.keychain_parts(&profile)?;
    profile.credential_chunks = if profile.client_certificate {
        u8::try_from(parts.len()).map_err(|_| Error::Invalid("The client credential is too large for the keychain.".into()))?
    } else {
        0
    };
    driver::probe_profile(ctx, &profile, credential).await?;
    check_scope()?;
    let profile = reserve_credential(ctx, &profile, change)?;
    let keys = profile.credential_keys();
    for (key, value) in keys.iter().zip(parts) {
        let result = match check_scope() {
            Ok(()) => ctx.set_secret(key, &value).await,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            release_reservation(ctx, &keys).await;
            return Err(error);
        }
    }
    if let Err(error) = check_scope().and_then(|()| commit_credential(ctx, &profile, change)) {
        release_reservation(ctx, &keys).await;
        return Err(error);
    }
    cleanup_credentials(ctx).await;
    Ok(profile)
}

fn reserve_credential(ctx: &Context, profile: &Profile, change: CredentialChange<'_>) -> Result<Profile> {
    Catalog::update(ctx, |catalog| {
        let mut reserved = profile.clone();
        change.verify(catalog)?;
        if matches!(change, CredentialChange::New { .. }) {
            reserved.id = fresh_id(catalog);
        }
        reserved.credential_revision = fresh_id(catalog);
        let retry_after = timestamp().saturating_add(RESERVATION_SECONDS);
        catalog.retired.extend(reserved.credential_keys().into_iter().map(|key| RetiredCredential { key, retry_after }));
        Ok(reserved)
    })
}

fn commit_credential(ctx: &Context, profile: &Profile, change: CredentialChange<'_>) -> Result<()> {
    let keys = profile.credential_keys();
    Catalog::update(ctx, |catalog| {
        let now = timestamp();
        if !keys.iter().all(|key| catalog.retired.iter().any(|pending| &pending.key == key && pending.retry_after > now)) {
            return Err(Error::Invalid("The credential reservation expired while the keychain was open. Try again.".into()));
        }
        match change {
            CredentialChange::Edit { previous, reviewed } => {
                let index = catalog.require_current(previous)?;
                if previous.endpoint_changed(profile) {
                    catalog.require_reviewed_endpoint(previous.id, reviewed)?;
                    catalog.table_views.forget_profile(previous.id);
                    catalog.query_history.forget_profile(previous.id);
                    catalog.query_recovery.forget_profile(previous.id);
                    catalog.object_favorites.forget_profile(previous.id);
                }
                catalog.profiles[index] = profile.clone();
                catalog.retire_credential(previous);
            }
            CredentialChange::New { source } => {
                catalog.require_addition(source)?;
                catalog.profiles.push(profile.clone());
            }
        }
        if profile.client_certificate {
            catalog.version = catalog.version.max(CLIENT_CERTIFICATE_CATALOG_VERSION);
        }
        catalog.retired.retain(|pending| !keys.contains(&pending.key));
        Ok(())
    })
}

async fn release_reservation(ctx: &Context, keys: &[String]) {
    // If storage is unavailable, the persisted reservation is still safe for later cleanup.
    if Catalog::update(ctx, |catalog| {
        let live = catalog.live_credential_keys();
        for key in keys.iter().filter(|key| !live.contains(*key)) {
            catalog.retire(key.clone());
        }
        Ok(())
    })
    .is_ok()
    {
        cleanup_credentials(ctx).await;
    }
}

async fn cleanup_credentials(ctx: &Context) {
    let Ok(catalog) = Catalog::load(ctx) else { return };
    let now = timestamp();
    if !catalog.retired.iter().any(|pending| pending.retry_after <= now) {
        return;
    }
    // Claim expired reservations in storage before touching the keychain. A late writer must
    // either publish its credential before this transaction or fail to commit afterward.
    let Ok(eligible) = Catalog::update(ctx, |catalog| {
        let live = catalog.live_credential_keys();
        let mut keys = Vec::new();
        for pending in &mut catalog.retired {
            if pending.retry_after <= now && !live.contains(&pending.key) {
                pending.retry_after = 0;
                keys.push(pending.key.clone());
            }
        }
        Ok(keys)
    }) else {
        return;
    };
    if eligible.is_empty() {
        return;
    }
    let mut removed = Vec::new();
    for key in eligible {
        if ctx.delete_secret(&key).await.is_ok() {
            removed.push(key);
        }
    }
    if removed.is_empty() {
        ctx.log(LogLevel::Warn, "A saved connection credential is queued for keychain cleanup.");
        return;
    }
    let _ = Catalog::update(ctx, |catalog| {
        catalog.retired.retain(|pending| !removed.contains(&pending.key));
        Ok(())
    });
}

fn timestamp() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Separate connection and keychain identifiers prevent a deleted slot being assigned to another server.
fn fresh_id(catalog: &Catalog) -> u64 {
    let random = RandomState::new();
    let now = SystemTime::now();
    let mut counter = 0u64;
    loop {
        let id = random.hash_one((now, counter));
        if id != 0
            && catalog.profiles.iter().all(|profile| profile.id != id && profile.credential_revision != id)
            && catalog.retired.iter().all(|pending| pending.key.split('-').all(|part| part.parse().ok() != Some(id)))
        {
            return id;
        }
        counter = counter.wrapping_add(1);
    }
}

async fn prompt_name(ctx: &Context, previous: &str) -> Result<Option<String>> {
    let options = InputOptions { prompt: Some("Profile name".into()), value: Some(previous.into()), ..Default::default() };
    let Some(name) = ctx.input(options).await? else { return Ok(None) };
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Error::Invalid("Enter a profile name of 1–80 printable characters.".into()));
    }
    Ok(Some(name.into()))
}

async fn prompt_endpoint(ctx: &Context, engine: Engine, previous: Option<&Profile>) -> Result<Option<Profile>> {
    let value = previous.map(|profile| {
        let user = utf8_percent_encode(&profile.user, NON_ALPHANUMERIC);
        let host = if profile.host.contains(':') { format!("[{}]", profile.host) } else { profile.host.clone() };
        format!("{user}@{host}:{} {}", profile.port, profile.database)
    });
    let options = InputOptions { prompt: Some("Server and database · user@host:port database".into()), value, ..Default::default() };
    ctx.input(options).await?.as_deref().map(|text| parse(text, engine)).transpose()
}

async fn prompt_password(ctx: &Context) -> Result<Option<String>> {
    let options = InputOptions { prompt: Some("Database password · stored in the system keychain".into()), password: true, ..Default::default() };
    ctx.input(options).await
}

async fn prompt_new_credential(ctx: &Context, profile: &Profile) -> Result<Option<Credential>> {
    let client_identity = if profile.client_certificate {
        let Some(identity) = choose_client_identity(ctx).await? else { return Ok(None) };
        Some(identity)
    } else {
        None
    };
    let Some(password) = prompt_password(ctx).await? else { return Ok(None) };
    Ok(Some(Credential { password, client_identity }))
}

async fn choose_environment(ctx: &Context, current: Environment) -> Result<Option<Environment>> {
    let items = Environment::OPTIONS.map(|environment| PickItem {
        label: environment.label().into(),
        detail: Some(if environment.supports_reviewed_writes() { "Read-only by default" } else { "Read-only enforced" }.into()),
        picked: environment == current,
    });
    let options = PickOptions { title: Some("Database environment".into()), ..Default::default() };
    let choice = ctx.quick_pick(items, options).await?;
    Ok(choice.and_then(|index| Environment::OPTIONS.get(index).copied()))
}

fn set_environment(profile: &mut Profile, environment: Environment) {
    if profile.environment != environment {
        profile.access = Access::ReadOnly;
    }
    profile.environment = environment;
    if environment != Environment::Development {
        profile.local_plaintext = false;
    }
}

#[derive(Clone, Copy)]
enum Transport {
    System,
    WorkspaceCa,
    Plaintext,
    ClientSystem,
    ClientWorkspaceCa,
}

enum TransportPolicy {
    New,
    Existing,
    Template,
}

async fn choose_transport(ctx: &Context, profile: &Profile, policy: TransportPolicy) -> Result<Option<Transport>> {
    let mut choices =
        vec![(Transport::System, "Verify server using system certificates"), (Transport::WorkspaceCa, "Verify server using a workspace CA file…")];
    if !matches!(policy, TransportPolicy::Template)
        && !profile.client_certificate
        && is_numeric_loopback(&profile.host)
        && profile.environment == Environment::Development
    {
        choices.push((Transport::Plaintext, "Allow plaintext for this development loopback address"));
    }
    if !matches!(policy, TransportPolicy::Existing) {
        choices
            .extend([(Transport::ClientSystem, "Client certificate with system CA…"), (Transport::ClientWorkspaceCa, "Client certificate with workspace CA…")]);
    }
    let options = PickOptions { title: Some("Transport security".into()), ..Default::default() };
    let index = ctx.quick_pick(choices.iter().map(|(_, label)| *label), options).await?;
    Ok(index.and_then(|index| choices.get(index)).map(|(mode, _)| *mode))
}

async fn apply_transport(ctx: &Context, profile: &mut Profile, mode: Transport) -> Result<bool> {
    profile.ca_certificate_pem = match mode {
        Transport::WorkspaceCa | Transport::ClientWorkspaceCa => {
            let Some(certificate) = choose_certificate(ctx).await? else { return Ok(false) };
            Some(certificate)
        }
        _ => None,
    };
    profile.local_plaintext = matches!(mode, Transport::Plaintext);
    if matches!(mode, Transport::ClientSystem | Transport::ClientWorkspaceCa) {
        profile.client_certificate = true;
    }
    Ok(true)
}

async fn configure_transport(ctx: &Context, profile: &mut Profile) -> Result<bool> {
    let Some(mode) = choose_transport(ctx, profile, TransportPolicy::Existing).await? else { return Ok(false) };
    apply_transport(ctx, profile, mode).await
}

async fn configure_verified_transport(ctx: &Context, previous: &Profile, candidate: &mut Profile, check_scope: &impl Fn() -> Result<()>) -> Result<bool> {
    check_scope()?;
    if !configure_transport(ctx, candidate).await? {
        return Ok(false);
    }
    if candidate.uses_loopback_plaintext() != previous.uses_loopback_plaintext() || candidate.ca_certificate_pem != previous.ca_certificate_pem {
        check_scope()?;
        let credential = driver::load_credential(ctx, previous).await?;
        check_scope()?;
        driver::probe_profile(ctx, candidate, &credential).await?;
    }
    Ok(true)
}

fn is_numeric_loopback(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok_and(|address| address.is_loopback())
}

async fn choose_certificate(ctx: &Context) -> Result<Option<String>> {
    let bytes = choose_pem_file(ctx, "Select a PEM certificate authority", &["**/*.pem", "**/*.crt"], MAX_CA_BYTES).await?;
    bytes.map(validate_certificate_bundle).transpose()
}

async fn choose_client_identity(ctx: &Context) -> Result<Option<ClientIdentity>> {
    let Some(certificate) = choose_pem_file(ctx, "Select the client certificate chain", &["**/*.pem", "**/*.crt"], MAX_CA_BYTES).await? else {
        return Ok(None);
    };
    let certificate_pem = validate_certificate_bundle(certificate)?;
    let Some(key) = choose_pem_file(ctx, "Select the client private key", &["**/*.pem", "**/*.key"], MAX_CLIENT_KEY_BYTES).await? else {
        return Ok(None);
    };
    let private_key_pem = validate_private_key(key)?;
    Ok(Some(ClientIdentity { certificate_pem, private_key_pem }))
}

async fn choose_pem_file(ctx: &Context, title: &str, globs: &[&str], limit: u64) -> Result<Option<Vec<u8>>> {
    let mut files = Vec::new();
    for glob in globs {
        files.extend(ctx.find_files(glob, 100).await?);
    }
    files.sort_unstable();
    files.dedup();
    if files.is_empty() {
        return Err(Error::NotFound("No matching PEM files were found in the workspace.".into()));
    }
    let items = files.iter().map(|uri| PickItem { label: uri.rsplit('/').next().unwrap_or(uri).into(), detail: Some(uri.clone()), picked: false });
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    let Some(uri) = ctx.quick_pick(items, options).await?.and_then(|index| files.get(index)) else {
        return Ok(None);
    };
    let stat = ctx.stat(uri).await?;
    if stat.is_dir {
        return Err(Error::Invalid("Select a PEM file.".into()));
    }
    if stat.size > limit {
        return Err(Error::Invalid(format!("The PEM file must be {} KiB or smaller.", limit / 1024)));
    }
    ctx.read_file(uri).await.map(Some)
}

fn validate_certificate_bundle(bytes: Vec<u8>) -> Result<String> {
    if bytes.len() as u64 > MAX_CA_BYTES {
        return Err(Error::Invalid("The certificate bundle must be 32 KiB or smaller.".into()));
    }
    let invalid = || Error::Invalid("Select a PEM file containing only CERTIFICATE blocks.".into());
    let text = String::from_utf8(bytes).map_err(|_| invalid())?;
    let mut remaining = text.trim();
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    if remaining.is_empty() {
        return Err(invalid());
    }
    while !remaining.is_empty() {
        remaining = pem_remainder(remaining, BEGIN, END).ok_or_else(invalid)?;
    }
    Ok(text)
}

fn validate_private_key(bytes: Vec<u8>) -> Result<String> {
    if bytes.len() as u64 > MAX_CLIENT_KEY_BYTES {
        return Err(Error::Invalid("The client private key must be 16 KiB or smaller.".into()));
    }
    let invalid = || Error::Invalid("Select one unencrypted PKCS#8, RSA, or EC private key in PEM format.".into());
    let text = String::from_utf8(bytes).map_err(|_| invalid())?;
    let valid = ["PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY"]
        .iter()
        .any(|kind| pem_remainder(text.trim(), &format!("-----BEGIN {kind}-----"), &format!("-----END {kind}-----")) == Some(""));
    if !valid {
        return Err(invalid());
    }
    Ok(text)
}

fn pem_remainder<'a>(text: &'a str, begin: &str, end: &str) -> Option<&'a str> {
    let (body, rest) = text.strip_prefix(begin)?.split_once(end)?;
    (!body.trim().is_empty() && body.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte.is_ascii_whitespace() || b"+/=".contains(&byte)))
        .then_some(rest.trim())
}

pub(crate) fn parse(text: &str, expected: Engine) -> Result<Profile> {
    let invalid = || Error::Invalid("Use user@host:port database. Enter the password separately.".into());
    let text = text.trim();
    let url;
    let url_text = if text.contains("://") {
        text
    } else {
        let (address, database) = text.split_once(char::is_whitespace).ok_or_else(invalid)?;
        if address.contains(['/', '?', '#']) || database.trim().is_empty() {
            return Err(invalid());
        }
        let scheme = if expected == Engine::Mysql { "mysql" } else { "postgresql" };
        url = format!("{scheme}://{address}/{}", utf8_percent_encode(database.trim(), NON_ALPHANUMERIC));
        &url
    };
    let uri = Url::parse(url_text).map_err(|_| invalid())?;
    let (engine, default_port) = match uri.scheme() {
        "postgres" | "postgresql" => (Engine::Postgres, 5432),
        "mysql" => (Engine::Mysql, 3306),
        _ => return Err(invalid()),
    };
    if engine != expected || uri.password().is_some() || uri.query().is_some() || uri.fragment().is_some() {
        return Err(invalid());
    }
    let host = uri.host_str().ok_or_else(invalid)?.trim_matches(['[', ']']).to_owned();
    let decode = |value: &str| percent_decode_str(value).decode_utf8().map(|value| value.into_owned()).map_err(|_| invalid());
    let user = decode(uri.username())?;
    let database = decode(uri.path().strip_prefix('/').unwrap_or(uri.path()))?;
    let port = uri.port().unwrap_or(default_port);
    if host.is_empty() || port == 0 || user.is_empty() || database.is_empty() || user.chars().any(char::is_control) || database.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(Profile {
        id: 0,
        name: format!("{database} @ {host}"),
        engine,
        host,
        port,
        database,
        user,
        local_plaintext: false,
        client_certificate: false,
        credential_chunks: 0,
        environment: Environment::default(),
        access: Access::default(),
        credential_revision: 0,
        ca_certificate_pem: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use codeyard_extension_test::{Call, MockHost, ProcessFixture};

    const LEGACY_SECRET: &str = "database-profile-41";

    struct ProfileTest;

    impl Extension for ProfileTest {
        fn activate(ctx: Context) -> Result<()> {
            ctx.command("seed-profile", async |ctx, profile| ctx.storage().set_json(PROFILES, &profile));
            ctx.command("profiles-add", async |ctx, _| add(&ctx).await);
            ctx.command("profiles-duplicate", async |ctx, _| duplicate(&ctx).await);
            ctx.command("profiles-edit", async |ctx, _| edit(&ctx).await);
            ctx.command("profiles-edit-while-available", async |ctx, input| {
                let remaining = std::cell::Cell::new(input.as_u64().expect("available scope witness checks"));
                edit_scoped(&ctx, |_| {
                    let available = remaining.get();
                    remaining.set(available.saturating_sub(1));
                    available > 0
                })
                .await
            });
            ctx.command("profiles-list", async |ctx, _| saved(&ctx));
            ctx.command("profiles-forget", async |ctx, _| remove(&ctx).await);
            ctx.command("profiles-current", async |ctx, profile| {
                let profile = serde_json::from_value(profile)?;
                ensure_current(&ctx, &profile)
            });
            ctx.command("profiles-organize", async |ctx, input| {
                if !input.is_null() {
                    let (profile, replacement): (Profile, Organization) = serde_json::from_value(input)?;
                    organize_profile(&ctx, &profile, |organization| {
                        organization.clone_from(&replacement);
                        Ok(())
                    })?;
                }
                Ok(organized(&ctx)?.into_iter().map(|entry| json!({"profile":entry.profile,"organization":entry.organization})).collect::<Vec<_>>())
            });
            ctx.command("profiles-bulk-organize", async |ctx, input| {
                let entries = input["entries"].as_array().expect("organization snapshots");
                let entries = entries
                    .iter()
                    .map(|entry| {
                        Ok(OrganizedProfile {
                            profile: serde_json::from_value(entry["profile"].clone())?,
                            organization: serde_json::from_value(entry["organization"].clone())?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                let group = input["group"].as_str().expect("group name");
                match input["operation"].as_str() {
                    Some("move") => move_profiles_to_group(&ctx, &entries, group),
                    Some("rename") => rename_profile_group(&ctx, &entries, group, input["new"].as_str().expect("new group name")),
                    Some("clear") => clear_profile_group(&ctx, &entries, group),
                    _ => panic!("fixture organization operation"),
                }
            });
            ctx.command("profiles-template-stale", async |ctx, args| {
                let stop_at = args.as_u64().expect("scope check to reject");
                let calls = std::cell::Cell::new(0u64);
                let check_scope = || {
                    calls.set(calls.get() + 1);
                    if calls.get() == stop_at {
                        return Err(Error::Invalid("Fixture workspace changed.".into()));
                    }
                    Ok(())
                };
                let initial = saved(&ctx)?;
                let candidate = parse("reader@db.example:5432 analytics", Engine::Postgres)?;
                let result =
                    persist_credential_checked(&ctx, candidate, CredentialChange::New { source: None }, &"fixture password".to_owned().into(), check_scope)
                        .await;
                assert_eq!(saved(&ctx)?, initial);
                Ok(result.unwrap_err().to_string())
            });
            ctx.command("profiles-read-history", async |ctx, input| {
                let profile = if input.is_null() { Catalog::load(&ctx)?.profiles.remove(0) } else { serde_json::from_value(input)? };
                read_query_history(&ctx, &profile)
            });
            ctx.command("profiles-update-history", async |ctx, args| {
                let profile = Catalog::load(&ctx)?.profiles.remove(0);
                update_query_history(&ctx, &profile, |history| {
                    if let Some(enabled) = args.get("enabled").and_then(Value::as_bool) {
                        history.set_enabled(enabled);
                    }
                    if let Some(sql) = args.get("sql").and_then(Value::as_str) {
                        history.record(sql);
                    }
                    Ok(history.clone())
                })
            });
            ctx.command("profiles-read-recovery", async |ctx, input| {
                let profile = if input.is_null() { Catalog::load(&ctx)?.profiles.remove(0) } else { serde_json::from_value(input)? };
                read_query_recovery(&ctx, &profile)
            });
            ctx.command("profiles-replace-recovery", async |ctx, args| {
                let profile = Catalog::load(&ctx)?.profiles.remove(0);
                let (expected, new): (Option<Recovery>, Option<Recovery>) = serde_json::from_value(args)?;
                replace_query_recovery(&ctx, &profile, expected.as_ref(), new.as_ref())
            });
            ctx.command("profiles-object-favorites", async |ctx, args| {
                let profile_id = args["id"].as_u64().expect("fixture profile id");
                let profile = Catalog::load(&ctx)?.profiles.into_iter().find(|profile| profile.id == profile_id).expect("fixture profile");
                if let Some(replacement) = args.get("favorites") {
                    let replacement: Vec<Object> = serde_json::from_value(replacement.clone())?;
                    update_object_favorites(&ctx, &profile, |favorites| {
                        favorites.clone_from(&replacement);
                        Ok(())
                    })?;
                }
                read_object_favorites(&ctx, &profile)
            });
            ctx.command("profiles-seed-query", async |ctx, _| crate::query_library::create(&ctx, 41, "Inventory", "SELECT 41"));
            ctx.command("profiles-seed-table-view", async |ctx, input| {
                let profile = Catalog::load(&ctx)?.profiles.remove(0);
                let settings = if input.is_null() { table_views::TableViewSettings::default() } else { serde_json::from_value(input)? };
                table_views::create(&ctx, &profile, &table(), "Inventory view", &settings)
            });
            ctx.command("profiles-delete-table-view", async |ctx, _| {
                let profile = Catalog::load(&ctx)?.profiles.remove(0);
                let object = table();
                let view = table_views::list(&ctx, &profile, &object)?.remove(0);
                table_views::delete(&ctx, &profile, &object, &view)
            });
            ctx.command("profiles-table-view-race", async |ctx, _| {
                let previous = Catalog::load(&ctx)?.profiles.remove(0);
                let reviewed = read_table_views(&ctx, &previous)?.revisions(previous.id);
                let mut changed = previous.clone();
                changed.port = 5555;
                let change = CredentialChange::Edit {
                    previous: &previous,
                    reviewed: Some(EndpointReview { views: &reviewed, history: None, recovery: None, favorites: &[] }),
                };
                let reserved = reserve_credential(&ctx, &changed, change)?;
                let key = reserved.secret_key();
                ctx.set_secret(&key, "uncommitted password").await?;
                let concurrent = table_views::create(&ctx, &previous, &table(), "Concurrent view", &Default::default())?;
                assert!(reserve_credential(&ctx, &changed, change).is_err());
                let error = commit_credential(&ctx, &reserved, change).unwrap_err();
                release_reservation(&ctx, &[key]).await;
                assert!(error.to_string().contains("table views changed in another window"));
                assert_eq!(table_views::list(&ctx, &previous, &table())?, vec![concurrent]);
                Ok(())
            });
            ctx.command("profiles-recovery-race", async |ctx, input| {
                let previous = Catalog::load(&ctx)?.profiles.remove(0);
                let recovery = read_query_recovery(&ctx, &previous)?;
                let review = EndpointReview { views: &[], history: None, recovery: recovery.as_ref(), favorites: &[] };
                let change = CredentialChange::Edit { previous: &previous, reviewed: Some(review) };
                let mut candidate = previous.clone();
                candidate.port = 5555;
                let reserved = reserve_credential(&ctx, &candidate, change)?;
                let concurrent: Recovery = serde_json::from_value(input)?;
                assert!(replace_query_recovery(&ctx, &previous, recovery.as_ref(), Some(&concurrent))?);
                let reserve_error = reserve_credential(&ctx, &candidate, change).unwrap_err();
                let commit_error = commit_credential(&ctx, &reserved, change).unwrap_err();
                release_reservation(&ctx, &reserved.credential_keys()).await;
                for error in [reserve_error, commit_error] {
                    assert!(error.to_string().contains("SQL draft recovery changed in another window"));
                }
                assert_eq!(read_query_recovery(&ctx, &previous)?, Some(concurrent));
                Ok(())
            });
            ctx.command("profiles-object-favorites-race", async |ctx, _| {
                let previous = Catalog::load(&ctx)?.profiles.remove(0);
                let favorites = read_object_favorites(&ctx, &previous)?;
                let review = EndpointReview { views: &[], history: None, recovery: None, favorites: &favorites };
                let change = CredentialChange::Edit { previous: &previous, reviewed: Some(review) };
                let mut candidate = previous.clone();
                candidate.port = 5555;
                let reserved = reserve_credential(&ctx, &candidate, change)?;
                let concurrent = Object { name: "concurrent".into(), ..table() };
                update_object_favorites(&ctx, &previous, |favorites| {
                    favorites.push(concurrent.clone());
                    Ok(())
                })?;
                let reserve_error = reserve_credential(&ctx, &candidate, change).unwrap_err();
                let commit_error = commit_credential(&ctx, &reserved, change).unwrap_err();
                release_reservation(&ctx, &reserved.credential_keys()).await;
                for error in [reserve_error, commit_error] {
                    assert!(error.to_string().contains("Object favorites changed in another window"));
                }
                assert!(read_object_favorites(&ctx, &previous)?.contains(&concurrent));
                Ok(())
            });
            ctx.command("profiles-duplicate-race", async |ctx, _| {
                let source = Catalog::load(&ctx)?.profiles.remove(0);
                let template = Profile { name: "Duplicate".into(), ..source.clone() };
                let change = CredentialChange::New { source: Some(&source) };
                let profile = reserve_credential(&ctx, &template, change)?;
                let key = profile.secret_key();
                ctx.set_secret(&key, "uncommitted copy password").await?;
                Catalog::update(&ctx, |catalog| {
                    let index = catalog.require_current(&source)?;
                    set_environment(&mut catalog.profiles[index], Environment::Production);
                    Ok(())
                })?;
                let error = commit_credential(&ctx, &profile, change).unwrap_err();
                release_reservation(&ctx, &[key]).await;
                assert!(error.to_string().contains("profile changed or was removed"));
                assert!(reserve_credential(&ctx, &template, change).is_err());
                Ok(())
            });
            ctx.command("profiles-multipart-reservation", async |ctx, _| {
                let previous = Catalog::load(&ctx)?.profiles.remove(0);
                let candidate = Profile { client_certificate: true, credential_chunks: 2, local_plaintext: false, ..previous.clone() };
                let change = CredentialChange::Edit { previous: &previous, reviewed: None };
                let reserved = reserve_credential(&ctx, &candidate, change)?;
                let keys = reserved.credential_keys();
                assert_eq!(keys.len(), 2);
                ctx.set_secret(&keys[0], "incomplete fixture credential").await?;
                Catalog::update(&ctx, |catalog| {
                    catalog.retired.retain(|part| part.key != keys[1]);
                    Ok(())
                })?;
                let error = commit_credential(&ctx, &reserved, change).unwrap_err();
                assert!(error.to_string().contains("reservation expired"));
                release_reservation(&ctx, &keys).await;
                assert!(Catalog::load(&ctx)?.retired.is_empty());
                Ok(())
            });
            ctx.command("profiles-query-forget-race", async |ctx, _| {
                let selected = Catalog::load(&ctx)?.profiles.remove(0);
                Catalog::update(&ctx, |catalog| {
                    let mut other = selected.clone();
                    other.id = 42;
                    catalog.profiles.push(other);
                    Ok(())
                })?;
                let other = crate::query_library::create(&ctx, 42, "Other query", "SELECT 42")?;
                let mut calls = 0;
                let error = update_queries(&ctx, selected.id, |library| {
                    calls += 1;
                    forget_current(&ctx, &selected)?;
                    library.forget_profile(42);
                    Ok(())
                })
                .unwrap_err();
                assert!(error.to_string().contains("profile was removed"));
                assert_eq!(calls, 1, "retry must check profile identity before applying a stale write");
                assert_eq!(crate::query_library::list(&ctx, 42)?, vec![other]);
                assert!(crate::query_library::list(&ctx, 41).is_err());
                assert!(crate::query_library::create(&ctx, 41, "Stale query", "SELECT 99").is_err());
                Ok(())
            });
            ctx.command("profiles-unrelated-conflict", async |ctx, _| {
                let previous = Catalog::load(&ctx)?.profiles.remove(0);
                let mut attempts = 0;
                Catalog::update(&ctx, |catalog| {
                    let index = catalog.require_current(&previous)?;
                    attempts += 1;
                    if attempts == 1 {
                        let mut concurrent = Catalog::load(&ctx)?;
                        let mut another_profile = previous.clone();
                        another_profile.id = 42;
                        another_profile.name = "Other connection".into();
                        concurrent.profiles.push(another_profile);
                        ctx.storage().set_json(PROFILES, &concurrent)?;
                    }
                    catalog.profiles[index].name = "Renamed connection".into();
                    Ok(())
                })?;
                Ok(attempts)
            });
            ctx.command("profiles-contention", async |ctx, _| {
                let mut attempts = 0;
                let error = Catalog::update(&ctx, |catalog| {
                    attempts += 1;
                    let mut concurrent = Catalog::load(&ctx)?;
                    concurrent.profiles[0].name = format!("Concurrent edit {attempts}");
                    ctx.storage().set_json(PROFILES, &concurrent)?;
                    catalog.profiles[0].name = "Losing edit".into();
                    Ok(())
                })
                .unwrap_err();
                Ok(json!({ "attempts": attempts, "error": error.to_string() }))
            });
            ctx.command("profiles-stale-rotation", async |ctx, _| {
                let previous = Catalog::load(&ctx)?.profiles.remove(0);
                let change = CredentialChange::Edit { previous: &previous, reviewed: None };
                let profile = reserve_credential(&ctx, &previous, change)?;
                let key = profile.secret_key();
                ctx.set_secret(&key, "stale-credential").await?;
                Catalog::update(&ctx, |catalog| {
                    let current = &mut catalog.profiles[0];
                    set_environment(current, Environment::Production);
                    Ok(())
                })?;
                let error = commit_credential(&ctx, &profile, change).unwrap_err();
                release_reservation(&ctx, &[key]).await;
                Ok(error.to_string())
            });
            Ok(())
        }
    }

    fn legacy_blob() -> Value {
        json!([{
            "id": 41, "name": "Analytics", "engine": "postgres", "host": "127.0.0.1", "port": 5544,
            "database": "analytics", "user": "alice", "local_plaintext": true
        }])
    }

    fn table() -> crate::driver::Object {
        crate::driver::Object { schema: "public".into(), name: "inventory".into(), kind: "table".into() }
    }

    fn seed_legacy(host: &MockHost) {
        host.secret(LEGACY_SECRET, "old-secret");
        host.command("seed-profile", legacy_blob()).unwrap();
    }

    fn verification_fixture(host: &MockHost, reply: Value) {
        host.process("./bin/database-driver", &["verify-profile"], ProcessFixture::ok(reply.to_string().into_bytes()));
    }

    fn allow_verification(host: &MockHost) {
        verification_fixture(host, json!({"profile_verified": true}));
    }

    #[test]
    fn a_stale_template_workspace_cannot_publish_a_profile_after_verify_or_keychain() {
        for (stop_at, writes) in [(2, 0), (4, 1)] {
            let host = MockHost::new();
            host.activate::<ProfileTest>().unwrap();
            seed_legacy(&host);
            allow_verification(&host);
            let initial = host.storage()[PROFILES].clone();

            let error = host.command("profiles-template-stale", json!(stop_at)).unwrap();
            assert!(error.as_str().unwrap().contains("Fixture workspace changed"));
            assert_eq!(host.calls().iter().filter(|call| matches!(call, Call::SecretSet { .. })).count(), writes);
            assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
            if writes == 0 {
                assert_eq!(host.storage()[PROFILES], initial);
            }
        }
    }

    #[test]
    fn server_query_history_is_opt_in_versioned_and_sticky() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        let legacy = host.storage()[PROFILES].clone();
        let empty = json!({"enabled":false,"statements":[]});
        assert_eq!(host.command("profiles-read-history", Value::Null).unwrap(), empty);
        assert_eq!(host.command("profiles-update-history", json!({"sql":"SELECT 1"})).unwrap(), empty);
        assert_eq!(host.storage()[PROFILES], legacy, "recording while disabled leaves even legacy bytes unchanged");

        let enabled = host.command("profiles-update-history", json!({"enabled":true})).unwrap();
        assert_eq!(enabled["enabled"], true);
        assert_eq!(enabled["statements"], json!([]));
        let catalog: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(catalog["version"], QUERY_HISTORY_CATALOG_VERSION);
        assert_eq!(catalog["query_history"]["41"], enabled);
        let mut under_version = catalog;
        under_version["version"] = COLUMN_LAYOUT_CATALOG_VERSION.into();
        assert!(Catalog::decode(Some(&serde_json::to_vec(&under_version).unwrap())).is_err());

        let statement = "\tSELECT '{{session_only}}';\r\n";
        let updated = host.command("profiles-update-history", json!({"sql":statement})).unwrap();
        assert_eq!(updated["statements"], json!([statement]));
        let stored = host.storage()[PROFILES].clone();
        assert_eq!(host.command("profiles-update-history", json!({"sql":statement})).unwrap(), updated);
        assert_eq!(host.storage()[PROFILES], stored);

        assert_eq!(host.command("profiles-update-history", json!({"enabled":false})).unwrap(), empty);
        let disabled: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(disabled["version"], QUERY_HISTORY_CATALOG_VERSION);
        assert!(disabled.get("query_history").is_none());
    }

    #[test]
    fn server_query_history_survives_rename_and_rotation_and_is_cleared_on_endpoint_change_and_forget() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        allow_verification(&host);
        let history = host.command("profiles-update-history", json!({"enabled":true,"sql":"SELECT 12"})).unwrap();

        host.answer_pick(&[0]).answer_pick(&[0]).answer_input("New profile name");
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap()["name"], "New profile name");
        assert_eq!(host.command("profiles-read-history", Value::Null).unwrap(), history);
        host.answer_pick(&[0]).answer_pick(&[5]).answer_input("rotated password");
        let previous = host.command("profiles-edit", Value::Null).unwrap();
        assert_eq!(host.command("profiles-read-history", Value::Null).unwrap(), history);

        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[0]);
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap(), Value::Null);
        assert_eq!(host.command("profiles-read-history", Value::Null).unwrap(), history);
        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[1]).answer_input("endpoint password");
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap()["port"], 5555);
        assert!(host.command("profiles-read-history", previous).is_err());
        assert_eq!(host.command("profiles-read-history", Value::Null).unwrap(), json!({"enabled":false,"statements":[]}));

        host.command("profiles-update-history", json!({"enabled":true,"sql":"SELECT 23"})).unwrap();
        host.answer_pick(&[0]).answer_pick(&[1]);
        host.command("profiles-forget", Value::Null).unwrap();
        let forgotten: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(forgotten["version"], QUERY_HISTORY_CATALOG_VERSION);
        assert_eq!(forgotten["profiles"], json!([]));
        assert!(forgotten.get("query_history").is_none());
    }

    #[test]
    fn server_draft_recovery_requires_consent_and_preserves_current_cas_value() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        let legacy = host.storage()[PROFILES].clone();
        assert_eq!(host.command("profiles-read-recovery", Value::Null).unwrap(), Value::Null);
        assert_eq!(host.command("profiles-replace-recovery", json!([null, null])).unwrap(), true);
        assert_eq!(host.storage()[PROFILES], legacy);

        let mut drafts = crate::query_tabs::QueryTabs::default();
        drafts.edit(1, "SELECT 41".into());
        let first = Recovery::new(drafts.draft_snapshot().unwrap(), None);
        let first = serde_json::to_value(first).unwrap();
        assert_eq!(host.command("profiles-replace-recovery", json!([null, first])).unwrap(), true);
        assert_eq!(host.command("profiles-read-recovery", Value::Null).unwrap(), first);

        let enabled = host.storage()[PROFILES].clone();
        let mut under_version: Value = serde_json::from_slice(&enabled).unwrap();
        assert_eq!(under_version["version"], QUERY_RECOVERY_CATALOG_VERSION);
        under_version["version"] = QUERY_HISTORY_CATALOG_VERSION.into();
        assert!(Catalog::decode(Some(&serde_json::to_vec(&under_version).unwrap())).is_err());
        assert_eq!(host.command("profiles-replace-recovery", json!([null, null])).unwrap(), false);
        assert_eq!(host.command("profiles-replace-recovery", json!([first, first])).unwrap(), true);
        assert_eq!(host.storage()[PROFILES], enabled);

        assert_eq!(host.command("profiles-replace-recovery", json!([first, null])).unwrap(), true);
        let disabled: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(disabled["version"], QUERY_RECOVERY_CATALOG_VERSION);
        assert!(disabled.get("query_recovery").is_none());
    }

    #[test]
    fn server_draft_recovery_gates_endpoint_changes_and_is_forgotten_with_the_profile() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        allow_verification(&host);
        let mut drafts = crate::query_tabs::QueryTabs::default();
        drafts.edit(1, "SELECT 41".into());
        let first = Recovery::new(drafts.draft_snapshot().unwrap(), None);
        drafts.edit(1, "SELECT 42".into());
        let concurrent = Recovery::new(drafts.draft_snapshot().unwrap(), Some(&first));
        let first = serde_json::to_value(first).unwrap();
        let concurrent = serde_json::to_value(concurrent).unwrap();
        assert_eq!(host.command("profiles-replace-recovery", json!([null, first])).unwrap(), true);

        host.answer_pick(&[0]).answer_pick(&[0]).answer_input("Renamed connection");
        host.command("profiles-edit", Value::Null).unwrap();
        host.answer_pick(&[0]).answer_pick(&[5]).answer_input("rotated password");
        let previous = host.command("profiles-edit", Value::Null).unwrap();
        assert_eq!(host.command("profiles-read-recovery", Value::Null).unwrap(), first);

        host.command("profiles-recovery-race", concurrent.clone()).unwrap();
        assert_eq!(host.command("profiles-read-recovery", Value::Null).unwrap(), concurrent);
        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[0]);
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap(), Value::Null);
        assert_eq!(host.command("profiles-read-recovery", Value::Null).unwrap(), concurrent);
        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[1]).answer_input("endpoint password");
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap()["port"], 5555);
        assert!(host.command("profiles-read-recovery", previous).is_err());
        assert_eq!(host.command("profiles-read-recovery", Value::Null).unwrap(), Value::Null);

        host.command("profiles-replace-recovery", json!([null, first])).unwrap();
        host.answer_pick(&[0]).answer_pick(&[1]);
        host.command("profiles-forget", Value::Null).unwrap();
        let forgotten: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(forgotten["version"], QUERY_RECOVERY_CATALOG_VERSION);
        assert_eq!(forgotten["profiles"], json!([]));
        assert!(forgotten.get("query_recovery").is_none());
    }

    #[test]
    fn server_favorites_are_versioned_and_isolated_through_profile_changes() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        let legacy = legacy_blob()[0].clone();
        let mut other = legacy.clone();
        other["id"] = 42.into();
        other["name"] = "Unrelated connection".into();
        host.command("seed-profile", json!([legacy, other])).unwrap();
        host.secret(LEGACY_SECRET, "old-secret");
        allow_verification(&host);
        let before = host.storage()[PROFILES].clone();
        let favorites = |args| host.command("profiles-object-favorites", args).unwrap();
        assert_eq!(favorites(json!({"id":41,"favorites":[]})), json!([]));
        assert_eq!(host.storage()[PROFILES], before);

        let objects = json!([table()]);
        assert_eq!(favorites(json!({"id":41,"favorites":objects})), objects);
        assert_eq!(favorites(json!({"id":42})), json!([]));
        assert_eq!(favorites(json!({"id":42,"favorites":objects})), objects);
        let after = host.storage()[PROFILES].clone();
        let mut under_version: Value = serde_json::from_slice(&after).unwrap();
        assert_eq!(under_version["version"], OBJECT_FAVORITES_CATALOG_VERSION);
        under_version["version"] = QUERY_RECOVERY_CATALOG_VERSION.into();
        assert!(Catalog::decode(Some(&serde_json::to_vec(&under_version).unwrap())).is_err());
        assert_eq!(favorites(json!({"id":41,"favorites":objects})), objects);
        assert_eq!(host.storage()[PROFILES], after);

        host.answer_pick(&[0]).answer_pick(&[0]).answer_input("Renamed connection");
        host.command("profiles-edit", Value::Null).unwrap();
        host.answer_pick(&[0]).answer_pick(&[5]).answer_input("rotated password");
        host.command("profiles-edit", Value::Null).unwrap();
        assert_eq!(favorites(json!({"id":41})), objects);

        host.command("profiles-object-favorites-race", Value::Null).unwrap();
        assert_eq!(favorites(json!({"id":41})).as_array().unwrap().len(), 2);
        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[0]);
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap(), Value::Null);
        assert_eq!(favorites(json!({"id":41})).as_array().unwrap().len(), 2);
        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[1]).answer_input("endpoint password");
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap()["port"], 5555);
        assert_eq!(favorites(json!({"id":41})), json!([]));
        assert_eq!(favorites(json!({"id":42})), objects);

        host.answer_pick(&[1]).answer_pick(&[1]);
        host.command("profiles-forget", Value::Null).unwrap();
        let forgotten: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(forgotten["version"], OBJECT_FAVORITES_CATALOG_VERSION);
        assert!(forgotten.get("object_favorites").is_none());
        assert_eq!(forgotten["profiles"][0]["id"], 41);
    }

    #[test]
    fn connection_organization_is_versioned_and_does_not_change_the_saved_profile() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        let first = legacy_blob()[0].clone();
        let mut second = first.clone();
        second["id"] = 42.into();
        second["name"] = "Support".into();
        host.command("seed-profile", json!([first, second])).unwrap();
        let legacy = host.storage()[PROFILES].clone();
        let initial = host.command("profiles-organize", Value::Null).unwrap();
        let first = initial[0]["profile"].clone();
        let second = initial[1]["profile"].clone();
        assert_eq!(first["id"], 41);
        assert_eq!(second["id"], 42);
        assert_eq!(host.command("profiles-organize", json!([first, {}])).unwrap(), initial);
        assert_eq!(host.storage()[PROFILES], legacy);

        host.command("profiles-organize", json!([first, {"group":"  Réseau  "}])).unwrap();
        let entries = host.command("profiles-organize", json!([second, {"group":"rÉSEAU","pinned":true}])).unwrap();
        assert_eq!(entries[0], json!({"profile":second,"organization":{"group":"Réseau","pinned":true}}));
        assert_eq!(entries[1], json!({"profile":first,"organization":{"group":"Réseau"}}));
        assert_eq!(host.command("profiles-list", Value::Null).unwrap(), json!([first, second]));

        let organized_bytes = host.storage()[PROFILES].clone();
        let mut stored: Value = serde_json::from_slice(&organized_bytes).unwrap();
        assert_eq!(stored["version"], ORGANIZATION_CATALOG_VERSION);
        assert_eq!(stored["organization"], json!({"41":{"group":"Réseau"},"42":{"group":"Réseau","pinned":true}}));
        stored["version"] = OBJECT_FAVORITES_CATALOG_VERSION.into();
        assert!(Catalog::decode(Some(&serde_json::to_vec(&stored).unwrap())).is_err());
        for group in ["", " \t ", "One\nTwo", "Invisible\u{200b}", "Direction\u{202e}"] {
            assert!(host.command("profiles-organize", json!([second, {"group":group}])).is_err(), "{group:?}");
        }
        assert!(host.command("profiles-organize", json!([second, {"group":"x".repeat(61)}])).is_err());
        assert_eq!(host.command("profiles-organize", json!([second, {"group":"RÉSEAU","pinned":true}])).unwrap(), entries);
        assert_eq!(host.storage()[PROFILES], organized_bytes);

        host.command("profiles-organize", json!([second, {}])).unwrap();
        host.command("profiles-organize", json!([first, {}])).unwrap();
        let cleared: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(cleared["version"], ORGANIZATION_CATALOG_VERSION);
        assert!(cleared.get("organization").is_none());
    }

    #[test]
    fn connection_organization_survives_profile_edits_but_duplicates_start_unorganized() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        allow_verification(&host);
        let original = host.command("profiles-list", Value::Null).unwrap()[0].clone();
        let settings = json!({"group":"Maintenance","pinned":true});
        host.command("profiles-organize", json!([original, settings])).unwrap();
        host.answer_pick(&[0]).answer_pick(&[0]).answer_input("Renamed");
        host.command("profiles-edit", Value::Null).unwrap();
        assert!(host.command("profiles-organize", json!([original, {}])).is_err());
        host.answer_pick(&[0]).answer_pick(&[5]).answer_input("rotated password");
        let updated = host.command("profiles-edit", Value::Null).unwrap();
        host.answer_pick(&[0]).answer_input("Copy").answer_input("copy password");
        let duplicate = host.command("profiles-duplicate", Value::Null).unwrap();
        assert_ne!(duplicate["id"], updated["id"]);
        assert!(host.calls().iter().any(|call| matches!(call, Call::QuickPick { items, options }
            if options.title.as_deref() == Some("Duplicate a saved connection")
                && items[0].label == "Pinned · Maintenance · Unclassified · Renamed")));

        let entries = host.command("profiles-organize", Value::Null).unwrap();
        assert_eq!(entries[0], json!({"profile":updated,"organization":settings}));
        assert_eq!(entries[1], json!({"profile":duplicate,"organization":{}}));
        host.answer_pick(&[0]).answer_pick(&[1]);
        host.command("profiles-forget", Value::Null).unwrap();
        let forgotten: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(forgotten["version"], ORGANIZATION_CATALOG_VERSION);
        assert!(forgotten.get("organization").is_none());
        assert_eq!(forgotten["profiles"], json!([duplicate]));
    }

    fn bulk_organization_fixture() -> MockHost {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        let template = legacy_blob()[0].clone();
        let profiles = ["Alpha", "Bravo", "Charlie"].into_iter().enumerate().map(|(index, name)| {
            let mut profile = template.clone();
            profile["id"] = json!(index + 41);
            profile["name"] = json!(name);
            profile
        });
        host.command("seed-profile", json!(profiles.collect::<Vec<_>>())).unwrap();
        host
    }

    #[test]
    fn bulk_move_preserves_latest_pins_and_requires_original_groups() {
        let host = bulk_organization_fixture();
        let list = || host.command("profiles-organize", Value::Null).unwrap();
        let initial = list();
        let alpha = initial[0]["profile"].clone();
        let bravo = initial[1]["profile"].clone();
        let charlie = initial[2]["profile"].clone();
        host.command("profiles-organize", json!([alpha, {"group":"Original"}])).unwrap();
        host.command("profiles-organize", json!([charlie, {"group":"Réseau"}])).unwrap();
        let reviewed = list();
        let selected = [&reviewed[0], &reviewed[1]];
        let move_to = |entries: &[&Value], group| host.command("profiles-bulk-organize", json!({"operation":"move","entries":entries,"group":group}));

        let before = host.storage()[PROFILES].clone();
        assert!(move_to(&[selected[0], selected[0]], "Different").is_err());
        assert_eq!(host.storage()[PROFILES], before);
        host.command("profiles-organize", json!([alpha, {"group":"Original","pinned":true}])).unwrap();
        move_to(&selected, " rÉSEAU ").unwrap();
        let moved = list();
        assert_eq!(moved[0]["organization"], json!({"group":"Réseau","pinned":true}));
        assert_eq!(moved[1]["organization"], json!({"group":"Réseau"}));
        assert_eq!(moved[2]["organization"], json!({"group":"Réseau"}));
        let before = host.storage()[PROFILES].clone();
        move_to(&[&moved[0], &moved[1]], "RÉSEAU").unwrap();
        assert_eq!(host.storage()[PROFILES], before);

        host.command("profiles-organize", json!([bravo, {"group":"Concurrent"}])).unwrap();
        let before = host.storage()[PROFILES].clone();
        let error = move_to(&[&moved[0], &moved[1]], "Different").unwrap_err();
        assert!(error.to_string().contains("Connection groups changed in another window"));
        assert_eq!(host.storage()[PROFILES], before, "stale selection cannot partially move Alpha");
    }

    #[test]
    fn bulk_rename_and_clear_require_complete_membership_and_never_merge_groups() {
        let host = bulk_organization_fixture();
        let list = || host.command("profiles-organize", Value::Null).unwrap();
        let initial = list();
        let alpha = &initial[0]["profile"];
        let bravo = &initial[1]["profile"];
        let charlie = &initial[2]["profile"];
        host.command("profiles-organize", json!([alpha, {"group":"Ops"}])).unwrap();
        host.command("profiles-organize", json!([bravo, {"group":"Ops"}])).unwrap();
        host.command("profiles-organize", json!([charlie, {"group":"Other"}])).unwrap();
        let reviewed = list();
        let rename = |new| host.command("profiles-bulk-organize", json!({"operation":"rename","entries":[reviewed[0],reviewed[1]],"group":"Ops","new":new}));
        let clear = |entries: &[&Value], group| host.command("profiles-bulk-organize", json!({"operation":"clear","entries":entries,"group":group}));

        let before = host.storage()[PROFILES].clone();
        assert!(rename("oTHER").unwrap_err().to_string().contains("group already uses that name"));
        rename("Ops").unwrap();
        assert_eq!(host.storage()[PROFILES], before);

        host.command("profiles-organize", json!([charlie, {"group":"Ops"}])).unwrap();
        let before = host.storage()[PROFILES].clone();
        assert!(rename("OPS").unwrap_err().to_string().contains("groups changed in another window"));
        assert!(clear(&[&reviewed[0], &reviewed[1]], "Ops").is_err());
        assert_eq!(host.storage()[PROFILES], before);

        host.command("profiles-organize", json!([charlie, {"group":"Other"}])).unwrap();
        host.command("profiles-organize", json!([alpha, {"group":"Ops","pinned":true}])).unwrap();
        rename("OPS").unwrap();
        let renamed = list();
        assert_eq!(renamed[0]["organization"], json!({"group":"OPS","pinned":true}));
        assert_eq!(renamed[1]["organization"], json!({"group":"OPS"}));
        clear(&[&renamed[0], &renamed[1]], "OPS").unwrap();
        let cleared = list();
        assert_eq!(cleared[0]["organization"], json!({"pinned":true}));
        assert_eq!(cleared[1]["organization"], json!({}));
        assert_eq!(cleared[2]["organization"], json!({"group":"Other"}));
    }

    fn client_fixture(host: &MockHost) -> (String, String) {
        let chain = "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n".to_owned();
        // The mock probe accepts this framing and it spans more than one keychain item.
        let key = format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", "A".repeat(3000));
        host.file("certs/client.crt", chain.as_bytes().to_vec());
        host.file("certs/client.key", key.as_bytes().to_vec());
        (chain, key)
    }

    fn stored_credential(host: &MockHost, profile: &Profile) -> Value {
        let secrets = host.secrets();
        let payload = profile.credential_keys().iter().map(|key| secrets.get(key).unwrap().as_str()).collect::<String>();
        serde_json::from_str(&payload).unwrap()
    }

    #[test]
    fn client_credentials_stay_in_keychain_and_password_rotation_keeps_the_pair() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        allow_verification(&host);
        let (certificate, key) = client_fixture(&host);
        host.answer_pick(&[0])
            .answer_input("alice@db.example:5432 payroll")
            .answer_input("Payroll")
            .answer_pick(&[2])
            .answer_pick(&[2])
            .answer_pick(&[0])
            .answer_pick(&[0])
            .answer_input("initial password");
        let added: Profile = serde_json::from_value(host.command("profiles-add", Value::Null).unwrap()).unwrap();
        assert!(added.client_certificate && added.credential_chunks >= 2);
        assert!(!added.uses_loopback_plaintext());
        let catalog: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(catalog["version"], CLIENT_CERTIFICATE_CATALOG_VERSION);
        let saved = catalog.to_string();
        assert!(!saved.contains("PRIVATE KEY") && !saved.contains("client.crt") && !saved.contains("initial password"));
        let expected_pair = json!({"certificate_pem": certificate, "private_key_pem": key});
        assert_eq!(stored_credential(&host, &added), json!({"password":"initial password", "client_identity":expected_pair}));

        host.answer_pick(&[0]).answer_pick(&[5]).answer_input("rotated password");
        let edited: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert_eq!(edited.id, added.id);
        assert_eq!(stored_credential(&host, &edited), json!({"password":"rotated password", "client_identity":expected_pair}));
        assert!(added.credential_keys().iter().all(|key| !host.secrets().contains_key(key)));

        host.answer_pick(&[0]).answer_pick(&[7]).answer_pick(&[1]).answer_input("new password");
        let edited: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert!(!edited.client_certificate);
        assert_eq!(edited.credential_chunks, 0);
        assert_eq!(host.secrets(), [(edited.secret_key(), "new password".into())].into());
        let catalog: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(catalog["version"], CLIENT_CERTIFICATE_CATALOG_VERSION);
    }

    #[test]
    fn multipart_credential_requires_every_reservation_and_cleans_failed_parts() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-multipart-reservation", Value::Null).unwrap();
        assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
        assert_eq!(host.command("profiles-list", Value::Null).unwrap()[0]["id"], 41);
    }

    #[test]
    fn saved_column_layouts_upgrade_the_catalog_and_keep_the_version_after_deletion() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-seed-table-view", Value::Null).unwrap();
        let mut legacy: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(legacy["version"], TABLE_VIEWS_CATALOG_VERSION);
        assert!(legacy["table_views"]["views"][0].get("columns").is_none());
        for version in CATALOG_VERSION..COLUMN_LAYOUT_CATALOG_VERSION {
            legacy["version"] = json!(version);
            assert!(Catalog::decode(Some(&serde_json::to_vec(&legacy).unwrap())).is_ok());
        }
        host.command("profiles-delete-table-view", Value::Null).unwrap();
        host.command("profiles-seed-table-view", json!({"browse":{"filters":[],"sorts":[]}, "columns":[]})).unwrap();
        let mut saved: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(saved["version"], COLUMN_LAYOUT_CATALOG_VERSION);
        assert_eq!(saved["table_views"]["views"][0]["columns"], json!([]));
        saved["version"] = json!(CLIENT_CERTIFICATE_CATALOG_VERSION);
        let err = Catalog::decode(Some(&serde_json::to_vec(&saved).unwrap())).unwrap_err();
        assert!(err.to_string().contains("column layout requires a newer profile catalog"));

        host.command("profiles-delete-table-view", Value::Null).unwrap();
        let deleted: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(deleted["version"], COLUMN_LAYOUT_CATALOG_VERSION);
        assert_eq!(deleted["table_views"]["views"], json!([]));
    }

    #[test]
    fn duplicate_and_endpoint_edit_of_mtls_profiles_require_fresh_files() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        allow_verification(&host);
        let (certificate, key) = client_fixture(&host);
        let mut profiles = legacy_blob();
        profiles[0]["client_certificate"] = json!(true);
        profiles[0]["credential_chunks"] = json!(1);
        profiles[0]["local_plaintext"] = json!(false);
        assert!(Catalog::decode(Some(&serde_json::to_vec(&profiles).unwrap())).is_err());
        host.command("seed-profile", json!({"version":CLIENT_CERTIFICATE_CATALOG_VERSION, "profiles":profiles})).unwrap();

        // Neither operation needs the old keychain item. Only the user-selected pair is used.
        host.answer_pick(&[0]).answer_input("Copy").answer_pick(&[0]).answer_pick(&[0]).answer_input("copy password");
        let copied: Profile = serde_json::from_value(host.command("profiles-duplicate", Value::Null).unwrap()).unwrap();
        assert_ne!(copied.id, 41);
        let expected_pair = json!({"certificate_pem": certificate, "private_key_pem": key});
        assert_eq!(stored_credential(&host, &copied), json!({"password":"copy password", "client_identity":expected_pair}));

        host.answer_pick(&[0])
            .answer_pick(&[1])
            .answer_input("alice@127.0.0.1:5555 analytics")
            .answer_pick(&[0])
            .answer_pick(&[0])
            .answer_input("endpoint password");
        let revised: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert_eq!(revised.id, 41);
        assert_eq!(revised.port, 5555);
        assert_eq!(stored_credential(&host, &revised), json!({"password":"endpoint password", "client_identity":expected_pair}));
        let calls = host.calls();
        assert!(calls.iter().all(|call| !matches!(call, Call::SecretGet(_))));
        assert_eq!(calls.iter().filter(|call| matches!(call, Call::ReadFile(uri) if uri.ends_with("client.key"))).count(), 2);
    }

    #[test]
    fn duplicate_uses_new_identity_and_password_without_copying_saved_work() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-seed-query", Value::Null).unwrap();
        host.command("profiles-seed-table-view", Value::Null).unwrap();
        let before = host.storage()[PROFILES].clone();
        let original: Profile = serde_json::from_value(host.command("profiles-list", Value::Null).unwrap()[0].clone()).unwrap();
        allow_verification(&host);

        host.answer_pick(&[0]).answer_input("Analytics copy").dismiss_input();
        assert_eq!(host.command("profiles-duplicate", Value::Null).unwrap(), Value::Null);
        assert_eq!(host.storage()[PROFILES], before);
        assert!(host.calls().iter().all(|call| !matches!(call, Call::SecretSet { .. })));
        assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(_))));

        host.answer_pick(&[0]).answer_input("Analytics copy").answer_input("independent password");
        let duplicate: Profile = serde_json::from_value(host.command("profiles-duplicate", Value::Null).unwrap()).unwrap();
        assert_eq!(duplicate.name, "Analytics copy");
        assert_ne!(duplicate.id, original.id);
        assert_ne!(duplicate.credential_revision, original.credential_revision);
        let mut original_metadata = original.clone();
        original_metadata.name.clone_from(&duplicate.name);
        original_metadata.id = duplicate.id;
        original_metadata.credential_revision = duplicate.credential_revision;
        assert_eq!(duplicate, original_metadata);
        assert_eq!(host.secrets(), [(original.secret_key(), "old-secret".into()), (duplicate.secret_key(), "independent password".into())].into());
        assert!(host.calls().iter().all(|call| !matches!(call, Call::SecretGet(_))));
        let calls = host.calls();
        let probe = calls.iter().position(|call| matches!(call, Call::Spawn(command) if command.args == ["verify-profile"])).unwrap();
        let write = calls.iter().position(|call| matches!(call, Call::SecretSet { .. })).unwrap();
        assert!(probe < write);
        let saved_before: Value = serde_json::from_slice(&before).unwrap();
        let saved_after: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(saved_after["queries"], saved_before["queries"]);
        assert_eq!(saved_after["table_views"], saved_before["table_views"]);
        assert_eq!(saved_after["profiles"][0], serde_json::to_value(&original).unwrap());
    }

    #[test]
    fn duplicate_rolls_back_its_password_when_source_changes_during_keychain_write() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-duplicate-race", Value::Null).unwrap();
        let saved = host.command("profiles-list", Value::Null).unwrap();
        assert_eq!(saved.as_array().unwrap().len(), 1);
        assert_eq!(saved[0]["environment"], "production");
        assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
    }

    #[test]
    fn duplicate_obeys_profile_cap_before_requesting_credentials() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        let template = legacy_blob()[0].clone();
        let full: Vec<_> = (1..=MAX_PROFILES)
            .map(|id| {
                let mut profile = template.clone();
                profile["id"] = json!(id);
                profile
            })
            .collect();
        host.command("seed-profile", json!(full)).unwrap();
        host.answer_pick(&[0]);
        let error = host.command("profiles-duplicate", Value::Null).unwrap_err();
        assert!(error.to_string().contains("Remove an unused profile"));
        assert!(host.calls().iter().all(|call| !matches!(call, Call::InputBox(_) | Call::SecretGet(_) | Call::SecretSet { .. })));
    }

    #[test]
    fn parses_profile_address_without_a_password() {
        let profile = parse("alice@[::1]:5544 analytics prod", Engine::Postgres).unwrap();
        assert_eq!(profile.host, "::1");
        assert_eq!(profile.port, 5544);
        assert_eq!(profile.database, "analytics prod");
        assert_eq!(profile.user, "alice");
        assert!(!profile.local_plaintext);
        assert!(parse("alice:password@localhost app", Engine::Postgres).is_err());
        assert!(parse("mysql://alice@localhost/app", Engine::Postgres).is_err());
        assert!(parse("alice@localhost:0 app", Engine::Postgres).is_err());
    }

    #[test]
    fn legacy_profiles_keep_their_credentials_and_enter_production_read_only() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        allow_verification(&host);
        let legacy = host.command("profiles-list", Value::Null).unwrap();
        let profile: Profile = serde_json::from_value(legacy[0].clone()).unwrap();
        assert_eq!(profile.secret_key(), LEGACY_SECRET);
        assert_eq!(profile.environment, Environment::Unclassified);
        assert!(!profile.allows_writes());
        assert!(profile.uses_loopback_plaintext());

        host.answer_pick(&[0]).answer_pick(&[2]).answer_pick(&[2]).answer_pick(&[0]);
        let edited: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert_eq!(edited.id, profile.id);
        assert_eq!(edited.environment, Environment::Production);
        assert!(!edited.local_plaintext);
        assert!(!edited.uses_loopback_plaintext());
        assert!(!edited.allows_writes());
        assert_eq!(host.secrets().get(LEGACY_SECRET).map(String::as_str), Some("old-secret"));
        assert!(host.command("profiles-current", legacy[0].clone()).is_err());

        host.answer_pick(&[0]).answer_pick(&[3]);
        assert!(host.command("profiles-edit", Value::Null).unwrap_err().to_string().contains("read-only"));
    }

    #[test]
    fn changing_the_endpoint_requires_a_new_password_and_retires_the_old_secret() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        allow_verification(&host);

        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:6550 payroll").dismiss_input();
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap(), Value::Null);
        assert_eq!(host.secrets().get(LEGACY_SECRET).map(String::as_str), Some("old-secret"));
        assert_eq!(host.storage()[PROFILES], serde_json::to_vec(&legacy_blob()).unwrap());

        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:6550 payroll").answer_input("new-secret");
        let changed: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert_eq!(changed.port, 6550);
        assert_eq!(changed.database, "payroll");
        assert_ne!(changed.secret_key(), LEGACY_SECRET);
        assert_eq!(host.secrets(), [(changed.secret_key(), "new-secret".into())].into());

        let stored = String::from_utf8(host.storage()[PROFILES].clone()).unwrap();
        assert!(!stored.contains("new-secret"));
        assert!(!stored.contains("old-secret"));
    }

    #[test]
    fn cancelled_removal_keeps_the_profile_and_confirmed_removal_deletes_the_password() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-seed-query", Value::Null).unwrap();
        host.command("profiles-seed-table-view", Value::Null).unwrap();

        host.answer_pick(&[0]).answer_pick(&[0]);
        host.command("profiles-forget", Value::Null).unwrap();
        assert!(!host.calls().iter().any(|call| matches!(call, Call::SecretDelete(_))));
        assert_eq!(host.command("profiles-list", Value::Null).unwrap().as_array().map(Vec::len), Some(1));
        assert!(String::from_utf8_lossy(&host.storage()[PROFILES]).contains("SELECT 41"));
        assert!(String::from_utf8_lossy(&host.storage()[PROFILES]).contains("Inventory view"));

        host.answer_pick(&[0]).answer_pick(&[1]);
        host.command("profiles-forget", Value::Null).unwrap();
        assert!(host.secrets().is_empty());
        assert_eq!(host.command("profiles-list", Value::Null).unwrap(), json!([]));
        assert!(!String::from_utf8_lossy(&host.storage()[PROFILES]).contains("SELECT 41"));
        assert!(!String::from_utf8_lossy(&host.storage()[PROFILES]).contains("Inventory view"));
    }

    #[test]
    fn endpoint_edit_clears_only_its_table_views_after_confirmation() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        allow_verification(&host);
        host.command("profiles-seed-table-view", Value::Null).unwrap();
        host.command("profiles-seed-query", Value::Null).unwrap();
        let before = host.storage()[PROFILES].clone();
        assert_eq!(serde_json::from_slice::<Value>(&before).unwrap()["version"], TABLE_VIEWS_CATALOG_VERSION);

        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[0]);
        assert_eq!(host.command("profiles-edit", Value::Null).unwrap(), Value::Null);
        assert_eq!(host.storage()[PROFILES], before);

        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[1]).answer_input("new password");
        let edited = host.command("profiles-edit", Value::Null).unwrap();
        assert_eq!(edited["port"], 5555);
        let catalog: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(catalog["table_views"]["views"], json!([]));
        assert_eq!(catalog["queries"]["queries"][0]["sql"], "SELECT 41");
    }

    #[test]
    fn an_endpoint_edit_preserves_views_created_during_the_keychain_prompt() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-table-view-race", Value::Null).unwrap();
        assert_eq!(host.command("profiles-list", Value::Null).unwrap()[0]["port"], 5544);
        assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
    }

    #[test]
    fn scoped_edit_rechecks_availability_before_metadata_or_keychain_writes() {
        for (action, available_checks, input, probes) in [(0, 4, "Cannot rename", 0), (5, 6, "Cannot rotate", 1)] {
            let host = MockHost::new();
            host.activate::<ProfileTest>().unwrap();
            seed_legacy(&host);
            allow_verification(&host);
            let before = host.storage()[PROFILES].clone();
            host.answer_pick(&[0]).answer_pick(&[action]).answer_input(input);
            let error = host.command("profiles-edit-while-available", json!(available_checks)).unwrap_err();
            assert!(error.to_string().contains("has an open workspace"));
            assert_eq!(host.storage()[PROFILES], before);
            assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
            let calls = host.calls();
            assert_eq!(calls.iter().filter(|call| matches!(call, Call::Spawn(_))).count(), probes);
            assert!(!calls.iter().any(|call| matches!(call, Call::SecretSet { .. })));
        }
    }

    #[test]
    fn failed_profile_verification_preserves_original_metadata_and_credentials() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-seed-table-view", Value::Null).unwrap();
        host.command("profiles-seed-query", Value::Null).unwrap();
        let before = host.storage()[PROFILES].clone();
        verification_fixture(&host, json!({"error": "Fixture database verification failed."}));

        // Endpoint change, password rotation, TLS change, then duplicate with a freshly entered password.
        host.answer_pick(&[0]).answer_pick(&[1]).answer_input("alice@127.0.0.1:5555 analytics").answer_pick(&[1]).answer_input("candidate password");
        assert!(host.command("profiles-edit", Value::Null).is_err());
        host.answer_pick(&[0]).answer_pick(&[5]).answer_input("rotated password");
        assert!(host.command("profiles-edit", Value::Null).is_err());
        host.answer_pick(&[0]).answer_pick(&[4]).answer_pick(&[0]);
        assert!(host.command("profiles-edit", Value::Null).is_err());
        host.answer_pick(&[0]).answer_pick(&[2]).answer_pick(&[2]).answer_pick(&[0]);
        assert!(host.command("profiles-edit", Value::Null).is_err());
        host.answer_pick(&[0]).answer_input("Duplicate candidate").answer_input("duplicate password");
        assert!(host.command("profiles-duplicate", Value::Null).is_err());

        assert_eq!(host.storage()[PROFILES], before, "failed verification must preserve metadata, saved views, and saved queries");
        assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
        let calls = host.calls();
        assert_eq!(calls.iter().filter(|call| matches!(call, Call::Spawn(command) if command.args == ["verify-profile"])).count(), 5);
        assert_eq!(calls.iter().filter(|call| matches!(call, Call::SecretGet(key) if key == LEGACY_SECRET)).count(), 2);
        assert!(calls.iter().all(|call| !matches!(call, Call::SecretSet { .. } | Call::SecretDelete(_))));
    }

    #[test]
    fn new_profile_requires_positive_verification_before_reserving_storage() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        verification_fixture(&host, json!({}));
        host.answer_pick(&[0])
            .answer_input("alice@db.example:5432 payroll")
            .answer_input("Payroll")
            .answer_pick(&[2])
            .answer_pick(&[0])
            .answer_input("candidate password");
        assert!(host.command("profiles-add", Value::Null).is_err());
        assert!(!host.storage().contains_key(PROFILES));
        assert!(host.secrets().is_empty());
        assert!(host.calls().iter().all(|call| !matches!(call, Call::SecretSet { .. })));
    }

    #[test]
    fn changing_tls_and_password_recovers_a_legacy_profile_with_no_secret() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        let mut legacy = legacy_blob();
        legacy[0]["ca_certificate_pem"] = json!("x".repeat(MAX_CA_BYTES as usize + 1));
        legacy[0]["local_plaintext"] = json!(false);
        host.command("seed-profile", legacy).unwrap();
        host.command("profiles-seed-table-view", Value::Null).unwrap();
        host.command("profiles-seed-query", Value::Null).unwrap();
        let before: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        allow_verification(&host);

        host.answer_pick(&[0]).answer_pick(&[6]).answer_pick(&[0]).answer_input("recovered password");
        let edited: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert_eq!(edited.id, 41);
        assert!(edited.ca_certificate_pem.is_none());
        assert_ne!(edited.secret_key(), LEGACY_SECRET);
        assert_eq!(host.secrets(), [(edited.secret_key(), "recovered password".into())].into());
        assert!(host.calls().iter().all(|call| !matches!(call, Call::SecretGet(_))));
        let after: Value = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(after["table_views"], before["table_views"]);
        assert_eq!(after["queries"], before["queries"]);
    }

    #[test]
    fn concurrent_profile_removal_cannot_resurrect_queries() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.command("profiles-seed-query", Value::Null).unwrap();
        host.command("profiles-query-forget-race", Value::Null).unwrap();
        let catalog = host.storage();
        let stored = String::from_utf8_lossy(&catalog[PROFILES]);
        assert!(!stored.contains("SELECT 41"));
        assert!(stored.contains("SELECT 42"));
    }

    #[test]
    fn unfinished_credentials_are_retried_when_their_reservation_expires() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        host.secret("interrupted-key", "old");
        host.secret("active-reservation", "new");
        host.command(
            "seed-profile",
            json!({
                "version": CATALOG_VERSION,
                "profiles": [],
                "retired": [
                    {"key": "interrupted-key", "retry_after": 0},
                    {"key": "active-reservation", "retry_after": u64::MAX}
                ]
            }),
        )
        .unwrap();
        host.command("profiles-add", Value::Null).unwrap();
        assert_eq!(host.secrets(), [("active-reservation".into(), "new".into())].into());
        let stored: Catalog = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert_eq!(stored.retired.len(), 1);
        assert_eq!(stored.retired[0].key, "active-reservation");
    }

    #[test]
    fn catalog_retries_a_cas_conflict_and_preserves_the_unrelated_profile() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        assert_eq!(host.command("profiles-unrelated-conflict", Value::Null).unwrap(), json!(2));
        let saved = host.command("profiles-list", Value::Null).unwrap();
        assert_eq!(saved.as_array().map(Vec::len), Some(2));
        assert_eq!(saved[0]["name"], "Other connection");
        assert_eq!(saved[1]["name"], "Renamed connection");
        assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
    }

    #[test]
    fn persistent_cas_conflicts_return_an_error_without_replacing_the_latest_metadata() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        let conflict = host.command("profiles-contention", Value::Null).unwrap();
        assert_eq!(conflict["attempts"], json!(CATALOG_ATTEMPTS));
        assert!(conflict["error"].as_str().unwrap().contains("another window"));
        let saved = host.command("profiles-list", Value::Null).unwrap();
        assert_eq!(saved[0]["name"], format!("Concurrent edit {CATALOG_ATTEMPTS}"));
    }

    #[test]
    fn a_concurrent_profile_restriction_aborts_password_rotation_and_cleans_only_its_reservation() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        let error = host.command("profiles-stale-rotation", Value::Null).unwrap();
        assert!(error.as_str().unwrap().contains("profile changed"));
        let saved = host.command("profiles-list", Value::Null).unwrap();
        assert_eq!(saved[0]["environment"], "production");
        assert_eq!(saved[0]["credential_revision"], 0);
        assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
        let stored: Catalog = serde_json::from_slice(&host.storage()[PROFILES]).unwrap();
        assert!(stored.retired.is_empty());
    }

    #[test]
    fn production_profile_imports_a_public_ca_without_leaking_password_into_storage() {
        const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n";
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        allow_verification(&host);
        host.file("certs/enterprise.crt", CERTIFICATE.as_bytes().to_vec());
        host.answer_pick(&[0])
            .answer_input("alice@db.example:5432 payroll")
            .answer_input("Payroll")
            .answer_pick(&[2])
            .answer_pick(&[1])
            .answer_pick(&[0])
            .answer_input("only-in-keychain");
        let profile: Profile = serde_json::from_value(host.command("profiles-add", Value::Null).unwrap()).unwrap();
        assert_eq!(profile.environment, Environment::Production);
        assert_eq!(profile.ca_certificate_pem.as_deref(), Some(CERTIFICATE));
        assert!(!profile.allows_writes());
        assert!(!profile.local_plaintext);
        let storage = String::from_utf8(host.storage()[PROFILES].clone()).unwrap();
        assert!(!storage.contains("only-in-keychain"));
        assert_eq!(host.secrets().get(&profile.secret_key()).map(String::as_str), Some("only-in-keychain"));
        let privkey = format!("{CERTIFICATE}-----BEGIN PRIVATE KEY-----\nQUJD\n-----END PRIVATE KEY-----");
        assert!(validate_certificate_bundle(privkey.into_bytes()).is_err());
    }

    #[test]
    fn bad_and_oversized_workspace_certificates_leave_the_previous_connection_intact() {
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        seed_legacy(&host);
        host.file("bad.pem", b"-----BEGIN PRIVATE KEY-----\nQUJD\n-----END PRIVATE KEY-----".to_vec());
        host.file("oversized.crt", vec![0; MAX_CA_BYTES as usize + 1]);

        host.answer_pick(&[0]).answer_pick(&[4]).answer_pick(&[1]).answer_pick(&[0]);
        let invalid = host.command("profiles-edit", Value::Null).unwrap_err().to_string();
        assert!(invalid.contains("only CERTIFICATE"), "{invalid}");

        host.answer_pick(&[0]).answer_pick(&[4]).answer_pick(&[1]).answer_pick(&[1]);
        let oversized = host.command("profiles-edit", Value::Null).unwrap_err().to_string();
        assert!(oversized.contains("32 KiB"), "{oversized}");
        assert!(!host.calls().iter().any(|call| matches!(call, Call::ReadFile(uri) if uri.ends_with("oversized.crt"))));
        assert_eq!(host.storage()[PROFILES], serde_json::to_vec(&legacy_blob()).unwrap());
        assert_eq!(host.secrets(), [(LEGACY_SECRET.into(), "old-secret".into())].into());
    }

    #[test]
    fn development_plaintext_and_custom_ca_are_mutually_exclusive() {
        const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n";
        let host = MockHost::new();
        host.activate::<ProfileTest>().unwrap();
        allow_verification(&host);
        host.file("enterprise.pem", CERTIFICATE.as_bytes().to_vec());
        host.answer_pick(&[1]).answer_input("alice@127.0.0.1 app").answer_input("Local").answer_pick(&[0]).answer_pick(&[2]).answer_input("keychain-only");
        let added: Profile = serde_json::from_value(host.command("profiles-add", Value::Null).unwrap()).unwrap();
        assert!(added.uses_loopback_plaintext());

        host.answer_pick(&[0]).answer_pick(&[4]).answer_pick(&[1]).answer_pick(&[0]);
        let secured: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert_eq!(secured.ca_certificate_pem.as_deref(), Some(CERTIFICATE));
        assert!(!secured.uses_loopback_plaintext());
        assert_eq!(secured.secret_key(), added.secret_key());

        host.answer_pick(&[0]).answer_pick(&[4]).answer_pick(&[2]);
        let plaintext: Profile = serde_json::from_value(host.command("profiles-edit", Value::Null).unwrap()).unwrap();
        assert!(plaintext.uses_loopback_plaintext());
        assert!(plaintext.ca_certificate_pem.is_none());
    }

    #[test]
    fn moving_a_reviewed_staging_profile_to_production_revokes_writes() {
        let mut profile = parse("alice@db.example:5432 payroll", Engine::Postgres).unwrap();
        set_environment(&mut profile, Environment::Staging);
        profile.access = Access::ReviewWrites;
        assert!(profile.allows_writes());
        set_environment(&mut profile, Environment::Production);
        assert_eq!(profile.access, Access::ReadOnly);
        assert!(!profile.allows_writes());
        profile.access = Access::ReviewWrites;
        assert!(!profile.allows_writes(), "production remains read-only even if the persisted access is inconsistent");
    }
}
