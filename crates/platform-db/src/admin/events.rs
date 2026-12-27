//! Scheduled announcements and optional Dark Matter rewards, scoped to one universe.
use super::grants::Amount;
use super::{Done, Work};
use crate::{Database, StaffError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimedPlayerEvent {
    pub universe_id: i64,
    pub title: String,
    pub message: String,
    pub starts_at: i64,
    pub ends_at: i64,
    pub reward_dm: i32,
    pub player_ids: Vec<i32>,
}

async fn authorize(work: &Work<'_>, universe_id: i64) -> Result<(), StaffError> {
    // Also recheck the original requester if this was a pending grant.
    if work.actor.session_id().is_none() || work.actor.is_mcp() {
        return Err(StaffError::PermissionDenied);
    }
    for staff in [Some(work.staff_id), work.approved_by]
        .into_iter()
        .flatten()
    {
        let allowed: bool = work
            .transaction
            .query_one(
                "SELECT staff_can($1,$2,'admin:manage') AND staff_can($1,$2,'game:events')",
                &[&staff, &universe_id],
            )
            .await?
            .get(0);
        if !allowed {
            return Err(StaffError::PermissionDenied);
        }
    }
    Ok(())
}

impl TimedPlayerEvent {
    pub(super) async fn amount(&self, work: &Work<'_>) -> Result<Option<Amount>, StaffError> {
        let now: i64 = work
            .transaction
            .query_one("SELECT unix_seconds(now())", &[])
            .await?
            .get(0);
        if self.starts_at < now - 300
            || self.starts_at > now + 365 * 86400
            || self.ends_at <= now
            || self.ends_at <= self.starts_at
            || self.ends_at > self.starts_at + 30 * 86400
            || !(0..=1000).contains(&self.reward_dm)
            || self.player_ids.len() > 100
        {
            return Err(StaffError::Invalid("input"));
        }
        let reward = i64::from(self.reward_dm);
        Ok(if self.player_ids.is_empty() {
            Amount::for_everybody(reward)
        } else {
            Amount::once(reward * self.player_ids.len() as i64)
        })
    }

    pub(super) async fn create(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        authorize(work, self.universe_id).await?;
        let title = self.title.trim();
        let message = game_messaging::check_profile_text(self.message.trim(), 2000)
            .map_err(|_| StaffError::Invalid("input"))?;
        if title.is_empty()
            || title.chars().any(char::is_control)
            || message.is_empty()
            || game_messaging::check_profile_text(title, 100).is_err()
        {
            return Err(StaffError::Invalid("input"));
        }
        if !self.player_ids.is_empty() {
            // The count also rejects duplicate ids. Recheck under lock on approval.
            let rows=work.transaction.query(
                "SELECT id, same_household($3,id) OR COALESCE(same_household($4,id),FALSE) AS own,
                    staff_outranks($3,id,$2) AND ($4::INTEGER IS NULL OR staff_outranks($4,id,$2)) AS below
                 FROM users WHERE id=ANY($1) AND universe_id=$2 AND NOT is_bot
                   AND deleted_at IS NULL AND account_status IS DISTINCT FROM 'deleted'
                   AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
                   AND NOT privacy_restriction_active AND NOT is_banned
                 ORDER BY id FOR SHARE",
                &[&self.player_ids,&self.universe_id,&work.staff_id,&work.approved_by]).await?;
            if rows.len() != self.player_ids.len() {
                return Err(StaffError::Invalid("input"));
            }
            if self.reward_dm > 0 {
                for row in rows {
                    if row.get::<_, bool>("own") {
                        return Err(StaffError::OwnHousehold);
                    }
                    if !row.get::<_, bool>("below") {
                        return Err(StaffError::Outranked);
                    }
                }
            }
        }
        // A grant can wait for approval beyond its start, but never past its end.
        let id:i32=work.transaction.query_opt(
            "INSERT INTO timed_player_events(universe_id,title,message,starts_at,ends_at,reward_dm,player_ids,created_by,approved_by)
             SELECT id,$2,$3,to_timestamp($4::BIGINT),to_timestamp($5::BIGINT),$6,$7,$8,$9
             FROM universes WHERE id=$1 AND unix_seconds(now()) < $5::BIGINT RETURNING id",
            &[&self.universe_id,&title,&message,&self.starts_at,&self.ends_at,&self.reward_dm,&self.player_ids,&work.staff_id,&work.approved_by])
            .await?.ok_or(StaffError::Conflict("state_changed"))?.get(0);
        Ok(Done::new(
            Value::Null,
            json!({"id":id,"universeId":self.universe_id,
            "title":title,"message":message,"startsAt":self.starts_at,"endsAt":self.ends_at,
            "rewardDm":self.reward_dm,"playerIds":self.player_ids,"cancelled":false,"claims":0}),
        ))
    }
}

pub(super) async fn cancel(work: &Work<'_>, universe_id: i64, id: i32) -> Result<Done, StaffError> {
    authorize(work, universe_id).await?;
    if work
        .transaction
        .execute(
            "UPDATE timed_player_events SET cancelled_at=clock_timestamp(),cancelled_by=$3
         WHERE universe_id=$1 AND id=$2 AND cancelled_at IS NULL AND ends_at>clock_timestamp()",
            &[&universe_id, &id, &work.staff_id],
        )
        .await?
        != 1
    {
        return Err(StaffError::Conflict("state_changed"));
    }
    Ok(Done::new(
        json!({"id":id,"cancelled":false}),
        json!({"id":id,"universeId":universe_id,"cancelled":true}),
    ))
}

impl Database {
    pub async fn timed_events_for_staff(&self, universe_id: i64) -> Result<Vec<Value>, StaffError> {
        let client = self.pool.get().await?;
        let rows=client.query(
            "SELECT jsonb_build_object('id',id,'universeId',universe_id,'title',title,
                 'message',message,'startsAt',unix_seconds(starts_at),'endsAt',unix_seconds(ends_at),
                 'rewardDm',reward_dm,'playerIds',player_ids,'cancelled',cancelled_at IS NOT NULL,
                 'claims',(SELECT count(*) FROM dark_matter_ledger WHERE kind='player_event' AND reference=e.id::TEXT))
             FROM timed_player_events e WHERE universe_id=$1 ORDER BY starts_at DESC,id DESC",
            &[&universe_id]).await?;
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }
}
