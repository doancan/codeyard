use std::collections::HashSet;

use codeyard_extension::prelude::{Context, Error, Result};
use serde::{Deserialize, Serialize};

use crate::driver::Source;
use crate::query_files::{self, Destination, ReadOptions, SelectedFile};
use crate::query_library::{SavedQuery, validate_name, validate_sql};

const VERSION: u8 = 1;
const MAX_QUERIES: usize = 64;
const MAX_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const SUFFIX: &str = ".codeyard-queries.json";

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bundle {
    pub version: u8,
    pub queries: Vec<Entry>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub name: String,
    pub sql: String,
}

impl Bundle {
    pub(crate) fn from_saved(queries: &[SavedQuery]) -> Result<Self> {
        let bundle = Self { version: VERSION, queries: queries.iter().map(|query| Entry { name: query.name.clone(), sql: query.sql.clone() }).collect() };
        bundle.validate()?;
        Ok(bundle)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.version != VERSION {
            return Err(Error::Invalid("This saved query bundle uses an unsupported version.".into()));
        }
        if self.queries.is_empty() || self.queries.len() > MAX_QUERIES {
            return Err(Error::Invalid(format!("A saved query bundle must contain 1–{MAX_QUERIES} queries.")));
        }
        let mut names = HashSet::new();
        for entry in &self.queries {
            if !names.insert(validate_name(&entry.name)?.to_lowercase()) {
                return Err(Error::Invalid("A saved query bundle cannot contain duplicate query names.".into()));
            }
            validate_sql(&entry.sql)?;
        }
        Ok(())
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let bundle: Self = serde_json::from_slice(bytes).map_err(|_| Error::Invalid("This file is not a valid Codeyard saved query bundle.".into()))?;
        bundle.validate()?;
        Ok(bundle)
    }
}

pub(crate) struct ImportedBundle {
    pub bundle: Bundle,
    file: SelectedFile,
}

impl ImportedBundle {
    pub(crate) fn check_current(&self, ctx: &Context) -> Result<()> {
        self.file.check_current(ctx)
    }
}

pub(crate) async fn import(ctx: &Context, source: &Source) -> Result<Option<ImportedBundle>> {
    let options = ReadOptions {
        suffix: SUFFIX,
        kind: "query bundle",
        title: "Choose a saved query bundle",
        placeholder: "Search query bundles",
        max_bytes: MAX_BYTES,
        limit_error,
    };
    let Some((file, bytes)) = query_files::read_selected(ctx, Some(source), options).await? else { return Ok(None) };
    let bundle = Bundle::decode(&bytes)?;
    Ok(Some(ImportedBundle { bundle, file }))
}

pub(crate) async fn export_destination(ctx: &Context, source: &Source) -> Result<Option<Destination>> {
    query_files::choose_destination(ctx, Some(source), SUFFIX, "New workspace-relative query bundle path", format!("saved-queries{SUFFIX}")).await
}

fn limit_error() -> Error {
    Error::Invalid("Choose a saved query bundle that is 2 MiB or smaller.".into())
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::json;

    use super::*;

    #[test]
    fn exports_exact_sql_without_saved_library_metadata() {
        let sql = "\t-- İstanbul 🦀\r\nSELECT '{{name}}';\r\n \t";
        let saved: SavedQuery = serde_json::from_value(json!({"id":440,"name":"Named query","sql":sql,"profile_id":81,"revision":2})).unwrap();
        let bundle = Bundle::from_saved(&[saved]).unwrap();
        let encoded = serde_json::to_vec(&bundle).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&encoded).unwrap(), json!({"version":1,"queries":[{"name":"Named query","sql":sql}]}));
        assert_eq!(Bundle::decode(&encoded).unwrap(), bundle);
    }

    #[test]
    fn rejects_invalid_bundle_structure_and_duplicate_names() {
        let valid_query = json!({"name":"Orders","sql":"SELECT 1"});
        for invalid in [
            json!({"version":2,"queries":[valid_query]}),
            json!({"version":1,"queries":[]}),
            json!({"version":1,"queries":[valid_query],"profile_id":81}),
            json!({"version":1,"queries":[{"name":"Orders","sql":"SELECT 1","id":440}]}),
            json!({"version":1,"queries":[valid_query,{"name":" orders ","sql":"SELECT 2"}]}),
            json!({"version":1,"queries":[{"name":"Orders","sql":" \t\r\n"}]}),
            json!({"version":1,"queries":[{"name":"Orders","sql":"SELECT \0"}]}),
            json!({"version":1,"queries":[{"name":"x".repeat(81),"sql":"SELECT 1"}]}),
            json!({"version":1,"queries":[{"name":"Orders","sql":"x".repeat(4097)}]}),
        ] {
            assert!(Bundle::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(), "{invalid}");
        }
        let queries: Vec<_> = (0..MAX_QUERIES).map(|index| Entry { name: format!("Query {index}"), sql: "SELECT 1".into() }).collect();
        let mut bundle = Bundle { version: VERSION, queries };
        assert!(bundle.validate().is_ok());
        bundle.queries.push(Entry { name: "Extra".into(), sql: "SELECT 1".into() });
        assert!(bundle.validate().is_err());
    }
}
