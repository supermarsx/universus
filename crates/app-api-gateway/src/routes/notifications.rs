use axum::extract::{rejection::JsonRejection, Path, Query};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use game_notifications::{Notification, NotificationGroup};
use platform_db::{
    Database, MarkReadOutcome, NotificationCreateError, NotificationInput,
    NotificationPreferenceChange, NotificationPreferenceError, NotificationPreferenceRow,
    NotificationRow, NotifyError, NotifyOutcome,
};
use serde::{Deserialize, Serialize};

use crate::accounts::AccountRepository;
use crate::auth_guard::{AuthUser, BearerToken};
use crate::authorization::{
    effective_numeric_user_id, numeric_subject, rule, ActorPolicy, RouteAuthorization,
};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success, Rejection};

const UNAVAILABLE: &str = "Notifications are unavailable";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListQuery {
    unread_only: Option<bool>,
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
    rule!("GET", "/api/notifications/preferences", ActorPolicy::Player),
    rule!(
        "PUT",
        "/api/notifications/preferences/:type_name",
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
            "/api/notifications/preferences",
            get(list_preferences_handler),
        )
        .route(
            "/api/notifications/preferences/:type_name",
            put(update_preference_handler),
        )
        .route(
            "/api/notifications/:notification_id/read",
            post(mark_read_handler),
        )
        .route("/api/notifications/read-all", post(mark_all_read_handler))
}

/// The account a player request is about, and the database.
fn target(
    user: &platform_auth::AuthUser,
    requested: Option<i64>,
    db: Option<Database>,
) -> Result<(i32, Database), Rejection> {
    let user_id = effective_numeric_user_id(user, requested)?;
    let user_id = account_id(user_id)?;
    let database = db.ok_or_else(|| Rejection::from(service_unavailable(UNAVAILABLE)))?;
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

async fn list_notifications_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, db) {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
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
    Extension(db): Extension<Option<Database>>,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, db) {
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
    Extension(accounts): Extension<AccountRepository>,
    Extension(db): Extension<Option<Database>>,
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
    let Some(database) = db else {
        return service_unavailable(UNAVAILABLE);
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
            let notification = to_notification(row);
            publish_realtime_notification(&accounts, user_id, "created", &notification).await;
            success(serde_json::json!({ "delivered": true, "notification": notification }))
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

async fn mark_read_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Query(query): Query<ListQuery>,
    Path(notification_id): Path<i32>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, db) {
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
    if !already_read {
        publish_realtime_notification(
            &accounts,
            user_id,
            "read",
            &serde_json::json!({ "notificationId": notification_id }),
        )
        .await;
    }
    success(serde_json::json!({ "success": true, "alreadyRead": already_read }))
}

async fn mark_all_read_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, db) {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    let updated = match database.mark_all_notifications_read(user_id).await {
        Ok(updated) => updated,
        Err(error) => return unavailable(&error),
    };
    let payload = serde_json::json!({ "updated": updated });
    if updated > 0 {
        publish_realtime_notification(&accounts, user_id, "read_all", &payload).await;
    }
    success(payload)
}

async fn list_preferences_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Query(query): Query<ListQuery>,
) -> Response {
    let (user_id, database) = match target(&user, query.user_id, db) {
        Ok(target) => target,
        Err(rejection) => return rejection.into_response(),
    };
    match database.list_notification_preferences(user_id).await {
        Ok(rows) => success(rows.into_iter().map(to_preference).collect::<Vec<_>>()),
        Err(error) => unavailable(&error),
    }
}

async fn update_preference_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Path(type_name): Path<String>,
    payload: Result<Json<PreferenceUpdateRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid notification preference");
    };
    let (user_id, database) = match target(&user, input.user_id, db) {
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

/// A hint for open windows. The stored state counts (RTM-005), so a failure is
/// logged and does not undo the change.
async fn publish_realtime_notification<T: Serialize>(
    accounts: &AccountRepository,
    user_id: i32,
    event_type: &str,
    payload: &T,
) {
    if !accounts.is_first_shard() {
        // Channels are named by account number only, and another player has the
        // same number on the first shard.
        tracing::debug!(user_id, event_type, "no realtime hint for other shards yet");
        return;
    }
    let Some(base_url) = std::env::var("REALTIME_GATEWAY_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return;
    };
    let envelope = platform_events::build_event(event_type, payload);
    let channel = platform_events::user_notification_channel(i64::from(user_id));
    if let Err(error) = platform_events::publish_http(&base_url, &channel, &envelope).await {
        tracing::warn!(
            %error,
            user_id,
            %channel,
            event_type,
            "realtime notification delivery failed"
        );
    }
}
