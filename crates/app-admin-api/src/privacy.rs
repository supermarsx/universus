use axum::{
    body::Body,
    extract::{MatchedPath, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Extension, Json, Router,
};
use platform_auth::Permission;
use platform_db::{
    Category, LegalHoldSource, PrivacyAdminDecision, PrivacyAdminDecisionInput,
    PrivacyAdminRequestDetail, PrivacyAdminRequestFilter, PrivacyDueDate, PrivacyError,
    PrivacyExecutionEventRow, PrivacyRequestEventRow, PrivacyRequestRow, PrivacyRequestStatus,
    PrivacyRequestType, PrivacyRestrictionState, PrivacyRetentionAudit, PrivacyRetentionSettings,
    PrivacyStaff, StaffActor, StaffError, StaffScope, LAST_SUPERADMIN_PRIVACY_CONFLICT,
};
use serde::{Deserialize, Serialize};

use crate::auth::{authorize, home_of, policy_of, AdminPolicy, RoutePolicy};
use crate::routing::{row_in, UNIVERSE_HEADER};
use crate::state::AppState;

const DECISIONS: &str = "/api/admin/privacy/requests/:request_id/decisions";
const BOT_REMOVALS: &str = "/api/admin/privacy/bot-removals/approval";
const OWN_REQUEST: &str = "privacy_own_request";

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/privacy/requests",
        AdminPolicy::private_read(Permission::PrivacyRead),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/privacy/requests/:request_id",
        AdminPolicy::private_read(Permission::PrivacyRead),
    ),
    RoutePolicy::new(
        "POST",
        DECISIONS,
        AdminPolicy::destructive(Permission::PrivacyManage),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/privacy/retention/run",
        AdminPolicy::destructive(Permission::PrivacyRetention),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/privacy/retention/settings",
        AdminPolicy::requires(Permission::PrivacyRead),
    ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/privacy/retention/settings",
        AdminPolicy::destructive(Permission::PrivacyRetention),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/privacy/retention/categories",
        AdminPolicy::requires(Permission::PrivacyRead),
    ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/privacy/retention/categories/:category",
        AdminPolicy::destructive(Permission::PrivacyRetention),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/privacy/retention/approval",
        AdminPolicy::destructive(Permission::PrivacyRetention),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/privacy/holds",
        AdminPolicy::private_read(Permission::PrivacyRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/privacy/holds",
        AdminPolicy::destructive(Permission::PrivacyManage),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/privacy/holds/:id/release",
        AdminPolicy::destructive(Permission::PrivacyManage),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/privacy/holds/:id/review",
        AdminPolicy::destructive(Permission::PrivacyManage),
    ),
    // Bots only: nothing about a person is in it.
    RoutePolicy::new(
        "GET",
        "/api/admin/privacy/bot-removals",
        AdminPolicy::requires(Permission::PrivacyRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/privacy/bot-removals/approval",
        AdminPolicy::destructive(Permission::PrivacyManage),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/privacy/restrictions/:user_id",
        AdminPolicy::private_read(Permission::PrivacyRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/privacy/restrictions/:user_id/release",
        AdminPolicy::destructive(Permission::PrivacyManage),
    ),
];

#[derive(Clone)]
struct PrivacyAdminPrincipal {
    /// For changes that go through the audited staff action.
    actor: StaffActor,
    /// The same person for the others.
    admin: PrivacyStaff,
    /// The universe that the request is about: the one the page names, or that
    /// of the account.
    universe_id: i64,
    /// For lists: every universe that the right covers, or only the named one.
    universes: Option<Vec<i64>>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/admin/privacy/requests", get(list_requests))
        .route(
            "/api/admin/privacy/requests/:request_id",
            get(request_detail),
        )
        .route(
            "/api/admin/privacy/requests/:request_id/decisions",
            post(record_decision),
        )
        .route("/api/admin/privacy/retention/run", post(run_retention))
        .route(
            "/api/admin/privacy/retention/settings",
            get(retention_settings),
        )
        .route(
            "/api/admin/privacy/retention/settings",
            put(update_retention_settings),
        )
        .route(
            "/api/admin/privacy/retention/categories",
            get(retention_categories),
        )
        .route(
            "/api/admin/privacy/retention/categories/:category",
            put(change_retention_category),
        )
        .route(
            "/api/admin/privacy/retention/approval",
            post(approve_retention),
        )
        .route("/api/admin/privacy/holds", get(holds).post(place_hold))
        .route("/api/admin/privacy/holds/:id/release", post(release_hold))
        .route("/api/admin/privacy/holds/:id/review", post(review_hold))
        .route("/api/admin/privacy/bot-removals", get(bot_removals))
        .route(
            "/api/admin/privacy/bot-removals/approval",
            post(approve_bot_removals),
        )
        .route(
            "/api/admin/privacy/restrictions/:user_id",
            get(restriction_state),
        )
        .route(
            "/api/admin/privacy/restrictions/:user_id/release",
            post(release_restriction),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_live_tenant_admin,
        ))
        .with_state(state)
}

async fn require_live_tenant_admin(
    State(state): State<AppState>,
    mut request: Request<Body>,
    next: Next<Body>,
) -> Response {
    let staff = match authorize(&state, &mut request).await {
        Ok(staff) => staff,
        Err(refusal) => return without_caching(refusal),
    };
    // The permission has to cover the universe of the request. Nobody needs an
    // account there.
    let named = match request.headers().get(UNIVERSE_HEADER) {
        None => None,
        Some(value) => match value.to_str().ok().and_then(|id| id.trim().parse().ok()) {
            Some(id) => Some(id),
            None => return error(StatusCode::NOT_FOUND, "privacy_request_not_found"),
        },
    };
    // The number of a request or an account says it as well.
    let found = match (named, row_in(request.uri().path())) {
        (None, Some((what, number))) => {
            match state.database.universe_of_number(what, number).await {
                Ok(Some(universe_id)) => Some(universe_id),
                Ok(None) => return error(StatusCode::NOT_FOUND, "privacy_request_not_found"),
                Err(cause) => return staff_refusal(StaffError::Database(cause.to_string())),
            }
        }
        _ => None,
    };
    let named = named.or(found);
    let own_universe = staff.access.universe_id;
    let universe_id: i64 = named.unwrap_or(own_universe);
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_string())
        .unwrap_or_default();
    let scope = match policy_of(request.method(), &route) {
        Some(AdminPolicy::Permission { permission, .. }) => staff.access.scope(permission),
        _ => None,
    };
    let universes = match (&scope, named) {
        (None, _) => return error(StatusCode::FORBIDDEN, "privacy_admin_forbidden"),
        (Some(_), Some(id)) => Some(vec![id]),
        (Some(StaffScope::Universes(ids)), None) => Some(ids.clone()),
        (Some(StaffScope::Everywhere), None) => None,
    };
    let covered = match &scope {
        Some(StaffScope::Everywhere) => true,
        Some(StaffScope::Universes(ids)) => ids.contains(&universe_id),
        None => false,
    };
    // Lists show what the right covers, and the periods are those of a database.
    let about_one =
        !(is_list(request.method(), &route) || route == "/api/admin/privacy/retention/categories");
    if !covered && found.is_some_and(|id| id != own_universe) {
        // Whether the number exists elsewhere is not theirs to know.
        return error(StatusCode::NOT_FOUND, "privacy_request_not_found");
    }
    if !covered && (about_one || named.is_some()) {
        return error(StatusCode::FORBIDDEN, "privacy_admin_forbidden");
    }
    if about_one || named.is_some() {
        platform_observability::http::note_universe(universe_id);
    }
    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
        .unwrap_or_default();
    let claims = match platform_auth::validate_token(&platform_auth::AuthConfig::from_env(), token)
    {
        Ok(claims) => claims,
        Err(_) => return error(StatusCode::UNAUTHORIZED, "privacy_admin_unauthorized"),
    };
    let Some(session_id) = claims.sid.as_deref() else {
        return error(StatusCode::UNAUTHORIZED, "privacy_admin_session_required");
    };
    // The session is where the account is.
    match home_of(&state, &request)
        .1
        .validate_privacy_admin_session(&claims.sub, session_id, claims.auth_epoch, own_universe)
        .await
    {
        Ok(true) => {}
        Ok(false) => return error(StatusCode::UNAUTHORIZED, "privacy_admin_session_invalid"),
        Err(cause) => {
            tracing::error!(?cause, "the session of a privacy officer cannot be checked");
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "privacy_admin_authentication_unavailable",
            );
        }
    }
    let Some(admin) = PrivacyStaff::of(&staff.actor) else {
        return error(StatusCode::FORBIDDEN, "privacy_admin_forbidden");
    };
    request.extensions_mut().insert(PrivacyAdminPrincipal {
        admin,
        actor: staff.actor,
        universe_id,
        universes,
    });
    next.run(request).await
}

/// Routes that answer for every universe the right covers.
fn is_list(method: &Method, route: &str) -> bool {
    match route {
        "/api/admin/privacy/requests"
        | "/api/admin/privacy/holds"
        | "/api/admin/privacy/bot-removals" => *method == Method::GET,
        // Approves what the list has shown.
        BOT_REMOVALS => true,
        _ => false,
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListQuery {
    request_type: Option<String>,
    status: Option<String>,
    user_id: Option<i32>,
    before_request_id: Option<i32>,
    limit: Option<i64>,
}

async fn list_requests(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Query(query): Query<ListQuery>,
) -> Response {
    let request_type = match query.request_type.as_deref().map(parse_request_type) {
        Some(None) => return error(StatusCode::BAD_REQUEST, "privacy_filter_invalid"),
        Some(Some(value)) => Some(value),
        None => None,
    };
    let status = match query.status.as_deref().map(parse_request_status) {
        Some(None) => return error(StatusCode::BAD_REQUEST, "privacy_filter_invalid"),
        Some(Some(value)) => Some(value),
        None => None,
    };
    match state
        .database
        .list_privacy_requests_for_admin(PrivacyAdminRequestFilter {
            universes: admin.universes,
            request_type,
            status,
            user_id: query.user_id,
            before_request_id: query.before_request_id,
            limit: query.limit.unwrap_or(50),
        })
        .await
    {
        Ok(requests) => success(&serde_json::json!({
            "requests": requests
                .iter()
                .map(|(request, due)| with_due_date(request, *due))
                .collect::<Vec<_>>()
        })),
        Err(error_value) => repository_error(error_value),
    }
}

async fn request_detail(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Path(request_id): Path<i32>,
) -> Response {
    match state
        .database
        .privacy_request_detail_for_admin(admin.universe_id, request_id)
        .await
    {
        Ok(detail) => success(&detail_payload(detail)),
        Err(error_value) => repository_error(error_value),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecisionBody {
    decision: String,
    reason_code: String,
    expected_version: i64,
}

async fn record_decision(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Path(request_id): Path<i32>,
    Json(body): Json<DecisionBody>,
) -> Response {
    let Some(decision) = parse_admin_decision(&body.decision) else {
        return error(StatusCode::BAD_REQUEST, "privacy_decision_invalid");
    };
    match state
        .database
        .record_privacy_decision_of(
            &admin.admin,
            PrivacyAdminDecisionInput {
                universe_id: admin.universe_id,
                request_id,
                admin_user_id: admin.admin.user_id(),
                decision,
                reason_code: body.reason_code,
            },
            Some(body.expected_version),
        )
        .await
    {
        Ok(request) => success(&request_payload(&request)),
        Err(error_value) => {
            if error_value == PrivacyError::OwnRequest {
                log_own_request(&state, &admin, DECISIONS, request_id).await;
            }
            repository_error(error_value)
        }
    }
}

/// Refused either way, also when it cannot be recorded.
async fn log_own_request(
    state: &AppState,
    admin: &PrivacyAdminPrincipal,
    route: &str,
    request_id: i32,
) {
    let path = DECISIONS.replace(":request_id", &request_id.to_string());
    if let Err(cause) = state
        .database
        .record_staff_refusal(&admin.actor, route, &path, OWN_REQUEST)
        .await
    {
        tracing::error!(%cause, request_id, "a refused privacy decision was not recorded");
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RetentionBody {
    outbox_retention_days: i32,
}

async fn run_retention(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Json(body): Json<RetentionBody>,
) -> Response {
    let result = match state
        .database
        .run_privacy_retention_by(
            body.outbox_retention_days,
            PrivacyRetentionAudit {
                universe_id: Some(admin.universe_id),
                admin_user_id: Some(admin.admin.user_id()),
                communication_evidence_redacted: 0,
                communication_events_deleted: 0,
            },
            Some(admin.admin),
        )
        .await
    {
        Ok((result, _)) => result,
        Err(error_value) => return repository_error(error_value),
    };
    success(&serde_json::json!({
        "artifactsPurged": result.artifacts_purged,
        "requestPayloadsRedacted": result.request_payloads_redacted,
        "outboxRowsDeleted": result.outbox_rows_deleted
    }))
}

async fn retention_settings(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
) -> Response {
    match state
        .database
        .privacy_retention_settings(admin.universe_id)
        .await
    {
        Ok(settings) => success(&retention_settings_payload(settings)),
        Err(error_value) => repository_error(error_value),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RetentionSettingsBody {
    evidence_retention_months: i32,
    /// Left as it is without this.
    request_due_months: Option<i32>,
    reason_code: String,
}

async fn update_retention_settings(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Json(body): Json<RetentionSettingsBody>,
) -> Response {
    match state
        .database
        .set_privacy_evidence_retention(
            admin.universe_id,
            admin.admin,
            body.evidence_retention_months,
            body.request_due_months,
            &body.reason_code,
        )
        .await
    {
        Ok(settings) => success(&retention_settings_payload(settings)),
        Err(error_value) => repository_error(error_value),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CategoriesQuery {
    /// Also counts what the next deletion takes, which can last some seconds.
    #[serde(default)]
    count: bool,
}

async fn retention_categories(
    State(state): State<AppState>,
    Query(query): Query<CategoriesQuery>,
) -> Response {
    match state.database.retention_overview(query.count).await {
        Ok(overview) => success(&overview),
        Err(error_value) => repository_error(error_value),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CategoryBody {
    months: i32,
    reason: String,
}

async fn change_retention_category(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Path(category): Path<String>,
    Json(body): Json<CategoryBody>,
) -> Response {
    let Some(category) = Category::from_code(&category) else {
        return staff_refusal(StaffError::NotFound);
    };
    match state
        .database
        .set_retention_months(&admin.actor, category, body.months, &body.reason)
        .await
    {
        Ok(()) => success(&serde_json::json!({"category": category.code(), "months": body.months})),
        Err(refused) => staff_refusal(refused),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasonBody {
    reason: String,
}

async fn approve_retention(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Json(body): Json<ReasonBody>,
) -> Response {
    match state
        .database
        .approve_retention(&admin.actor, &body.reason)
        .await
    {
        Ok(counted) => success(&serde_json::json!({ "counted": counted })),
        Err(refused) => staff_refusal(refused),
    }
}

async fn holds(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
) -> Response {
    match state.database.legal_holds(admin.universes.as_deref()).await {
        Ok(holds) => success(&serde_json::json!({ "holds": holds })),
        Err(error_value) => repository_error(error_value),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HoldBody {
    user_id: i32,
    reason: String,
    /// `YYYY-MM-DD`; without it in 90 days.
    review_on: Option<String>,
}

async fn place_hold(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Json(body): Json<HoldBody>,
) -> Response {
    match state
        .database
        .place_legal_hold(
            &admin.actor,
            admin.universe_id,
            body.user_id,
            &body.reason,
            body.review_on.as_deref(),
        )
        .await
    {
        Ok(id) => success(&serde_json::json!({ "id": id })),
        Err(refused) => staff_refusal(refused),
    }
}

async fn release_hold(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Path(id): Path<i64>,
    Json(body): Json<ReasonBody>,
) -> Response {
    match state
        .database
        .release_legal_hold(&admin.actor, admin.universe_id, id, &body.reason)
        .await
    {
        Ok(()) => success(&serde_json::json!({ "id": id })),
        Err(refused) => staff_refusal(refused),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewBody {
    /// `account` or `request`, as in the list.
    source: String,
    reason: String,
    review_on: String,
}

async fn review_hold(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Path(id): Path<i64>,
    Json(body): Json<ReviewBody>,
) -> Response {
    let source = match body.source.as_str() {
        "account" => LegalHoldSource::Account,
        "request" => LegalHoldSource::Request,
        _ => return staff_refusal(StaffError::Invalid("source")),
    };
    match state
        .database
        .review_legal_hold(
            &admin.actor,
            admin.universe_id,
            source,
            id,
            &body.reason,
            &body.review_on,
        )
        .await
    {
        Ok(()) => success(&serde_json::json!({"id": id, "reviewOn": body.review_on})),
        Err(refused) => staff_refusal(refused),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BotRemovalBody {
    reason_code: String,
    /// What the person was shown: a request that changed since is refused.
    requests: Vec<ShownRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShownRequest {
    /// Where it was shown. Another shard may have a request with this number.
    shard_id: String,
    id: i32,
    version: i64,
}

async fn bot_removals(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
) -> Response {
    match state
        .database
        .waiting_bot_removals(admin.universes.as_deref(), admin.admin.user_id())
        .await
    {
        Ok((removals, total)) => success(&serde_json::json!({
            "total": total,
            "removals": removals.iter().map(|removal| serde_json::json!({
                "shardId": state.shard_id,
                "id": removal.request_id,
                "version": removal.version,
                "userId": removal.user_id,
                "username": removal.username,
                "requestedAtUnix": removal.requested_at_unix,
            })).collect::<Vec<_>>(),
        })),
        Err(error_value) => repository_error(error_value),
    }
}

async fn approve_bot_removals(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Json(body): Json<BotRemovalBody>,
) -> Response {
    if body
        .requests
        .iter()
        .any(|one| one.shard_id != state.shard_id)
    {
        return error(StatusCode::CONFLICT, "privacy_request_elsewhere");
    }
    let requests: Vec<_> = body
        .requests
        .iter()
        .map(|one| (one.id, one.version))
        .collect();
    let answers = match state
        .database
        .approve_bot_removals(
            admin.universes.as_deref(),
            admin.admin.clone(),
            &body.reason_code,
            &requests,
        )
        .await
    {
        Ok(answers) => answers,
        Err(error_value) => return repository_error(error_value),
    };
    let (mut approved, mut refused) = (Vec::new(), Vec::new());
    for (id, answer) in answers {
        let Err(error_value) = answer else {
            approved.push(id);
            continue;
        };
        if error_value == PrivacyError::OwnRequest {
            log_own_request(&state, &admin, BOT_REMOVALS, id).await;
        }
        let (_, code) = refusal(&error_value);
        refused.push(serde_json::json!({"id": id, "code": code}));
    }
    success(&serde_json::json!({ "approved": approved, "refused": refused }))
}

async fn restriction_state(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Path(user_id): Path<i32>,
) -> Response {
    match state
        .database
        .privacy_restriction_state(admin.universe_id, user_id)
        .await
    {
        Ok(restriction) => success(&restriction_payload(user_id, &restriction)),
        Err(error_value) => repository_error(error_value),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReleaseRestrictionBody {
    reason_code: String,
}

async fn release_restriction(
    State(state): State<AppState>,
    Extension(admin): Extension<PrivacyAdminPrincipal>,
    Path(user_id): Path<i32>,
    Json(body): Json<ReleaseRestrictionBody>,
) -> Response {
    match state
        .database
        .release_privacy_restriction_by(
            admin.universe_id,
            user_id,
            Some(admin.admin),
            &body.reason_code,
        )
        .await
    {
        Ok(restriction) => success(&restriction_payload(user_id, &restriction)),
        Err(error_value) => repository_error(error_value),
    }
}

fn retention_settings_payload(settings: PrivacyRetentionSettings) -> serde_json::Value {
    serde_json::json!({
        "evidenceRetentionMonths": settings.evidence_retention_months,
        "requestDueMonths": settings.request_due_months,
        "changedByAdminId": settings.changed_by_admin_id,
        "changedAtUnix": settings.changed_at_unix
    })
}

fn restriction_payload(user_id: i32, state: &PrivacyRestrictionState) -> serde_json::Value {
    serde_json::json!({
        "userId": user_id,
        "active": state.active,
        "restrictedAtUnix": state.restricted_at_unix,
        "releaseAllowed": state.release_allowed,
        "events": state.events.iter().map(|event| serde_json::json!({
            "id": event.id,
            "requestId": event.request_id,
            "action": event.action,
            "actorType": event.actor_type,
            "actorUserId": event.actor_user_id,
            "reasonCode": event.reason_code,
            "createdAtUnix": event.created_at_unix
        })).collect::<Vec<_>>()
    })
}

fn request_payload(request: &PrivacyRequestRow) -> serde_json::Value {
    serde_json::json!({
        "id": request.id,
        "universeId": request.universe_id,
        "userId": request.user_id,
        "requestType": request.request_type.as_str(),
        "status": request.status.as_str(),
        "requestedAtUnix": request.requested_at_unix,
        "coolingOffUntilUnix": request.cooling_off_until_unix,
        "completedAtUnix": request.completed_at_unix,
        "cancelledAtUnix": request.cancelled_at_unix,
        "legalHoldActive": request.legal_hold_active,
        "retentionUntilUnix": request.retention_until_unix,
        "version": request.version
    })
}

/// By when the request must be answered, and whether that day has passed (PRV-018).
fn with_due_date(request: &PrivacyRequestRow, due: PrivacyDueDate) -> serde_json::Value {
    let mut payload = request_payload(request);
    payload["dueAtUnix"] = due.due_at_unix.into();
    payload["overdue"] = due.overdue.into();
    payload
}

fn detail_payload(detail: PrivacyAdminRequestDetail) -> serde_json::Value {
    serde_json::json!({
        "request": with_due_date(&detail.request, detail.due),
        "timeline": detail.timeline.iter().map(timeline_payload).collect::<Vec<_>>(),
        "decisions": detail.decisions.iter().map(|decision| serde_json::json!({
            "id": decision.id,
            "adminUserId": decision.admin_user_id,
            "decision": decision.decision,
            "reasonCode": decision.reason_code,
            "decidedAtUnix": decision.decided_at_unix
        })).collect::<Vec<_>>(),
        "executions": detail.executions.iter().map(execution_payload).collect::<Vec<_>>()
    })
}

fn timeline_payload(event: &PrivacyRequestEventRow) -> serde_json::Value {
    serde_json::json!({
        "id": event.id,
        "eventType": event.event_type,
        "fromStatus": event.from_status.map(PrivacyRequestStatus::as_str),
        "toStatus": event.to_status.as_str(),
        "actorType": event.actor_type,
        "reasonCode": event.reason_code,
        "requestVersion": event.request_version,
        "createdAtUnix": event.created_at_unix
    })
}

fn execution_payload(event: &PrivacyExecutionEventRow) -> serde_json::Value {
    serde_json::json!({
        "id": event.id,
        "action": event.action,
        "actorType": event.actor_type,
        "actorUserId": event.actor_user_id,
        "reasonCode": event.reason_code,
        "fieldNames": event.field_names,
        "createdAtUnix": event.created_at_unix
    })
}

fn parse_request_type(value: &str) -> Option<PrivacyRequestType> {
    match value {
        "export" => Some(PrivacyRequestType::Export),
        "correction" => Some(PrivacyRequestType::Correction),
        "restriction" => Some(PrivacyRequestType::Restriction),
        "erasure" => Some(PrivacyRequestType::Erasure),
        _ => None,
    }
}

fn parse_request_status(value: &str) -> Option<PrivacyRequestStatus> {
    match value {
        "pending" => Some(PrivacyRequestStatus::Pending),
        "cooling_off" => Some(PrivacyRequestStatus::CoolingOff),
        "in_review" => Some(PrivacyRequestStatus::InReview),
        "approved" => Some(PrivacyRequestStatus::Approved),
        "queued" => Some(PrivacyRequestStatus::Queued),
        "processing" => Some(PrivacyRequestStatus::Processing),
        "completed" => Some(PrivacyRequestStatus::Completed),
        "cancelled" => Some(PrivacyRequestStatus::Cancelled),
        "rejected" => Some(PrivacyRequestStatus::Rejected),
        "failed" => Some(PrivacyRequestStatus::Failed),
        "blocked_legal_hold" => Some(PrivacyRequestStatus::BlockedLegalHold),
        _ => None,
    }
}

fn parse_admin_decision(value: &str) -> Option<PrivacyAdminDecision> {
    match value {
        "approve" => Some(PrivacyAdminDecision::Approve),
        "reject" => Some(PrivacyAdminDecision::Reject),
        "apply_legal_hold" => Some(PrivacyAdminDecision::ApplyLegalHold),
        "release_legal_hold" => Some(PrivacyAdminDecision::ReleaseLegalHold),
        _ => None,
    }
}

fn staff_refusal(refused: StaffError) -> Response {
    if let StaffError::Database(cause) = &refused {
        tracing::error!(%cause, "a privacy change failed");
    }
    error(
        StatusCode::from_u16(refused.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        refused.code(),
    )
}

fn repository_error(error_value: PrivacyError) -> Response {
    let (status, code) = refusal(&error_value);
    error(status, code)
}

fn refusal(error_value: &PrivacyError) -> (StatusCode, &'static str) {
    match error_value {
        PrivacyError::InvalidInput(_) => (StatusCode::BAD_REQUEST, "privacy_input_invalid"),
        PrivacyError::NotFound => (StatusCode::NOT_FOUND, "privacy_request_not_found"),
        PrivacyError::Forbidden => (StatusCode::FORBIDDEN, "privacy_admin_forbidden"),
        PrivacyError::OwnRequest => (StatusCode::FORBIDDEN, OWN_REQUEST),
        PrivacyError::Conflict(LAST_SUPERADMIN_PRIVACY_CONFLICT) => {
            (StatusCode::CONFLICT, "last_superadmin")
        }
        PrivacyError::Conflict(_) => (StatusCode::CONFLICT, "privacy_request_conflict"),
        PrivacyError::CoolingOff => (StatusCode::CONFLICT, "privacy_cooling_off_active"),
        PrivacyError::LegalHold => (StatusCode::CONFLICT, "privacy_legal_hold_active"),
        PrivacyError::LeaseLost | PrivacyError::DeliveryDenied => {
            (StatusCode::CONFLICT, "privacy_request_conflict")
        }
        PrivacyError::Database(cause) => {
            tracing::error!(%cause, "the privacy records cannot be read or written");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "privacy_repository_unavailable",
            )
        }
    }
}

#[derive(Serialize)]
struct Envelope<T> {
    success: bool,
    data: T,
}

fn success<T: Serialize>(payload: &T) -> Response {
    json_response(
        StatusCode::OK,
        &Envelope {
            success: true,
            data: payload,
        },
    )
}

fn error(status: StatusCode, code: &'static str) -> Response {
    json_response(status, &serde_json::json!({"success": false, "code": code}))
}

fn json_response<T: Serialize>(status: StatusCode, payload: &T) -> Response {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{\"success\":false}".to_vec());
    let mut response = (status, body).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    without_caching(response)
}

fn without_caching(mut response: Response) -> Response {
    let headers: &mut HeaderMap = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, max-age=0"),
    );
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    response
}
