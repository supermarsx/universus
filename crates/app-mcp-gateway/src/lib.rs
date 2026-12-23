#![forbid(unsafe_code)]
//! The MCP servers for players and for staff, over streamable HTTP.
//!
//! A request goes through three steps:
//!
//! 1. [`gate`] checks the token, against the database for every request, and
//!    finds the person's shard.
//! 2. [`handler`] speaks MCP. For a call it asks `platform_mcp::judge_call`,
//!    which knows the policy, the scopes and the rates, and puts the call on
//!    record before it runs.
//! 3. [`game`] sends the call as an ordinary request through the router of the
//!    API gateway or the admin API, inside this process. The route checks its
//!    own permission and counts its own limits, as for the site.
//!
//! A call that changes something takes one more: `writes` makes sure that a
//! repeated one acts once, and that a staff tool which needs a second person
//! is only put before one.
//!
//! `oauth` gives tokens to clients that a player let in on the site. Only the
//! player server has it: tokens for staff are made by hand.
//!
//! The two servers listen on ports of their own and share no token.

pub mod game;
pub mod gate;
pub mod handler;
mod oauth;
mod writes;

use std::sync::Arc;
use std::time::Duration;

use axum_08::body::{Body, HttpBody};
use axum_08::extract::Request;
use axum_08::middleware::Next;
use axum_08::response::Response;
use axum_08::{middleware, routing::get, Router};
use platform_observability::rest::arriving;
use platform_policy::Server;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

use game::Game;
use gate::Gate;
use handler::Tools;

pub const SERVICE_NAME: &str = "app-mcp-gateway";
/// SEC-007.
const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Under which names a server is reached, against DNS rebinding.
#[derive(Debug, Clone, Default)]
pub struct Names {
    /// Values of `Host`. Empty allows loopback names only.
    pub hosts: Vec<String>,
    /// Values of `Origin`. A request that has none does not come from a page of
    /// another site; any other value that is not here is refused.
    pub origins: Vec<String>,
}

impl Names {
    /// Comma-separated lists.
    pub fn from_env(hosts: &str, origins: &str) -> Self {
        Self {
            hosts: platform_config::parse_list_env(hosts),
            origins: platform_config::parse_list_env(origins),
        }
    }
}

/// One of the two servers, with its MCP endpoint at `/mcp`.
pub fn router(server: Server, game: Arc<Game>, names: Names) -> Router {
    let mut config = StreamableHttpServerConfig::default()
        // Nothing is kept between requests, so any instance can answer any of
        // them and a revoked token has no session to live on in.
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(Some(Duration::from_secs(15)))
        .with_max_request_body_bytes(MAX_BODY_BYTES)
        .with_allowed_origins(names.origins)
        .enforce_origin_validation();
    if !names.hosts.is_empty() {
        config = config.with_allowed_hosts(names.hosts);
    }
    let tools = Tools::new(server, game.clone());
    let service = StreamableHttpService::new(
        move || Ok(tools.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let ready = game.clone();
    let access = match server {
        Server::Player => oauth::router(game.clone()),
        Server::Staff => Router::new(),
    };
    Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn_with_state(
            Gate { server, game },
            gate::check_token,
        ))
        .merge(access)
        .route("/health", get(|| async { "ok" }))
        .route(
            "/ready",
            get(move || {
                let game = ready.clone();
                async move { gate::readiness(&game).await }
            }),
        )
        .layer(middleware::from_fn(read_to_the_end))
}

/// See [`platform_observability::rest`], which has this for the older axum.
async fn read_to_the_end(request: Request, next: Next) -> Response {
    let (head, body) = request.into_parts();
    if body.is_end_stream() {
        return next.run(Request::from_parts(head, body)).await;
    }
    let (body, rest) = arriving(body.into_data_stream());
    let request = Request::from_parts(head, Body::from_stream(body));
    let response = next.run(request).await;
    rest.forget().await;
    response
}
