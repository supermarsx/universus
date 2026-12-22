use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::channels::{authorize_channel, ChannelInfo};
use crate::state::AppState;
use crate::ErrorEnvelope;

#[derive(Serialize)]
pub(crate) struct ChatChannelsResponse {
    channels: Vec<ChannelInfo>,
}

#[derive(Clone, Serialize)]
struct ChatRestrictionItem {
    id: i64,
    user_id: i64,
    channel_id: Option<i64>,
    restriction_type: String,
    reason: String,
    restricted_by: i64,
    expires_at_unix: Option<i64>,
    created_at_unix: i64,
}

#[derive(Serialize)]
struct ChatRestrictionsResponse {
    restrictions: Vec<ChatRestrictionItem>,
    total: usize,
}

#[derive(Default, Deserialize)]
pub(crate) struct ChatRestrictionsQuery {
    #[serde(rename = "userId")]
    user_id: Option<i64>,
    #[serde(rename = "channelId")]
    channel_id: Option<i64>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
pub(crate) struct UpsertChatRestrictionRequest {
    #[serde(rename = "userId")]
    user_id: i64,
    #[serde(rename = "channelId")]
    channel_id: Option<i64>,
    #[serde(rename = "restrictionType")]
    restriction_type: String,
    reason: String,
    #[serde(rename = "restrictedBy")]
    restricted_by: i64,
    #[serde(rename = "expiresAtUnix")]
    expires_at_unix: Option<i64>,
}

#[derive(Deserialize)]
pub(crate) struct DeleteChatRestrictionRequest {
    #[serde(rename = "userId")]
    user_id: i64,
    #[serde(rename = "channelId")]
    channel_id: Option<i64>,
    #[serde(rename = "restrictionType")]
    restriction_type: String,
}

pub(crate) async fn rest_chat_channels(
    State(state): State<AppState>,
    Extension(auth_user): Extension<platform_auth::AuthUser>,
) -> Json<ChatChannelsResponse> {
    let channels = state
        .runtime
        .channel_snapshot()
        .into_iter()
        .filter(|(name, _)| authorize_channel(&auth_user, name).is_ok())
        .map(|(name, subscriber_count)| ChannelInfo {
            name,
            subscriber_count,
        })
        .collect();

    Json(ChatChannelsResponse { channels })
}

pub(crate) async fn rest_chat_restrictions(
    State(state): State<AppState>,
    Query(query): Query<ChatRestrictionsQuery>,
) -> (StatusCode, Json<serde_json::Value>) {
    let Some(database) = state.database else {
        return (
            StatusCode::OK,
            Json(serde_json::json!(ChatRestrictionsResponse {
                restrictions: Vec::new(),
                total: 0
            })),
        );
    };

    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    match database
        .list_chat_restrictions(query.user_id, query.channel_id, limit)
        .await
    {
        Ok(rows) => {
            let restrictions = rows
                .into_iter()
                .map(map_chat_restriction)
                .collect::<Vec<_>>();
            (
                StatusCode::OK,
                Json(serde_json::json!(ChatRestrictionsResponse {
                    total: restrictions.len(),
                    restrictions
                })),
            )
        }
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: format!("failed to load chat restrictions: {error}"),
            })),
        ),
    }
}

pub(crate) async fn rest_upsert_chat_restriction(
    State(state): State<AppState>,
    Extension(auth_user): Extension<platform_auth::AuthUser>,
    Json(payload): Json<UpsertChatRestrictionRequest>,
) -> (StatusCode, Json<serde_json::Value>) {
    if payload.user_id <= 0
        || payload.restricted_by <= 0
        || payload.restriction_type.trim().is_empty()
        || payload.reason.trim().is_empty()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: "userId, restrictedBy, restrictionType, and reason are required".to_string(),
            })),
        );
    }

    let restricted_by = match authenticated_numeric_user_id(&auth_user, None) {
        Ok(user_id) => user_id as i64,
        Err(response) => return response,
    };

    let Some(database) = state.database else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: "DATABASE_URL not configured".to_string(),
            })),
        );
    };

    let input = platform_db::ChatRestrictionUpsert {
        user_id: payload.user_id,
        channel_id: payload.channel_id,
        restriction_type: payload.restriction_type,
        reason: payload.reason,
        restricted_by,
        expires_at_unix: payload.expires_at_unix,
    };

    match database.upsert_chat_restriction(input).await {
        Ok(row) => (
            StatusCode::OK,
            Json(serde_json::json!(map_chat_restriction(row))),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: format!("failed to upsert chat restriction: {error}"),
            })),
        ),
    }
}

pub(crate) async fn rest_delete_chat_restriction(
    State(state): State<AppState>,
    Json(payload): Json<DeleteChatRestrictionRequest>,
) -> (StatusCode, Json<serde_json::Value>) {
    if payload.user_id <= 0 || payload.restriction_type.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: "userId and restrictionType are required".to_string(),
            })),
        );
    }

    let Some(database) = state.database else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: "DATABASE_URL not configured".to_string(),
            })),
        );
    };

    match database
        .remove_chat_restriction(
            payload.user_id,
            payload.channel_id,
            payload.restriction_type.as_str(),
        )
        .await
    {
        Ok(removed) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "removed": removed
            })),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!(ErrorEnvelope {
                status: "error",
                error: format!("failed to remove chat restriction: {error}"),
            })),
        ),
    }
}

fn authenticated_numeric_user_id(
    auth_user: &platform_auth::AuthUser,
    claimed_user_id: Option<u64>,
) -> Result<u64, (StatusCode, Json<serde_json::Value>)> {
    let parsed_id = auth_user
        .user_id
        .parse::<u64>()
        .ok()
        .filter(|user_id| (1..=i64::MAX as u64).contains(user_id));
    let authenticated_id =
        parsed_id.unwrap_or_else(|| platform_auth::stable_numeric_subject_id(&auth_user.user_id));
    if !is_admin(auth_user)
        && parsed_id.is_some()
        && claimed_user_id.is_some_and(|user_id| user_id != authenticated_id)
    {
        return Err(forbidden_operation());
    }
    Ok(authenticated_id)
}

fn is_admin(auth_user: &platform_auth::AuthUser) -> bool {
    platform_auth::require_role(auth_user, platform_auth::UserRole::Admin).is_ok()
}

fn forbidden_operation() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!(ErrorEnvelope {
            status: "error",
            error: "forbidden".to_string(),
        })),
    )
}

fn map_chat_restriction(row: platform_db::ChatRestrictionRow) -> ChatRestrictionItem {
    ChatRestrictionItem {
        id: row.id,
        user_id: row.user_id,
        channel_id: row.channel_id,
        restriction_type: row.restriction_type,
        reason: row.reason,
        restricted_by: row.restricted_by,
        expires_at_unix: row.expires_at_unix,
        created_at_unix: row.created_at_unix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(user_id: &str, role: &str) -> platform_auth::AuthUser {
        platform_auth::AuthUser {
            role: role.to_string(),
            ..crate::sessions::test_support::player(user_id)
        }
    }

    #[test]
    fn string_jwt_subjects_use_a_server_derived_legacy_numeric_id() {
        let subject = "user:durable-account-id";
        let derived = authenticated_numeric_user_id(&user(subject, "player"), Some(999)).unwrap();
        assert_eq!(derived, platform_auth::stable_numeric_subject_id(subject));
        assert_ne!(derived, 999);
    }

    #[test]
    fn a_player_cannot_claim_another_numeric_id() {
        let (status, _) =
            authenticated_numeric_user_id(&user("11", "player"), Some(99)).unwrap_err();
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(
            authenticated_numeric_user_id(&user("1", "admin"), Some(99)).unwrap(),
            1
        );
    }
}
