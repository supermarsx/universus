//! Payment preferences never substitute for a billing country. A seasonal
//! character uses the membership of its original account.
use crate::{Database, DbResult};

impl Database {
    pub async fn payment_currency(&self, user: i32) -> DbResult<(Option<String>, Option<String>)> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row = client
            .query_opt(
                "SELECT preferred_currency, UPPER(TRIM(country_code)) FROM users WHERE id=$1",
                &[&user],
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.map(|r| (r.get(0), r.get(1))).unwrap_or_default())
    }

    pub async fn save_payment_currency(&self, user: i32, currency: Option<&str>) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        client
            .execute(
                "UPDATE users SET preferred_currency=$2 WHERE id=$1 AND NOT is_bot",
                &[&user, &currency],
            )
            .await
            .map(|count| count == 1)
            .map_err(|e| e.to_string())
    }

    pub async fn membership_owner(&self, user: i32) -> DbResult<i32> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        client
            .query_one(
                "SELECT COALESCE(season_owner_id,id) FROM users WHERE id=$1",
                &[&user],
            )
            .await
            .map(|row| row.get(0))
            .map_err(|e| e.to_string())
    }

    pub async fn membership_required(&self, user: i32, mode: Option<&str>) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        client.query_one("SELECT CASE WHEN EXISTS(
              SELECT 1 FROM config_parameters WHERE parameter_key='funding.membership_mode'
              AND retired_at IS NULL AND current_value='required'
            ) THEN NOT EXISTS(
              SELECT 1 FROM users u JOIN funding_payments f ON f.user_id=COALESCE(u.season_owner_id,u.id)
              WHERE u.id=$1 AND f.kind='membership' AND f.mode=$2 AND NOT f.closed AND f.paid AND f.paid_until>now()
            ) ELSE FALSE END",&[&user,&mode]).await.map(|row|row.get(0)).map_err(|e|e.to_string())
    }
}
