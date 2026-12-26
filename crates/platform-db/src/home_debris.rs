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

#[derive(Default)]
pub struct HomeScenes {
    pub debris: HashMap<i32, HomeDebris>,
    pub latest_battle_at: HashMap<i32, i64>,
}

impl Database {
    /// By the number of the planet; planets without debris are missing. A moon
    /// shares the field of its planet (DEB-002).
    pub async fn debris_at_planets_of(&self, user_id: &str) -> DbResult<HashMap<i32, HomeDebris>> {
        Ok(self.home_scenes(user_id, false).await?.debris)
    }

    /// The planet owner is the defender in combat_reports_readable_by. Restrict
    /// that branch by defender and time (idx_combat_reports_defender_time),
    /// then match the actual planet rather than recycled coordinates. No
    /// participants, report IDs or shared intelligence leave the database.
    pub async fn home_scenes(&self, user_id: &str, with_battles: bool) -> DbResult<HomeScenes> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(HomeScenes::default());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT planet.id, COALESCE(field.metal, 0) AS metal,
                        COALESCE(field.crystal, 0) AS crystal, COALESCE(field.deuterium, 0) AS deuterium,
                        recent.fought_at
                 FROM planets AS planet
                 LEFT JOIN (
                     SELECT report.target_planet_id, report.universe_id,
                            FLOOR(EXTRACT(EPOCH FROM MAX(report.fought_at)))::BIGINT AS fought_at
                     FROM combat_reports AS report
                     JOIN users AS reader ON reader.id = report.defender_id AND reader.universe_id = report.universe_id
                     WHERE $2::BOOLEAN AND report.defender_id = $1 AND report.target_kind = 'planet'
                       AND report.fought_at > NOW() - INTERVAL '6 hours' AND report.fought_at <= NOW()
                     GROUP BY report.target_planet_id, report.universe_id
                 ) AS recent ON recent.target_planet_id = planet.id AND recent.universe_id = planet.universe_id
                 LEFT JOIN debris_fields AS field
                   ON field.universe_id = planet.universe_id AND field.galaxy = planet.galaxy
                  AND field.system = planet.system AND field.position = planet.position
                 WHERE planet.user_id = $1
                   AND (field.metal > 0 OR field.crystal > 0 OR field.deuterium > 0 OR recent.fought_at IS NOT NULL)",
                &[&user_id, &with_battles],
            )
            .await
            .map_err(|error| error.to_string())?;
        let mut scenes = HomeScenes::default();
        for row in rows {
            let id = row.get("id");
            if let Some(at) = row.get("fought_at") {
                scenes.latest_battle_at.insert(id, at);
            }
            let debris = HomeDebris {
                metal: row.get("metal"),
                crystal: row.get("crystal"),
                deuterium: row.get("deuterium"),
            };
            if debris.metal > 0 || debris.crystal > 0 || debris.deuterium > 0 {
                scenes.debris.insert(id, debris);
            }
        }
        Ok(scenes)
    }
}
