//! Mutes, the chat log, and reported lines of the chat (ACT-005, CHT-010).

use platform_auth::Permission;
use serde_json::{json, Value};

use super::{tell_player, Done, Work};
use crate::{
    active_chat_mutes, delete_chat_line, lift_chat_mute, open_reported_chat_line, search_chat_log,
    set_chat_mute, ChatLogLine, ChatLogSearch, ChatMute, Database, StaffAction, StaffActionSpec,
    StaffActor, StaffError, StaffTarget,
};

fn facts(mute: Option<&ChatMute>) -> Value {
    match mute {
        Some(mute) => json!({"muted": true, "channelId": mute.channel_id, "reason": mute.reason,
                             "endsAtUnix": mute.expires_at_unix}),
        None => json!({"muted": false}),
    }
}

/// A mute of one channel, or of all with `None`. It replaces the one in force.
pub(super) async fn mute(
    work: &Work<'_>,
    user_id: i32,
    channel_id: Option<i32>,
    ends_at_unix: Option<i64>,
) -> Result<Done, StaffError> {
    let checks = work
        .transaction
        .query_one(
            "SELECT $1::BIGINT IS NULL
                    OR $1 BETWEEN EXTRACT(EPOCH FROM now())::BIGINT + 1
                              AND EXTRACT(EPOCH FROM now())::BIGINT + 315360000 AS time_ok,
                    $2::INTEGER IS NULL
                    OR EXISTS (SELECT 1 FROM chat_channels WHERE id = $2) AS channel_ok",
            &[&ends_at_unix, &channel_id],
        )
        .await?;
    if !checks.get::<_, bool>("time_ok") {
        return Err(StaffError::Invalid("ends_at"));
    }
    if !checks.get::<_, bool>("channel_ok") {
        return Err(StaffError::Invalid("channel_id"));
    }
    let running = active_chat_mutes(work.transaction, user_id).await?;
    let before = running.iter().find(|mute| mute.channel_id == channel_id);
    let before = facts(before);
    let mute = set_chat_mute(
        work.transaction,
        user_id,
        channel_id,
        work.reason,
        Some(work.staff_id),
        ends_at_unix,
    )
    .await?;
    tell_player(
        work.transaction,
        user_id,
        "chat_muted",
        "You cannot write in the chat for now",
        work.reason,
        json!({"reason": work.reason, "channelId": channel_id, "endsAtUnix": ends_at_unix}),
    )
    .await?;
    Ok(Done::new(before, facts(Some(&mute))))
}

pub(super) async fn unmute(
    work: &Work<'_>,
    user_id: i32,
    channel_id: Option<i32>,
) -> Result<Done, StaffError> {
    let lifted = lift_chat_mute(work.transaction, user_id, channel_id)
        .await?
        .ok_or(StaffError::Conflict("not_muted"))?;
    tell_player(
        work.transaction,
        user_id,
        "chat_unmuted",
        "You can write in the chat again",
        "A mute was lifted.",
        json!({"channelId": channel_id}),
    )
    .await?;
    Ok(Done::new(facts(Some(&lifted)), facts(None)))
}

pub(super) async fn delete_line(work: &Work<'_>, line_id: i64) -> Result<Done, StaffError> {
    delete_chat_line(work.transaction, line_id)
        .await?
        .ok_or(StaffError::Conflict("already_deleted"))?;
    // The text is not copied into the log.
    Ok(Done::new(
        json!({"deleted": false}),
        json!({"deleted": true}),
    ))
}

impl Database {
    /// The public channels of one universe. Every search is recorded.
    pub async fn chat_log(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        search: &ChatLogSearch<'_>,
    ) -> Result<Vec<ChatLogLine>, StaffError> {
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "chat.search",
                permission: Permission::ContentModerate,
                destructive: false,
                target: StaffTarget::in_universe(universe_id, "universe", universe_id, None),
                reason: None,
            },
        )
        .await?;
        let lines = search_chat_log(&**action.transaction(), universe_id, search).await?;
        let after = json!({"authorId": search.author_id, "lines": lines.len()});
        action.finish(None, Some(after)).await?;
        Ok(lines)
    }

    /// The reported line with those around it, the only way to the chat of an
    /// alliance. Every opening is recorded, without the text.
    pub async fn open_case_chat(
        &self,
        actor: &StaffActor,
        case_id: i64,
        reason: &str,
    ) -> Result<Vec<ChatLogLine>, StaffError> {
        let staff_id = actor.user_id().ok_or(StaffError::SessionRequired)?;
        let mut client = self.pool.get().await?;
        let case = client
            .query_opt(
                "SELECT universe_id, accused_id FROM moderation_cases WHERE id = $1",
                &[&case_id],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "case.open_chat",
                permission: Permission::ContentModerate,
                destructive: false,
                target: StaffTarget::in_universe(
                    case.get("universe_id"),
                    "case",
                    case_id,
                    case.get("accused_id"),
                ),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        if reason.trim().is_empty() {
            return Err(action.refuse(StaffError::Invalid("reason_required")).await);
        }
        let opened = open_reported_chat_line(action.transaction(), case_id, staff_id).await?;
        let Some(lines) = opened else {
            return Err(action.refuse(StaffError::Conflict("no_chat_line")).await);
        };
        let after = json!({"caseId": case_id, "lines": lines.len()});
        action.finish(None, Some(after)).await?;
        Ok(lines)
    }
}
