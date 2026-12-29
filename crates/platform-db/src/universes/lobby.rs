use crate::{Database, DbResult};

impl Database {
    /// None means there is only one character. Some(None) means ask on login.
    pub async fn lobby_destination(&self, user: &str) -> DbResult<Option<Option<i64>>> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row = client.query_opt(
            "SELECT COALESCE(u.merged_into,p.lobby_universe_id) FROM users p LEFT JOIN universes u ON u.id=p.lobby_universe_id WHERE p.id=$1::text::integer
             AND eligible_season_owner(p) AND EXISTS (
                 SELECT FROM users c WHERE c.season_owner_id=p.id
                   AND c.privacy_erased_at IS NULL AND c.deleted_at IS NULL)",
            &[&user],
        ).await.map_err(|e| e.to_string())?;
        Ok(row.map(|r| r.get(0)))
    }

    /// The caller resolves the primary identity from the authenticated session.
    /// Check ownership again on each write, even if a stale lobby showed the world.
    pub async fn set_lobby_destination(&self, owner: i32, world: Option<i64>) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        client
            .execute(
                "UPDATE users p SET lobby_universe_id=$2
             WHERE p.id=$1 AND eligible_season_owner(p)
             AND ($2::bigint IS NULL OR p.universe_id=$2 OR EXISTS (
                 SELECT FROM users c WHERE c.season_owner_id=p.id AND c.universe_id=$2
                   AND eligible_season_character(c) AND NOT COALESCE(c.is_locked,false)
                   AND c.deleted_at IS NULL))",
                &[&owner, &world],
            )
            .await
            .map(|count| count == 1)
            .map_err(|e| e.to_string())
    }
}
