//! An opted-in bot only needs the amount it may spend from its own account.
//! The shop trigger repeats the checks under the account lock at checkout.
use crate::{BotTurn, Database, DbResult};

impl Database {
    pub async fn bot_shop_allowance(&self, turn: &BotTurn) -> DbResult<i64> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row = client
            .query_one(
                "SELECT CASE WHEN EXISTS (
                 SELECT 1 FROM bot_turns WHERE user_id=$1 AND kind='shop'
                   AND created_at>statement_timestamp()-INTERVAL '1 hour'
             ) THEN 0 ELSE COALESCE(bot_shop_allowance($1),0) END",
                &[&turn.user_id],
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.get(0))
    }
}
