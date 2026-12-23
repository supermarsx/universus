//! Plays the computer players (BOT-001 to BOT-010).
//!
//! `POST /api/admin/bots/process-all` gives a turn to every bot that is due. The
//! bot worker calls it, and staff can. Bots are made, changed, paused and
//! removed at the admin API (`crates/app-admin-api/src/bots.rs`), which writes
//! every change to the audit log.

pub mod play;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::header::{AUTHORIZATION, CONTENT_LENGTH};
use axum::http::{Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use platform_db::Database;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use play::{play_due_bots, TURNS_AT_ONCE};

pub const SERVICE_NAME: &str = "app-bot-api";
pub const DEFAULT_PORT: u16 = 3002;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// No turn begins later than this in one call. With the longest turn it stays
/// below the time that the worker waits for an answer.
const TURN_BUDGET: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub struct AppState {
    /// `None` if `DATABASE_URL` is not set. Then every answer is a 503.
    database: Option<Database>,
    places: Arc<Semaphore>,
    sessions: platform_auth::GatewaySessionLookup,
    client: reqwest::Client,
    gateway: String,
}

impl AppState {
    fn new(database: Option<Database>) -> Self {
        let client = reqwest::Client::new();
        let gateway = std::env::var("API_GATEWAY_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:3000".to_string());
        Self {
            database,
            places: Arc::new(Semaphore::new(TURNS_AT_ONCE)),
            // The API gateway knows the sessions, also those of other shards.
            sessions: platform_auth::GatewaySessionLookup::new(client.clone(), &gateway),
            client,
            gateway: gateway.trim_end_matches('/').to_string(),
        }
    }
}

#[derive(Serialize)]
struct ServiceStatus {
    status: &'static str,
    service: &'static str,
}

/// With the database that `DATABASE_URL` names.
pub fn build_router() -> Router {
    let database = Database::try_from_env().unwrap_or_else(|cause| {
        tracing::error!(%cause, "DATABASE_URL cannot be used");
        None
    });
    build_router_with(database)
}

pub fn build_router_with(database: Option<Database>) -> Router {
    let state = AppState::new(database);
    let admin_router = Router::new()
        .route("/api/admin/bots", get(overview).post(process_all))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_admin_auth,
        ));
    let process_router = Router::new()
        .route("/api/admin/bots/process-all", post(process_all))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_process_auth,
        ));
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .merge(admin_router)
        .merge(process_router)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn(refuse_large_body))
        .with_state(state)
}

/// Before anything is read. A body that does not tell its length is counted
/// while it is read.
async fn refuse_large_body(
    request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    let length = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if length.is_some_and(|length| length > MAX_BODY_BYTES as u64) {
        return auth_failure(StatusCode::PAYLOAD_TOO_LARGE, "The request is too large");
    }
    next.run(request).await
}

/// Who may let the bots play.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Admitted {
    Admins,
    /// Also a service with the scope `bot.process`.
    AdminsAndWorker,
}

async fn require_admin_auth(
    State(state): State<AppState>,
    request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    authorize(state, request, next, Admitted::Admins).await
}

async fn require_process_auth(
    State(state): State<AppState>,
    request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    authorize(state, request, next, Admitted::AdminsAndWorker).await
}

async fn authorize(
    state: AppState,
    mut request: Request<axum::body::Body>,
    next: Next<axum::body::Body>,
    admitted: Admitted,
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
    let (user, has_session) = match platform_auth::authenticate_session(
        &config,
        &state.sessions,
        authorization,
        platform_auth::SessionRequirement::default(),
    )
    .await
    {
        Ok(accepted) => (accepted.user(), accepted.session.is_some()),
        Err(rejection) => {
            if rejection.status() == 403 {
                note_refusal(&state, authorization, route).await;
            }
            return session_failure(rejection);
        }
    };
    let admin = platform_auth::require_role(&user, platform_auth::UserRole::Admin).is_ok();
    let worker = admitted == Admitted::AdminsAndWorker
        && platform_auth::require_service_scope(&user, "bot.process").is_ok();
    if !admin && !worker {
        if has_session {
            note_refusal(&state, authorization, route).await;
        }
        return auth_failure(StatusCode::FORBIDDEN, "Forbidden");
    }
    // A service, or a token of the local development setup, is no person.
    if has_session {
        let admitted = admit_staff_change(
            &state,
            authorization,
            request.method(),
            request.uri().path(),
        )
        .await;
        if let Err(refusal) = admitted {
            return refusal;
        }
    }

    request.extensions_mut().insert(user);
    next.run(request).await
}

/// Has the gateway put a refused request on record (ADM-014). The caller is
/// refused in every case.
async fn note_refusal(state: &AppState, token: &str, route: String) {
    let answer = state
        .client
        .post(format!("{}/api/auth/staff-refusals", state.gateway))
        .bearer_auth(token)
        .json(&serde_json::json!({"route": &route}))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    if let Err(cause) = answer {
        tracing::error!(cause = %cause.without_url(), route, "a refused staff request was not recorded");
    }
}

/// How the record names a request.
fn route_of(request: &Request<axum::body::Body>) -> String {
    format!("bots: {} {}", request.method(), request.uri().path())
}

/// A change by staff needs a sign-in proof of the last minutes and is put on
/// record before it begins (ADM-009, ADM-014). The gateway does both.
async fn admit_staff_change(
    state: &AppState,
    token: &str,
    method: &Method,
    path: &str,
) -> Result<(), Response> {
    if matches!(*method, Method::GET | Method::HEAD) {
        return Ok(());
    }
    let unavailable = |cause: String| {
        tracing::error!(%cause, "a staff change could not be recorded");
        auth_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "Staff changes are unavailable",
        )
    };
    let answer = state
        .client
        .post(format!("{}/api/staff-changes", state.gateway))
        .bearer_auth(token)
        .json(&serde_json::json!({"route": format!("bots: {method} {path}")}))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .map_err(|error| unavailable(error.without_url().to_string()))?;
    match answer.status().as_u16() {
        200 => Ok(()),
        // With the code that tells the page to ask for the password again.
        401 | 403 => {
            let body = answer
                .json::<serde_json::Value>()
                .await
                .unwrap_or_else(|_| serde_json::json!({"success": false, "error": "Forbidden"}));
            Err((StatusCode::FORBIDDEN, Json(body)).into_response())
        }
        status => Err(unavailable(format!("the gateway answered {status}"))),
    }
}

fn session_failure(rejection: platform_auth::SessionRejection) -> Response {
    if let platform_auth::SessionRejection::Unavailable(cause) = &rejection {
        tracing::error!(%cause, "session check failed");
    }
    auth_failure(
        StatusCode::from_u16(rejection.status()).unwrap_or(StatusCode::UNAUTHORIZED),
        rejection.message(),
    )
}

fn auth_failure(status: StatusCode, error: &'static str) -> Response {
    (status, Json(json!({"success": false, "error": error}))).into_response()
}

fn unavailable(cause: &str) -> Response {
    tracing::error!(%cause, "bots are unavailable");
    auth_failure(StatusCode::SERVICE_UNAVAILABLE, "Bots are unavailable")
}

fn ok(data: impl Serialize) -> Response {
    Json(json!({"success": true, "data": data})).into_response()
}

pub fn listen_port(default_port: u16) -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(default_port)
}

pub async fn serve() -> Result<(), String> {
    platform_observability::init(SERVICE_NAME);
    let database = Database::try_from_env()?.ok_or("DATABASE_URL is required")?;
    database.monitor().start()?;
    let app = platform_observability::http::observe(build_router_with(Some(database)));
    let addr = SocketAddr::from(([0, 0, 0, 0], listen_port(DEFAULT_PORT)));
    tracing::info!(service = SERVICE_NAME, %addr, "startup");
    axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .with_graceful_shutdown(platform_observability::asked_to_stop())
        .await
        .map_err(|error| error.to_string())
}

async fn health() -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: SERVICE_NAME,
    })
}

/// Ready when the database answers and has the tables of the bots.
async fn ready(State(state): State<AppState>) -> Response {
    let Some(database) = &state.database else {
        return unavailable("there is no database");
    };
    match database.due_bots().await {
        Ok(_) => health().await.into_response(),
        Err(cause) => unavailable(&cause),
    }
}

async fn overview(State(state): State<AppState>) -> Response {
    let Some(database) = &state.database else {
        return unavailable("there is no database");
    };
    let read = async {
        let (enabled, universes) = database.bot_overview().await?;
        Ok::<Value, String>(json!({
            "enabled": enabled,
            "due": database.due_bots().await?,
            "active": universes.iter().map(|one| one.active).sum::<i64>(),
            "late": universes.iter().map(|one| one.late).sum::<i64>(),
            "failing": universes.iter().map(|one| one.failing).sum::<i64>(),
            "turnsLastHour": universes.iter().map(|one| one.turns_last_hour).sum::<i64>(),
        }))
    };
    match read.await {
        Ok(data) => ok(data),
        Err(cause) => unavailable(&cause),
    }
}

/// The body means nothing. It is read so that its size is checked.
async fn process_all(State(state): State<AppState>, _body: Bytes) -> Response {
    let Some(database) = &state.database else {
        return unavailable("there is no database");
    };
    let played = match play_due_bots(database, &state.places, TURN_BUDGET).await {
        Ok(played) => played,
        Err(cause) => return unavailable(&cause),
    };
    if let Err(cause) = database.delete_old_bot_turns().await {
        tracing::error!(%cause, "old turns of bots were not deleted");
    }
    tracing::info!(
        processed = played.processed,
        acted = played.acted,
        refused = played.refused,
        failed = played.failed,
        remaining = played.remaining,
        "bots played"
    );
    ok(played)
}

#[cfg(test)]
mod tests {
    /// The gateway only records refusals for the routes of that list (ADM-014).
    #[test]
    fn the_list_of_staff_routes_is_the_router() {
        let source = include_str!("lib.rs").replace("\r\n", "\n");
        let mut routes = Vec::new();
        for call in source.split("\n        .route(").skip(1) {
            let call = &call[..call.find("\n        .").unwrap_or(call.len())];
            let path = call.split('"').nth(1).unwrap();
            for method in ["get", "post", "put", "delete"] {
                if path.starts_with("/api/") && call.contains(&format!("{method}(")) {
                    routes.push((method.to_uppercase(), path.to_string()));
                }
            }
        }
        let mut listed: Vec<_> = platform_auth::BOT_STAFF_ROUTES
            .iter()
            .map(|(method, path)| (method.to_string(), path.to_string()))
            .collect();
        routes.sort();
        listed.sort();
        assert_eq!(routes, listed);
    }
}
