//! Computer players may collect a cosmetic badge from their own processed
//! statistics. No administrative grants, points or achievement rewards.
use crate::{BotPlan, BotTurn, Database, DbResult};
use tokio_postgres::types::Json;

const ELIGIBLE: &str = "
    FROM achievements a
    JOIN badges b ON b.id = a.badge_id
    JOIN player_statistics s ON s.user_id = $1 AND s.stat = a.stat AND s.value >= a.threshold
    WHERE a.is_active AND NOT a.is_secret AND badge_is_public(b.id)
      AND NOT matrix_shop_badge(b.code)
      AND NOT EXISTS (SELECT 1 FROM user_badges WHERE user_id = $1 AND badge_id = b.id)
      AND bot_society_enabled($1, 'badges')";

impl Database {
    pub async fn bot_can_wear_portrait(&self, user: i32, code: &str) -> DbResult<bool> {
        let mut client = self.pool.get().await.map_err(text)?;
        let tx = client.transaction().await.map_err(text)?;
        let kind = crate::cosmetics::wearable_kind(&tx, user, code).await;
        tx.rollback().await.map_err(text)?;
        match kind {
            Ok(kind) => Ok(kind.as_deref() == Some("avatar")),
            Err(crate::PremiumShopError::Conflict(_)) => Ok(false),
            Err(error) => Err(format!("{error:?}")),
        }
    }

    pub async fn next_bot_badge(&self, turn: &BotTurn) -> DbResult<Option<i32>> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .query_opt(
                &format!("SELECT b.id {ELIGIBLE} ORDER BY a.points DESC, a.id LIMIT 1"),
                &[&turn.user_id],
            )
            .await
            .map(|row| row.map(|r| r.get(0)))
            .map_err(text)
    }

    /// Check the exact current turn, including account, universe, capability
    /// and action parameters. Badge ownership is issued only here, with a
    /// second threshold check; display and wear use ordinary player APIs.
    pub async fn approve_bot_profile(&self, turn: &BotTurn, plan: &BotPlan) -> DbResult<bool> {
        let scope = match plan.kind {
            "badge_claim" | "badge_display" => "badges",
            "avatar_equip" => "avatar",
            _ => return Ok(false),
        };
        let client = self.pool.get().await.map_err(text)?;
        let planned: bool = client
            .query_one(
                "SELECT bot_society_enabled($1, $2) AND bot_society_planned($1,$3,$4)
             AND EXISTS (SELECT 1 FROM bot_turns WHERE user_id=$1 AND turn=$5
                         AND kind=$3 AND state='planned' AND action=$4)",
                &[
                    &turn.user_id,
                    &scope,
                    &plan.kind,
                    &Json(&plan.action),
                    &turn.turn,
                ],
            )
            .await
            .map_err(text)?
            .get(0);
        if !planned || plan.kind != "badge_claim" {
            return Ok(planned);
        }
        let Some(id) = plan.action["badgeId"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
        else {
            return Ok(false);
        };
        client
            .execute(
                &format!(
                    "INSERT INTO user_badges (user_id,badge_id)
             SELECT $1,b.id {ELIGIBLE} AND b.id=$2
             AND bot_society_planned($1,'badge_claim',jsonb_build_object('badgeId',$2::INT))
             LIMIT 1 ON CONFLICT DO NOTHING"
                ),
                &[&turn.user_id, &id],
            )
            .await
            .map(|count| count == 1)
            .map_err(text)
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
