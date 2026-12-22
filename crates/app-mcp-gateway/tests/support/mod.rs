//! Both MCP servers on real ports, the site next to them, and the official
//! client.
#![allow(dead_code)]

#[path = "../../../app-api-gateway/tests/support/signed_in.rs"]
pub mod signed_in;

use std::net::SocketAddr;
use std::sync::Arc;

use app_api_gateway::accounts::AccountRepository;
use app_mcp_gateway::{game::Game, router, Names};
use platform_auth::TrustedProxies;
use platform_db::{Database, McpTokenRequest, StaffActor};
use platform_mcp::{oauth::Endpoints, scopes};
use platform_policy::{RateLimiter, Server};
use platform_testkit::TestDatabase;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{RunningService, ServiceError};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{json, Value};
use signed_in::Actor;
use tokio::net::TcpListener;

pub type Client = RunningService<RoleClient, ()>;

/// Allows every tool on both servers.
pub fn everything() -> Value {
    json!({"format": 1, "servers": {"player": true, "staff": true},
           "rules": [{"id": "all", "effect": "allow"}]})
}

pub struct Servers {
    pub player: String,
    pub staff: String,
}

impl Servers {
    pub async fn start(first: Database, accounts: AccountRepository) -> Self {
        Self::counting(first, accounts, RateLimiter::local()).await
    }

    pub async fn counting(
        first: Database,
        accounts: AccountRepository,
        limiter: RateLimiter,
    ) -> Self {
        let game = Arc::new(Game::new(
            first,
            accounts,
            limiter,
            TrustedProxies::default(),
        ));
        Self {
            player: listen(Server::Player, game.clone()).await,
            staff: listen(Server::Staff, game).await,
        }
    }

    /// With clients that may ask players for access, under the real addresses.
    pub async fn with_client_access(
        first: Database,
        accounts: AccountRepository,
    ) -> (Self, Endpoints) {
        let player = bind().await;
        let address = player.local_addr().unwrap();
        let endpoints = Endpoints::new(
            &format!("http://{address}/mcp"),
            "http://localhost:8080",
            true,
        )
        .unwrap();
        let game = Arc::new(
            Game::new(
                first,
                accounts,
                RateLimiter::local(),
                TrustedProxies::default(),
            )
            .with_client_access(Some(endpoints.clone())),
        );
        let servers = Self {
            player: serve(player, Server::Player, game.clone()),
            staff: listen(Server::Staff, game).await,
        };
        (servers, endpoints)
    }

    pub async fn of(db: &TestDatabase) -> Self {
        let database = db.database();
        Self::start(
            database.clone(),
            AccountRepository::from_environment(Some(database)),
        )
        .await
    }
}

async fn bind() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}

async fn listen(server: Server, game: Arc<Game>) -> String {
    serve(bind().await, server, game)
}

fn serve(listener: TcpListener, server: Server, game: Arc<Game>) -> String {
    let address = listener.local_addr().unwrap();
    let app =
        router(server, game, Names::default()).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum_08::serve(listener, app).await.unwrap() });
    format!("http://{address}/mcp")
}

pub async fn try_connect(url: &str, secret: &str) -> Result<Client, String> {
    let config = StreamableHttpClientTransportConfig::with_uri(url).auth_header(secret);
    ().serve(StreamableHttpClientTransport::from_config(config))
        .await
        .map_err(|error| error.to_string())
}

pub async fn connect(url: &str, secret: &str) -> Client {
    try_connect(url, secret).await.expect("connect")
}

pub async fn names(client: &Client) -> Vec<String> {
    client
        .list_all_tools()
        .await
        .expect("list tools")
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect()
}

pub async fn call_tool(
    client: &Client,
    name: &str,
    arguments: Value,
) -> Result<CallToolResult, ServiceError> {
    let request = CallToolRequestParams::new(name.to_string())
        .with_arguments(arguments.as_object().unwrap().clone());
    client.call_tool(request).await
}

/// The data of an answer that is no error.
pub async fn data(client: &Client, name: &str, arguments: Value) -> Value {
    let result = call_tool(client, name, arguments).await.expect(name);
    assert_ne!(result.is_error, Some(true), "{name}: {result:?}");
    result.structured_content.unwrap()["data"].clone()
}

/// Nothing but that the tool is not available.
pub async fn is_refused(client: &Client, name: &str) -> bool {
    match call_tool(client, name, json!({})).await {
        Err(ServiceError::McpError(error)) => {
            assert_eq!(error.message, "This tool is not available", "{name}");
            true
        }
        Err(other) => panic!("{name}: {other}"),
        Ok(_) => false,
    }
}

pub async fn set_policy(db: &TestDatabase, document: &Value) {
    db.client()
        .await
        .execute(
            "INSERT INTO mcp_policy_versions (document, reason) VALUES ($1, 'test')",
            &[document],
        )
        .await
        .unwrap();
}

fn request(server: Server) -> McpTokenRequest {
    McpTokenRequest {
        name: "Test".to_string(),
        scopes: scopes(server)
            .iter()
            .map(|(scope, _)| scope.to_string())
            .collect(),
        days: 5,
    }
}

/// A token with every scope.
pub async fn player_token(database: &Database, user_id: i32, universe_id: i64) -> String {
    let epoch = database
        .staff_connection()
        .await
        .unwrap()
        .query_one("SELECT auth_epoch FROM users WHERE id = $1", &[&user_id])
        .await
        .unwrap()
        .get(0);
    database
        .issue_player_mcp_token(user_id, universe_id, epoch, &request(Server::Player))
        .await
        .unwrap()
        .secret
}

/// Gives the right to have one, too.
pub async fn staff_token(db: &TestDatabase, actor: &Actor) -> String {
    db.allow_staff_mcp_tokens(actor.id).await;
    let session: String = db
        .client()
        .await
        .query_one(
            "SELECT session_id FROM staff_sessions WHERE user_id = $1",
            &[&actor.id],
        )
        .await
        .unwrap()
        .get(0);
    let database = db.database();
    let staff = StaffActor::session(actor.id, &session, None);
    let access = database.staff_access(&staff).await.unwrap().unwrap();
    database
        .issue_staff_mcp_token(&staff, &access, &request(Server::Staff))
        .await
        .unwrap()
        .secret
}
