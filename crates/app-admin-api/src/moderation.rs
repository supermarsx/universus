//! Bans, warnings and the queue of reports (ACT-002 to ACT-005, ACT-010,
//! ACT-017, ACT-019).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    CaseDecision, CaseFilter, CaseRow, ChatLogLine, ChatLogSearch, StaffActor, StaffChange,
    StaffError, StaffRequest,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{read_command, run, Nothing};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const BAN: AdminPolicy = AdminPolicy::destructive(Permission::UserBan);
const WARN: AdminPolicy = AdminPolicy::requires(Permission::UserWarn);
const MUTE: AdminPolicy = AdminPolicy::requires(Permission::UserMute);
const CONTENT: AdminPolicy = AdminPolicy::requires(Permission::ContentModerate);
const CASES: AdminPolicy = AdminPolicy::requires(Permission::ReportsWrite);
/// Players in one request (ACT-019).
const BULK_LIMIT: usize = 200;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("POST", "/api/admin/users/:id/block", BAN),
    RoutePolicy::new("POST", "/api/admin/users/:id/unblock", BAN),
    RoutePolicy::new("POST", "/api/admin/users/:id/warn", WARN),
    RoutePolicy::new("POST", "/api/admin/users/:id/mute", MUTE),
    RoutePolicy::new("POST", "/api/admin/users/:id/unmute", MUTE),
    RoutePolicy::new(
        "GET",
        "/api/admin/chat",
        AdminPolicy::private_read(Permission::ContentModerate),
    ),
    RoutePolicy::new("POST", "/api/admin/universes/:id/chat/slow", CONTENT),
    RoutePolicy::new(
        "POST",
        "/api/admin/universes/:id/chat/clear",
        AdminPolicy::destructive(Permission::ContentModerate),
    ),
    RoutePolicy::new("POST", "/api/admin/chat/lines/:id/delete", CONTENT),
    RoutePolicy::new("POST", "/api/admin/cases/:id/chat", CONTENT),
    RoutePolicy::new("POST", "/api/admin/bulk/block", BAN),
    RoutePolicy::new("POST", "/api/admin/bulk/warn", WARN),
    RoutePolicy::new(
        "GET",
        "/api/admin/cases",
        AdminPolicy::requires(Permission::ReportsRead),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/cases/:id",
        AdminPolicy::private_read(Permission::ReportsRead),
    ),
    RoutePolicy::new("POST", "/api/admin/cases/:id/assign", CASES),
    RoutePolicy::new("POST", "/api/admin/cases/:id/notes", CASES),
    RoutePolicy::new("POST", "/api/admin/cases/:id/decision", CASES),
    RoutePolicy::new(
        "POST",
        "/api/admin/cases/:id/messages",
        AdminPolicy::requires(Permission::ContentModerate),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/users/:id/block", post(block))
        .route("/api/admin/users/:id/unblock", post(unblock))
        .route("/api/admin/users/:id/warn", post(warn))
        .route("/api/admin/users/:id/mute", post(mute))
        .route("/api/admin/users/:id/unmute", post(unmute))
        .route("/api/admin/chat", get(chat_log))
        .route("/api/admin/universes/:id/chat/slow", post(slow_mode))
        .route("/api/admin/universes/:id/chat/clear", post(clear_chat))
        .route("/api/admin/chat/lines/:id/delete", post(delete_chat_line))
        .route("/api/admin/cases/:id/chat", post(open_chat))
        .route("/api/admin/bulk/block", post(block_several))
        .route("/api/admin/bulk/warn", post(warn_several))
        .route("/api/admin/cases", get(queue))
        .route("/api/admin/cases/:id", get(detail))
        .route("/api/admin/cases/:id/assign", post(assign))
        .route("/api/admin/cases/:id/notes", post(note))
        .route("/api/admin/cases/:id/decision", post(decide))
        .route("/api/admin/cases/:id/messages", post(open_messages))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BlockBody {
    /// `null` is for good. It must be written, so that nobody does it by leaving
    /// something out.
    #[serde(deserialize_with = "Option::deserialize")]
    ends_at_unix: Option<i64>,
    case_id: Option<i64>,
}

async fn block(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: BlockBody| {
        Ok(StaffChange::Ban {
            user_id,
            ends_at_unix: body.ends_at_unix,
            case_id: body.case_id,
        })
    })
    .await
}

async fn unblock(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::Unban { user_id })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WarnBody {
    case_id: Option<i64>,
}

async fn warn(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: WarnBody| {
        Ok(StaffChange::Warn {
            user_id,
            case_id: body.case_id,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MuteBody {
    /// Left out: every channel.
    channel_id: Option<i32>,
    /// `null` is for good, and has to be written.
    #[serde(deserialize_with = "Option::deserialize")]
    ends_at_unix: Option<i64>,
}

async fn mute(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: MuteBody| {
        Ok(StaffChange::Mute {
            user_id,
            channel_id: body.channel_id,
            ends_at_unix: body.ends_at_unix,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UnmuteBody {
    channel_id: Option<i32>,
}

async fn unmute(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: UnmuteBody| {
        Ok(StaffChange::Unmute {
            user_id,
            channel_id: body.channel_id,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SlowMode {
    channel_id: i32,
    seconds: i32,
}

async fn slow_mode(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: SlowMode| {
        Ok(StaffChange::SetChatSlowMode {
            universe_id,
            channel_id: body.channel_id,
            seconds: body.seconds,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClearChat {
    channel_id: i32,
    through_id: i64,
}

async fn clear_chat(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ClearChat| {
        Ok(StaffChange::ClearChat {
            universe_id,
            channel_id: body.channel_id,
            through_id: body.through_id,
        })
    })
    .await
}

async fn delete_chat_line(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(line_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::DeleteChatLine { line_id })
    })
    .await
}

fn lines_json(lines: &[ChatLogLine]) -> Value {
    lines
        .iter()
        .map(|line| {
            json!({
                "id": line.id,
                "channelId": line.channel_id,
                "channel": line.channel,
                "replyToId": line.reply_to_id,
                "avatar": line.avatar,
                "authorId": line.author_id,
                "author": line.author,
                "text": line.text,
                "sentAt": line.sent_at,
                "deleted": line.deleted,
                "editedAt": line.edited_at,
                "editHistory": line.edit_history,
            })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatQuery {
    universe_id: i64,
    /// `global`, `trade` or `help`.
    channel: Option<String>,
    author_id: Option<i32>,
    text: Option<String>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

async fn chat_log(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<ChatQuery>,
) -> Response {
    let channel = match query.channel.as_deref() {
        None => None,
        Some(key) => match game_chat::ChatChannelKind::parse(key) {
            Some(kind) if kind != game_chat::ChatChannelKind::Alliance => Some(kind),
            _ => return staff_error(StaffError::Invalid("channel")),
        },
    };
    let search = ChatLogSearch {
        channel,
        author_id: query.author_id,
        text: query.text.as_deref(),
        before: query.before_id,
        limit: query.limit.unwrap_or(50),
    };
    answer(
        state
            .database
            .chat_log(&staff.actor, query.universe_id, &search)
            .await
            .map(|(lines, rooms)| json!({"lines": lines_json(&lines), "rooms":rooms})),
    )
}

async fn open_chat(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
    Json(body): Json<ReasonBody>,
) -> Response {
    answer(
        state
            .database
            .open_case_chat(&staff.actor, case_id, &body.reason)
            .await
            .map(|lines| json!({"caseId": case_id, "lines": lines_json(&lines)})),
    )
}

/// Without `confirmedCount` nothing happens, and the answer says how many
/// players it would be. With it, every player is one change of its own.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SeveralBody {
    user_ids: Vec<i32>,
    confirmed_count: Option<usize>,
    ends_at_unix: Option<Value>,
}

async fn several(
    state: &AppState,
    actor: &StaffActor,
    body: Value,
    make: impl Fn(i32, Option<i64>) -> StaffChange,
) -> Result<Value, StaffError> {
    let command = read_command::<SeveralBody>(body)?;
    let mut users = command.body.user_ids;
    users.sort_unstable();
    users.dedup();
    if users.is_empty() || users.len() > BULK_LIMIT {
        return Err(StaffError::Invalid("user_ids"));
    }
    if command.command_id.len() > 52 {
        // The number of the player is added to it.
        return Err(StaffError::Invalid("command_id"));
    }
    let ends_at_unix = match command.body.ends_at_unix {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_i64().ok_or(StaffError::Invalid("ends_at"))?),
    };
    match command.body.confirmed_count {
        None => return Ok(json!({"needsConfirmation": true, "count": users.len()})),
        Some(count) if count != users.len() => return Err(StaffError::Conflict("count_changed")),
        Some(_) => {}
    }
    let mut results = Vec::with_capacity(users.len());
    for user_id in users {
        let request = StaffRequest {
            command_id: format!("{}:{user_id}", command.command_id),
            reason: command.reason.clone(),
            change: make(user_id, ends_at_unix),
        };
        results.push(match state.database.staff_change(actor, &request).await {
            Ok(_) => json!({"userId": user_id, "done": true}),
            Err(refused) => {
                if let StaffError::Database(cause) = &refused {
                    tracing::error!(%cause, user_id, "one of several changes failed");
                }
                json!({"userId": user_id, "done": false, "error": refused.code()})
            }
        });
    }
    Ok(json!({"needsConfirmation": false, "count": results.len(), "results": results}))
}

fn answer(result: Result<Value, StaffError>) -> Response {
    match result {
        Ok(value) => ok(value),
        Err(refused) => staff_error(refused),
    }
}

async fn block_several(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    // As for one player: "for good" has to be written.
    if body.get("endsAtUnix").is_none() {
        return staff_error(StaffError::Invalid("ends_at"));
    }
    answer(
        several(&state, &staff.actor, body, |user_id, ends_at_unix| {
            StaffChange::Ban {
                user_id,
                ends_at_unix,
                case_id: None,
            }
        })
        .await,
    )
}

async fn warn_several(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    if body.get("endsAtUnix").is_some() {
        return staff_error(StaffError::Invalid("input"));
    }
    answer(
        several(&state, &staff.actor, body, |user_id, _| StaffChange::Warn {
            user_id,
            case_id: None,
        })
        .await,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QueueQuery {
    status: Option<String>,
    accused_id: Option<i32>,
    assigned_to: Option<i32>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

fn case_json(case: &CaseRow) -> Value {
    json!({
        "id": case.id,
        "universeId": case.universe_id,
        "subjectKind": case.subject_kind,
        "subjectId": case.subject_id,
        "accusedId": case.accused_id,
        "accusedName": case.accused_name,
        "status": case.status,
        "reports": case.reports,
        "openedAtUnix": case.opened_at_unix,
        "lastReportedAtUnix": case.last_reported_at_unix,
        "assignedTo": case.assigned_to,
        "decision": case.decision,
        "decisionReason": case.decision_reason,
        "decidedBy": case.decided_by,
        "decidedAtUnix": case.decided_at_unix,
    })
}

async fn queue(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<QueueQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::ReportsRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let filter = CaseFilter {
        status: query.status,
        accused_id: query.accused_id,
        assigned_to: query.assigned_to,
        before_id: query.before_id,
        limit: query.limit.unwrap_or(50),
    };
    answer(
        state
            .database
            .moderation_queue(&scope, &filter)
            .await
            .map(|cases| json!({"cases": cases.iter().map(case_json).collect::<Vec<_>>()})),
    )
}

async fn detail(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::ReportsRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    answer(
        state
            .database
            .moderation_case(&scope, case_id)
            .await
            .map(|detail| {
                let mut case = case_json(&detail.case);
                case["reportList"] = detail
                    .reports
                    .iter()
                    .map(|report| {
                        json!({
                            "reporterId": report.reporter_id,
                            "reason": report.reason,
                            "note": report.note,
                            "text": report.reported_text,
                            "reportedAtUnix": report.reported_at_unix,
                        })
                    })
                    .collect();
                case["notes"] = detail
                    .notes
                    .iter()
                    .map(|note| {
                        json!({
                            "authorId": note.author_id,
                            "note": note.note,
                            "writtenAtUnix": note.written_at_unix,
                        })
                    })
                    .collect();
                case
            }),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AssignBody {
    /// `null` puts the case back.
    #[serde(deserialize_with = "Option::deserialize")]
    staff_id: Option<i32>,
}

async fn assign(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: AssignBody| {
        Ok(StaffChange::AssignCase {
            case_id,
            staff_id: body.staff_id,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteBody {
    note: String,
}

async fn note(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: NoteBody| {
        Ok(StaffChange::NoteCase {
            case_id,
            note: body.note,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionBody {
    decision: String,
}

async fn decide(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: DecisionBody| {
        let decision = CaseDecision::ALL
            .into_iter()
            .find(|decision| decision.as_str() == body.decision)
            .ok_or(StaffError::Invalid("decision"))?;
        Ok(StaffChange::DecideCase { case_id, decision })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasonBody {
    reason: String,
}

async fn open_messages(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(case_id): Path<i64>,
    Json(body): Json<ReasonBody>,
) -> Response {
    let opened = state
        .database
        .open_case_messages(&staff.actor, case_id, &body.reason)
        .await;
    answer(opened.map(|conversation| {
        json!({
            "caseId": conversation.case_id,
            "accusedId": conversation.accused_id,
            "messages": conversation.messages.iter().map(|line| json!({
                "messageId": line.message_id,
                "isContext": line.is_context,
                "fromUserId": line.from_user_id,
                "fromUsername": line.from_username,
                "subject": line.subject,
                "body": line.body,
                "sentAt": line.sent_at,
            })).collect::<Vec<_>>(),
        })
    }))
}
