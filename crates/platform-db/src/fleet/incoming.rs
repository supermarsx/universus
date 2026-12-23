//! Hostile fleets on their way to a player, as the target may see them (FLT-021):
//! origin, target and arrival, but no ships, cargo, mission or sender.

use std::collections::BTreeMap;

use super::types::parse_optional_i32;
use crate::{Database, DbResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetPlace {
    /// `planet` or `moon`.
    pub kind: String,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
}

/// One attack: a single fleet, or all fleets of a joint attack that are still on
/// their way, which arrive together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingAttack {
    pub target: FleetPlace,
    /// `false` if the reader's ships only hold there.
    pub own_target: bool,
    pub arrives_at_unix: i64,
    /// Number and origin of each fleet, the first one sent first.
    pub fleets: Vec<(i32, FleetPlace)>,
}

impl Database {
    /// Attacks and moon destruction missions on their way to the planets and moons
    /// of this player, and to those where the player's ships hold for an ally.
    /// Spies are left out (ESP-005).
    pub async fn incoming_attacks_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
    ) -> DbResult<Vec<IncomingAttack>> {
        let Some(user_id) = parse_optional_i32(user_id) else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        // The function decides; the places before it only keep the search short.
        let rows = client
            .query(
                "SELECT fleet.id, fleet.acs_group_id, planet.user_id = $1 AS own_target,
                        fleet.target_kind, fleet.target_galaxy, fleet.target_system,
                        fleet.target_position, fleet.origin_kind, fleet.origin_galaxy,
                        fleet.origin_system, fleet.origin_position,
                        EXTRACT(EPOCH FROM fleet.arrives_at)::BIGINT AS arrives_at
                 FROM fleets AS fleet
                 JOIN planets AS planet
                   ON planet.id = fleet.target_planet_id AND planet.universe_id = $2
                 WHERE fleet.universe_id = $2 AND fleet.status = 'outbound'
                   AND fleet.mission_type IN ('attack', 'acs_attack', 'acs_join', 'destroy')
                   AND fleet.target_planet_id IN (
                       SELECT id FROM planets WHERE user_id = $1 AND universe_id = $2
                       UNION
                       SELECT target_planet_id FROM fleets
                       WHERE user_id = $1 AND universe_id = $2 AND status = 'holding')
                   AND $1 IN (SELECT hostile_fleet_watchers(fleet.id))
                 ORDER BY fleet.arrives_at, fleet.id",
                &[&user_id, &universe_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let mut attacks = Vec::<IncomingAttack>::new();
        let mut groups = BTreeMap::new();
        for row in &rows {
            let fleet = (
                row.get("id"),
                FleetPlace {
                    kind: row.get("origin_kind"),
                    galaxy: row.get("origin_galaxy"),
                    system: row.get("origin_system"),
                    position: row.get("origin_position"),
                },
            );
            let group = row.get::<_, Option<i32>>("acs_group_id");
            if let Some(known) = group.and_then(|group| groups.get(&group)) {
                let attack: &mut IncomingAttack = &mut attacks[*known];
                attack.fleets.push(fleet);
                continue;
            }
            if let Some(group) = group {
                groups.insert(group, attacks.len());
            }
            attacks.push(IncomingAttack {
                target: FleetPlace {
                    kind: row.get("target_kind"),
                    galaxy: row.get("target_galaxy"),
                    system: row.get("target_system"),
                    position: row.get("target_position"),
                },
                own_target: row.get("own_target"),
                arrives_at_unix: row.get("arrives_at"),
                fleets: vec![fleet],
            });
        }
        Ok(attacks)
    }
}
