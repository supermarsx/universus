//! Registry of the servers behind the shards, for administrators.
//!
//! The registry is in the directory database. Without it every route answers
//! 503; what is not built answers 501.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_db::{
    CrossServerMessageCreateInput, Database, ShardHealthRow, ShardRoutingStats, ShardServerRow,
    ShardServerUpsert,
};
use serde::{Deserialize, Serialize};

use crate::accounts::AccountRepository;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, not_implemented, service_unavailable, success};

const UNAVAILABLE: &str = "The shard registry is unavailable";
const MOVING: &str = "A player cannot move alone; staff move whole universes at the admin site";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterServerRequest {
    server_id: String,
    server_type: Option<String>,
    region: Option<String>,
    endpoint: String,
    status: Option<String>,
    current_load: Option<i64>,
    max_capacity: Option<i64>,
    health_score: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnqueueMessageRequest {
    source_server_id: String,
    target_server_id: String,
    message_type: String,
    #[serde(default)]
    payload: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RequeueFailedMessagesRequest {
    target_server_id: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct ServerListQuery {
    region: Option<String>,
    status: Option<String>,
    #[serde(alias = "serverType")]
    server_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessagesQuery {
    target_server_id: Option<String>,
    limit: Option<i64>,
}

/// Every shard has its own player 5, so the universe is needed with several.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlayerQuery {
    universe_id: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerPayload {
    server_id: String,
    server_type: String,
    region: String,
    endpoint: String,
    status: String,
    current_load: i64,
    max_capacity: i64,
    health_score: f64,
    last_heartbeat_unix: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthPayload {
    server_id: String,
    status: String,
    health_score: f64,
    current_load: i64,
    max_capacity: i64,
    load_percent: f64,
    last_heartbeat_unix: i64,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/shards/health/overview", ActorPolicy::Admin),
    rule!(
        "GET",
        "/api/shards/leaderboards/:category",
        ActorPolicy::Admin
    ),
    rule!("GET", "/api/shards/messages/failed", ActorPolicy::Admin),
    rule!("GET", "/api/shards/messages/status", ActorPolicy::Admin),
    rule!("POST", "/api/shards/routing/calculate", ActorPolicy::Admin),
    rule!("GET", "/api/shards/routing/player/:id", ActorPolicy::Admin),
    rule!(
        "GET",
        "/api/shards/routing/servers/available",
        ActorPolicy::Admin
    ),
    rule!("GET", "/api/shards/routing/stats", ActorPolicy::Admin),
    rule!("GET", "/api/shards/servers", ActorPolicy::Admin),
    rule!("GET", "/api/shards/servers/:id/health", ActorPolicy::Admin),
    rule!("GET", "/api/shards/servers/stats", ActorPolicy::Admin),
    rule!(
        "POST",
        "/api/shards/routing/migrate",
        ActorPolicy::SuperAdmin
    ),
    rule!(
        "POST",
        "/api/shards/messages/broadcast",
        ActorPolicy::AdminOrService {
            scope: "shards.messages.write"
        }
    ),
    rule!(
        "POST",
        "/api/shards/messages/enqueue",
        ActorPolicy::AdminOrService {
            scope: "shards.messages.write"
        }
    ),
    rule!(
        "POST",
        "/api/shards/messages/requeue-failed",
        ActorPolicy::AdminOrService {
            scope: "shards.messages.write"
        }
    ),
    rule!(
        "POST",
        "/api/shards/servers/register",
        ActorPolicy::AdminOrService {
            scope: "shards.servers.register"
        }
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/shards/servers", get(list_servers_handler))
        .route(
            "/api/shards/servers/register",
            post(register_server_handler),
        )
        .route(
            "/api/shards/messages/enqueue",
            post(enqueue_message_handler),
        )
        .route("/api/shards/servers/:id/health", get(server_health_handler))
        .route(
            "/api/shards/routing/player/:id",
            get(routing_player_handler),
        )
        .route(
            "/api/shards/routing/servers/available",
            get(routing_available_servers_handler),
        )
        .route(
            "/api/shards/routing/calculate",
            post(routing_calculate_handler),
        )
        .route("/api/shards/routing/migrate", post(routing_migrate_handler))
        .route("/api/shards/routing/stats", get(routing_stats_handler))
        .route("/api/shards/servers/stats", get(servers_stats_handler))
        .route("/api/shards/health/overview", get(health_overview_handler))
        .route(
            "/api/shards/leaderboards/:category",
            get(leaderboard_by_category_handler),
        )
        .route("/api/shards/messages/status", get(messages_status_handler))
        .route(
            "/api/shards/messages/broadcast",
            post(messages_broadcast_handler),
        )
        .route(
            "/api/shards/messages/failed",
            get(list_failed_messages_handler),
        )
        .route(
            "/api/shards/messages/requeue-failed",
            post(requeue_failed_messages_handler),
        )
}

/// The registry, or the 503 to answer with.
type Registry = Extension<Option<Database>>;

fn unavailable(error: &str) -> Response {
    tracing::error!(%error, "shard registry operation failed");
    service_unavailable(UNAVAILABLE)
}

async fn list_servers_handler(
    Extension(db): Registry,
    Query(query): Query<ServerListQuery>,
) -> Response {
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    let wanted = |filter: &Option<String>, value: &str| {
        filter
            .as_ref()
            .is_none_or(|filter| filter.eq_ignore_ascii_case(value))
    };
    match database.list_shard_servers().await {
        Ok(servers) => success(
            servers
                .into_iter()
                .filter(|server| {
                    wanted(&query.region, &server.region)
                        && wanted(&query.status, &server.status)
                        && wanted(&query.server_type, &server.server_type)
                })
                .map(server_payload)
                .collect::<Vec<_>>(),
        ),
        Err(error) => unavailable(&error),
    }
}

async fn register_server_handler(
    Extension(db): Registry,
    payload: Result<Json<RegisterServerRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("serverId and endpoint are required");
    };
    let server_id = input.server_id.trim();
    let endpoint = input.endpoint.trim();
    let load = input.current_load.unwrap_or(0);
    let capacity = input.max_capacity.unwrap_or(1_000);
    let health = input.health_score.unwrap_or(1.0);
    if server_id.is_empty() || endpoint.is_empty() {
        return bad_request("serverId and endpoint are required");
    }
    if load < 0 || capacity <= 0 || !(0.0..=1.0).contains(&health) {
        return bad_request(
            "currentLoad must not be negative, maxCapacity must be positive and healthScore \
             between 0 and 1",
        );
    }
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    let server = ShardServerUpsert {
        server_id: server_id.to_string(),
        server_type: input
            .server_type
            .unwrap_or_else(|| "game".to_string())
            .trim()
            .to_lowercase(),
        region: input.region.unwrap_or_else(|| "global".to_string()),
        endpoint: endpoint.to_string(),
        status: input.status.unwrap_or_else(|| "online".to_string()),
        current_load: load,
        max_capacity: capacity,
        health_score: health,
    };
    match database.upsert_shard_server(server).await {
        Ok(server) => success(server_payload(server)),
        Err(error) => unavailable(&error),
    }
}

async fn server_health_handler(Extension(db): Registry, Path(id): Path<String>) -> Response {
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    match database.shard_health(&id).await {
        Ok(Some(health)) => success(health_payload(health)),
        Ok(None) => not_found("Server not found"),
        Err(error) => unavailable(&error),
    }
}

async fn routing_player_handler(
    Extension(accounts): Extension<AccountRepository>,
    Path(player_id): Path<i64>,
    Query(query): Query<PlayerQuery>,
) -> Response {
    let place = match query.universe_id {
        Some(universe_id) => accounts.for_universe(universe_id).await,
        None if accounts.several_shards().is_none() => Ok(Some(accounts)),
        None => return bad_request("universeId is required: every shard numbers its own players"),
    };
    let accounts = match place {
        Ok(Some(accounts)) => accounts,
        Ok(None) => return not_found("Universe not found"),
        Err(error) => return unavailable(&format!("{error:?}")),
    };
    let Some(shard) = accounts.shard() else {
        return service_unavailable(UNAVAILABLE);
    };
    match shard.database().account_by_id(&player_id.to_string()).await {
        Ok(Some(account))
            if query.universe_id.is_none() || account.universe_id == query.universe_id =>
        {
            success(serde_json::json!({
                "playerId": player_id,
                "universeId": account.universe_id,
                "shardId": shard.shard_id()
            }))
        }
        Ok(_) => not_found("Player not found"),
        Err(error) => unavailable(&error),
    }
}

async fn routing_available_servers_handler(Extension(db): Registry) -> Response {
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    match database.list_shard_servers().await {
        Ok(servers) => success(
            servers
                .into_iter()
                .filter(|server| {
                    server.status.eq_ignore_ascii_case("online")
                        && server.current_load < server.max_capacity
                })
                .map(server_payload)
                .collect::<Vec<_>>(),
        ),
        Err(error) => unavailable(&error),
    }
}

async fn routing_calculate_handler() -> Response {
    not_implemented("Placing players by region is not available: a universe has one shard")
}

async fn routing_migrate_handler() -> Response {
    not_implemented(MOVING)
}

async fn leaderboard_by_category_handler() -> Response {
    not_implemented("Leaderboards across shards are not available yet")
}

async fn messages_broadcast_handler() -> Response {
    not_implemented("Broadcasting to all shards is not available yet")
}

async fn routing_stats_handler(Extension(db): Registry) -> Response {
    stats_answer(db, |stats| {
        serde_json::json!({
            "totalServers": stats.total_servers,
            "healthyServers": stats.healthy_servers,
            "overloadedServers": stats.overloaded_servers,
            "totalCapacity": stats.total_capacity,
            "totalLoad": stats.total_load,
            "averageLoadPercent": stats.average_load_percent,
            "migrationCount": stats.migration_count
        })
    })
    .await
}

async fn servers_stats_handler(Extension(db): Registry) -> Response {
    stats_answer(db, |stats| {
        serde_json::json!({
            "totalServers": stats.total_servers,
            "healthyServers": stats.healthy_servers,
            "overloadedServers": stats.overloaded_servers,
            "totalCapacity": stats.total_capacity,
            "totalLoad": stats.total_load,
            "averageLoadPercent": stats.average_load_percent
        })
    })
    .await
}

async fn health_overview_handler(Extension(db): Registry) -> Response {
    stats_answer(db, |stats| {
        serde_json::json!({
            "status": if stats.healthy_servers > 0 { "healthy" } else { "degraded" },
            "totalServers": stats.total_servers,
            "healthyServers": stats.healthy_servers,
            "averageLoadPercent": stats.average_load_percent
        })
    })
    .await
}

async fn stats_answer(
    db: Option<Database>,
    payload: impl FnOnce(ShardRoutingStats) -> serde_json::Value,
) -> Response {
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    match database.shard_routing_stats().await {
        Ok(stats) => success(payload(stats)),
        Err(error) => unavailable(&error),
    }
}

async fn messages_status_handler(
    Extension(db): Registry,
    Query(query): Query<MessagesQuery>,
) -> Response {
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    let servers = match database.shard_routing_stats().await {
        Ok(stats) => stats.total_servers,
        Err(error) => return unavailable(&error),
    };
    match database
        .cross_server_message_stats(query.target_server_id.as_deref())
        .await
    {
        Ok(stats) => success(serde_json::json!({
            "connectedServers": servers,
            "deliveryMode": "at-least-once",
            "queueLag": stats.queue_lag_seconds,
            "status": "ok",
            "queues": {
                "queued": stats.queued,
                "retry": stats.retry,
                "processing": stats.processing,
                "failed": stats.failed,
                "processed": stats.processed
            }
        })),
        Err(error) => unavailable(&error),
    }
}

async fn requeue_failed_messages_handler(
    Extension(db): Registry,
    payload: Result<Json<RequeueFailedMessagesRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid requeue payload");
    };
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    let limit = input.limit.unwrap_or(100).clamp(1, 5000);
    match database
        .requeue_failed_cross_server_messages(input.target_server_id.as_deref(), limit)
        .await
    {
        Ok(requeued) => success(serde_json::json!({ "accepted": true, "requeued": requeued })),
        Err(error) => unavailable(&error),
    }
}

async fn list_failed_messages_handler(
    Extension(db): Registry,
    Query(query): Query<MessagesQuery>,
) -> Response {
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    match database
        .list_cross_server_messages(query.target_server_id.as_deref(), Some("failed"), limit)
        .await
    {
        Ok(messages) => success(
            messages
                .into_iter()
                .map(|message| {
                    serde_json::json!({
                        "messageId": message.id,
                        "sourceServerId": message.source_server_id,
                        "targetServerId": message.target_server_id,
                        "messageType": message.message_type,
                        "status": message.status,
                        "attemptCount": message.attempt_count,
                        "lastError": message.last_error,
                        "payload": message.payload
                    })
                })
                .collect::<Vec<_>>(),
        ),
        Err(error) => unavailable(&error),
    }
}

async fn enqueue_message_handler(
    Extension(db): Registry,
    payload: Result<Json<EnqueueMessageRequest>, JsonRejection>,
) -> Response {
    const REQUIRED: &str = "sourceServerId, targetServerId and messageType are required";
    let Ok(Json(input)) = payload else {
        return bad_request(REQUIRED);
    };
    let (source, target, kind) = (
        input.source_server_id.trim(),
        input.target_server_id.trim(),
        input.message_type.trim(),
    );
    if source.is_empty() || target.is_empty() || kind.is_empty() {
        return bad_request(REQUIRED);
    }
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
    };
    match database
        .enqueue_cross_server_message(CrossServerMessageCreateInput {
            source_server_id: source.to_string(),
            target_server_id: target.to_string(),
            message_type: kind.to_string(),
            payload: input.payload.into(),
        })
        .await
    {
        Ok(message) => success(serde_json::json!({
            "accepted": true,
            "messageId": message.id,
            "status": message.status
        })),
        Err(error) => unavailable(&error),
    }
}

fn server_payload(server: ShardServerRow) -> ServerPayload {
    ServerPayload {
        server_id: server.server_id,
        server_type: server.server_type,
        region: server.region,
        endpoint: server.endpoint,
        status: server.status,
        current_load: server.current_load,
        max_capacity: server.max_capacity,
        health_score: server.health_score,
        last_heartbeat_unix: server.last_heartbeat_unix,
    }
}

fn health_payload(health: ShardHealthRow) -> HealthPayload {
    HealthPayload {
        server_id: health.server_id,
        status: health.status,
        health_score: health.health_score,
        current_load: health.current_load,
        max_capacity: health.max_capacity,
        load_percent: health.load_percent,
        last_heartbeat_unix: health.last_heartbeat_unix,
    }
}
