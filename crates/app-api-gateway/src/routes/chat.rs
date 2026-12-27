//! Chat of the universe and of the alliance (CHT-001 to CHT-010).
//!
//! Lines are written by players: they are sent as stored and the page escapes
//! them. New lines also reach open windows through the realtime gateway; after a
//! gap a window asks for the lines `after` the last one it has.

mod helpbot;

use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_messaging::ReportReason;
use platform_db::{ChatChannelRow, ChatError, ChatMute, ChatPage};
use serde::Deserialize;
use serde_json::{json, Value};

use super::messages::{body, caller, Body, Db, Handled};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success, Rejection};

pub const POLICIES: &[RouteAuthorization] = &[
    rule!(
        "POST",
        "/api/chat/channels/:channel_id/helpbot",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/chat/mentions", ActorPolicy::Player),
    rule!("POST", "/api/chat/lines/:line_id/edit", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/chat/lines/:line_id/delete",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/chat/channels", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/chat/channels/:channel_id/lines",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/chat/channels/:channel_id/lines",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/chat/lines/:line_id/report",
        ActorPolicy::Player
    ),
    rule!(
        "GET",
        "/api/chat/lines/:line_id/reactions",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/chat/lines/:line_id/reactions",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/chat/channels/:channel_id/helpbot", post(helpbot::ask))
        .route("/api/chat/mentions", get(mentions_handler))
        .route("/api/chat/lines/:line_id/edit", post(edit_handler))
        .route("/api/chat/lines/:line_id/delete", post(delete_handler))
        .route("/api/chat/channels", get(channels_handler))
        .route("/api/chat/channels/:channel_id/lines", get(history_handler))
        .route("/api/chat/channels/:channel_id/lines", post(send_handler))
        .route("/api/chat/lines/:line_id/report", post(report_handler))
        .route("/api/chat/lines/:line_id/reactions", get(reactions_handler))
        .route("/api/chat/lines/:line_id/reactions", post(react_handler))
}

fn refuse(error: ChatError) -> Rejection {
    let message = error.to_string();
    let forbidden = |code: &str, mute: Option<&ChatMute>| {
        let mut answer = json!({ "success": false, "error": message, "code": code });
        if let Some(mute) = mute {
            answer["mute"] = mute_payload(mute);
        }
        (StatusCode::FORBIDDEN, Json(answer)).into_response()
    };
    match &error {
        ChatError::ChannelNotFound | ChatError::LineNotFound => not_found(&message),
        ChatError::EditExpired => forbidden("chat_edit_expired", None),
        ChatError::DeleteExpired => forbidden("chat_delete_expired", None),
        ChatError::Muted(mute) => forbidden("muted", Some(mute)),
        ChatError::AccountTooNew(_) => crate::response::refused(StatusCode::FORBIDDEN, &message),
        ChatError::EmailUnverified => forbidden("email_unverified", None),
        ChatError::Restricted => forbidden("account_restricted", None),
        ChatError::BlockedWord | ChatError::Invalid(_) => bad_request(&message),
        ChatError::IdempotencyConflict => conflict(&message),
        ChatError::RateLimited {
            retry_after_seconds,
        } => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after_seconds.to_string())],
            Json(crate::refusals::body(&message)),
        )
            .into_response(),
        ChatError::Retryable(_) => {
            tracing::warn!(%message, "chat action rolled back");
            service_unavailable("Chat is unavailable")
        }
        ChatError::Database(_) => {
            tracing::error!(%message, "chat database error");
            service_unavailable("Chat is unavailable")
        }
    }
    .into()
}

/// `until` is a Unix time; null means for good.
fn mute_payload(mute: &ChatMute) -> Value {
    json!({ "reason": mute.reason, "until": mute.expires_at_unix })
}

fn channel_payload(channel: &ChatChannelRow) -> Value {
    json!({
        "id": channel.id,
        "kind": channel.kind.key(),
        "maxLength": channel.max_chars,
        "secondsBetweenLines": channel.seconds_between_lines,
        "mute": channel.mute.as_ref().map(mute_payload)
    })
}

fn channel_id(value: &str) -> Result<i32, Rejection> {
    value
        .parse()
        .map_err(|_| refuse(ChatError::ChannelNotFound))
}

#[derive(Deserialize)]
struct HistoryQuery {
    before: Option<i64>,
    after: Option<i64>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendRequest {
    command_id: String,
    text: String,
    reply_to_id: Option<i32>,
}

#[derive(Deserialize)]
struct ReactionRequest {
    reaction: String,
    active: bool,
}

#[derive(Deserialize)]
struct ReportRequest {
    reason: String,
    note: Option<String>,
}

#[derive(Deserialize)]
struct MentionSearch {
    prefix: String,
}

async fn mentions_handler(
    AuthUser(user): AuthUser,
    Query(search): Query<MentionSearch>,
    Extension(database): Db,
) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    Ok(success(
        database
            .chat_mentions(user_id, &search.prefix)
            .await
            .map_err(refuse)?,
    ))
}

async fn channels_handler(AuthUser(user): AuthUser, Extension(database): Db) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    let channels = database.chat_channels(user_id).await.map_err(refuse)?;
    let max = if helpbot::provider().is_some() {
        database.helpbot_limit(user_id).await.unwrap_or_default()
    } else {
        None
    };
    Ok(success(
        channels
            .iter()
            .map(|channel| {
                let mut item = channel_payload(channel);
                if channel.kind.key() == "help" && channel.mute.is_none() {
                    if let Some(limit) = max {
                        item["helpBotMaxChars"] = json!(limit);
                    }
                }
                item
            })
            .collect::<Vec<_>>(),
    ))
}

async fn history_handler(
    AuthUser(user): AuthUser,
    Path(channel): Path<String>,
    Query(query): Query<HistoryQuery>,
    Extension(database): Db,
) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    let page = match (query.before, query.after) {
        (None, None) => ChatPage::Latest,
        (Some(id), None) => ChatPage::Before(id),
        (None, Some(id)) => ChatPage::After(id),
        (Some(_), Some(_)) => return Err(bad_request("Use before or after, not both").into()),
    };
    let history = database
        .chat_history(user_id, channel_id(&channel)?, page, query.limit)
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({ "lines": history.lines, "hasMore": history.has_more }),
    ))
}

async fn send_handler(
    AuthUser(user): AuthUser,
    Path(channel): Path<String>,
    Extension(database): Db,
    payload: Body<SendRequest>,
) -> Handled {
    let input = body(payload)?;
    let (user_id, database) = caller(&user, database)?;
    let sent = database
        .send_chat_reply(
            user_id,
            channel_id(&channel)?,
            &input.command_id,
            &input.text,
            input.reply_to_id,
        )
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({ "line": sent.line, "alreadySent": sent.already_sent }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditRequest {
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteRequest {}

async fn edit_handler(
    AuthUser(user): AuthUser,
    Path(line): Path<String>,
    Extension(database): Db,
    payload: Body<EditRequest>,
) -> Handled {
    let input = body(payload)?;
    let (user_id, database) = caller(&user, database)?;
    let line_id = line.parse().map_err(|_| refuse(ChatError::LineNotFound))?;
    database
        .change_own_chat_line(user_id, line_id, Some(&input.text))
        .await
        .map(success)
        .map_err(refuse)
}

async fn delete_handler(
    AuthUser(user): AuthUser,
    Path(line): Path<String>,
    Extension(database): Db,
    payload: Body<DeleteRequest>,
) -> Handled {
    body(payload)?;
    let (user_id, database) = caller(&user, database)?;
    let line_id = line.parse().map_err(|_| refuse(ChatError::LineNotFound))?;
    database
        .change_own_chat_line(user_id, line_id, None)
        .await
        .map(success)
        .map_err(refuse)
}

async fn reactions_handler(
    AuthUser(user): AuthUser,
    Path(line): Path<String>,
    Extension(database): Db,
) -> Handled {
    reaction_response(&user, &line, database, None).await
}

async fn react_handler(
    AuthUser(user): AuthUser,
    Path(line): Path<String>,
    Extension(database): Db,
    payload: Body<ReactionRequest>,
) -> Handled {
    let input = body(payload)?;
    reaction_response(
        &user,
        &line,
        database,
        Some((&input.reaction, input.active)),
    )
    .await
}

async fn reaction_response(
    user: &platform_auth::AuthUser,
    line: &str,
    database: Option<platform_db::Database>,
    change: Option<(&str, bool)>,
) -> Handled {
    let (user_id, database) = caller(user, database)?;
    let line_id = line.parse().map_err(|_| refuse(ChatError::LineNotFound))?;
    let (channel_id, state) = database
        .chat_reactions(user_id, line_id, change)
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({"channelId":channel_id,"lineId":line_id,"reactions":state.counts,"myReactions":state.mine}),
    ))
}

async fn report_handler(
    AuthUser(user): AuthUser,
    Path(line): Path<String>,
    Extension(database): Db,
    payload: Body<ReportRequest>,
) -> Handled {
    let input = body(payload)?;
    let reason = ReportReason::parse(&input.reason).ok_or_else(|| bad_request("Unknown reason"))?;
    let line_id = line.parse().map_err(|_| refuse(ChatError::LineNotFound))?;
    let (user_id, database) = caller(&user, database)?;
    database
        .report_chat_line(user_id, line_id, reason, input.note.as_deref())
        .await
        .map_err(refuse)?;
    // Without the number of the case: it would tell how many others there are.
    Ok(success(json!({ "reported": true })))
}
