use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;

use app_planet_worker::{
    status_router, write_base_set, PlanetWorker, WorkerSettings, SERVICE_NAME,
};
use platform_db::Database;
use tokio::sync::watch;

const DEFAULT_PORT: u16 = 3011;

/// Without arguments: works on the queue. `base-set DIRECTORY` draws the
/// stand-in pictures of the gateway and ends.
#[tokio::main]
async fn main() -> ExitCode {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    if let [command, directory] = arguments.as_slice() {
        if command == "base-set" {
            return match write_base_set(Path::new(directory)) {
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
    let address = SocketAddr::from((
        [0, 0, 0, 0],
        port_from_env("PLANET_WORKER_HEALTH_PORT", DEFAULT_PORT)?,
    ));
    tracing::info!(threads = settings.threads, %address, "planet worker started");
    database.monitor().start()?;
    let worker = PlanetWorker::new(database, settings);
    let server = axum::Server::try_bind(&address)
        .map_err(|error| error.to_string())?
        .serve(status_router(worker.clone()).into_make_service());
    tokio::spawn(server);
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = stop.send(true);
    });
    let result = worker.run(stopped).await;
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

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
