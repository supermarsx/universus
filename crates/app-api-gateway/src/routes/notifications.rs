use axum::extract::{rejection::JsonRejection, Path, Query};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use game_notifications::{Notification, NotificationGroup};
use platform_db::{
    Database, MarkReadOutcome, NotificationCreateError, NotificationInput,
    NotificationPreferenceChange, NotificationPreferenceError, NotificationPreferenceRow,
    NotificationRow, NotifyError, NotifyOutcome,
};
use serde::{Deserialize, Serialize};

use crate::auth_guard::{AuthUser, BearerToken};
use crate::authorization::{
    effective_numeric_user_id, numeric_subject, rule, ActorPolicy, RouteAuthorization,
};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success, Rejection};
use crate::shard_route::Places;

const UNAVAILABLE: &str = "Notifications are unavailable";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListQuery {
    archived: Option<bool>,
    search: Option<String>,
    unread_only: Option<bool>,
    paged: Option<bool>,
    before: Option<String>,
    limit: Option<i64>,
    user_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateNotificationRequest {
    user_id: Option<i64>,
    #[serde(rename = "type")]
    type_name: String,
    title: String,
    message: String,
    priority: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreferenceUpdateRequest {
    user_id: Option<i64>,
    in_app: Option<bool>,
    sound: Option<bool>,
    browser: Option<bool>,
    email: Option<bool>,
    sms: Option<bool>,
    min_priority: Option<i32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreferencePayload {
    inherited: bool,
    default_preset: String,
    #[serde(rename = "type")]
    type_name: String,
    group: NotificationGroup,
    description: Option<String>,
    mandatory: bool,
    in_app: bool,
    sound: bool,
    browser: bool,
    email: bool,
    sms: bool,
    min_priority: i32,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/notifications", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/notifications/:notification_id/read",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/notifications/browser", ActorPolicy::Player),
    rule!("PUT", "/api/notifications/browser", ActorPolicy::Player),
    rule!("GET", "/api/notifications/preferences", ActorPolicy::Player),
    rule!("PUT", "/api/notifications/preferences", ActorPolicy::Player),
    rule!(
        "PUT",
        "/api/notifications/preferences/:type_name",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/notifications/:notification_id/archive",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/notifications/:notification_id/restore",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/notifications/:notification_id/delete",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/notifications/read-all", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/notifications/unread-count",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/notifications",
        ActorPolicy::AdminOrService {
            scope: "notifications.write"
        }
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/notifications", get(list_notifications_handler))
        .route("/api/notifications", post(create_notification_handler))
        .route("/api/notifications/unread-count", get(unread_count_handler))
        .route(
            "/api/notifications/browser",
            get(|user, places| browser_preferences(user, places, None))
                .put(update_browser_preferences),
        )
        .route(
            "/api/notifications/preferences",
            get(list_preferences_handler).put(preset_handler),
        )
        .route(
            "/api/notifications/preferences/:type_name",
            put(update_preference_handler),
        )
        .route(
            "/api/notifications/:notification_id/read",
            post(mark_read_handler),
        )
        .route(
            "/api/notifications/:notification_id/archive",
            post(|user, places, id| change_folder(user, places, id, NoticeAction::Archive)),
        )
        .route(
            "/api/notifications/:notification_id/restore",
            post(|user, places, id| change_folder(user, places, id, NoticeAction::Restore)),
        )
        .route(
            "/api/notifications/:notification_id/delete",
            post(|user, places, id| change_folder(user, places, id, NoticeAction::Delete)),
        )
        .route("/api/notifications/read-all", post(mark_all_read_handler))
}

/// The account a player request is about, and the database.
async fn target(
    user: &platform_auth::AuthUser,
    requested: Option<i64>,
    places: &Places,
) -> Result<(i32, Database), Rejection> {
    let user_id = effective_numeric_user_id(user, requested)?;
    let user_id = account_id(user_id)?;
    let database = places.of_account(&user.user_id, user_id).await?;
    Ok((user_id, database))
}

fn account_id(user_id: i64) -> Result<i32, Rejection> {
    i32::try_from(user_id)
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| bad_request("Invalid user id").into())
}

fn unavailable(error: &dyn std::fmt::Display) -> Response {
    tracing::error!(%error, "notification database error");
    service_unavailable(UNAVAILABLE)
}

fn notification_cursor(value: &str) -> Option<(i64, i32)> {
    let (time, id) = value.split_once(':')?;
    let micros = time.parse().ok()?;
    let id = id.parse().ok()?;
    ((0..=253_402_300_799_999_999).contains(&micros) && id > 0).then_some((micros, id))
}

async fn list_notifications_handler(
    AuthUser(user): AuthUser,
    places: Places,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    let search = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if search.is_some_and(|s| s.contains('\0') || s.chars().count() > 160) {
        return bad_request("Invalid notification search");
    }
    let archived = query.archived.unwrap_or(false);
    let paged = query.paged.unwrap_or(false) || query.before.is_some();
    if paged || archived || search.is_some() {
        let before = match query.before.as_deref() {
            None => None,
            Some(value) => match notification_cursor(value) {
                Some(cursor) => Some(cursor),
                None => return bad_request("Invalid notification cursor"),
            },
        };
        let limit = query.limit.unwrap_or(30).clamp(1, 100);
        let mut rows = match database
            .search_notifications_before(
                user_id,
                query.unread_only.unwrap_or(false),
                limit + 1,
                before,
                archived,
                search,
            )
            .await
        {
            Ok(rows) => rows,
            Err(error) => return unavailable(&error),
        };
        let next = if rows.len() > limit as usize {
            rows.pop();
            rows.last()
                .map(|(row, micros)| format!("{micros}:{}", row.id))
        } else {
            None
        };
        let items: Vec<_> = rows
            .into_iter()
            .map(|(row, _)| to_notification(row))
            .collect();
        if !paged {
            return success(items);
        }
        return success(serde_json::json!({"items":items, "nextCursor":next}));
    }
    match database
        .list_notifications(
            user_id,
            query.unread_only.unwrap_or(false),
            query.limit.unwrap_or(50),
        )
        .await
    {
        Ok(rows) => success(rows.into_iter().map(to_notification).collect::<Vec<_>>()),
        Err(error) => unavailable(&error),
    }
}

async fn unread_count_handler(
    AuthUser(user): AuthUser,
    places: Places,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    match database.notification_unread_count(user_id).await {
        Ok(count) => success(serde_json::json!({ "unreadCount": count })),
        Err(error) => unavailable(&error),
    }
}

/// `delivered: false` is a normal answer: the player switched the type off.
async fn create_notification_handler(
    BearerToken(subject): BearerToken,
    places: Places,
    payload: Result<Json<CreateNotificationRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Type, title and message are required");
    };
    let user_id = input.user_id.unwrap_or_else(|| numeric_subject(&subject));
    let user_id = match account_id(user_id) {
        Ok(user_id) => user_id,
        Err(rejection) => return rejection.into_response(),
    };
    let database = match places.of_account(&subject, user_id).await {
        Ok(database) => database,
        Err(rejection) => return rejection.into_response(),
    };
    let created = database
        .create_notification(&NotificationInput {
            priority: input.priority,
            ..NotificationInput::new(
                user_id,
                input.type_name.trim(),
                &input.title,
                &input.message,
            )
        })
        .await;
    match created {
        Ok(NotifyOutcome::Stored(row)) => {
            // Step 226 tells open windows, here and for every other source.
            success(serde_json::json!({
                "delivered": true,
                "notification": to_notification(row)
            }))
        }
        Ok(NotifyOutcome::Suppressed) => {
            success(serde_json::json!({ "delivered": false, "reason": "preferences" }))
        }
        Err(NotificationCreateError::Notify(
            error @ (NotifyError::UnknownType(_) | NotifyError::Invalid(_)),
        )) => bad_request(&error.to_string()),
        Err(NotificationCreateError::Notify(NotifyError::UnknownUser(_))) => {
            not_found("Player not found")
        }
        Err(error) => unavailable(&error),
    }
}

enum NoticeAction {
    Archive,
    Restore,
    Delete,
}

async fn change_folder(
    AuthUser(user): AuthUser,
    places: Places,
    Path(notification_id): Path<i32>,
    action: NoticeAction,
) -> Response {
    let (owner, database) = match target(&user, None, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    let result = match action {
        NoticeAction::Delete => match database.delete_notification(owner, notification_id).await {
            Ok(Some(false)) => return conflict("Receipt delivery pending"),
            result => result.map(|deleted| deleted.unwrap_or(false)),
        },
        NoticeAction::Archive | NoticeAction::Restore => {
            database
                .set_notification_archived(
                    owner,
                    notification_id,
                    matches!(action, NoticeAction::Archive),
                )
                .await
        }
    };
    match result {
        Ok(true) => success(serde_json::json!({})),
        Ok(false) => not_found("Notification not found"),
        Err(error) => unavailable(&error),
    }
}

async fn mark_read_handler(
    AuthUser(user): AuthUser,
    places: Places,
    Query(query): Query<ListQuery>,
    Path(notification_id): Path<i32>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    let already_read = match database
        .mark_notification_read(user_id, notification_id)
        .await
    {
        Ok(MarkReadOutcome::Marked) => false,
        Ok(MarkReadOutcome::AlreadyRead) => true,
        Ok(MarkReadOutcome::NotFound) => return not_found("Notification not found"),
        Err(error) => return unavailable(&error),
    };
    success(serde_json::json!({ "success": true, "alreadyRead": already_read }))
}

async fn mark_all_read_handler(
    AuthUser(user): AuthUser,
    places: Places,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    let updated = match database.mark_all_notifications_read(user_id).await {
        Ok(updated) => updated,
        Err(error) => return unavailable(&error),
    };
    success(serde_json::json!({ "updated": updated }))
}

async fn update_browser_preferences(
    user: AuthUser,
    places: Places,
    payload: Result<Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid notification preference");
    };
    browser_preferences(user, places, Some(input)).await
}

async fn browser_preferences(
    AuthUser(user): AuthUser,
    places: Places,
    patch: Option<serde_json::Value>,
) -> Response {
    let (user_id, database) = match target(&user, None, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    match database.browser_notifications(user_id, patch).await {
        Ok(Some(data)) => success(data),
        Ok(None) => crate::response::refused(axum::http::StatusCode::FORBIDDEN, "Forbidden"),
        Err(error @ NotificationPreferenceError::Invalid(_)) => bad_request(&error.to_string()),
        Err(error) => unavailable(&error),
    }
}

async fn list_preferences_handler(
    AuthUser(user): AuthUser,
    places: Places,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    match database.list_notification_preferences(user_id).await {
        Ok(rows) => success(rows.into_iter().map(to_preference).collect::<Vec<_>>()),
        Err(error) => unavailable(&error),
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum PresetRequest {
    Preset {
        preset: String,
    },
    Channel {
        channel: String,
        enabled: bool,
    },
    Section {
        channel: String,
        enabled: bool,
        group: NotificationGroup,
    },
}

async fn preset_handler(
    AuthUser(user): AuthUser,
    places: Places,
    payload: Result<Json<PresetRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid notification preset");
    };
    let (user_id, database) = match target(&user, None, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    let saved = match input {
        PresetRequest::Preset { preset } => {
            database.apply_notification_preset(user_id, &preset).await
        }
        PresetRequest::Section {
            channel,
            enabled,
            group,
        } => {
            let rows = match database.list_notification_preferences(user_id).await {
                Ok(rows) => rows,
                Err(error) => return unavailable(&error),
            };
            let types: Vec<_> = rows
                .into_iter()
                .filter(|row| NotificationGroup::of_category(&row.category) == group)
                .map(|row| row.type_name)
                .collect();
            database
                .set_notification_channel_for(user_id, &channel, enabled, Some(&types))
                .await
        }
        PresetRequest::Channel { channel, enabled } => {
            database
                .set_notification_channel(user_id, &channel, enabled)
                .await
        }
    };
    match saved {
        Ok(()) => match database.list_notification_preferences(user_id).await {
            Ok(rows) => success(rows.into_iter().map(to_preference).collect::<Vec<_>>()),
            Err(error) => unavailable(&error),
        },
        Err(error @ NotificationPreferenceError::Invalid(_)) => bad_request(&error.to_string()),
        Err(error) => unavailable(&error),
    }
}

async fn update_preference_handler(
    AuthUser(user): AuthUser,
    places: Places,
    Path(type_name): Path<String>,
    payload: Result<Json<PreferenceUpdateRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid notification preference");
    };
    let (user_id, database) = match target(&user, input.user_id, &places).await {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    let change = NotificationPreferenceChange {
        in_app: input.in_app,
        sound: input.sound,
        browser: input.browser,
        email: input.email,
        sms: input.sms,
        min_priority: input.min_priority,
    };
    if change == NotificationPreferenceChange::default() {
        return bad_request("No preference given");
    }
    match database
        .update_notification_preference(user_id, &type_name, change)
        .await
    {
        Ok(row) => success(to_preference(row)),
        Err(NotificationPreferenceError::UnknownType) => not_found("Notification type not found"),
        Err(error @ NotificationPreferenceError::Mandatory) => conflict(&error.to_string()),
        Err(error @ NotificationPreferenceError::Invalid(_)) => bad_request(&error.to_string()),
        Err(error @ NotificationPreferenceError::Database(_)) => unavailable(&error),
    }
}

fn to_notification(row: NotificationRow) -> Notification {
    Notification {
        id: row.id,
        user_id: row.user_id,
        type_name: row.type_name,
        category: row.category,
        title: row.title,
        message: row.message,
        priority: row.priority,
        is_read: row.is_read,
        reference_type: row.reference_type,
        reference_id: row.reference_id,
        metadata: row.metadata,
        created_at: format!("unix:{}", row.created_at_unix),
        read_at: row.read_at_unix.map(|value| format!("unix:{value}")),
    }
}

fn to_preference(row: NotificationPreferenceRow) -> PreferencePayload {
    PreferencePayload {
        inherited: row.inherited,
        default_preset: row.default_preset,
        group: NotificationGroup::of_category(&row.category),
        type_name: row.type_name,
        description: row.description,
        mandatory: row.mandatory,
        in_app: row.in_app,
        sound: row.sound,
        browser: row.browser,
        email: row.email,
        sms: row.sms,
        min_priority: row.min_priority,
    }
}
