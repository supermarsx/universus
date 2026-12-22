//! Anti-cheat rules, what they found, appeals, and the opinion of a language
//! model (ANT-004 to ANT-019). Cases are assigned, commented and decided with
//! the routes of all cases, `/api/admin/cases/:id/...`.

use std::sync::Arc;

use adapter_provider_llm::Reviewer;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use game_antiabuse::{Mode, Rule, RuleAction, RuleKey};
use platform_auth::Permission;
use platform_db::{
    Database, OpinionOrder, OpinionOutcome, OpinionTicket, ReviewPage, StaffChange, StaffError,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{read_command, run};
use crate::response::{error, ok, staff_error};
use crate::state::{AppState, Review};

const READ: AdminPolicy = AdminPolicy::requires(Permission::ReportsRead);
const READ_ABOUT_A_PLAYER: AdminPolicy = AdminPolicy::private_read(Permission::ReportsRead);
const CHANGE_RULES: AdminPolicy = AdminPolicy::destructive(Permission::SecurityManage);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/anticheat/rules", READ),
    RoutePolicy::new("PUT", "/api/admin/anticheat/rules/:key", CHANGE_RULES),
    RoutePolicy::new(
        "POST",
        "/api/admin/anticheat/rules/:key/reset",
        CHANGE_RULES,
    ),
    RoutePolicy::new("GET", "/api/admin/anticheat/rules/:key/history", READ),
    RoutePolicy::new("GET", "/api/admin/anticheat/cases", READ),
    RoutePolicy::new("GET", "/api/admin/anticheat/cases/:id", READ_ABOUT_A_PLAYER),
    RoutePolicy::new(
        "POST",
        "/api/admin/anticheat/cases/:id/opinion",
        AdminPolicy::requires(Permission::ReportsWrite),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/anticheat/findings/:id/judgement",
        AdminPolicy::requires(Permission::ReportsWrite),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/anticheat/cases/:id/ban",
        AdminPolicy::destructive(Permission::UserBan),
    ),
    RoutePolicy::new("GET", "/api/admin/anticheat/notes", READ_ABOUT_A_PLAYER),
    RoutePolicy::new("GET", "/api/admin/anticheat/trials", READ),
    RoutePolicy::new("GET", "/api/admin/anticheat/appeals", READ_ABOUT_A_PLAYER),
    RoutePolicy::new(
        "POST",
        "/api/admin/anticheat/appeals/:id/decision",
        AdminPolicy::destructive(Permission::UserBan),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/anticheat/rules", get(rules))
        .route("/api/admin/anticheat/rules/:key", put(set_rule))
        .route("/api/admin/anticheat/rules/:key/reset", post(reset_rule))
        .route("/api/admin/anticheat/rules/:key/history", get(rule_history))
        .route("/api/admin/anticheat/cases", get(cases))
        .route("/api/admin/anticheat/cases/:id", get(case))
        .route("/api/admin/anticheat/cases/:id/opinion", post(ask_opinion))
        .route(
            "/api/admin/anticheat/findings/:id/judgement",
            post(judge_finding),
        )
        .route("/api/admin/anticheat/cases/:id/ban", post(release_ban))
        .route("/api/admin/anticheat/notes", get(notes))
        .route("/api/admin/anticheat/trials", get(trials))
        .route("/api/admin/anticheat/appeals", get(appeals))
        .route(
            "/api/admin/anticheat/appeals/:id/decision",
            post(decide_appeal),
        )
}

fn answer(result: Result<Value, StaffError>) -> Response {
    result.map_or_else(staff_error, ok)
}

fn rule_key(name: &str) -> Result<RuleKey, StaffError> {
    RuleKey::parse(name).ok_or(StaffError::NotFound)
}

async fn rules(State(state): State<AppState>) -> Response {
    let review = match &state.review {
        Review::Off => json!({"state": "off"}),
        Review::Misconfigured => json!({"state": "misconfigured"}),
        Review::By(reviewer) => json!({
            "state": "on", "provider": reviewer.provider(), "model": reviewer.model(),
            "dailyLimit": reviewer.daily_limit(),
        }),
    };
    answer(
        state
            .database
            .antiabuse_rules()
            .await
            .map(|rules| json!({"rules": rules, "opinions": review})),
    )
}

async fn rule_history(State(state): State<AppState>, Path(key): Path<String>) -> Response {
    let key = match rule_key(&key) {
        Ok(key) => key,
        Err(refused) => return staff_error(refused),
    };
    answer(
        state
            .database
            .antiabuse_rule_history(key)
            .await
            .map(|versions| json!({"versions": versions})),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RuleBody {
    expected_version: i32,
    mode: Mode,
    action: RuleAction,
    severity: i32,
    window_hours: i32,
    ban_hours: Option<i32>,
    strong_evidence: bool,
    params: std::collections::BTreeMap<String, i64>,
}

async fn set_rule(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: RuleBody| {
        Ok(StaffChange::SetAntiabuseRule {
            rule: Rule {
                key: rule_key(&key)?,
                version: body.expected_version,
                mode: body.mode,
                action: body.action,
                severity: body.severity,
                window_hours: body.window_hours,
                ban_hours: body.ban_hours,
                strong_evidence: body.strong_evidence,
                params: body.params,
            },
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResetBody {
    expected_version: i32,
}

async fn reset_rule(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ResetBody| {
        Ok(StaffChange::ResetAntiabuseRule {
            key: rule_key(&key)?,
            expected_version: body.expected_version,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PageQuery {
    status: Option<String>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

impl From<PageQuery> for ReviewPage {
    fn from(query: PageQuery) -> Self {
        Self {
            status: query.status,
            before_id: query.before_id,
            limit: query.limit.unwrap_or(50),
        }
    }
}

async fn cases(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<PageQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::ReportsRead) else {
        return staff_error(StaffError::PermissionDenied);
    };
    let found = state.database.antiabuse_cases(&scope, &query.into()).await;
    answer(found.map(|cases| json!({"cases": cases})))
}

async fn trials(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<PageQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::ReportsRead) else {
        return staff_error(StaffError::PermissionDenied);
    };
    let found = state.database.antiabuse_trials(&scope, &query.into()).await;
    answer(found.map(|trials| json!({"trials": trials})))
}

async fn appeals(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<PageQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::ReportsRead) else {
        return staff_error(StaffError::PermissionDenied);
    };
    let found = state.database.ban_appeals(&scope, &query.into()).await;
    answer(found.map(|appeals| json!({"appeals": appeals})))
}

async fn case(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::ReportsRead) else {
        return staff_error(StaffError::PermissionDenied);
    };
    answer(state.database.antiabuse_case(&scope, case_id).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JudgementBody {
    /// False: it was no breach.
    confirmed: bool,
    /// The page has said that confirming bans the player (`confirmingBans`), and
    /// that is wanted.
    #[serde(default)]
    and_ban: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NoFields {}

async fn release_ban(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: NoFields| {
        Ok(StaffChange::ReleaseRuleBan { case_id })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NotesQuery {
    user_id: Option<i32>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

async fn notes(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<NotesQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::ReportsRead) else {
        return staff_error(StaffError::PermissionDenied);
    };
    let page = ReviewPage {
        status: None,
        before_id: query.before_id,
        limit: query.limit.unwrap_or(50),
    };
    let found = state
        .database
        .antiabuse_notes(&scope, query.user_id, &page)
        .await;
    answer(found.map(|notes| json!({"notes": notes})))
}

async fn judge_finding(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(finding_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: JudgementBody| {
            Ok(StaffChange::JudgeFinding {
                finding_id,
                confirmed: body.confirmed,
                and_ban: body.and_ban,
            })
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecisionBody {
    accept: bool,
}

async fn decide_appeal(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(appeal_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: DecisionBody| {
        Ok(StaffChange::DecideAppeal {
            appeal_id,
            accept: body.accept,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpinionBody {
    /// Also sends what the player wrote, without names as far as they can be
    /// recognized.
    #[serde(default)]
    include_appeal: bool,
}

async fn ask_opinion(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    let unavailable = |code| error(StatusCode::SERVICE_UNAVAILABLE, code);
    let reviewer = match &state.review {
        Review::Off => return unavailable("opinions_off"),
        Review::Misconfigured => return unavailable("opinions_misconfigured"),
        Review::By(reviewer) => reviewer.clone(),
    };
    let command = match read_command::<OpinionBody>(body) {
        Ok(command) => command,
        Err(refused) => return staff_error(refused),
    };
    let order = OpinionOrder {
        case_id,
        command_id: command.command_id,
        reason: command.reason.unwrap_or_default(),
        include_appeal: command.body.include_appeal,
        provider: reviewer.provider().to_string(),
        model: reviewer.model().to_string(),
        daily_limit: reviewer.daily_limit(),
    };
    let ticket = match state.database.order_opinion(&staff.actor, &order).await {
        Ok(ticket) => ticket,
        Err(refused) => return staff_error(refused),
    };
    let opinion_id = ticket.id;
    if ticket.is_new {
        // A task of its own: the answer is paid for, also if the browser of the
        // person who asked is gone by then.
        let work = tokio::spawn(obtain(state.database.clone(), reviewer, ticket));
        match work.await {
            Ok(Ok(())) => {}
            Ok(Err(refused)) => return staff_error(refused),
            Err(failure) => {
                tracing::error!(%failure, "an opinion ended without a result");
                return unavailable("opinion_failed");
            }
        }
    }
    answer(state.database.antiabuse_opinion(opinion_id).await)
}

/// Holds no database connection while the provider thinks. The result goes into
/// the opinion and nowhere else.
async fn obtain(
    database: Database,
    reviewer: Arc<Reviewer>,
    ticket: OpinionTicket,
) -> Result<(), StaffError> {
    let outcome = match reviewer.review(&ticket.facts).await {
        Ok(opinion) => OpinionOutcome::Said {
            score: opinion.score,
            opinion: opinion.opinion,
            input_tokens: opinion.input_tokens,
            output_tokens: opinion.output_tokens,
        },
        Err(failure) => {
            tracing::warn!(opinion = ticket.id, %failure, "no opinion on an anti-cheat case");
            OpinionOutcome::Failed(failure.0)
        }
    };
    database.finish_opinion(ticket.id, &outcome).await
}
