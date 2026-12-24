use std::path::Path;
use std::process::ExitCode;

use app_planet_worker::{
    status_router, write_base_set, write_layer_set, PlanetWorker, WorkerSettings, SERVICE_NAME,
};
use platform_db::Database;

const DEFAULT_PORT: u16 = 3011;

/// Without arguments: works on the queue. `base-set DIRECTORY` draws the
/// stand-in pictures of the gateway and ends; `layer-set DIRECTORY` draws the
/// cloud that the player site lets drift.
#[tokio::main]
async fn main() -> ExitCode {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    if let [command, directory] = arguments.as_slice() {
        let write = match command.as_str() {
            "base-set" => Some(write_base_set as fn(&Path) -> anyhow::Result<()>),
            "layer-set" => Some(write_layer_set as fn(&Path) -> anyhow::Result<()>),
            _ => None,
        };
        if let Some(write) = write {
            return match write(Path::new(directory)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error:#}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    platform_observability::init(SERVICE_NAME);
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "planet worker stopped");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let settings = WorkerSettings::from_env()?;
    let database = database_from_env()?;
    let port = port_from_env("PLANET_WORKER_HEALTH_PORT", DEFAULT_PORT)?;
    let address = platform_observability::listen_address(port)?;
    tracing::info!(threads = settings.threads, %address, "planet worker started");
    database.monitor().start()?;
    let worker = PlanetWorker::new(database, settings);
    let server = axum::Server::try_bind(&address)
        .map_err(|error| error.to_string())?
        .serve(status_router(worker.clone()).into_make_service());
    tokio::spawn(server);
    let work = worker.run(platform_observability::stopping());
    // A database that does not answer cannot get the picture back.
    let result = platform_observability::finish_within(platform_observability::IN_HAND, work)
        .await
        .unwrap_or(Ok(()));
    if let Err(error) = &result {
        tracing::error!(%error, "planet worker stopped");
    }
    // A drawing that goes on must not hold up the end of the process.
    std::process::exit(i32::from(result.is_err()))
}

/// The pictures are in the directory database if there is one of its own.
fn database_from_env() -> Result<Database, String> {
    let url = ["DIRECTORY_DATABASE_URL", "DATABASE_URL"]
        .into_iter()
        .find_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|url| !url.trim().is_empty())
        })
        .ok_or("DATABASE_URL is required")?;
    Database::from_database_url(&url)
}

fn port_from_env(name: &str, default: u16) -> Result<u16, String> {
    match std::env::var(name) {
        Ok(text) if !text.trim().is_empty() => text
            .trim()
            .parse()
            .map_err(|_| format!("{name} must be a port number")),
        _ => Ok(default),
    }
}
