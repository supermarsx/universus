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
                    OR $1 BETWEEN unix_seconds(now()) + 1
                              AND unix_seconds(now()) + 315360000 AS time_ok,
                    $2::INTEGER IS NULL
                    OR chat_channel_is_open_to($2, $3) AS channel_ok",
            &[&ends_at_unix, &channel_id, &user_id],
        )
        .await?;
    if !checks.get::<_, bool>("time_ok") {
        return Err(StaffError::Invalid("ends_at"));
    }
    if !checks.get::<_, bool>("channel_ok") {
        return Err(StaffError::Invalid("channel_id"));
    }
    let running = active_chat_mutes(&**work.transaction, user_id).await?;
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

/// Serialize staff actions and verify that the channel belongs to the authorized universe.
async fn public_room(
    work: &Work<'_>,
    universe_id: i64,
    channel_id: i32,
) -> Result<i32, StaffError> {
    let room = work
        .transaction
        .query_opt(
            "SELECT COALESCE(rate_limit_seconds, 3) FROM chat_channels
         WHERE universe_id = $1 AND id = $2 AND alliance_id IS NULL
           AND channel_type IN ('global', 'help', 'trade') AND is_active FOR NO KEY UPDATE",
            &[&universe_id, &channel_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    Ok(room.get(0))
}

pub(super) async fn slow_mode(
    work: &Work<'_>,
    universe_id: i64,
    channel_id: i32,
    seconds: i32,
) -> Result<Done, StaffError> {
    if !(0..=3600).contains(&seconds) {
        return Err(StaffError::Invalid("seconds"));
    }
    let before = public_room(work, universe_id, channel_id).await?;
    work.transaction
        .execute(
            "UPDATE chat_channels SET rate_limit_seconds = $2 WHERE id = $1",
            &[&channel_id, &seconds],
        )
        .await?;
    Ok(Done::new(
        json!({"seconds":before}),
        json!({"seconds":seconds}),
    ))
}

/// Staff evidence and reports remain intact. The existing per-line event trigger
/// removes each affected message from connected clients just like a single delete.
pub(super) async fn clear(
    work: &Work<'_>,
    universe_id: i64,
    channel_id: i32,
    through_id: i64,
) -> Result<Done, StaffError> {
    public_room(work, universe_id, channel_id).await?;
    work.transaction
        .query_opt(
            "SELECT id FROM chat_messages WHERE channel_id=$1 AND id=$2::BIGINT FOR SHARE",
            &[&channel_id, &through_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let removed = work.transaction.execute(
        "UPDATE chat_messages SET is_deleted=TRUE, deleted_at=clock_timestamp() AT TIME ZONE 'UTC'
         WHERE channel_id=$1 AND id <= $2::BIGINT AND NOT is_deleted",
        &[&channel_id, &through_id],
    ).await?;
    Ok(Done::new(
        json!({"throughId":through_id}),
        json!({"throughId":through_id,"removed":removed}),
    ))
}

impl Database {
    /// The public channels of one universe. Every search is recorded.
    pub async fn chat_log(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        search: &ChatLogSearch<'_>,
    ) -> Result<(Vec<ChatLogLine>, Value), StaffError> {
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
        let rooms: Value = action.transaction().query(
            "SELECT c.id, c.channel_type, COALESCE(c.rate_limit_seconds, 3) AS seconds,
                    (SELECT m.id::BIGINT FROM chat_messages m
                     WHERE m.channel_id = c.id AND NOT m.is_deleted ORDER BY m.id DESC LIMIT 1) AS through_id
             FROM chat_channels c WHERE c.universe_id = $1 AND c.alliance_id IS NULL
               AND c.channel_type IN ('global','trade','help') AND c.is_active ORDER BY c.id",
            &[&universe_id],
        ).await?.iter().map(|row| json!({
            "id":row.get::<_, i32>("id"),
            "channel":row.get::<_, &str>("channel_type"),
            "seconds":row.get::<_, i32>("seconds"),
            "throughId":row.get::<_, Option<i64>>("through_id"),
        })).collect();
        let after = json!({"authorId": search.author_id, "lines": lines.len()});
        action.finish(None, Some(after)).await?;
        Ok((lines, rooms))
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
