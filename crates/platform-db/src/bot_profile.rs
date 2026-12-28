//! Profile presentation only. The achievement worker awards eligible badges.
use crate::{BotPlan, BotTurn, Database, DbResult};
use tokio_postgres::types::Json;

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

    /// Require the active bot's exact planned action before using the player APIs.
    pub async fn approve_bot_profile(&self, turn: &BotTurn, plan: &BotPlan) -> DbResult<bool> {
        let scope = match plan.kind {
            "badge_display" => "badges",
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
        Ok(planned)
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
