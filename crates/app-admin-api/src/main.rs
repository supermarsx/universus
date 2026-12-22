use std::net::SocketAddr;

use anyhow::{Context, Result};
use app_admin_api::{build_router, state::AppState, SERVICE_NAME};

const DEFAULT_PORT: u16 = 3001;

fn listen_port(default_port: u16) -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(default_port)
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    platform_auth::AuthConfig::from_env()
        .validate_runtime()
        .context("validating authentication configuration")?;

    let database = platform_db::Database::try_from_env()
        .map_err(anyhow::Error::msg)?
        .context("DATABASE_URL is required for GDPR administration")?;
    database
        .privacy_repository_ready()
        .await
        .context("validating GDPR administration schema")?;
    let app = build_router(AppState::new(database));

    let addr = SocketAddr::from(([0, 0, 0, 0], listen_port(DEFAULT_PORT)));
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .await
        .context("server failed")?;

    Ok(())
}
