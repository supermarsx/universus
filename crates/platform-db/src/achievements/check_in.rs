use super::{lock_account, text};
use crate::{post_dark_matter, Database, DbResult};
use serde_json::{json, Value};

impl Database {
    /// A preview has no side effects. A claim names the day shown to the player,
    /// so a delayed retry cannot collect tomorrow's reward just after midnight.
    pub async fn daily_check_in(&self, user: i32, claim: Option<&str>) -> DbResult<Value> {
        let mut db = self.pool.get().await.map_err(text)?;
        let tx = db.transaction().await.map_err(text)?;
        if claim.is_some() && lock_account(&tx, user).await?.is_none() {
            return Ok(json!({"enabled":false}));
        }
        let Some(row)=tx.query_opt(
            "WITH today AS (SELECT to_char(statement_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD') AS day),
                  defaults AS (SELECT jsonb_object_agg(parameter_key,current_value) AS settings
                     FROM config_parameters WHERE retired_at IS NULL AND parameter_key IN (
                     'gameplay.daily_reward_enabled','gameplay.daily_reward_dm','gameplay.daily_bonus_dm','gameplay.daily_bonus_dates'))
             SELECT u.id,day,defaults.settings || u.game_settings AS settings,u.season_id IS NOT NULL AS seasonal,
                    (SELECT amount FROM dark_matter_ledger WHERE user_id=p.id AND kind='daily_check_in' AND reference=day) AS paid
             FROM users p JOIN universes u ON p.universe_id=u.id CROSS JOIN today CROSS JOIN defaults
             WHERE p.id=$1 AND NOT p.is_bot AND NOT p.is_banned AND p.privacy_erased_at IS NULL
               AND NOT p.privacy_restriction_active AND u.state='online' AND u.merged_into IS NULL
               AND season_access(u.id,p.id)='open'", &[&user]).await.map_err(text)? else {
            return Ok(json!({"enabled":false}));
        };
        let day: &str = row.get("day");
        let settings: Option<Value> = row.get("settings");
        let config = settings.unwrap_or_default();
        let value = |key: &str| config[key].as_str().unwrap_or("");
        let amount = |key: &str| {
            value(key)
                .parse::<i32>()
                .ok()
                .filter(|n| (0..=1000).contains(n))
                .unwrap_or_default()
        };
        let base = amount("gameplay.daily_reward_dm");
        let bonus = if row.get::<_, bool>("seasonal")
            || value("gameplay.daily_bonus_dates")
                .split(',')
                .any(|item| item.trim() == day)
        {
            amount("gameplay.daily_bonus_dm")
        } else {
            0
        };
        let total = base + bonus;
        let enabled = value("gameplay.daily_reward_enabled") == "true" && total > 0;
        let paid: Option<i32> = row.get("paid");
        let credited = enabled
            && claim == Some(day)
            && paid.is_none()
            && post_dark_matter(
                &tx,
                row.get("id"),
                user,
                i64::from(total),
                "daily_check_in",
                day,
            )
            .await?;
        tx.commit().await.map_err(text)?;
        Ok(
            json!({"enabled":enabled,"day":day,"amount":paid.unwrap_or(total),"bonus":bonus,
            "claimed":paid.is_some()||credited,"credited":credited}),
        )
    }
}
