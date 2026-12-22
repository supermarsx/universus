//! Names of channels, and who may listen or publish there.

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::Json;
use platform_auth::{AuthUser, UserRole};
use platform_db::{LiveAudience, LiveEvent};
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
    Extension(auth_user): Extension<AuthUser>,
) -> Json<Envelope<ChannelsPayload>> {
    let channels = state
        .runtime
        .channel_snapshot()
        .into_iter()
        .filter(|(name, _)| may_listen(&auth_user, name).is_ok())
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ChannelError {
    Forbidden,
    Invalid,
    TooManySubscriptions,
    Disconnected,
    Unavailable,
}

impl ChannelError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden_channel",
            Self::Invalid => "invalid_channel",
            Self::TooManySubscriptions => "subscription_limit",
            Self::Disconnected => "disconnected",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Names follow `u:{universe}:{kind}[:{id}]`; the others belong to no universe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channel<'a> {
    /// News of the operators for everybody.
    Global,
    /// Reports of workers, for staff.
    Operations,
    Universe(i64),
    /// `player` and `notifications`: for one player.
    Player {
        universe_id: i64,
        user_id: &'a str,
    },
    Chat {
        universe_id: i64,
        channel_id: i32,
    },
}

impl<'a> Channel<'a> {
    pub(crate) fn parse(name: &'a str) -> Result<Self, ChannelError> {
        let plain =
            |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b':' | b'_' | b'-');
        if name.is_empty() || name.len() > 128 || !name.bytes().all(plain) {
            return Err(ChannelError::Invalid);
        }
        if matches!(name, "global" | "announcements" | "battle-feed") {
            return Ok(Self::Global);
        }
        if name
            .strip_prefix("ops.")
            .is_some_and(|rest| !rest.is_empty())
        {
            return Ok(Self::Operations);
        }
        let mut parts = name.splitn(4, ':');
        let universe_id = match (parts.next(), parts.next().map(str::parse::<i64>)) {
            (Some("u"), Some(Ok(universe_id))) if universe_id > 0 => universe_id,
            _ => return Err(ChannelError::Invalid),
        };
        match (parts.next(), parts.next()) {
            (None, None) => Ok(Self::Universe(universe_id)),
            (Some("player" | "notifications"), Some(user_id)) if !user_id.is_empty() => {
                Ok(Self::Player {
                    universe_id,
                    user_id,
                })
            }
            (Some("chat"), Some(id)) => Ok(Self::Chat {
                universe_id,
                channel_id: id.parse().map_err(|_| ChannelError::Invalid)?,
            }),
            _ => Err(ChannelError::Invalid),
        }
    }
}

fn is_staff_or_service(user: &AuthUser) -> bool {
    platform_auth::require_role(user, UserRole::Admin).is_ok()
        || platform_auth::require_service_scope(user, "realtime.publish").is_ok()
}

/// What the session allows. Whether an alliance channel is open to a player is
/// asked of the database besides (see `sessions`).
pub(crate) fn may_listen<'a>(user: &AuthUser, name: &'a str) -> Result<Channel<'a>, ChannelError> {
    let channel = Channel::parse(name)?;
    let allowed = match channel {
        Channel::Global => true,
        Channel::Operations => is_staff_or_service(user),
        Channel::Universe(universe_id) | Channel::Chat { universe_id, .. } => {
            user.universe_id == Some(universe_id)
        }
        // Staff has no reason to read along with a player.
        Channel::Player {
            universe_id,
            user_id,
        } => user.universe_id == Some(universe_id) && user.user_id == user_id,
    };
    if allowed {
        Ok(channel)
    } else {
        Err(ChannelError::Forbidden)
    }
}

/// For the publishing route. Chat lines come from the database only.
pub(crate) fn may_publish(user: &AuthUser, name: &str) -> Result<(), ChannelError> {
    match Channel::parse(name)? {
        Channel::Chat { .. } => Err(ChannelError::Forbidden),
        _ if is_staff_or_service(user) => Ok(()),
        _ => Err(ChannelError::Forbidden),
    }
}

pub(crate) fn player_channel(universe_id: i64, user_id: &str) -> String {
    format!("u:{universe_id}:player:{user_id}")
}

pub(crate) fn channel_of(event: &LiveEvent) -> String {
    match &event.audience {
        LiveAudience::Player {
            universe_id,
            user_id,
        } if event.event_type.starts_with("notification.") => {
            platform_events::user_notification_channel(*universe_id, user_id)
        }
        LiveAudience::Player {
            universe_id,
            user_id,
        } => player_channel(*universe_id, &user_id.to_string()),
        LiveAudience::Universe { universe_id } => format!("u:{universe_id}"),
        LiveAudience::ChatChannel {
            universe_id,
            channel_id,
            ..
        } => format!("u:{universe_id}:chat:{channel_id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::test_support::player;

    #[test]
    fn channel_policy_is_identity_and_role_aware() {
        let listener = player("1");
        for open in [
            "global",
            "u:7",
            "u:7:player:1",
            "u:7:notifications:1",
            "u:7:chat:3",
        ] {
            assert!(may_listen(&listener, open).is_ok(), "{open}");
        }
        for closed in [
            "u:7:player:2",
            "u:7:notifications:2",
            // The same player and channel in another universe.
            "u:8",
            "u:8:player:1",
            "u:8:notifications:1",
            "u:8:chat:3",
            "ops.scheduler",
        ] {
            assert_eq!(
                may_listen(&listener, closed),
                Err(ChannelError::Forbidden),
                "{closed}"
            );
        }
        for unknown in [
            "",
            "ops.",
            "player:1",
            "notifications:1",
            "universe:7",
            "alliance:4",
            "u:7:",
            "u:7:fleet:1",
            "u:7:chat:x",
            "u:7:chat:3:4",
            "u:0",
            "u:x:player:1",
            "u:7:player:1 ",
        ] {
            assert_eq!(
                may_listen(&listener, unknown),
                Err(ChannelError::Invalid),
                "{unknown}"
            );
        }
    }

    #[test]
    fn staff_publishes_but_neither_reads_along_nor_speaks_in_chat() {
        let mut staff = player("9");
        staff.role = "superadmin".to_string();
        assert!(may_listen(&staff, "ops.scheduler").is_ok());
        assert_eq!(
            may_listen(&staff, "u:7:notifications:1"),
            Err(ChannelError::Forbidden)
        );
        assert_eq!(may_publish(&staff, "u:7:notifications:1"), Ok(()));
        assert_eq!(
            may_publish(&staff, "u:7:chat:3"),
            Err(ChannelError::Forbidden)
        );
        assert_eq!(
            may_publish(&player("1"), "u:7:player:1"),
            Err(ChannelError::Forbidden)
        );
    }
}
