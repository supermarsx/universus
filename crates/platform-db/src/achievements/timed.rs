use super::{lock_account, text};
use crate::{post_dark_matter, Database, DbResult};
use serde_json::{json, Value};

// A shared eligibility query keeps discovery and direct claims in sync.
// Never return a recipient list or staff identity to a player.
pub(crate) const ELIGIBLE: &str = "
    FROM timed_player_events e
    JOIN users p ON p.universe_id=e.universe_id
    JOIN universes u ON p.universe_id=u.id
    WHERE p.id=$1 AND NOT p.is_bot AND NOT p.is_banned
      AND p.deleted_at IS NULL AND p.account_status IS DISTINCT FROM 'deleted'
      AND p.privacy_erased_at IS NULL AND NOT p.privacy_erasure_pending AND NOT p.privacy_restriction_active
      AND u.state='online' AND u.merged_into IS NULL AND season_access(u.id,p.id)='open'
      AND e.enabled AND e.cancelled_at IS NULL AND e.ends_at>statement_timestamp()
      AND (e.condition_met OR e.starts_at>statement_timestamp())
      AND (cardinality(e.player_ids)=0 OR p.id=ANY(e.player_ids))
      AND (e.reward_dm=0 OR NOT EXISTS (
          SELECT 1 FROM unnest(ARRAY[e.created_by,e.approved_by] || e.activation_staff) staff_id
           WHERE staff_id IS NOT NULL AND same_household(staff_id,p.id)))";

impl Database {
    pub async fn refresh_event_conditions(&self) -> DbResult<i64> {
        let db = self.pool.get().await.map_err(text)?;
        Ok(db
            .query_one("SELECT refresh_event_conditions()", &[])
            .await
            .map_err(text)?
            .get(0))
    }

    pub async fn timed_events_for_player(&self, user: i32) -> DbResult<Value> {
        let db = self.pool.get().await.map_err(text)?;
        let rows = db.query(&format!(
            "SELECT jsonb_build_object('id',e.id,'title',e.title,'message',e.message,
              'startsAt',ceil(extract(epoch from e.starts_at))::bigint,
              'endsAt',NULLIF(ceil(extract(epoch from e.ends_at))::bigint,253402300799),
              'condition',e.activation_condition,'conditionMet',e.condition_met,
              'ruleChanges',event_rule_details(e.universe_id,e.rule_overrides),
              'rewardDm',e.reward_dm,'claimed',EXISTS(
                SELECT 1 FROM dark_matter_ledger WHERE user_id=p.id
                  AND kind='player_event' AND reference=e.id::text))
              {ELIGIBLE}
              AND (e.announce_at IS NULL OR e.announce_at<=statement_timestamp())
              ORDER BY (e.starts_at<=statement_timestamp()) DESC,
                CASE WHEN e.starts_at<=statement_timestamp() THEN e.ends_at ELSE e.starts_at END,e.id
              LIMIT 100"), &[&user]).await.map_err(text)?;
        Ok(json!({"events":rows.into_iter().map(|row| row.get::<_, Value>(0)).collect::<Vec<_>>()}))
    }

    pub async fn claim_timed_event(&self, user: i32, event: i32) -> DbResult<Option<Value>> {
        let mut db = self.pool.get().await.map_err(text)?;
        let tx = db.transaction().await.map_err(text)?;
        let Some(universe) = lock_account(&tx, user).await? else {
            return Ok(None);
        };
        // Serialize against cancellation before reading the server clock. Concurrent
        // players can hold share locks together. Retries reuse the same ledger key.
        if tx
            .query_opt(
                "SELECT id FROM timed_player_events WHERE id=$1 AND universe_id=$2 FOR SHARE",
                &[&event, &universe],
            )
            .await
            .map_err(text)?
            .is_none()
        {
            return Ok(None);
        }
        let Some(row) = tx
            .query_opt(
                &format!(
                    "SELECT e.reward_dm {ELIGIBLE}
               AND e.id=$2 AND e.reward_dm>0 AND e.starts_at<=statement_timestamp()"
                ),
                &[&user, &event],
            )
            .await
            .map_err(text)?
        else {
            return Ok(None);
        };
        let amount: i32 = row.get(0);
        let credited = post_dark_matter(
            &tx,
            universe,
            user,
            i64::from(amount),
            "player_event",
            &event.to_string(),
        )
        .await?;
        tx.commit().await.map_err(text)?;
        Ok(Some(
            json!({"claimed":true,"credited":credited,"rewardDm":amount}),
        ))
    }
}
