//! Destroying a moon ("RIP"), as far as it can be known before the battle.
//!
//! The attempt itself is part of a fleet mission: `fleet::combat` resolves it
//! and `fleet::moon_hooks` ends the moon.

use game_moon::mechanics::{deathstar_loss_percent, destroy_chance_percent};

use crate::config::load_balance_for_user;
use crate::{Database, DbResult};

/// What a destroy mission would face, before the battle (MOO-045).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoonDestructionOdds {
    pub diameter: i32,
    pub destroy_chance_percent: f64,
    /// For each deathstar, if the moon survives.
    pub deathstar_loss_percent: f64,
}

impl Database {
    /// The chance and the risk of a destroy mission at a moon in the player's
    /// universe. Only the diameter counts, which the map shows.
    pub async fn moon_destruction_odds(
        &self,
        viewer_id: &str,
        (galaxy, system, position): (i32, i32, i32),
        deathstars: i64,
    ) -> DbResult<Option<MoonDestructionOdds>> {
        let Ok(viewer_id) = viewer_id.parse::<i32>() else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rules = load_balance_for_user(&**client, viewer_id)
            .await
            .map_err(|error| error.to_string())?
            .moon;
        let row = client
            .query_opt(
                "SELECT moon.diameter
                 FROM moons AS moon
                 JOIN users AS viewer
                   ON viewer.id = $1 AND viewer.universe_id = moon.universe_id
                 JOIN planets AS planet ON planet.id = moon.planet_id
                 WHERE planet.galaxy = $2 AND planet.system = $3 AND planet.position = $4
                   AND moon.destroyed_at IS NULL",
                &[&viewer_id, &galaxy, &system, &position],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| {
            let diameter = row.get("diameter");
            MoonDestructionOdds {
                diameter,
                destroy_chance_percent: destroy_chance_percent(deathstars, diameter, &rules),
                deathstar_loss_percent: deathstar_loss_percent(diameter, &rules),
            }
        }))
    }
}
