//! The SMS service: sends the text messages of the outbox and lets other
//! services queue messages and read the state of the outbox.
//!
//! Requests contain no number and no text. Without `SMS_PROVIDER_URL` the
//! service runs, sends nothing and reports that SMS is off.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use app_sms_api::SmsCarrier;
use axum::extract::{Query, State};
use axum::http::{header::AUTHORIZATION, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use platform_auth::{authenticate_request, require_service_scope, AuthConfig, AuthUser};
use platform_db::{
    CommunicationActor, CommunicationCategory, CommunicationChannel, CommunicationEnqueueInput,
    process_instance, CommunicationEvidenceKey, Database, ShardRouter,
    COMMUNICATION_SCOPE_AUDIT_READ,
    COMMUNICATION_SCOPE_ENQUEUE, COMMUNICATION_SCOPE_GLOBAL,
};
use platform_messages::{
    dispatchers, number, run_dispatchers, setting, token_authority, Carrier, Dispatcher,
    DispatcherSettings, Health, ShardDispatchers,
};
use serde::{Deserialize, Serialize};

const SERVICE_NAME: &str = "app-sms-api";

#[derive(Clone)]
struct AppState {
    shards: ShardRouter,
    evidence_key: CommunicationEvidenceKey,
    dispatchers: ShardDispatchers<SmsCarrier>,
    max_staleness_seconds: u64,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    code: &'static str,
}

impl ApiError {
    const fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            code: "service_authorization_required",
        }
    }

    const fn invalid(code: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
        }
    }

    const fn internal(code: &'static str) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code,
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    success: bool,
    code: &'static str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                success: false,
                code: self.code,
            }),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EnqueueRequest {
    universe_id: i64,
    user_id: i32,
    category: String,
    template_key: String,
    payload_identity: String,
    idempotency_key: String,
    #[serde(default = "default_max_attempts")]
    max_attempts: i32,
}

const fn default_max_attempts() -> i32 {
    5
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EnqueueResponse {
    success: bool,
    job_id: i64,
    state: &'static str,
    idempotent_replay: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TenantQuery {
    universe_id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AuditQuery {
    universe_id: i64,
    #[serde(default = "default_audit_limit")]
    limit: i64,
}

const fn default_audit_limit() -> i64 {
    100
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusItem {
    universe_id: i64,
    channel: &'static str,
    category: &'static str,
    state: &'static str,
    job_count: i64,
    oldest_created_at_unix: i64,
    newest_updated_at_unix: i64,
}

#[derive(Serialize)]
struct StatusResponse {
    success: bool,
    items: Vec<StatusItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeliveryAuditItem {
    event_id: i64,
    job_id: i64,
    channel: &'static str,
    category: &'static str,
    event_type: String,
    state: &'static str,
    reason_code: Option<String>,
    attempt: i32,
    created_at_unix: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ControlAuditItem {
    event_id: i64,
    control_type: String,
    channel: &'static str,
    category: Option<&'static str>,
    action: String,
    reason_code: String,
    control_version: i64,
    created_at_unix: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditResponse {
    success: bool,
    delivery_events: Vec<DeliveryAuditItem>,
    control_events: Vec<ControlAuditItem>,
}

fn communication_actor(user: AuthUser) -> Result<CommunicationActor, ApiError> {
    if let Some(universe_id) = user.universe_id {
        CommunicationActor::authenticated_service(user.user_id, universe_id, user.scopes)
            .map_err(|_| ApiError::unauthorized())
    } else {
        if !user
            .scopes
            .iter()
            .any(|scope| scope == COMMUNICATION_SCOPE_GLOBAL)
        {
            return Err(ApiError::unauthorized());
        }
        CommunicationActor::authenticated_global_service(user.user_id, user.scopes)
            .map_err(|_| ApiError::unauthorized())
    }
}

fn authenticated_actor(
    headers: &HeaderMap,
    required_scope: &str,
    universe_id: i64,
) -> Result<CommunicationActor, ApiError> {
    let auth = AuthConfig::from_env();
    auth.validate_runtime()
        .map_err(|_| ApiError::internal("authentication_configuration_unavailable"))?;
    let authorization = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(ApiError::unauthorized)?;
    let user = authenticate_request(&auth, authorization).map_err(|_| ApiError::unauthorized())?;
    require_service_scope(&user, required_scope).map_err(|_| ApiError::unauthorized())?;
    let actor = communication_actor(user)?;
    actor
        .require_universe(universe_id)
        .map_err(|_| ApiError::unauthorized())?;
    Ok(actor)
}

async fn health(State(state): State<Arc<AppState>>) -> Response {
    Health::check(
        SERVICE_NAME,
        &state.shards,
        &state.dispatchers,
        state.max_staleness_seconds,
    )
    .await
}

/// The database that holds a universe now.
async fn database_of(state: &AppState, universe_id: i64) -> Result<Database, ApiError> {
    match state.shards.shard_of_universe(universe_id).await {
        Ok(Some(shard)) => Ok(shard.database().clone()),
        Ok(None) => Err(ApiError::invalid("universe_unknown")),
        Err(error) => {
            tracing::warn!(service = SERVICE_NAME, universe_id, %error, "no shard for a request");
            Err(ApiError::internal("shard_unavailable"))
        }
    }
}

async fn enqueue(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<EnqueueRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let actor = authenticated_actor(&headers, COMMUNICATION_SCOPE_ENQUEUE, request.universe_id)?;
    let category = CommunicationCategory::parse(&request.category)
        .map_err(|_| ApiError::invalid("communication_category_invalid"))?;
    let result = database_of(&state, request.universe_id)
        .await?
        .enqueue_communication(
            CommunicationEnqueueInput {
                universe_id: request.universe_id,
                user_id: request.user_id,
                channel: CommunicationChannel::Sms,
                category,
                template_key: request.template_key,
                payload_identity: request.payload_identity,
                idempotency_key: request.idempotency_key,
                max_attempts: request.max_attempts,
            },
            &actor,
            &state.evidence_key,
        )
        .await
        .map_err(|_| ApiError::invalid("communication_enqueue_rejected"))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(EnqueueResponse {
            success: true,
            job_id: result.job.id,
            state: result.job.state.as_str(),
            idempotent_replay: result.idempotent_replay,
        }),
    ))
}

async fn status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TenantQuery>,
) -> Result<Json<StatusResponse>, ApiError> {
    let actor = authenticated_actor(&headers, COMMUNICATION_SCOPE_AUDIT_READ, query.universe_id)?;
    let items = database_of(&state, query.universe_id)
        .await?
        .communication_status_aggregates(query.universe_id, &actor)
        .await
        .map_err(|_| ApiError::internal("communication_status_unavailable"))?
        .into_iter()
        .map(|item| StatusItem {
            universe_id: item.universe_id,
            channel: item.channel.as_str(),
            category: item.category.as_str(),
            state: item.state.as_str(),
            job_count: item.job_count,
            oldest_created_at_unix: item.oldest_created_at_unix,
            newest_updated_at_unix: item.newest_updated_at_unix,
        })
        .collect();
    Ok(Json(StatusResponse {
        success: true,
        items,
    }))
}

async fn audit(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<AuditQuery>,
) -> Result<Json<AuditResponse>, ApiError> {
    let actor = authenticated_actor(&headers, COMMUNICATION_SCOPE_AUDIT_READ, query.universe_id)?;
    let database = database_of(&state, query.universe_id).await?;
    let delivery_events = database
        .communication_audit_events(query.universe_id, query.limit, &actor)
        .await
        .map_err(|_| ApiError::internal("communication_audit_unavailable"))?
        .into_iter()
        .map(|event| DeliveryAuditItem {
            event_id: event.id,
            job_id: event.outbox_id,
            channel: event.channel.as_str(),
            category: event.category.as_str(),
            event_type: event.event_type,
            state: event.state.as_str(),
            reason_code: event.reason_code,
            attempt: event.attempt,
            created_at_unix: event.created_at_unix,
        })
        .collect();
    let control_events = database
        .communication_control_audit_events(query.universe_id, query.limit, &actor)
        .await
        .map_err(|_| ApiError::internal("communication_audit_unavailable"))?
        .into_iter()
        .map(|event| ControlAuditItem {
            event_id: event.id,
            control_type: event.control_type,
            channel: event.channel.as_str(),
            category: event.category.map(CommunicationCategory::as_str),
            action: event.action,
            reason_code: event.reason_code,
            control_version: event.control_version,
            created_at_unix: event.created_at_unix,
        })
        .collect();
    Ok(Json(AuditResponse {
        success: true,
        delivery_events,
        control_events,
    }))
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/send", post(enqueue))
        .route("/api/status", get(status))
        .route("/api/audit", get(audit))
        .with_state(state)
}

fn universe_ids_from_env() -> Result<Option<Vec<i64>>, String> {
    let Some(list) =
        setting("SMS_WORKER_UNIVERSE_IDS").or_else(|| setting("SMS_WORKER_UNIVERSE_ID"))
    else {
        return Ok(None);
    };
    list.split(',')
        .map(|id| id.trim().parse::<i64>().ok().filter(|id| *id > 0))
        .collect::<Option<Vec<_>>>()
        .map(Some)
        .ok_or_else(|| "SMS_WORKER_UNIVERSE_IDS must be a list of universe ids or empty".into())
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    if let Err(error) = run().await {
        tracing::error!(service = SERVICE_NAME, error, "SMS service cannot run");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let lease_seconds = number("SMS_DISPATCH_LEASE_SECONDS", 90, 5..=900)?;
    if lease_seconds < number("SMS_PROVIDER_TIMEOUT_SECONDS", 15, 1..=120)? + 5 {
        return Err(
            "SMS_DISPATCH_LEASE_SECONDS must exceed SMS_PROVIDER_TIMEOUT_SECONDS by 5".into(),
        );
    }
    let universe_ids = universe_ids_from_env()?;
    let settings = DispatcherSettings {
        universe_ids: universe_ids.clone(),
        worker_id: process_instance(
            &setting("SMS_DISPATCH_WORKER_ID").unwrap_or_else(|| "sms-api-dispatcher".into()),
        ),
        concurrency: number("SMS_WORKER_CLAIM_LIMIT", 8, 1..=100)? as usize,
        lease_seconds,
        poll_interval: Duration::from_millis(
            number("SMS_WORKER_POLL_MILLIS", 1_000, 50..=60_000)? as u64
        ),
        retry_base_seconds: 15,
    };
    let max_staleness_seconds =
        number("SMS_READINESS_MAX_STALENESS_SECONDS", 30, 1..=3_600)? as u64;
    let port = number("PORT", 3003, 1..=65_535)? as u16;
    let token_file = setting("COMMUNICATION_SERVICE_TOKEN_FILE")
        .map(PathBuf::from)
        .ok_or("COMMUNICATION_SERVICE_TOKEN_FILE is required")?;
    AuthConfig::from_env()
        .validate_runtime()
        .map_err(|_| "the authentication configuration is invalid")?;
    let evidence_key = CommunicationEvidenceKey::from_env()
        .map_err(|_| "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 is invalid")?;
    let shards = ShardRouter::from_environment()?;
    shards.announce(SERVICE_NAME);

    let carrier = SmsCarrier::from_env();
    match &carrier {
        Ok(carrier) => tracing::info!(
            service = SERVICE_NAME,
            provider = carrier.provider_key(),
            port,
            "SMS service started"
        ),
        Err(reason) => tracing::warn!(service = SERVICE_NAME, reason, port, "SMS is off"),
    }
    let dispatchers = dispatchers(&shards, |shard| {
        Dispatcher::new(
            shard.database().clone(),
            carrier.clone(),
            token_authority(token_file.clone(), universe_ids.clone()),
            evidence_key.clone(),
            settings.clone(),
        )
    });
    let mut stop = platform_messages::shutdown_signal();
    let sending = {
        let (shards, dispatchers, stop) = (shards.clone(), Arc::clone(&dispatchers), stop.clone());
        tokio::spawn(async move { run_dispatchers(&shards, &dispatchers, stop).await })
    };
    let state = Arc::new(AppState {
        shards,
        evidence_key,
        dispatchers,
        max_staleness_seconds,
    });
    axum::Server::try_bind(&SocketAddr::from(([0, 0, 0, 0], port)))
        .map_err(|error| format!("port {port}: {error}"))?
        .serve(router(state).into_make_service())
        .with_graceful_shutdown(async move {
            let _ = stop.wait_for(|stopping| *stopping).await;
        })
        .await
        .map_err(|error| error.to_string())?;
    sending.await.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enqueue_contract_rejects_destination_body_and_arbitrary_variables() {
        let unsafe_request = serde_json::json!({
            "universeId": 1,
            "userId": 7,
            "category": "security",
            "templateKey": "password_reset",
            "payloadIdentity": "security_event:dead-beef",
            "idempotencyKey": "sms:test:0001",
            "contact": "+12065550123",
            "message": "secret body"
        });
        assert!(serde_json::from_value::<EnqueueRequest>(unsafe_request).is_err());
    }

    #[test]
    fn enqueue_response_contains_no_contact_or_message_material() {
        let body = serde_json::to_string(&EnqueueResponse {
            success: true,
            job_id: 4,
            state: "pending",
            idempotent_replay: false,
        })
        .unwrap();
        assert!(!body.contains("destination"));
        assert!(!body.contains("contact"));
        assert!(!body.contains("message"));
    }
}
