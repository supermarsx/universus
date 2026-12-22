use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::{MatchedPath, Path, Query, State};
use axum::http::{header::AUTHORIZATION, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub const SERVICE_NAME: &str = "app-bot-api";
pub const DEFAULT_PORT: u16 = 3002;

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Mutex<BotStore>>,
    sessions: platform_auth::GatewaySessionLookup,
    client: reqwest::Client,
    gateway: String,
}

impl AppState {
    fn new() -> Self {
        let client = reqwest::Client::new();
        let gateway = std::env::var("API_GATEWAY_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:3000".to_string());
        Self {
            inner: Arc::new(Mutex::new(BotStore::default())),
            // This service has no database; the API gateway knows the sessions.
            sessions: platform_auth::GatewaySessionLookup::new(client.clone(), &gateway),
            client,
            gateway: gateway.trim_end_matches('/').to_string(),
        }
    }
}

#[derive(Default)]
struct BotStore {
    bots: HashMap<u64, Bot>,
    action_log: HashMap<u64, Vec<BotAction>>,
    next_id: u64,
    next_action_id: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Bot {
    id: u64,
    username: String,
    email: String,
    personality_type: String,
    is_active: bool,
    difficulty_level: u8,
    think_interval_minutes: u16,
    total_resources_plundered: u64,
    win_rate: f32,
}

#[derive(Clone, Serialize)]
struct BotAction {
    id: u64,
    action: String,
    bot_active: bool,
    details: serde_json::Value,
}

#[derive(Serialize)]
struct ServiceStatus {
    status: &'static str,
    service: &'static str,
}

#[derive(Serialize)]
struct ApiResponse<T: Serialize> {
    success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl<T: Serialize> ApiResponse<T> {
    fn ok(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            message: None,
            error: None,
        }
    }

    fn ok_message(message: impl Into<String>) -> Self {
        Self {
            success: true,
            data: None,
            message: Some(message.into()),
            error: None,
        }
    }

    fn err(error: impl Into<String>) -> Self {
        Self {
            success: false,
            data: None,
            message: None,
            error: Some(error.into()),
        }
    }
}

#[derive(Deserialize)]
struct ListBotsQuery {
    is_active: Option<bool>,
    personality_type: Option<String>,
    min_difficulty: Option<u8>,
    max_difficulty: Option<u8>,
}

#[derive(Deserialize)]
struct BotActionsQuery {
    limit: Option<usize>,
    action_type: Option<String>,
}

#[derive(Deserialize)]
struct CreateBotRequest {
    username: String,
    email: String,
    personality_type: String,
    difficulty_level: Option<u8>,
}

#[derive(Deserialize)]
struct UpdateBotRequest {
    is_active: Option<bool>,
    difficulty_level: Option<u8>,
    think_interval_minutes: Option<u16>,
}

#[derive(Deserialize)]
struct LeaderboardQuery {
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct BulkCreateBotsRequest {
    count: u16,
    personality_type: String,
    difficulty_level: Option<u8>,
}

#[derive(Serialize)]
struct BulkCreateBotsResult {
    requested: u16,
    created: u16,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct UniverseGenerateRequest {
    botCount: Option<u16>,
    personalities: Option<Vec<String>>,
    skillLevels: Option<Vec<String>>,
    distributeEvenly: Option<bool>,
}

#[derive(Serialize)]
struct UniverseGenerateResponse {
    success: bool,
    #[serde(rename = "botsGenerated")]
    bots_generated: u16,
    message: String,
}

#[derive(Serialize)]
struct BotDetails {
    bot: Bot,
    #[serde(rename = "recentActions")]
    recent_actions: Vec<BotAction>,
    statistics: BotStatistics,
    targets: Vec<serde_json::Value>,
}

#[derive(Serialize, Default)]
struct BotStatistics {
    total_actions: usize,
    enable_count: usize,
    disable_count: usize,
    think_count: usize,
    update_count: usize,
    created_count: usize,
}

#[derive(Serialize)]
struct Personality {
    r#type: &'static str,
    name: &'static str,
    description: &'static str,
    traits: serde_json::Value,
}

fn valid_personality(personality: &str) -> bool {
    matches!(
        personality,
        "aggressive_conqueror"
            | "strategic_builder"
            | "diplomatic_negotiator"
            | "resource_hoarder"
            | "speed_rusher"
            | "tech_enthusiast"
            | "alliance_focused"
            | "solo_survivor"
    )
}

fn personalities() -> Vec<Personality> {
    vec![
        Personality {
            r#type: "aggressive_conqueror",
            name: "Aggressive Conqueror",
            description: "Prioritizes military expansion, frequent attacks, rapid fleet building",
            traits: serde_json::json!({"aggression": 90, "military": 95, "economy": 40}),
        },
        Personality {
            r#type: "strategic_builder",
            name: "Strategic Builder",
            description: "Focuses on infrastructure, balanced development, defensive strategies",
            traits: serde_json::json!({"aggression": 30, "economy": 85, "research": 75}),
        },
        Personality {
            r#type: "diplomatic_negotiator",
            name: "Diplomatic Negotiator",
            description: "Alliance-focused, trade-oriented, peaceful expansion",
            traits: serde_json::json!({"diplomacy": 95, "aggression": 15, "economy": 70}),
        },
        Personality {
            r#type: "resource_hoarder",
            name: "Resource Hoarder",
            description: "Maximum resource gathering, conservative playstyle, long-term planning",
            traits: serde_json::json!({"economy": 95, "risk_tolerance": 15, "aggression": 10}),
        },
        Personality {
            r#type: "speed_rusher",
            name: "Speed Rusher",
            description:
                "Early game aggression, rapid technology advancement, timing-based attacks",
            traits: serde_json::json!({"aggression": 95, "military": 90, "risk_tolerance": 90}),
        },
        Personality {
            r#type: "tech_enthusiast",
            name: "Tech Enthusiast",
            description: "Research-focused, advanced technology, innovative strategies",
            traits: serde_json::json!({"research": 95, "economy": 75, "aggression": 35}),
        },
        Personality {
            r#type: "alliance_focused",
            name: "Alliance-Focused",
            description: "Team player, supports allies, coordinated attacks",
            traits: serde_json::json!({"diplomacy": 90, "military": 65, "economy": 65}),
        },
        Personality {
            r#type: "solo_survivor",
            name: "Solo Survivor",
            description: "Independent play, self-sufficiency, defensive positioning",
            traits: serde_json::json!({"economy": 80, "military": 70, "diplomacy": 30}),
        },
    ]
}

pub fn build_router() -> Router {
    let state = AppState::new();

    let admin_router = Router::new()
        .route("/api/admin/bots/health", get(bots_health))
        .route("/api/admin/bots/bulk", post(bulk_create_bots))
        .route(
            "/api/admin/bots/universe/:id/generate",
            post(generate_bots_for_universe),
        )
        .route("/api/admin/bots/leaderboard/top", get(leaderboard_top))
        .route(
            "/api/admin/bots/personalities/list",
            get(list_personalities),
        )
        .route("/api/admin/bots/think/:id", post(think_by_id))
        .route("/api/admin/bots/:id/think", post(think_by_id))
        .route("/api/admin/bots/:id/enable", post(enable_bot))
        .route("/api/admin/bots/:id/disable", post(disable_bot))
        .route("/api/admin/bots/:id/actions", get(bot_actions))
        .route("/api/admin/bots/:id/statistics", get(bot_statistics))
        .route("/api/admin/bots", get(list_bots).post(create_bot))
        .route(
            "/api/admin/bots/:id",
            get(get_bot).put(update_bot).delete(delete_bot),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_admin_auth,
        ));

    let process_router = Router::new()
        .route("/api/admin/bots/process-all", post(process_all_bots))
        .route("/api/admin/bots/process/all", post(process_all_bots))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_process_auth,
        ));

    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .merge(admin_router)
        .merge(process_router)
        .with_state(state)
}

async fn require_admin_auth(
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
    if platform_auth::require_role(&user, platform_auth::UserRole::Admin).is_err() {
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

async fn require_process_auth(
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
    let human_admin = platform_auth::require_role(&user, platform_auth::UserRole::Admin).is_ok();
    let scoped_service = platform_auth::require_service_scope(&user, "bot.process").is_ok();
    if !human_admin && !scoped_service {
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
    let (method, path) = (request.method(), request.uri().path());
    let known = platform_auth::bot_staff_route(method.as_str(), path).is_some();
    let path = match request.extensions().get::<MatchedPath>() {
        // Something else than a number where the number belongs.
        Some(template) if !known => template.as_str(),
        _ => path,
    };
    format!("bots: {method} {path}")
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
    (status, Json(ApiResponse::<serde_json::Value>::err(error))).into_response()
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

    let addr = SocketAddr::from(([0, 0, 0, 0], listen_port(DEFAULT_PORT)));
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    axum::Server::bind(&addr)
        .serve(build_router().into_make_service())
        .await
        .expect("server failed");
}

async fn health() -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: SERVICE_NAME,
    })
}

async fn ready() -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: SERVICE_NAME,
    })
}

async fn bots_health() -> Json<ServiceStatus> {
    Json(ServiceStatus {
        status: "ok",
        service: SERVICE_NAME,
    })
}

async fn list_bots(
    State(state): State<AppState>,
    Query(filters): Query<ListBotsQuery>,
) -> Json<ApiResponse<Vec<Bot>>> {
    let store = state.inner.lock().expect("state lock poisoned");
    let mut bots: Vec<Bot> = store.bots.values().cloned().collect();

    bots.retain(|bot| {
        filters
            .is_active
            .map(|value| bot.is_active == value)
            .unwrap_or(true)
            && filters
                .personality_type
                .as_ref()
                .map(|value| &bot.personality_type == value)
                .unwrap_or(true)
            && filters
                .min_difficulty
                .map(|value| bot.difficulty_level >= value)
                .unwrap_or(true)
            && filters
                .max_difficulty
                .map(|value| bot.difficulty_level <= value)
                .unwrap_or(true)
    });

    bots.sort_by_key(|bot| bot.id);

    Json(ApiResponse::ok(bots))
}

async fn get_bot(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
) -> (StatusCode, Json<ApiResponse<BotDetails>>) {
    let store = state.inner.lock().expect("state lock poisoned");
    let Some(bot) = store.bots.get(&bot_id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    };

    (
        StatusCode::OK,
        Json(ApiResponse::ok(BotDetails {
            bot,
            recent_actions: recent_actions_for_bot(&store, bot_id, Some(50), None),
            statistics: build_bot_statistics(&store, bot_id),
            targets: Vec::new(),
        })),
    )
}

async fn create_bot(
    State(state): State<AppState>,
    Json(request): Json<CreateBotRequest>,
) -> (StatusCode, Json<ApiResponse<Bot>>) {
    if request.username.trim().is_empty()
        || request.email.trim().is_empty()
        || request.personality_type.trim().is_empty()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::err(
                "Missing required fields: username, email, personality_type",
            )),
        );
    }

    if !valid_personality(&request.personality_type) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::err("Invalid personality type")),
        );
    }

    let difficulty_level = request.difficulty_level.unwrap_or(5);
    if !(1..=10).contains(&difficulty_level) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::err(
                "Difficulty level must be between 1 and 10",
            )),
        );
    }

    let mut store = state.inner.lock().expect("state lock poisoned");
    let duplicate = store
        .bots
        .values()
        .any(|bot| bot.username == request.username || bot.email == request.email);
    if duplicate {
        return (
            StatusCode::CONFLICT,
            Json(ApiResponse::err("Username or email already exists")),
        );
    }

    store.next_id += 1;
    let id = store.next_id;

    let bot = Bot {
        id,
        username: request.username,
        email: request.email,
        personality_type: request.personality_type,
        is_active: true,
        difficulty_level,
        think_interval_minutes: 20,
        total_resources_plundered: 0,
        win_rate: 0.0,
    };

    store.bots.insert(bot.id, bot.clone());
    append_bot_action(&mut store, bot.id, "created");

    (StatusCode::CREATED, Json(ApiResponse::ok(bot)))
}

async fn update_bot(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
    Json(request): Json<UpdateBotRequest>,
) -> (StatusCode, Json<ApiResponse<Bot>>) {
    if let Some(difficulty_level) = request.difficulty_level {
        if !(1..=10).contains(&difficulty_level) {
            return (
                StatusCode::BAD_REQUEST,
                Json(ApiResponse::err(
                    "Difficulty level must be between 1 and 10",
                )),
            );
        }
    }

    let mut store = state.inner.lock().expect("state lock poisoned");
    let Some(bot) = store.bots.get_mut(&bot_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    };

    if request.is_active.is_none()
        && request.difficulty_level.is_none()
        && request.think_interval_minutes.is_none()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::err("No valid fields to update")),
        );
    }

    if let Some(is_active) = request.is_active {
        bot.is_active = is_active;
    }
    if let Some(difficulty_level) = request.difficulty_level {
        bot.difficulty_level = difficulty_level;
    }
    if let Some(think_interval_minutes) = request.think_interval_minutes {
        bot.think_interval_minutes = think_interval_minutes;
    }

    let response = bot.clone();
    append_bot_action(&mut store, bot_id, "updated");

    (StatusCode::OK, Json(ApiResponse::ok(response)))
}

async fn delete_bot(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
) -> (StatusCode, Json<ApiResponse<()>>) {
    let mut store = state.inner.lock().expect("state lock poisoned");
    if store.bots.remove(&bot_id).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    }

    (
        StatusCode::OK,
        Json(ApiResponse::ok_message("Bot deleted successfully")),
    )
}

async fn bulk_create_bots(
    State(state): State<AppState>,
    Json(request): Json<BulkCreateBotsRequest>,
) -> (StatusCode, Json<ApiResponse<BulkCreateBotsResult>>) {
    if request.count == 0 || request.count > 50 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::err("Count must be between 1 and 50")),
        );
    }
    if !valid_personality(&request.personality_type) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::err("Invalid personality type")),
        );
    }

    let difficulty_level = request.difficulty_level.unwrap_or(5);
    if !(1..=10).contains(&difficulty_level) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiResponse::err(
                "Difficulty level must be between 1 and 10",
            )),
        );
    }

    let mut store = state.inner.lock().expect("state lock poisoned");
    let mut created: u16 = 0;

    for _ in 0..request.count {
        store.next_id += 1;
        let id = store.next_id;
        let username = format!("Bot_{}_{}", request.personality_type, id);
        let email = format!("bot_{}_{}@bot.local", request.personality_type, id);

        let bot = Bot {
            id,
            username,
            email,
            personality_type: request.personality_type.clone(),
            is_active: true,
            difficulty_level,
            think_interval_minutes: 20,
            total_resources_plundered: 0,
            win_rate: 0.0,
        };

        store.bots.insert(id, bot);
        append_bot_action(&mut store, id, "created");
        created += 1;
    }

    (
        StatusCode::CREATED,
        Json(ApiResponse::ok(BulkCreateBotsResult {
            requested: request.count,
            created,
        })),
    )
}

async fn generate_bots_for_universe(
    Path(universe_id): Path<u64>,
    Json(request): Json<UniverseGenerateRequest>,
) -> (StatusCode, Json<UniverseGenerateResponse>) {
    if universe_id == 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(UniverseGenerateResponse {
                success: false,
                bots_generated: 0,
                message: "Invalid universe id".to_string(),
            }),
        );
    }

    let _ = request.personalities;
    let _ = request.skillLevels;
    let _ = request.distributeEvenly;

    let bot_count = request.botCount.unwrap_or(100);

    (
        StatusCode::OK,
        Json(UniverseGenerateResponse {
            success: true,
            bots_generated: bot_count,
            message: format!("Successfully generated {bot_count} bots for universe"),
        }),
    )
}

async fn process_all_bots() -> Json<ApiResponse<()>> {
    Json(ApiResponse::ok_message("Bot processing triggered"))
}

async fn think_by_id(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
) -> (StatusCode, Json<ApiResponse<()>>) {
    let mut store = state.inner.lock().expect("state lock poisoned");
    if !store.bots.contains_key(&bot_id) {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    }
    append_bot_action(&mut store, bot_id, "think_triggered");

    (
        StatusCode::OK,
        Json(ApiResponse::ok_message("Bot think cycle triggered")),
    )
}

async fn enable_bot(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
) -> (StatusCode, Json<ApiResponse<Bot>>) {
    let mut store = state.inner.lock().expect("state lock poisoned");
    let Some(bot) = store.bots.get_mut(&bot_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    };

    bot.is_active = true;
    let response = bot.clone();
    append_bot_action(&mut store, bot_id, "enabled");

    (StatusCode::OK, Json(ApiResponse::ok(response)))
}

async fn disable_bot(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
) -> (StatusCode, Json<ApiResponse<Bot>>) {
    let mut store = state.inner.lock().expect("state lock poisoned");
    let Some(bot) = store.bots.get_mut(&bot_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    };

    bot.is_active = false;
    let response = bot.clone();
    append_bot_action(&mut store, bot_id, "disabled");

    (StatusCode::OK, Json(ApiResponse::ok(response)))
}

async fn bot_actions(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
    Query(query): Query<BotActionsQuery>,
) -> (StatusCode, Json<ApiResponse<Vec<BotAction>>>) {
    let store = state.inner.lock().expect("state lock poisoned");
    if !store.bots.contains_key(&bot_id) {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    }

    (
        StatusCode::OK,
        Json(ApiResponse::ok(recent_actions_for_bot(
            &store,
            bot_id,
            query.limit,
            query.action_type.as_deref(),
        ))),
    )
}

async fn bot_statistics(
    State(state): State<AppState>,
    Path(bot_id): Path<u64>,
) -> (StatusCode, Json<ApiResponse<BotStatistics>>) {
    let store = state.inner.lock().expect("state lock poisoned");
    if !store.bots.contains_key(&bot_id) {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiResponse::err("Bot not found")),
        );
    }

    (
        StatusCode::OK,
        Json(ApiResponse::ok(build_bot_statistics(&store, bot_id))),
    )
}

async fn leaderboard_top(
    State(state): State<AppState>,
    Query(query): Query<LeaderboardQuery>,
) -> Json<ApiResponse<Vec<Bot>>> {
    let limit = query.limit.unwrap_or(20);
    let store = state.inner.lock().expect("state lock poisoned");
    let mut leaderboard: Vec<Bot> = store
        .bots
        .values()
        .filter(|bot| bot.is_active)
        .cloned()
        .collect();

    leaderboard.sort_by(|a, b| {
        b.total_resources_plundered
            .cmp(&a.total_resources_plundered)
            .then_with(|| {
                b.win_rate
                    .partial_cmp(&a.win_rate)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    leaderboard.truncate(limit);

    Json(ApiResponse::ok(leaderboard))
}

async fn list_personalities() -> Json<ApiResponse<Vec<Personality>>> {
    Json(ApiResponse::ok(personalities()))
}

fn append_bot_action(store: &mut BotStore, bot_id: u64, action: &str) {
    store.next_action_id += 1;
    let bot_active = store
        .bots
        .get(&bot_id)
        .map(|bot| bot.is_active)
        .unwrap_or(false);

    let entry = BotAction {
        id: store.next_action_id,
        action: action.to_string(),
        bot_active,
        details: serde_json::json!({}),
    };

    store.action_log.entry(bot_id).or_default().push(entry);
}

fn recent_actions_for_bot(
    store: &BotStore,
    bot_id: u64,
    limit: Option<usize>,
    action_type: Option<&str>,
) -> Vec<BotAction> {
    let cap = limit.unwrap_or(100);

    store
        .action_log
        .get(&bot_id)
        .map(|actions| {
            actions
                .iter()
                .rev()
                .filter(|action| {
                    action_type
                        .map(|kind| action.action == kind)
                        .unwrap_or(true)
                })
                .take(cap)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn build_bot_statistics(store: &BotStore, bot_id: u64) -> BotStatistics {
    let actions = store
        .action_log
        .get(&bot_id)
        .map(|value| value.as_slice())
        .unwrap_or(&[]);

    BotStatistics {
        total_actions: actions.len(),
        enable_count: actions
            .iter()
            .filter(|item| item.action == "enabled")
            .count(),
        disable_count: actions
            .iter()
            .filter(|item| item.action == "disabled")
            .count(),
        think_count: actions
            .iter()
            .filter(|item| item.action == "think_triggered")
            .count(),
        update_count: actions
            .iter()
            .filter(|item| item.action == "updated")
            .count(),
        created_count: actions
            .iter()
            .filter(|item| item.action == "created")
            .count(),
    }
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
