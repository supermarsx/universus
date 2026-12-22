use std::net::SocketAddr;

use axum::extract::State;
use axum::http::{header::AUTHORIZATION, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;

mod bridge;
mod channels;
mod chat;
mod sessions;
mod state;

use state::{app_state_from_env, AppState};

pub const SERVICE_NAME: &str = "app-realtime-gateway";
pub const DEFAULT_PORT: u16 = 3004;

#[derive(Serialize)]
struct ServiceStatus {
    status: &'static str,
    service: &'static str,
}

#[derive(Serialize)]
struct WebSocketInfo {
    service: &'static str,
    websocket: bool,
    endpoint: &'static str,
    format: &'static str,
    authentication: Vec<&'static str>,
    client_frames: Vec<&'static str>,
    active_connections: usize,
    queue_capacity: usize,
    max_subscriptions: usize,
    heartbeat_interval_seconds: u64,
    idle_timeout_seconds: u64,
    cookie_origin_validation: bool,
    transport: &'static str,
    redis_connected: Option<bool>,
}

#[derive(Serialize)]
struct ReadinessStatus {
    status: &'static str,
    service: &'static str,
    transport: &'static str,
    redis_configured: bool,
    redis_connected: Option<bool>,
    database_configured: bool,
    database_connected: Option<bool>,
    active_connections: usize,
    dropped_events: u64,
    backpressure_disconnects: u64,
}

#[derive(Serialize)]
pub(crate) struct Envelope<T> {
    pub(crate) status: &'static str,
    pub(crate) data: T,
}

#[derive(Serialize)]
pub(crate) struct ErrorEnvelope {
    pub(crate) status: &'static str,
    pub(crate) error: String,
}

pub fn build_router() -> Router {
    app_with_state(AppState::default())
}

fn app_with_state(state: AppState) -> Router {
    let player_router = Router::new()
        .route("/chat/channels", get(chat::rest_chat_channels))
        .route("/notifications", get(not_implemented))
        .route("/notifications/unread/count", get(not_implemented))
        .route("/notifications/preferences", get(not_implemented))
        .route(
            "/notifications/preferences/:type_id",
            axum::routing::put(not_implemented),
        )
        .route("/chat/conversations", get(not_implemented))
        .route(
            "/chat/conversations/:conversation_id/messages",
            get(not_implemented),
        )
        .route(
            "/chat/messages/:message_id",
            axum::routing::put(not_implemented),
        )
        .route(
            "/chat/messages/:message_id",
            axum::routing::delete(not_implemented),
        )
        .route("/chat/messages/:message_id/flag", post(not_implemented))
        .route(
            "/chat/messages/:message_id/reactions",
            post(not_implemented),
        )
        .route("/players/online", get(not_implemented))
        .route("/trade/offers", get(not_implemented))
        .route("/trade/history", get(not_implemented))
        .route("/api/realtime/chat/channels", get(chat::rest_chat_channels))
        .route("/api/realtime/chat/conversations", get(not_implemented))
        .route(
            "/api/realtime/chat/conversations/:conversation_id/messages",
            get(not_implemented),
        )
        .route(
            "/api/realtime/chat/messages/:message_id",
            axum::routing::put(not_implemented),
        )
        .route(
            "/api/realtime/chat/messages/:message_id",
            axum::routing::delete(not_implemented),
        )
        .route(
            "/api/realtime/chat/messages/:message_id/flag",
            post(not_implemented),
        )
        .route(
            "/api/realtime/chat/messages/:message_id/reactions",
            post(not_implemented),
        )
        .route("/api/realtime/notifications", get(not_implemented))
        .route(
            "/api/realtime/notifications/unread/count",
            get(not_implemented),
        )
        .route(
            "/api/realtime/notifications/preferences",
            get(not_implemented),
        )
        .route(
            "/api/realtime/notifications/preferences/:type_id",
            axum::routing::put(not_implemented),
        )
        .route("/api/realtime/players/online", get(not_implemented))
        .route("/api/realtime/trade/offers", get(not_implemented))
        .route("/api/realtime/trade/history", get(not_implemented))
        .route("/api/realtime/channels", get(channels::list_channels))
        .route("/api/realtime/subscribe", post(channels::legacy_subscribe))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_player_auth,
        ));

    let admin_router = Router::new()
        .route(
            "/chat/restrictions",
            get(chat::rest_chat_restrictions)
                .post(chat::rest_upsert_chat_restriction)
                .delete(chat::rest_delete_chat_restriction),
        )
        .route("/chat/messages/:message_id/pin", post(not_implemented))
        .route(
            "/api/realtime/chat/restrictions",
            get(chat::rest_chat_restrictions)
                .post(chat::rest_upsert_chat_restriction)
                .delete(chat::rest_delete_chat_restriction),
        )
        .route(
            "/api/realtime/chat/messages/:message_id/pin",
            post(not_implemented),
        )
        .route("/api/realtime/events/recent", get(bridge::recent_events))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_admin_auth,
        ));

    let publish_router = Router::new()
        .route("/api/realtime/publish", post(bridge::publish))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_publish_auth,
        ));

    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/ws", get(sessions::upgrade))
        .route("/ws-info", get(ws_info))
        .merge(player_router)
        .merge(admin_router)
        .merge(publish_router)
        .with_state(state)
}

async fn require_player_auth(
    State(state): State<AppState>,
    request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    require_auth_role(state, request, next, platform_auth::UserRole::Player).await
}

async fn require_admin_auth(
    State(state): State<AppState>,
    request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    require_auth_role(state, request, next, platform_auth::UserRole::Admin).await
}

async fn require_publish_auth(
    State(state): State<AppState>,
    mut request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    let Some(authorization) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
    else {
        return auth_failure(StatusCode::UNAUTHORIZED, "Unauthorized");
    };

    let config = platform_auth::AuthConfig::from_env();
    let user = match platform_auth::authenticate_session(
        &config,
        &state,
        authorization,
        platform_auth::SessionRequirement::default(),
    )
    .await
    {
        Ok(accepted) => accepted.user(),
        Err(rejection) => return session_failure(rejection),
    };
    let human_admin = platform_auth::require_role(&user, platform_auth::UserRole::Admin).is_ok();
    let scoped_service = platform_auth::require_service_scope(&user, "realtime.publish").is_ok();
    if !human_admin && !scoped_service {
        return auth_failure(StatusCode::FORBIDDEN, "Forbidden");
    }

    request.extensions_mut().insert(user);
    next.run(request).await
}

async fn require_auth_role(
    state: AppState,
    mut request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
    minimum: platform_auth::UserRole,
) -> Response {
    let Some(authorization) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
    else {
        return auth_failure(StatusCode::UNAUTHORIZED, "Unauthorized");
    };

    let config = platform_auth::AuthConfig::from_env();
    let user = match platform_auth::authenticate_session(
        &config,
        &state,
        authorization,
        platform_auth::SessionRequirement::default(),
    )
    .await
    {
        Ok(accepted) => accepted.user(),
        Err(rejection) => return session_failure(rejection),
    };
    if platform_auth::require_role(&user, minimum).is_err() {
        return auth_failure(StatusCode::FORBIDDEN, "Forbidden");
    }

    request.extensions_mut().insert(user);
    next.run(request).await
}

pub(crate) fn session_failure(rejection: platform_auth::SessionRejection) -> Response {
    if let platform_auth::SessionRejection::Unavailable(cause) = &rejection {
        tracing::error!(%cause, "session check failed");
    }
    auth_failure(
        StatusCode::from_u16(rejection.status()).unwrap_or(StatusCode::UNAUTHORIZED),
        rejection.message(),
    )
}

pub(crate) fn auth_failure(status: StatusCode, error: &'static str) -> Response {
    (
        status,
        Json(ErrorEnvelope {
            status: "error",
            error: error.to_string(),
        }),
    )
        .into_response()
}

/// Answer for routes whose durable implementation does not exist yet. They used
/// to return invented players, chat lines, trades and notifications, or edit a
/// process-local copy of messages that were never stored.
async fn not_implemented() -> Response {
    auth_failure(StatusCode::NOT_IMPLEMENTED, "not_implemented")
}

pub fn listen_port(default_port: u16) -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(default_port)
}

pub async fn serve() {
    tracing_subscriber::fmt::init();

    platform_auth::AuthConfig::from_env()
        .validate_runtime()
        .expect("invalid authentication configuration");

    let state = app_state_from_env()
        .await
        .expect("invalid realtime transport configuration");
    let app = app_with_state(state);
    let addr = SocketAddr::from(([0, 0, 0, 0], listen_port(DEFAULT_PORT)));
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .await
        .expect("server failed");
}

async fn health() -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: SERVICE_NAME,
    })
}

async fn ready(State(state): State<AppState>) -> (StatusCode, Json<ReadinessStatus>) {
    let database_connected = match state.database.as_ref() {
        Some(database) => Some(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(2), database.ping()).await,
            Ok(Ok(()))
        )),
        None if state.database_configured => Some(false),
        None => None,
    };
    let ready = state.runtime.is_ready() && database_connected.unwrap_or(true);
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(ReadinessStatus {
            status: if ready { "ok" } else { "unavailable" },
            service: SERVICE_NAME,
            transport: state.runtime.transport_name(),
            redis_configured: state.runtime.redis_configured(),
            redis_connected: state
                .runtime
                .redis_configured()
                .then(|| state.runtime.redis_connected()),
            database_configured: state.database_configured,
            database_connected,
            active_connections: state.runtime.active_connections(),
            dropped_events: state.runtime.dropped_events(),
            backpressure_disconnects: state.runtime.backpressure_disconnects(),
        }),
    )
}

async fn ws_info(State(state): State<AppState>) -> Json<WebSocketInfo> {
    Json(WebSocketInfo {
        service: SERVICE_NAME,
        websocket: true,
        endpoint: "/ws",
        format: "json",
        authentication: vec!["authorization_bearer", "universus_token_cookie"],
        client_frames: vec!["subscribe", "unsubscribe", "ping"],
        active_connections: state.runtime.active_connections(),
        queue_capacity: state.runtime.queue_capacity(),
        max_subscriptions: state.runtime.max_subscriptions(),
        heartbeat_interval_seconds: state.runtime.heartbeat_interval_seconds(),
        idle_timeout_seconds: state.runtime.idle_timeout_seconds(),
        cookie_origin_validation: true,
        transport: state.runtime.transport_name(),
        redis_connected: state
            .runtime
            .redis_configured()
            .then(|| state.runtime.redis_connected()),
    })
}

#[cfg(test)]
mod readiness_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn configured_but_unavailable_database_fails_readiness() {
        let state = AppState::with_dependencies(bridge::RealtimeRuntime::local(), None, true);
        let response = app_with_state(state)
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn unavailable_redis_fails_readiness_without_local_fallback() {
        let state =
            AppState::with_dependencies(bridge::RealtimeRuntime::redis_unavailable(), None, false);
        let response = app_with_state(state)
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
