use axum::extract::State;
use axum::http::{header::AUTHORIZATION, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use platform_observability::{Figure, Monitor};
use serde::Serialize;

mod bridge;
mod channels;
mod hub;
mod live;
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
    cache_connected: Option<bool>,
}

#[derive(Serialize)]
struct ReadinessStatus {
    status: &'static str,
    service: &'static str,
    transport: &'static str,
    cache_configured: bool,
    cache_connected: Option<bool>,
    database_configured: bool,
    database_connected: Option<bool>,
    journal_read: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unavailable_shards: Vec<String>,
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

/// The gateway of one or several databases, reading their journals. A broker is only needed for
/// events of the publishing route.
pub async fn build_gateway(
    shards: impl Into<platform_db::ShardRouter>,
    redis_url: Option<&str>,
) -> Result<Router, String> {
    let runtime = match redis_url {
        Some(url) => bridge::RealtimeRuntime::redis(url).await?,
        None => bridge::RealtimeRuntime::local(),
    };
    let state = AppState::with_dependencies(runtime, Some(shards.into()), true);
    state.follow_journal(state::DEFAULT_POLL_INTERVAL);
    Ok(app_with_state(state))
}

fn app_with_state(state: AppState) -> Router {
    let player_router = Router::new()
        .route("/api/realtime/channels", get(channels::list_channels))
        .route("/api/realtime/subscribe", post(channels::legacy_subscribe))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_player_auth,
        ));

    let admin_router = Router::new()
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

    let route = route_of(&request);
    let config = platform_auth::AuthConfig::from_env();
    let accepted = match platform_auth::authenticate_session(
        &config,
        &state,
        authorization,
        platform_auth::SessionRequirement::default(),
    )
    .await
    {
        Ok(accepted) => accepted,
        Err(rejection) => {
            note_refusal(&state, route, authorization, &rejection).await;
            return session_failure(rejection);
        }
    };
    if let Err(refusal) = require_conditions(accepted.session.as_ref()) {
        if let Some(code) = refusal.code {
            note_refused(&state, route, &accepted.claims, code).await;
        }
        return refusal.answer;
    }
    let user = accepted.user();
    let human_admin = platform_auth::require_role(&user, platform_auth::UserRole::Admin).is_ok();
    let scoped_service = platform_auth::require_service_scope(&user, "realtime.publish").is_ok();
    if !human_admin && !scoped_service {
        note_refused(&state, route, &accepted.claims, "permission_denied").await;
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

    let route = route_of(&request);
    let config = platform_auth::AuthConfig::from_env();
    let staff = minimum != platform_auth::UserRole::Player;
    let accepted = match platform_auth::authenticate_session(
        &config,
        &state,
        authorization,
        platform_auth::SessionRequirement::default(),
    )
    .await
    {
        Ok(accepted) => accepted,
        Err(rejection) => {
            if staff {
                note_refusal(&state, route, authorization, &rejection).await;
            }
            return session_failure(rejection);
        }
    };
    if let Err(refusal) = require_conditions(accepted.session.as_ref()) {
        if let Some(code) = refusal.code.filter(|_| staff) {
            note_refused(&state, route, &accepted.claims, code).await;
        }
        return refusal.answer;
    }
    let user = accepted.user();
    if platform_auth::require_role(&user, minimum).is_err() {
        if staff {
            note_refused(&state, route, &accepted.claims, "permission_denied").await;
        }
        return auth_failure(StatusCode::FORBIDDEN, "Forbidden");
    }

    request.extensions_mut().insert(user);
    next.run(request).await
}

pub(crate) struct ConditionRefusal {
    /// `None` if nobody can tell what is missing.
    code: Option<&'static str>,
    pub(crate) answer: Response,
}

/// Nothing of the game without the current terms (IDN-003), or after seven days
/// without a verified address (IDN-005). The API gateway says the same.
pub(crate) fn require_conditions(
    session: Option<&platform_auth::LiveSession>,
) -> Result<(), Box<ConditionRefusal>> {
    let missing = match session.map(platform_auth::LiveSession::missing_condition) {
        None | Some(Ok(None)) => return Ok(()),
        Some(Ok(Some(missing))) => missing,
        Some(Err(error)) => {
            tracing::error!(%error, "invalid terms settings");
            return Err(Box::new(ConditionRefusal {
                code: None,
                answer: auth_failure(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Account service is unavailable",
                ),
            }));
        }
    };
    let answer = Json(serde_json::json!({
        "success": false,
        "code": missing.code(),
        "error": missing.message(),
    }));
    Err(Box::new(ConditionRefusal {
        code: Some(missing.code()),
        answer: (StatusCode::FORBIDDEN, answer).into_response(),
    }))
}

/// How the record names a request. These paths have no placeholders.
fn route_of(request: &Request<axum::body::Body>) -> String {
    format!("realtime: {} {}", request.method(), request.uri().path())
}

/// A live session that may not come here. Without one there is no account to name.
async fn note_refusal(
    state: &AppState,
    route: String,
    token: &str,
    rejection: &platform_auth::SessionRejection,
) {
    let config = platform_auth::AuthConfig::from_env();
    if rejection.status() != 403 {
        return;
    }
    if let Ok(claims) = platform_auth::validate_token(&config, token) {
        note_refused(state, route, &claims, rejection.code()).await;
    }
}

/// Puts a refused staff request on record (ADM-014).
async fn note_refused(
    state: &AppState,
    route: String,
    claims: &platform_auth::Claims,
    refusal: &str,
) {
    // On record where the account is.
    let shard = match state.shard_of(claims.universe_id).await {
        Ok(Some(shard)) => shard,
        Ok(None) => return,
        Err(error) => {
            tracing::error!(%error, "a refusal is not on record");
            return;
        }
    };
    // The peer is the site or a proxy, which says nothing about the caller.
    shard
        .database()
        .note_refused_caller(claims, None, &route, &route, refusal)
        .await;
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

pub fn listen_port(default_port: u16) -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(default_port)
}

pub async fn serve() {
    platform_observability::init(SERVICE_NAME);

    platform_auth::AuthConfig::from_env()
        .validate_runtime()
        .expect("invalid authentication configuration");
    platform_auth::RequiredTerms::from_environment().expect("invalid terms settings");

    let state = app_state_from_env()
        .await
        .expect("invalid realtime transport configuration");
    monitor(&state).start().expect("invalid METRICS_PORT");
    let app = platform_observability::http::observe(app_with_state(state));
    let addr = platform_observability::listen_address(listen_port(DEFAULT_PORT))
        .expect("invalid LISTEN_ADDRESS");
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    let server = axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .with_graceful_shutdown(platform_observability::asked_to_stop());
    platform_observability::until_stopped(server)
        .await
        .expect("server failed");
}

/// What players are told comes from the database, so only that is needed. Without
/// the cache the reports of workers reach one instance only. With several shards the
/// players of one still have their events when another is gone.
fn monitor(state: &AppState) -> Monitor {
    let monitor = match &state.shards {
        Some(shards) => shards.monitor(),
        None => Monitor::new(),
    };
    let (journal, journals) = (state.clone(), state.clone());
    let (bus, sockets) = (state.clone(), state.clone());
    let gone = |present: bool, what: &str| present.then_some(()).ok_or_else(|| what.to_string());
    monitor
        .needs("journal", move || {
            let (shards, live) = journal.live_journals();
            async move { gone(shards == 0 || live > 0, "no journal of live events is read") }
        })
        .uses("journals of all shards", move || {
            let (shards, live) = journals.live_journals();
            async move { gone(live == shards, "a journal of live events is not read") }
        })
        .uses("cache", move || {
            let ready = bus.runtime.bus_is_ready();
            async move { gone(ready, "the cache does not answer") }
        })
        .figures(move || {
            let runtime = &sockets.runtime;
            let figures = [
                (
                    "universus_sockets_open",
                    "Open connections of players",
                    runtime.active_connections() as f64,
                ),
                (
                    "universus_socket_events_dropped",
                    "Events not delivered since the start, because the player was too slow",
                    runtime.dropped_events() as f64,
                ),
                (
                    "universus_sockets_closed_as_too_slow",
                    "Connections closed since the start, because the player was too slow",
                    runtime.backpressure_disconnects() as f64,
                ),
            ]
            .map(|(name, help, value)| Figure {
                name,
                help,
                labels: Vec::new(),
                value,
            });
            async move { figures.to_vec() }
        })
}

async fn health() -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: SERVICE_NAME,
    })
}

async fn ready(State(state): State<AppState>) -> (StatusCode, Json<ReadinessStatus>) {
    // Without one of the shards the players of the others still have theirs.
    let unavailable_shards = match &state.shards {
        Some(shards) => state::unavailable_shards(shards).await,
        None => Vec::new(),
    };
    let database_connected = match &state.shards {
        Some(shards) => Some(unavailable_shards.len() < shards.shards().len()),
        None if state.database_configured => Some(false),
        None => None,
    };
    let journal_read = state
        .shards
        .is_some()
        .then(|| state.journals.values().any(live::Journal::is_live));
    let bus_ready = state.runtime.bus_is_ready();
    // What players are told comes from the database. Without the broker only
    // reports of workers are missing, which is no reason to turn players away.
    let ready = database_connected.unwrap_or(true)
        && journal_read.unwrap_or(true)
        && (bus_ready || state.shards.is_some());
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(ReadinessStatus {
            status: match (ready, bus_ready) {
                (true, true) => "ok",
                (true, false) => "degraded",
                (false, _) => "unavailable",
            },
            service: SERVICE_NAME,
            transport: state.runtime.transport_name(),
            cache_configured: state.runtime.cache_configured(),
            cache_connected: state
                .runtime
                .cache_configured()
                .then(|| state.runtime.cache_connected()),
            database_configured: state.database_configured,
            database_connected,
            journal_read,
            unavailable_shards,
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
        cache_connected: state
            .runtime
            .cache_configured()
            .then(|| state.runtime.cache_connected()),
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
