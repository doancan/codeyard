use std::net::Ipv6Addr;

use codeyard_extension::prelude::{Error, Result};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};

use crate::driver::{Engine, Profile};
use crate::profiles::{self, Environment};

const VERSION: u8 = 1;
pub(crate) const MAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Template {
    pub version: u8,
    pub name: String,
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub environment: Environment,
}

impl Template {
    pub(crate) fn from_profile(profile: &Profile) -> Result<Self> {
        let template = Self {
            version: VERSION,
            name: profile.name.clone(),
            engine: profile.engine,
            host: profile.host.clone(),
            port: profile.port,
            database: profile.database.clone(),
            user: profile.user.clone(),
            environment: profile.environment,
        };
        template.to_profile()?;
        Ok(template)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(Error::Invalid("Choose a connection template of 32 KiB or smaller.".into()));
        }
        let template: Self = serde_json::from_slice(bytes).map_err(|_| Error::Invalid("Choose a valid Codeyard connection template JSON file.".into()))?;
        template.to_profile()?;
        Ok(template)
    }

    pub(crate) fn to_profile(&self) -> Result<Profile> {
        if self.version != VERSION {
            return Err(Error::Invalid("The connection template uses an unsupported version.".into()));
        }
        let scheme = match self.engine {
            Engine::Postgres => "postgresql",
            Engine::Mysql => "mysql",
            Engine::Sqlite => return Err(Error::Invalid("Choose a PostgreSQL or MySQL connection template.".into())),
        };
        let valid_text = |value: &str, max| !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control);
        if !valid_text(&self.name, 80)
            || !valid_text(&self.database, 256)
            || !valid_text(&self.user, 256)
            || self.host.len() > 255
            || self.host.is_empty()
            || self.host.chars().any(char::is_whitespace)
            || self.host.chars().any(char::is_control)
            || self.host.contains([',', '/', '\\', '[', ']', '%', '@', '?', '#'])
            || (self.host.contains(':') && self.host.parse::<Ipv6Addr>().is_err())
            || self.port == 0
        {
            return Err(Error::Invalid("The connection template has an invalid name or endpoint.".into()));
        }

        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        let user = utf8_percent_encode(&self.user, NON_ALPHANUMERIC);
        let database = utf8_percent_encode(&self.database, NON_ALPHANUMERIC);
        let endpoint = format!("{scheme}://{user}@{host}:{}/{}", self.port, database);
        let mut candidate = profiles::parse(&endpoint, self.engine)?;
        if candidate.host != self.host || candidate.port != self.port || candidate.user != self.user || candidate.database != self.database {
            return Err(Error::Invalid("Use a canonical server address in the connection template.".into()));
        }
        candidate.name.clone_from(&self.name);
        candidate.environment = self.environment;
        Ok(candidate)
    }
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::json;

    use super::*;

    #[test]
    fn preserves_only_shareable_connection_fields() {
        let mut profile = profiles::parse("postgresql://first%40last@[::1]:5444/my%20database", Engine::Postgres).unwrap();
        profile.name = "Shared database".into();
        profile.id = 41;
        profile.credential_revision = 72;
        profile.credential_chunks = 3;
        profile.client_certificate = true;
        profile.ca_certificate_pem = Some("fixture CA".into());
        profile.local_plaintext = true;
        profile.environment = Environment::Development;
        profile.access = profiles::Access::ReviewWrites;
        let original = Template::from_profile(&profile).unwrap();
        let expected = json!({"version":1,"name":"Shared database","engine":"postgres","host":"::1","port":5444,"database":"my database","user":"first@last","environment":"development"});
        assert_eq!(serde_json::to_value(&original).unwrap(), expected);

        let template = Template::decode(&serde_json::to_vec(&expected).unwrap()).unwrap();
        let candidate = template.to_profile().unwrap();
        assert_eq!(template, original);
        assert_eq!(candidate.id, 0);
        assert_eq!(candidate.credential_revision, 0);
        assert_eq!(candidate.credential_chunks, 0);
        assert!(!candidate.local_plaintext && !candidate.client_certificate && candidate.ca_certificate_pem.is_none());
        assert_eq!(candidate.access, profiles::Access::ReadOnly);
    }

    #[test]
    fn rejects_repurposed_fields_and_invalid_endpoints() {
        let valid = json!({"version":1,"name":"Shared database","engine":"mysql","host":"localhost","port":3306,"database":"analytics","user":"alice","environment":"production"});
        for (key, value) in [
            ("version", json!(2)),
            ("engine", json!("sqlite")),
            ("name", json!("x".repeat(81))),
            ("host", json!("other.example@localhost")),
            ("host", json!("localhost/path")),
            ("host", json!("localhost,other.example")),
            ("host", json!("local%68ost")),
            ("host", json!("localhost:5433")),
            ("port", json!(0)),
            ("database", json!(" \n")),
            ("user", json!("x".repeat(257))),
            ("environment", json!("unknown")),
            ("password", json!("secret")),
            ("local_plaintext", json!(true)),
            ("access", json!("review_writes")),
            ("client_certificate", json!(true)),
            ("ca_certificate_pem", json!("example")),
        ] {
            let mut changed = valid.clone();
            changed[key] = value;
            assert!(Template::decode(&serde_json::to_vec(&changed).unwrap()).is_err(), "{key}");
        }
        assert!(Template::decode(&vec![b' '; MAX_BYTES + 1]).is_err());
    }
}
