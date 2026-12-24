//! The debris around a player's own planets, for their pictures (IMG-020).

use std::collections::HashMap;

use crate::cached::Cached;
use crate::{Database, DbResult};

/// What a debris field holds. The galaxy shows the same to everybody (DEB-005).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeDebris {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

impl Database {
    /// By the number of the planet; planets without debris are missing. A moon
    /// shares the field of its planet (DEB-002).
    pub async fn debris_at_planets_of(&self, user_id: &str) -> DbResult<HashMap<i32, HomeDebris>> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(HashMap::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT planet.id, COALESCE(field.metal, 0) AS metal,
                        COALESCE(field.crystal, 0) AS crystal, field.deuterium
                 FROM planets AS planet
                 JOIN debris_fields AS field
                   ON field.universe_id = planet.universe_id AND field.galaxy = planet.galaxy
                  AND field.system = planet.system AND field.position = planet.position
                 WHERE planet.user_id = $1
                   AND (field.metal > 0 OR field.crystal > 0 OR field.deuterium > 0)",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .iter()
            .map(|row| {
                let debris = HomeDebris {
                    metal: row.get("metal"),
                    crystal: row.get("crystal"),
                    deuterium: row.get("deuterium"),
                };
                (row.get("id"), debris)
            })
            .collect())
    }
}
