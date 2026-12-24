use std::net::SocketAddr;
use std::sync::Arc;

use app_api_gateway::accounts::AccountRepository;
use app_mcp_gateway::{game::Game, router, Names, SERVICE_NAME};
use axum_08::extract::{MatchedPath, Request};
use axum_08::http::{HeaderValue, StatusCode};
use axum_08::middleware::Next;
use axum_08::response::{IntoResponse, Response};
use platform_auth::TrustedProxies;
use platform_db::{Database, ShardRouter};
use platform_mcp::oauth::Endpoints;
use platform_observability::http;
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
    let limiter = RateLimiter::from_env().expect("invalid rate limit configuration");
    let accounts = AccountRepository::from_environment(Some(database.clone()));
    accounts
        .several_shards()
        .map_or_else(|| database.monitor(), ShardRouter::monitor)
        .uses("cache", move || {
            let limiter = limiter.clone();
            async move { limiter.answers().await }
        })
        .start()
        .expect("invalid METRICS_PORT");
    let game = Arc::new(
        Game::new(
            database,
            accounts,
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

/// What [`http::observe`] does for the other services, which use an older axum.
async fn observe(mut request: Request, next: Next) -> Response {
    let route = request.extensions().get::<MatchedPath>().map_or_else(
        || http::UNMATCHED.to_string(),
        |path| path.as_str().to_string(),
    );
    let method = request.method().to_string();
    let received = request
        .headers()
        .get(http::REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok());
    let id = http::accept_request_id(received);
    let header = HeaderValue::from_str(&id).ok();
    if let Some(header) = header.clone() {
        request
            .headers_mut()
            .insert(http::REQUEST_ID_HEADER, header);
    }
    let outcome = |response: &Response| (response.status().as_u16(), None);
    let work = async {
        if let Some(refusal) = http::refusal(&route).await {
            let problems = refusal.missing.join(", ");
            return (StatusCode::SERVICE_UNAVAILABLE, problems).into_response();
        }
        next.run(request).await
    };
    let mut response = http::track(&route, &method, id, outcome, work).await;
    if let Some(header) = header {
        response
            .headers_mut()
            .insert(http::REQUEST_ID_HEADER, header);
    }
    response
}

async fn serve(server: Server, game: Arc<Game>, port: u16, names: Names) {
    let address = platform_observability::listen_address(port).expect("invalid LISTEN_ADDRESS");
    let listener = TcpListener::bind(address)
        .await
        .expect("the port is not free");
    tracing::info!(service = SERVICE_NAME, server = server.as_str(), %address, "startup");
    let app = router(server, game, names)
        .layer(axum_08::middleware::from_fn(observe))
        .into_make_service_with_connect_info::<SocketAddr>();
    let server = axum_08::serve(listener, app)
        .with_graceful_shutdown(platform_observability::asked_to_stop());
    platform_observability::until_stopped(server)
        .await
        .expect("server failed");
}
