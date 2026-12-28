//! Private messages, the inbox and reports to moderators (MSG-001 to MSG-009).
//!
//! Subjects, texts and names are written by players: they are sent as stored and
//! the page escapes them. Reports have no text of their own. `kind` and `report`
//! say what a row is; `subject` and `body` of reports are plain English for pages
//! that do not write their own.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use game_messaging::{MessageKind, ReportReason};
use platform_db::{
    Database, MessageBox, MessageReportKind, MessageRow, MessageSendInput, MessagingError,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth_guard::AuthUser;
use crate::authorization::{numeric_subject, rule, ActorPolicy, RouteAuthorization};
use crate::response::{
    bad_request, conflict, not_found, refused, service_unavailable, success, Rejection,
};

const DEFAULT_PAGE: i64 = 25;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/messages", ActorPolicy::Player),
    rule!("GET", "/api/messages/unread-count", ActorPolicy::Player),
    rule!("POST", "/api/messages/send", ActorPolicy::Player),
    rule!("POST", "/api/messages/read", ActorPolicy::Player),
    rule!("GET", "/api/messages/:message_id", ActorPolicy::Player),
    rule!("DELETE", "/api/messages/:message_id", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/messages/:message_id/edit",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/messages/:message_id/delete",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/messages/:message_id/report",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/player-reports", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/messages", get(list_messages_handler))
        .route("/api/messages/unread-count", get(unread_count_handler))
        .route("/api/messages/send", post(send_message_handler))
        .route("/api/messages/read", post(mark_read_handler))
        .route("/api/messages/:message_id", get(open_message_handler))
        .route("/api/messages/:message_id", delete(delete_message_handler))
        .route("/api/messages/:message_id/edit", post(edit_message_handler))
        .route(
            "/api/messages/:message_id/delete",
            post(retract_message_handler),
        )
        .route(
            "/api/messages/:message_id/report",
            post(report_message_handler),
        )
        .route("/api/player-reports", post(report_player_handler))
}

pub(super) type Handled = Result<Response, Rejection>;
pub(super) type Db = Extension<Option<Database>>;
pub(super) type Body<T> = Result<Json<T>, JsonRejection>;

/// The signed-in player and the database.
pub(super) fn caller(
    user: &platform_auth::AuthUser,
    database: Option<Database>,
) -> Result<(i32, Database), Rejection> {
    let database = database.ok_or_else(|| Rejection::from(unavailable()))?;
    let user_id = i32::try_from(numeric_subject(&user.user_id))
        .map_err(|_| Rejection::from(bad_request("Invalid user id")))?;
    Ok((user_id, database))
}

pub(super) fn body<T>(payload: Body<T>) -> Result<T, Rejection> {
    payload
        .map(|Json(value)| value)
        .map_err(|_| bad_request("Invalid request body").into())
}

pub(super) fn refuse(error: MessagingError) -> Rejection {
    let message = error.to_string();
    match error {
        MessagingError::NotFound(_) | MessagingError::Undeliverable => not_found(&message),
        MessagingError::Invalid(_) => bad_request(&message),
        MessagingError::Conflict("message_edit_expired") => crate::auth_guard::refusal(
            StatusCode::CONFLICT,
            "message_edit_expired",
            "The 30-minute editing window has ended",
        ),
        MessagingError::Conflict("message_delete_expired") => crate::auth_guard::refusal(
            StatusCode::CONFLICT,
            "message_delete_expired",
            "The 5-minute deletion window has ended",
        ),
        MessagingError::BlockedByYou
        | MessagingError::Conflict(_)
        | MessagingError::IdempotencyConflict => conflict(&message),
        MessagingError::EmailUnverified => {
            crate::auth_guard::refusal(StatusCode::FORBIDDEN, "email_unverified", &message)
        }
        MessagingError::Restricted => refused(StatusCode::FORBIDDEN, &message),
        MessagingError::RateLimited {
            retry_after_seconds,
        } => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after_seconds.to_string())],
            Json(crate::refusals::body(&message)),
        )
            .into_response(),
        MessagingError::Retryable(_) => {
            tracing::warn!(%message, "messaging action rolled back");
            unavailable()
        }
        MessagingError::Database(_) => {
            tracing::error!(%message, "messaging database error");
            unavailable()
        }
    }
    .into()
}

fn unavailable() -> Response {
    service_unavailable("Messages are unavailable")
}

fn message_id(value: &str) -> Result<i32, Rejection> {
    value
        .parse::<i32>()
        .map_err(|_| not_found("Message not found").into())
}

fn message_kind(value: Option<&str>) -> Result<Option<MessageKind>, Rejection> {
    value
        .map(|key| {
            MessageKind::parse(key).ok_or_else(|| Rejection::from(bad_request("Unknown kind")))
        })
        .transpose()
}

fn report_reason(value: &str) -> Result<ReportReason, Rejection> {
    ReportReason::parse(value).ok_or_else(|| bad_request("Unknown reason").into())
}

#[derive(Deserialize)]
struct ListQuery {
    /// `inbox` (default) or `outbox`.
    #[serde(rename = "box")]
    message_box: Option<String>,
    kind: Option<String>,
    /// Id of the last message of the previous page.
    before: Option<i32>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageRequest {
    command_id: String,
    to: String,
    to_user_id: Option<i32>,
    subject: String,
    body: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MarkReadRequest {
    kind: Option<String>,
    /// The newest id the player has seen.
    up_to: i32,
}

#[derive(Deserialize)]
struct ReportMessageRequest {
    reason: String,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportPlayerRequest {
    /// Public subject. Evidence is resolved by the server, never supplied by the reporter.
    kind: String,
    at: Option<[i32; 3]>,
    target_id: i32,
    reason: String,
    note: Option<String>,
}

async fn list_messages_handler(
    AuthUser(user): AuthUser,
    Query(query): Query<ListQuery>,
    Extension(database): Db,
) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    let message_box = match query.message_box.as_deref() {
        None | Some("inbox") => MessageBox::Inbox,
        Some("outbox") => MessageBox::Outbox,
        Some(_) => return Err(bad_request("box must be inbox or outbox").into()),
    };
    let kind = message_kind(query.kind.as_deref())?;
    let messages = database
        .list_player_messages(
            user_id,
            message_box,
            kind,
            query.before,
            query.limit.unwrap_or(DEFAULT_PAGE),
        )
        .await
        .map_err(refuse)?;
    let messages = messages.iter().map(message_payload).collect::<Vec<_>>();
    Ok(success(messages))
}

async fn unread_count_handler(AuthUser(user): AuthUser, Extension(database): Db) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    let counts = database
        .unread_player_messages(user_id)
        .await
        .map_err(refuse)?;
    let count_of = |kind: MessageKind| {
        counts
            .iter()
            .find(|(present, _)| *present == kind)
            .map_or(0, |(_, count)| *count)
    };
    let by_kind = MessageKind::ALL
        .into_iter()
        .map(|kind| (kind.key().to_string(), json!(count_of(kind))))
        .collect::<serde_json::Map<_, _>>();
    let total = counts.iter().map(|(_, count)| count).sum::<i64>();
    Ok(success(json!({ "unreadCount": total, "byKind": by_kind })))
}

async fn open_message_handler(
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Extension(database): Db,
) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    let message = database
        .open_player_message(user_id, message_id(&id)?)
        .await
        .map_err(refuse)?;
    Ok(success(message_payload(&message)))
}

async fn send_message_handler(
    AuthUser(user): AuthUser,
    Extension(database): Db,
    payload: Body<SendMessageRequest>,
) -> Handled {
    let input = body(payload)?;
    let (user_id, database) = caller(&user, database)?;
    let sent = database
        .send_player_message_to(
            user_id,
            input.to_user_id,
            &MessageSendInput {
                command_id: &input.command_id,
                recipient: &input.to,
                subject: &input.subject,
                body: &input.body,
            },
        )
        .await
        .map_err(refuse)?;
    Ok(success(json!({
        "messageId": sent.message_id,
        "sentAt": sent.sent_at,
        "alreadySent": sent.already_sent
    })))
}

async fn mark_read_handler(
    AuthUser(user): AuthUser,
    Extension(database): Db,
    payload: Body<MarkReadRequest>,
) -> Handled {
    let input = body(payload)?;
    let kind = message_kind(input.kind.as_deref())?;
    let (user_id, database) = caller(&user, database)?;
    let changed = database
        .mark_player_messages_read(user_id, kind, input.up_to)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "markedRead": changed })))
}

async fn delete_message_handler(
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Extension(database): Db,
) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    database
        .delete_player_message(user_id, message_id(&id)?)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "deleted": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditMessage {
    subject: String,
    body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetractMessage {}

async fn edit_message_handler(
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Extension(database): Db,
    payload: Body<EditMessage>,
) -> Handled {
    let input = body(payload)?;
    let (sender, database) = caller(&user, database)?;
    let id = message_id(&id)?;
    let edited = database
        .edit_player_message(sender, id, &input.subject, &input.body)
        .await
        .map_err(refuse)?;
    Ok(success(json!({"messageId":id,"editedAt":edited})))
}

async fn retract_message_handler(
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Extension(database): Db,
    payload: Body<RetractMessage>,
) -> Handled {
    body(payload)?;
    let (sender, database) = caller(&user, database)?;
    let id = message_id(&id)?;
    database
        .retract_player_message(sender, id)
        .await
        .map_err(refuse)?;
    Ok(success(json!({"messageId":id,"retracted":true})))
}

async fn report_message_handler(
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Extension(database): Db,
    payload: Body<ReportMessageRequest>,
) -> Handled {
    let input = body(payload)?;
    let reason = report_reason(&input.reason)?;
    let (user_id, database) = caller(&user, database)?;
    database
        .report_player_message(user_id, message_id(&id)?, reason, input.note.as_deref())
        .await
        .map_err(refuse)?;
    Ok(reported())
}

async fn report_player_handler(
    AuthUser(user): AuthUser,
    Extension(database): Db,
    payload: Body<ReportPlayerRequest>,
) -> Handled {
    let input = body(payload)?;
    let reason = report_reason(&input.reason)?;
    let (user_id, database) = caller(&user, database)?;
    let note = input.note.as_deref();
    match input.kind.as_str() {
        "world_name" => {
            let at = input
                .at
                .ok_or_else(|| bad_request("Unknown public report subject"))?;
            database
                .report_world_name(user_id, input.target_id, at, reason, note)
                .await
        }
        "player_profile" | "player_bio" => {
            let kind = if input.kind == "player_bio" {
                platform_db::ReportedKind::PlayerBio
            } else {
                platform_db::ReportedKind::PlayerProfile
            };
            database
                .report_profile(user_id, input.target_id, kind, reason, note)
                .await
        }
        "alliance_name" => {
            database
                .report_alliance_content(user_id, input.target_id, true, reason, note)
                .await
        }
        "player_name" => {
            database
                .report_player_name(user_id, input.target_id, reason, note)
                .await
        }
        "alliance_text" => {
            database
                .report_alliance_text(user_id, input.target_id, reason, note)
                .await
        }
        _ => return Err(bad_request("Unknown public report subject").into()),
    }
    .map_err(refuse)?;
    Ok(reported())
}

/// Without the number of the case: it would tell how many others there are.
fn reported() -> Response {
    success(json!({ "reported": true }))
}

fn message_payload(message: &MessageRow) -> Value {
    let name = message.other.as_ref().map(|other| {
        other
            .username
            .clone()
            .unwrap_or_else(|| "Deleted player".to_string())
    });
    let mut payload = json!({
        "id": message.id,
        "kind": message.kind.key(),
        "subject": message.subject,
        "unread": message.unread,
        "sentAt": message.sent_at
    });
    let party = if message.sent_by_reader { "to" } else { "from" };
    if let Some(edited_at) = &message.edited_at {
        payload["editedAt"] = json!(edited_at);
    }
    if let Some(badge) = &message.staff_badge {
        payload["staffBadge"] = json!(badge);
    }
    payload[party] = json!(name);
    payload[format!("{party}UserId")] = json!(message.other.as_ref().map(|other| other.user_id));
    payload[format!("{party}Deleted")] = json!(message
        .other
        .as_ref()
        .is_some_and(|other| other.username.is_none()));
    if let Some(tag) = &message.alliance_tag {
        payload["allianceTag"] = json!(tag);
    }
    if let Some(body) = &message.body {
        payload["body"] = json!(body);
    }
    if let Some(report) = &message.report {
        let (kind, title, path) = match report.kind {
            MessageReportKind::Battle => ("battle", "Battle report", "/api/reports/combat"),
            MessageReportKind::Missiles => ("missiles", "Missile report", "/api/missiles/reports"),
            MessageReportKind::Espionage => {
                ("espionage", "Espionage report", "/api/reports/espionage")
            }
        };
        let place = format!("{}:{}:{}", report.galaxy, report.system, report.position);
        payload["subject"] = json!(format!("{title} {place}"));
        if message.body.is_some() {
            payload["body"] = json!(format!("{title} for {place}. The report has the details."));
        }
        payload["report"] = json!({
            "kind": kind,
            "id": report.report_id,
            "url": format!("{path}/{}", report.report_id),
            "galaxy": report.galaxy,
            "system": report.system,
            "position": report.position,
            "role": report.role,
            "winner": report.winner,
            "outcome": report.outcome
        });
    }
    payload
}
