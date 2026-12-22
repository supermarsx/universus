use std::net::SocketAddr;
use std::sync::Arc;

use app_api_gateway::accounts::AccountRepository;
use app_mcp_gateway::{game::Game, router, Names, SERVICE_NAME};
use platform_auth::TrustedProxies;
use platform_db::Database;
use platform_mcp::oauth::Endpoints;
use platform_policy::{RateLimiter, Server};
use tokio::net::TcpListener;

const PLAYER_PORT: u16 = 3020;
const STAFF_PORT: u16 = 3021;

#[tokio::main]
async fn main() {
    platform_observability::init(SERVICE_NAME);
    let database = Database::try_from_env()
        .expect("invalid DATABASE_URL")
        .expect("DATABASE_URL is required");
    let endpoints = Endpoints::from_env().expect("invalid public addresses");
    if endpoints.is_none() {
        tracing::info!("MCP_PUBLIC_URL is not set: only tokens made by hand are accepted");
    }
    let game = Arc::new(
        Game::new(
            database.clone(),
            AccountRepository::from_environment(Some(database)),
            RateLimiter::from_env().expect("invalid rate limit configuration"),
            TrustedProxies::from_env().expect("invalid trusted proxy configuration"),
        )
        .with_client_access(endpoints),
    );
    tokio::join!(
        serve(
            Server::Player,
            game.clone(),
            platform_config::parse_u16_env("MCP_PORT", PLAYER_PORT),
            Names::from_env("MCP_ALLOWED_HOSTS", "MCP_ALLOWED_ORIGINS"),
        ),
        serve(
            Server::Staff,
            game,
            platform_config::parse_u16_env("MCP_STAFF_PORT", STAFF_PORT),
            Names::from_env("MCP_STAFF_ALLOWED_HOSTS", "MCP_STAFF_ALLOWED_ORIGINS"),
        ),
    );
}

async fn serve(server: Server, game: Arc<Game>, port: u16, names: Names) {
    let address = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = TcpListener::bind(address)
        .await
        .expect("the port is not free");
    tracing::info!(service = SERVICE_NAME, server = server.as_str(), %address, "startup");
    let app = router(server, game, names).into_make_service_with_connect_info::<SocketAddr>();
    axum_08::serve(listener, app).await.expect("server failed");
}
