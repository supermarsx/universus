//! Migrations of single shards, asked for by staff and run by the sharding
//! service with the one migration script (SHD-019).

use tokio_postgres::Row;

use super::MoveError;
use crate::{require_lease, Lease, ShardRouter};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardMigrationRun {
    pub id: i64,
    pub shard_id: String,
    pub state: String,
    pub last_applied: Option<String>,
    pub error: Option<String>,
    pub requested_at_unix: i64,
    pub finished_at_unix: Option<i64>,
}

/// The variables with which `psql` and the migration script connect to a
/// database.
pub(super) fn client_environment(
    database_url: &str,
) -> Result<Vec<(&'static str, String)>, String> {
    let config: tokio_postgres::Config = database_url
        .parse()
        .map_err(|error: tokio_postgres::Error| error.to_string())?;
    let host = config
        .get_hosts()
        .first()
        .map(|host| match host {
            tokio_postgres::config::Host::Tcp(name) => name.clone(),
            #[cfg(unix)]
            tokio_postgres::config::Host::Unix(path) => path.display().to_string(),
        })
        .ok_or("the address names no host")?;
    let user = config.get_user().ok_or("the address names no user")?;
    let password = String::from_utf8(config.get_password().unwrap_or_default().to_vec())
        .map_err(|_| "the password is not text")?;
    // Never less than the address asks for.
    let encryption = match config.get_ssl_mode() {
        tokio_postgres::config::SslMode::Disable => "disable",
        tokio_postgres::config::SslMode::Prefer => "prefer",
        _ => "require",
    };
    Ok(vec![
        ("PGSSLMODE", encryption.to_string()),
        ("PGHOST", host),
        (
            "PGPORT",
            config
                .get_ports()
                .first()
                .copied()
                .unwrap_or(5432)
                .to_string(),
        ),
        ("PGUSER", user.to_string()),
        ("PGPASSWORD", password),
        (
            "PGDATABASE",
            config.get_dbname().unwrap_or(user).to_string(),
        ),
    ])
}

const COLUMNS: &str = "id, shard_id, state, last_applied, error,
    EXTRACT(EPOCH FROM requested_at)::BIGINT AS requested_at,
    EXTRACT(EPOCH FROM finished_at)::BIGINT AS finished_at";

fn read_run(row: &Row) -> ShardMigrationRun {
    ShardMigrationRun {
        id: row.get("id"),
        shard_id: row.get("shard_id"),
        state: row.get("state"),
        last_applied: row.get("last_applied"),
        error: row.get("error"),
        requested_at_unix: row.get("requested_at"),
        finished_at_unix: row.get("finished_at"),
    }
}

impl ShardRouter {
    /// The latest runs first.
    pub async fn shard_migration_runs(
        &self,
        shard_id: &str,
    ) -> Result<Vec<ShardMigrationRun>, MoveError> {
        Ok(self
            .directory()
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM shard_migration_runs WHERE shard_id = $1
                     ORDER BY id DESC LIMIT 20"
                ),
                &[&shard_id],
            )
            .await?
            .iter()
            .map(read_run)
            .collect())
    }

    /// The oldest run that has not ended. One that was already running belonged
    /// to a process that is gone; the script goes on where it stopped.
    pub async fn start_shard_migration(
        &self,
        lease: &Lease,
    ) -> Result<Option<ShardMigrationRun>, MoveError> {
        let mut client = self.directory().pool.get().await?;
        let transaction = client.transaction().await?;
        require_lease(&*transaction, lease).await?;
        let run = transaction
            .query_opt(
                &format!(
                    "UPDATE shard_migration_runs SET state = 'running'
                     WHERE id = (SELECT id FROM shard_migration_runs
                                 WHERE finished_at IS NULL ORDER BY id LIMIT 1)
                     RETURNING {COLUMNS}"
                ),
                &[],
            )
            .await?
            .as_ref()
            .map(read_run);
        transaction.commit().await?;
        Ok(run)
    }

    pub async fn finish_shard_migration(
        &self,
        lease: &Lease,
        run_id: i64,
        last_applied: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), MoveError> {
        let mut client = self.directory().pool.get().await?;
        let transaction = client.transaction().await?;
        require_lease(&*transaction, lease).await?;
        transaction
            .execute(
                "UPDATE shard_migration_runs
                 SET state = CASE WHEN $3::TEXT IS NULL THEN 'done' ELSE 'failed' END,
                     last_applied = $2, error = $3, finished_at = now()
                 WHERE id = $1 AND finished_at IS NULL",
                &[&run_id, &last_applied, &error],
            )
            .await?;
        transaction.commit().await?;
        Ok(())
    }
}

impl crate::Database {
    /// The file name of the newest step that this database has.
    pub async fn last_applied_migration(&self) -> crate::DbResult<Option<String>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                "SELECT filename FROM universus_schema_migrations ORDER BY version DESC LIMIT 1",
                &[],
            )
            .await
            .map(|row| row.map(|row| row.get("filename")))
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::client_environment;

    #[test]
    fn the_migration_script_gets_the_whole_address() {
        let read = |url| {
            client_environment(url).map(|variables| {
                variables
                    .into_iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        };
        assert_eq!(
            read("postgres://owner:p%40ss@db.example:6543/game?sslmode=require").unwrap(),
            "PGSSLMODE=require PGHOST=db.example PGPORT=6543 PGUSER=owner PGPASSWORD=p@ss \
             PGDATABASE=game"
        );
        assert_eq!(
            read("postgres://owner@db/game").unwrap(),
            "PGSSLMODE=prefer PGHOST=db PGPORT=5432 PGUSER=owner PGPASSWORD= PGDATABASE=game"
        );
        assert!(read("postgres:///game").is_err());
    }
}
