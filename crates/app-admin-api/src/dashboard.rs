//! Figures, the state of the service, and incidents (ADM-018, ANA-004).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, patch, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    IncidentInput, IncidentRow, StaffChange, StaffError, FEATURE_DAYS, SMALLEST_GROUP,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{missing_step, AdminPolicy, RoutePolicy, Staff};
use crate::commands::run;
use crate::figures;
use crate::response::{error, ok, staff_error};
use crate::routing::HomeShard;
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::requires(Permission::MonitoringRead);
const WRITE: AdminPolicy = AdminPolicy::requires(Permission::MonitoringWrite);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/dashboard", READ),
    // For every role: each count needs its own permission. The handler asks for
    // an open admin session itself.
    RoutePolicy::new("GET", "/api/admin/waiting", AdminPolicy::Staff),
    RoutePolicy::new("GET", "/api/admin/monitoring", READ),
    RoutePolicy::new(
        "GET",
        "/api/admin/analytics",
        AdminPolicy::requires(Permission::AnalyticsView),
    ),
    RoutePolicy::new("GET", "/api/admin/status", READ),
    RoutePolicy::new("POST", "/api/admin/status/incidents", WRITE),
    RoutePolicy::new("PATCH", "/api/admin/status/incidents/:id", WRITE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/dashboard", get(dashboard))
        .route("/api/admin/waiting", get(waiting))
        .route("/api/admin/monitoring", get(monitoring))
        .route("/api/admin/analytics", get(analytics))
        .route("/api/admin/status", get(incidents))
        .route("/api/admin/status/incidents", post(open_incident))
        .route("/api/admin/status/incidents/:id", patch(update_incident))
}

async fn dashboard(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    let Some(scope) = staff.access.scope(Permission::MonitoringRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    match state.database.dashboard_figures(&scope).await {
        Ok(figures) => ok(json!({
            "players": figures.players,
            "online": figures.online,
            "activeToday": figures.active_today,
            "registeredToday": figures.registered_today,
            "banned": figures.banned,
            "planets": figures.planets,
            "fleets": {
                "inFlight": figures.fleets_in_flight,
                "overdue": figures.fleets_overdue,
                "stuck": figures.fleets_stuck,
            },
            "orders": {
                "open": figures.orders_open,
                "overdue": figures.orders_overdue,
                "refundsOwed": figures.refunds_owed,
            },
            "casesOpen": figures.cases_open,
            "tasks": {
                "waiting": figures.tasks_waiting,
                "overdue": figures.tasks_overdue,
                "failed": figures.tasks_failed,
            },
            "mail": {"waiting": figures.mail_waiting, "dead": figures.mail_dead},
            "incidentsOpen": figures.incidents_open,
        })),
        Err(refused) => staff_error(refused),
    }
}

/// Requests of assistants wait on the shards of those who asked, and staff of
/// all shards may approve them. Without the answer of a shard it is not known
/// how many do.
async fn approvals_of_all_shards(
    state: &AppState,
    staff: &Staff,
    home: &HomeShard,
) -> (i64, Option<i64>) {
    let (mut waiting, mut approvers) = (0, Some(0));
    for shard in state.router.shards() {
        let myself = (shard.shard_id() == home.shard_id).then_some(staff.access.user_id);
        let counted = match state.router.usable(shard).await {
            Ok(()) => shard
                .database()
                .mcp_waiting(&staff.access, myself)
                .await
                .map_err(|cause| cause.to_string()),
            Err(cause) => Err(cause.to_string()),
        };
        match counted {
            Ok((there, others)) => {
                waiting += there;
                approvers = approvers.map(|known| known + others);
            }
            Err(cause) => {
                tracing::warn!(%cause, shard_id = %shard.shard_id(), "requests were not counted");
                approvers = None;
            }
        }
    }
    (waiting, approvers)
}

/// How much waits for this person, and who they are.
async fn waiting(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    home: Option<Extension<HomeShard>>,
) -> Response {
    if !staff.access.address_allowed {
        return error(StatusCode::FORBIDDEN, "address_not_allowed");
    }
    if let Some(step) = missing_step(&staff.access) {
        return error(StatusCode::FORBIDDEN, step);
    }
    let mut counted = state.database.staff_waiting(&staff.access).await;
    if let (Ok(waiting), Some(Extension(home)), None) =
        (&mut counted, home, state.router.only_shard())
    {
        if waiting.mcp_approvals.is_some() {
            let (requests, others) = approvals_of_all_shards(&state, &staff, &home).await;
            waiting.mcp_approvals = Some(requests);
            waiting.other_approvers = others;
        }
    }
    match counted {
        Ok(waiting) => ok(json!({
            "userId": staff.access.user_id,
            "cases": waiting.cases,
            "anticheatCases": waiting.anticheat_cases,
            "appeals": waiting.appeals,
            "privacyRequests": waiting.privacy_requests,
            "fleetsStuck": waiting.fleets_stuck,
            "refundsOwed": waiting.refunds_owed,
            "ordersDelayed": waiting.orders_delayed,
            "deadMessages": waiting.dead_messages,
            "mcpApprovals": waiting.mcp_approvals,
            "otherApprovers": waiting.other_approvers,
            "grants": waiting.grants,
            "view": waiting.view.map(|view| json!({
                "viewId": view.id,
                "playerId": view.player_id,
                "playerName": view.player_name,
                "endsAtUnix": view.ends_at_unix,
            })),
        })),
        Err(refused) => staff_error(refused),
    }
}

async fn monitoring(State(state): State<AppState>) -> Response {
    let shards = figures::for_staff(&state.shards()).await;
    if state.router.only_shard().is_some() {
        return match state.database.task_figures().await {
            Ok(tasks) => ok(json!({"tasks": tasks, "shards": shards})),
            Err(refused) => staff_error(refused),
        };
    }
    // Every shard has tasks of its own.
    let (mut tasks, mut missing) = (Vec::new(), Vec::new());
    for shard in state.router.shards() {
        let found = match state.router.usable(shard).await {
            Ok(()) => shard.database().task_figures().await.ok(),
            Err(_) => None,
        };
        let Some(found) = found else {
            missing.push(shard.shard_id());
            continue;
        };
        tasks.extend(found.into_iter().map(|mut task| {
            task["shardId"] = json!(shard.shard_id());
            task
        }));
    }
    ok(json!({"tasks": tasks, "shards": shards, "unavailableShards": missing}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalyticsQuery {
    days: Option<i32>,
}

async fn analytics(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<AnalyticsQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::AnalyticsView) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let read = state
        .database
        .player_analytics(&scope, query.days.unwrap_or(30))
        .await;
    match read {
        Ok(figures) => ok(json!({
            "days": figures.days.iter().map(|day| json!({
                "day": day.day, "registrations": day.registrations, "active": day.active,
            })).collect::<Vec<_>>(),
            "months": figures.months.iter().map(|month| json!({
                "month": month.month, "registrations": month.registrations,
                "active": month.active,
            })).collect::<Vec<_>>(),
            "retention": figures.retention.iter().map(|span| json!({
                "days": span.days, "registered": span.registered, "returned": span.returned,
            })).collect::<Vec<_>>(),
            "features": figures.features.iter().map(|(feature, uses)| json!({
                "feature": feature, "uses": uses,
            })).collect::<Vec<_>>(),
            "featureDays": FEATURE_DAYS,
            "pageViews": figures.page_views.iter().map(|(page,views)| json!({
                "page":page,"views":views
            })).collect::<Vec<_>>(),
            "pageViewDays": FEATURE_DAYS,
            "onlyWithConsent": ["active", "retention", "features"],
            // Null: withheld, because it is about fewer people than this, or
            // because a figure about fewer could be worked out from it (ANA-003).
            "smallestGroup": SMALLEST_GROUP,
        })),
        Err(refused) => staff_error(refused),
    }
}

fn incident_json(row: &IncidentRow) -> Value {
    json!({
        "id": row.id,
        "title": row.incident.title,
        "description": row.incident.description,
        "status": row.incident.status,
        "severity": row.incident.severity,
        "components": row.incident.components,
        "startedAtUnix": row.started_at_unix,
        "endedAtUnix": row.ended_at_unix,
    })
}

async fn incidents(State(state): State<AppState>) -> Response {
    match state.database.incidents(50).await {
        Ok(rows) => ok(json!({"incidents": rows.iter().map(incident_json).collect::<Vec<_>>()})),
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IncidentBody {
    title: String,
    #[serde(default)]
    description: String,
    status: String,
    severity: String,
    #[serde(default)]
    components: Vec<String>,
}

impl From<IncidentBody> for IncidentInput {
    fn from(body: IncidentBody) -> Self {
        Self {
            title: body.title,
            description: body.description,
            status: body.status,
            severity: body.severity,
            components: body.components,
        }
    }
}

async fn open_incident(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: IncidentBody| {
        Ok::<_, StaffError>(StaffChange::OpenIncident {
            incident: body.into(),
        })
    })
    .await
}

async fn update_incident(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(incident_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: IncidentBody| {
        Ok(StaffChange::UpdateIncident {
            incident_id,
            incident: body.into(),
        })
    })
    .await
}
