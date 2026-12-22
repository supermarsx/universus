use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Serialize;

use crate::state::AppState;
use crate::{Envelope, ErrorEnvelope};

#[derive(Serialize)]
pub(crate) struct ChannelsPayload {
    pub(crate) channels: Vec<ChannelInfo>,
}

#[derive(Serialize)]
pub(crate) struct ChannelInfo {
    pub(crate) name: String,
    pub(crate) subscriber_count: usize,
}

pub(crate) async fn list_channels(
    State(state): State<AppState>,
    Extension(auth_user): Extension<platform_auth::AuthUser>,
) -> Json<Envelope<ChannelsPayload>> {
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

    Json(Envelope {
        status: "ok",
        data: ChannelsPayload { channels },
    })
}

pub(crate) async fn legacy_subscribe() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::UPGRADE_REQUIRED,
        Json(serde_json::json!(ErrorEnvelope {
            status: "error",
            error: "subscriptions require the /ws WebSocket transport".to_string(),
        })),
    )
}

#[derive(Debug)]
pub(crate) enum ChannelError {
    Forbidden,
    Invalid,
    TooManySubscriptions,
    Disconnected,
}

impl ChannelError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden_channel",
            Self::Invalid => "invalid_channel",
            Self::TooManySubscriptions => "subscription_limit",
            Self::Disconnected => "disconnected",
        }
    }
}

pub(crate) fn authorize_channel(
    user: &platform_auth::AuthUser,
    requested: &str,
) -> Result<String, &'static str> {
    authorize_channel_inner(user, requested).map_err(|error| error.code())
}

pub(crate) fn authorize_channel_inner(
    user: &platform_auth::AuthUser,
    requested: &str,
) -> Result<String, ChannelError> {
    let channel = requested.trim();
    if channel.is_empty()
        || channel.len() > 128
        || !channel
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b':' | b'_' | b'-'))
    {
        return Err(ChannelError::Invalid);
    }

    let admin = platform_auth::require_role(user, platform_auth::UserRole::Admin).is_ok();
    let scoped_publisher = platform_auth::require_service_scope(user, "realtime.publish").is_ok();
    if matches!(channel, "global" | "announcements" | "battle-feed") {
        return Ok(channel.to_string());
    }
    if let Some(target) = channel
        .strip_prefix("player:")
        .or_else(|| channel.strip_prefix(platform_events::USER_NOTIFICATION_CHANNEL_PREFIX))
    {
        return if admin || scoped_publisher || target == user.user_id {
            Ok(channel.to_string())
        } else {
            Err(ChannelError::Forbidden)
        };
    }
    if let Some(target) = channel.strip_prefix("universe:") {
        return if admin || scoped_publisher || target.parse::<i64>().ok() == user.universe_id {
            Ok(channel.to_string())
        } else {
            Err(ChannelError::Forbidden)
        };
    }
    if channel.starts_with("ops.")
        || channel.starts_with("alliance:")
        || channel.starts_with("planet:")
        || channel.starts_with("combat:")
        || channel.starts_with("chat:")
    {
        return if admin || scoped_publisher {
            Ok(channel.to_string())
        } else {
            Err(ChannelError::Forbidden)
        };
    }
    Err(ChannelError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::test_support::player;

    #[test]
    fn channel_policy_is_identity_and_role_aware() {
        let player = player("player-1");
        assert!(authorize_channel_inner(&player, "player:player-1").is_ok());
        assert!(matches!(
            authorize_channel_inner(&player, "player:player-2"),
            Err(ChannelError::Forbidden)
        ));
        assert!(authorize_channel_inner(&player, "universe:7").is_ok());
        assert!(matches!(
            authorize_channel_inner(&player, "ops.scheduler"),
            Err(ChannelError::Forbidden)
        ));
    }
}
