//! Looks after the shards (SHD-015 to SHD-019): measures them, moves universes,
//! keeps what all shards have in common the same, and runs their migrations.
//! Staff give the orders at the admin site.
//!
//! Environment:
//! - `DATABASE_URL`, `SHARD_DATABASES`, `DIRECTORY_DATABASE_URL`: as everywhere
//! - `SHARD_OWNER_DATABASES`: `shard-1=postgres://...;shard-2=...`, each as the
//!   owner of the tables. Required with several shards. With one it is needed
//!   for migrations only
//! - `MIGRATION_COMMAND` (default `sh /opt/universus/database/scripts/migrate-db.sh`)
//! - `MIGRATION_SQL_DIR` (default `/opt/universus/database/sql/steps`)
//! - `SHARDING_WORKER_HEALTH_PORT` (default 3012)
//! - `SERVER_ENDPOINT`, `SERVER_REGION`, `SERVER_MAX_CAPACITY`: for the registry
//!   of servers, which gets an entry for every shard
//! - `SHARD_STALE_AFTER_SECS` (default 120)
//! - `METRICS_PORT`: opens `/metrics` for Prometheus, never to be published
//! - `REALTIME_GATEWAY_URL`: where moves and migrations are announced

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use app_sharding_worker::{status_router, Settings, ShardKeeper, SERVICE_NAME};
use platform_db::{ShardRouter, UniverseMover};
use tokio::sync::watch;

#[tokio::main]
async fn main() -> ExitCode {
    platform_observability::init(SERVICE_NAME);
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(service = SERVICE_NAME, %error, "sharding worker cannot run");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let command = text("MIGRATION_COMMAND")
        .unwrap_or_else(|| "sh /opt/universus/database/scripts/migrate-db.sh".to_string());
    let settings = Settings {
        migration_command: command.split_whitespace().map(str::to_string).collect(),
        migration_steps: PathBuf::from(
            text("MIGRATION_SQL_DIR")
                .unwrap_or_else(|| "/opt/universus/database/sql/steps".to_string()),
        ),
        endpoint: text("SERVER_ENDPOINT").unwrap_or_else(|| "http://localhost:3000".to_string()),
        region: text("SERVER_REGION").unwrap_or_else(|| "global".to_string()),
        capacity: number("SERVER_MAX_CAPACITY", 100_000)?,
        stale_after_seconds: number("SHARD_STALE_AFTER_SECS", 120)?,
        realtime_url: text("REALTIME_GATEWAY_URL"),
    };
    let port = u16::try_from(number("SHARDING_WORKER_HEALTH_PORT", 3012)?)
        .map_err(|_| "SHARDING_WORKER_HEALTH_PORT must be a port number")?;
    let shards = ShardRouter::from_environment()?;
    let mover = UniverseMover::from_environment(shards.clone())?;
    if mover.is_none() && shards.only_shard().is_none() {
        return Err(
            "SHARD_OWNER_DATABASES is required with several shards: without it settings, roles \
             and prices would differ between them, and no universe could move"
                .to_string(),
        );
    }
    shards.announce(SERVICE_NAME);
    let (stop, stopped) = watch::channel(false);
    let directory = shards.directory().clone();
    let keeper = ShardKeeper::new(shards, mover, settings)?;
    // Only the directory: with a shard that does not answer the work goes on.
    let measured = Arc::clone(&keeper);
    directory
        .monitor()
        .figures(move || {
            let keeper = Arc::clone(&measured);
            async move { keeper.figures().await }
        })
        .start()?;
    let address = SocketAddr::from(([0, 0, 0, 0], port));
    let server = axum::Server::try_bind(&address)
        .map_err(|error| format!("port {port}: {error}"))?
        .serve(status_router(Arc::clone(&keeper)).into_make_service());
    tokio::spawn(server);
    tracing::info!(service = SERVICE_NAME, %address, "sharding worker started");
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = stop.send(true);
    });
    keeper.run(stopped).await;
    Ok(())
}

fn text(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn number(name: &str, default: i64) -> Result<i64, String> {
    text(name)
        .map_or(Ok(default), |value| value.parse())
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| format!("{name} must be a positive number"))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
