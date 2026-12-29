//! Anti-cheat rules, what they found, appeals, and the opinion of a language
//! model (ANT-004 to ANT-019). Cases are assigned, commented and decided with
//! the routes of all cases, `/api/admin/cases/:id/...`.

use std::sync::Arc;

use adapter_provider_llm::Reviewer;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RuleScope {
    #[serde(default, deserialize_with = "world_id")]
    universe_id: Option<i64>,
}

// Omitted means global. Reject an explicit null so a malformed local request
// cannot accidentally update the shard defaults.
fn world_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    i64::deserialize(d).map(Some)
}

fn rule_scope(
    headers: &HeaderMap,
    staff: &Staff,
    world: Option<i64>,
    permission: Permission,
) -> Result<(), StaffError> {
    if let Some(header) = headers.get(crate::routing::UNIVERSE_HEADER) {
        let sent = header
            .to_str()
            .ok()
            .and_then(|text| text.trim().parse::<i64>().ok());
        if sent.is_none() || sent != world {
            return Err(StaffError::Invalid("universe_id"));
        }
    }
    if let Some(id) = world {
        if id <= 0 {
            return Err(StaffError::Invalid("universe_id"));
        }
        if !staff.access.allows_in(permission, id) {
            return Err(StaffError::PermissionDenied);
        }
        platform_observability::http::note_universe(id);
    }
    Ok(())
}

async fn current_review(state: &AppState) -> Review {
    let Review::By(reviewer) = &state.review else {
        return state.review.clone();
    };
    let Ok(policy) = state.database.ai_policy().await else {
        return Review::Misconfigured;
    };
    if !policy.review_enabled {
        return Review::Off;
    }
    match reviewer.configured(
        &policy.review_model,
        policy.review_timeout,
        policy.review_limit,
        policy.review_tokens,
    ) {
        Ok(value) => Review::By(Arc::new(value)),
        Err(_) => Review::Misconfigured,
    }
}

async fn rules(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    headers: HeaderMap,
    Query(scope): Query<RuleScope>,
) -> Response {
    if let Err(e) = rule_scope(&headers, &staff, scope.universe_id, Permission::ReportsRead) {
        return staff_error(e);
    }
    let review = match current_review(&state).await {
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
            .antiabuse_rules_for(scope.universe_id)
            .await
            .map(
                |rules| json!({"rules": rules, "opinions": review,"universeId":scope.universe_id}),
            ),
    )
}

async fn rule_history(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    headers: HeaderMap,
    Query(scope): Query<RuleScope>,
    Path(key): Path<String>,
) -> Response {
    if let Err(e) = rule_scope(&headers, &staff, scope.universe_id, Permission::ReportsRead) {
        return staff_error(e);
    }
    let key = match rule_key(&key) {
        Ok(key) => key,
        Err(refused) => return staff_error(refused),
    };
    answer(
        state
            .database
            .antiabuse_rule_history_for(key, scope.universe_id)
            .await
            .map(|versions| json!({"versions": versions})),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RuleBody {
    #[serde(default, deserialize_with = "world_id")]
    universe_id: Option<i64>,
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
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: RuleBody| {
        rule_scope(
            &headers,
            &staff,
            body.universe_id,
            Permission::SecurityManage,
        )?;
        let rule = Rule {
            key: rule_key(&key)?,
            version: body.expected_version,
            mode: body.mode,
            action: body.action,
            severity: body.severity,
            window_hours: body.window_hours,
            ban_hours: body.ban_hours,
            strong_evidence: body.strong_evidence,
            params: body.params,
        };
        Ok(if let Some(universe_id) = body.universe_id {
            StaffChange::UniverseAntiabuseRule {
                universe_id,
                rule,
                reset_to: None,
            }
        } else {
            StaffChange::SetAntiabuseRule { rule }
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResetBody {
    #[serde(default, deserialize_with = "world_id")]
    universe_id: Option<i64>,
    expected_global_version: Option<i32>,
    expected_version: i32,
}

async fn reset_rule(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ResetBody| {
        rule_scope(
            &headers,
            &staff,
            body.universe_id,
            Permission::SecurityManage,
        )?;
        let key = rule_key(&key)?;
        match (body.universe_id, body.expected_global_version) {
            (Some(universe_id), Some(expected)) => Ok(StaffChange::UniverseAntiabuseRule {
                universe_id,
                rule: Rule {
                    version: body.expected_version,
                    ..Rule::default_for(key)
                },
                reset_to: Some(expected),
            }),
            (None, None) => Ok(StaffChange::ResetAntiabuseRule {
                key,
                expected_version: body.expected_version,
            }),
            _ => Err(StaffError::Invalid("expected_global_version")),
        }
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
    let reviewer = match current_review(&state).await {
        Review::Off => return unavailable("opinions_off"),
        Review::Misconfigured => return unavailable("opinions_misconfigured"),
        Review::By(reviewer) => reviewer,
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
