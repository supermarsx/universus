//! Which databases there are, from the environment. Every service reads the
//! same variables:
//!
//! - `DATABASE_URL`: the first shard, called `SHARD_ID` (default `shard-1`)
//! - `SHARD_DATABASES`: further shards, `shard-2=postgres://...;shard-3=...`
//! - `DIRECTORY_DATABASE_URL`: required with several shards; may be the first one

use super::{ShardConnection, ShardRouter};
use crate::{Database, DbResult};

/// The databases of the shards.
#[derive(Clone)]
pub struct ShardSettings {
    first: String,
    database_url: Option<String>,
    others: Vec<ShardConnection>,
    directory_url: Option<String>,
}

impl ShardSettings {
    pub fn from_environment() -> DbResult<Self> {
        Self::read(|name| std::env::var(name).ok())
    }

    pub fn read(variable: impl Fn(&str) -> Option<String>) -> DbResult<Self> {
        let text = |name: &str| {
            variable(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let others = named_databases(
            "SHARD_DATABASES",
            &text("SHARD_DATABASES").unwrap_or_default(),
        )?;
        let directory_url = text("DIRECTORY_DATABASE_URL");
        if !others.is_empty() && directory_url.is_none() {
            return Err(
                "DIRECTORY_DATABASE_URL is required with SHARD_DATABASES; it may be the same \
                 as DATABASE_URL"
                    .to_string(),
            );
        }
        Ok(Self {
            first: text("SHARD_ID").unwrap_or_else(|| "shard-1".to_string()),
            database_url: text("DATABASE_URL"),
            others,
            directory_url,
        })
    }

    /// Whether the game database is all there is, the directory included.
    pub fn is_single(&self) -> bool {
        self.others.is_empty() && self.directory_url.is_none()
    }

    /// For the services that keep the directory: they enter shards, universes
    /// and accounts. `first` is used if there is only one database.
    pub fn router(&self, first: Database, email_key: Vec<u8>) -> DbResult<ShardRouter> {
        if self.is_single() {
            return Ok(ShardRouter::single(&self.first, first, email_key));
        }
        ShardRouter::connect(
            self.directory_url.as_deref(),
            &self.connections()?,
            email_key,
        )
    }

    /// For all other services: they only ask the directory.
    pub fn reader(&self) -> DbResult<ShardRouter> {
        let connections = self.connections()?;
        if self.others.is_empty() {
            let database = Database::from_database_url(&connections[0].database_url)?;
            return Ok(ShardRouter::single(&self.first, database, Vec::new()));
        }
        ShardRouter::connect_reader(self.directory_url.as_deref(), &connections)
    }

    /// The shards, the first one first.
    pub fn connections(&self) -> DbResult<Vec<ShardConnection>> {
        let database_url = self
            .database_url
            .clone()
            .ok_or("DATABASE_URL is required")?;
        let mut shards = vec![ShardConnection {
            shard_id: self.first.clone(),
            database_url,
        }];
        shards.extend(self.others.iter().cloned());
        Ok(shards)
    }
}

/// A list like `shard-2=postgres://...;shard-3=...`.
pub(crate) fn named_databases(variable: &str, list: &str) -> DbResult<Vec<ShardConnection>> {
    list.split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            // Not quoted in the error: it holds a password.
            let (shard_id, database_url) = entry.split_once('=').ok_or_else(|| {
                format!("{variable} must be a list like shard-2=postgres://...;shard-3=...")
            })?;
            Ok(ShardConnection {
                shard_id: shard_id.trim().to_string(),
                database_url: database_url.trim().to_string(),
            })
        })
        .collect()
}

impl ShardRouter {
    /// The shards of a service that does not keep the directory itself.
    pub fn from_environment() -> DbResult<Self> {
        ShardSettings::from_environment()?.reader()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(variables: &[(&str, &str)]) -> DbResult<ShardSettings> {
        ShardSettings::read(|name| {
            variables
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn one_database_needs_no_further_settings() {
        let settings = read(&[("DATABASE_URL", "postgres://u@a/one")]).unwrap();
        assert!(settings.is_single());
        assert_eq!(settings.connections().unwrap()[0].shard_id, "shard-1");
        assert!(read(&[]).unwrap().connections().is_err());
    }

    #[test]
    fn several_shards_need_a_directory_and_nothing_else() {
        let first = ("DATABASE_URL", "postgres://u@a/one");
        let second = ("SHARD_DATABASES", " shard-2 = postgres://u:p=w@b/two ; ");
        let missing = read(&[first, second]).err().unwrap();
        assert!(missing.contains("DIRECTORY_DATABASE_URL"), "{missing}");
        let settings = read(&[
            first,
            second,
            ("DIRECTORY_DATABASE_URL", "postgres://u@a/one"),
            ("SHARD_ID", "shard-a"),
        ])
        .unwrap();
        assert!(!settings.is_single());
        let shards = settings.connections().unwrap();
        assert_eq!(
            [shards[0].shard_id.as_str(), shards[1].shard_id.as_str()],
            ["shard-a", "shard-2"]
        );
        assert_eq!(shards[1].database_url, "postgres://u:p=w@b/two");
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_repeated_in_the_error() {
        let error = read(&[("SHARD_DATABASES", "secret")]).err().unwrap();
        assert!(!error.contains("secret"), "{error}");
    }
}
