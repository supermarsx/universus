//! What a player sees of the map: owners, alliance tags, planets, moons and
//! debris of the own universe (UNI-003, DEB-005). Stocks, units, buildings and
//! activity of others are never read here.

use game_galaxy::GalaxyConfig;
use tokio_postgres::Row;

use crate::{Database, DbResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalaxySummaryRow {
    pub galaxy: i32,
    pub planets: i64,
    pub players: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalaxyMoonRow {
    pub name: String,
    /// For the picture only. Players see its sealed address, not the seed.
    pub visual_seed: i64,
    pub diameter: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalaxyPlanetRow {
    pub name: String,
    /// These two for the picture only, as for moons.
    pub visual_archetype: String,
    pub visual_seed: i64,
    pub owner: String,
    pub player_id: i32,
    pub alliance_tag: Option<String>,
    pub on_vacation: bool,
    /// The planet belongs to the player who asks.
    pub own: bool,
    pub moon: Option<GalaxyMoonRow>,
}

/// A position with something on it. Others are not listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalaxySlotRow {
    pub position: i32,
    pub planet: Option<GalaxyPlanetRow>,
    pub debris_metal: i64,
    pub debris_crystal: i64,
    pub debris_deuterium: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebrisFieldRow {
    pub id: i32,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DebrisFilter {
    pub id: Option<i32>,
    pub galaxy: Option<i32>,
    pub system: Option<i32>,
    pub position: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebrisTotalsRow {
    pub fields: i64,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

pub const MAX_DEBRIS_PAGE: i64 = 200;

impl Database {
    /// The size of the map, from the saved settings.
    pub async fn galaxy_bounds(&self) -> DbResult<GalaxyConfig> {
        let fleet = self
            .balance_settings()
            .await
            .map_err(|error| error.to_string())?
            .fleet;
        Ok(GalaxyConfig {
            max_galaxies: fleet.max_galaxies,
            max_systems: fleet.max_systems,
            max_positions: fleet.max_positions,
        })
    }

    /// One snapshot for all owned sites. Only public map details cross ownership.
    pub async fn galaxy_colonies(&self, universe: i64, player: i32) -> DbResult<serde_json::Value> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client.query_one(
            "WITH mine AS (
                SELECT id, galaxy, system FROM planets WHERE universe_id=$1 AND user_id=$2
             ), sites AS (
                SELECT id AS planet, NULL::INTEGER AS moon FROM mine
                UNION ALL
                SELECT NULL, m.id FROM moons m JOIN mine ON mine.id=m.planet_id
                 WHERE m.user_id=$2 AND m.universe_id=$1 AND m.destroyed_at IS NULL
             ), orders AS (
                SELECT s.*, 'buildings' AS kind, q.building_type AS item, q.status, q.paused_at,
                       q.end_time, q.id, q.is_demolition AS demolition, q.level AS amount
                  FROM sites s JOIN construction_queue q ON q.planet_id=s.planet OR q.moon_id=s.moon
                 WHERE q.status IN ('queued','processing','waiting')
                UNION ALL
                SELECT s.*, 'shipyard', q.unit_type, q.status, q.paused_at, q.end_time, q.id,
                       FALSE, q.quantity-q.delivered_quantity
                  FROM sites s JOIN shipyard_queue q ON q.planet_id=s.planet OR q.moon_id=s.moon
                 WHERE q.status IN ('queued','processing','waiting')
                UNION ALL
                SELECT s.*, 'research', q.research_type, q.status, q.paused_at, q.end_time, q.id,
                       FALSE, q.level
                  FROM sites s JOIN research_queue q ON q.planet_id=s.planet OR s.planet=ANY(q.linked_planet_ids)
                 WHERE q.user_id=$2 AND q.status IN ('queued','processing','waiting')
             )
             SELECT jsonb_build_object(
               'neighbors', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                 'galaxy',p.galaxy,'system',p.system,'position',p.position,'planetName',p.name,
                 'occupant',u.username,'playerId',u.id,'allianceTag',a.tag,'isVacation',u.vacation_mode,
                 'moon',m.name) ORDER BY p.position)
               FROM (SELECT DISTINCT galaxy,system FROM mine) home
               JOIN planets p USING(galaxy,system)
               JOIN users u ON u.id=p.user_id
               LEFT JOIN alliances a ON a.id=u.alliance_id
               LEFT JOIN moons m ON m.planet_id=p.id AND m.destroyed_at IS NULL
               WHERE p.universe_id=$1 AND p.user_id<>$2),'[]'::jsonb),
               'orders', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                 'planet',planet,'moon',moon,'kind',kind,'item',item,'amount',amount,'demolition',demolition,
                 'status',CASE WHEN paused_at IS NOT NULL THEN 'paused' ELSE status END,
                 'ends',extract(epoch FROM end_time)::BIGINT) ORDER BY status='waiting',id)
                FROM orders),'[]'::jsonb))",
            &[&universe, &player],
        ).await.map_err(|error| error.to_string())?;
        Ok(row.get(0))
    }

    pub async fn galaxy_summary(
        &self,
        universe_id: i64,
        max_galaxies: i32,
    ) -> DbResult<Vec<GalaxySummaryRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT number AS galaxy, COUNT(planet.id) AS planets,
                        COUNT(DISTINCT planet.user_id) AS players
                 FROM generate_series(1, $2::INTEGER) AS number
                 LEFT JOIN planets AS planet
                   ON planet.universe_id = $1 AND planet.galaxy = number
                 GROUP BY number
                 ORDER BY number",
                &[&universe_id, &max_galaxies],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .iter()
            .map(|row| GalaxySummaryRow {
                galaxy: row.get("galaxy"),
                planets: row.get("planets"),
                players: row.get("players"),
            })
            .collect())
    }

    /// The positions of one system that hold a planet or debris. The caller
    /// passes the universe of the signed-in player, never one from the request.
    pub async fn galaxy_system(
        &self,
        universe_id: i64,
        viewer_id: i32,
        galaxy: i32,
        system: i32,
    ) -> DbResult<Vec<GalaxySlotRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "WITH here AS (
                     SELECT planet.id, planet.position, planet.name,
                            planet.visual_archetype, planet.visual_seed,
                            planet.user_id = $2 AS own, owner.username AS owner, owner.id AS player_id,
                            owner.vacation_mode, alliance.tag AS alliance_tag
                     FROM planets AS planet
                     JOIN users AS owner ON owner.id = planet.user_id
                     LEFT JOIN alliances AS alliance ON alliance.id = owner.alliance_id
                     WHERE planet.universe_id = $1
                       AND planet.galaxy = $3 AND planet.system = $4
                 ), debris AS (
                     SELECT position, COALESCE(metal, 0) AS metal,
                            COALESCE(crystal, 0) AS crystal, deuterium
                     FROM debris_fields
                     WHERE universe_id = $1 AND galaxy = $3 AND system = $4
                       AND (metal > 0 OR crystal > 0 OR deuterium > 0)
                 )
                 SELECT COALESCE(here.position, debris.position) AS position,
                        here.name, here.owner, here.player_id, here.own, here.vacation_mode,
                        here.alliance_tag, here.visual_archetype, here.visual_seed,
                        COALESCE(moon.visual_seed, moon_visual_seed(moon.id, moon.planet_id))
                            AS moon_seed,
                        moon.name::TEXT AS moon_name, moon.diameter AS moon_diameter,
                        COALESCE(debris.metal, 0) AS debris_metal,
                        COALESCE(debris.crystal, 0) AS debris_crystal,
                        COALESCE(debris.deuterium, 0) AS debris_deuterium
                 FROM here
                 FULL JOIN debris ON debris.position = here.position
                 LEFT JOIN moons AS moon
                   ON moon.universe_id = $1 AND moon.planet_id = here.id
                  AND moon.destroyed_at IS NULL
                 ORDER BY 1",
                &[&universe_id, &viewer_id, &galaxy, &system],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.iter().map(map_slot).collect())
    }

    /// Debris fields of one universe in map order, after the coordinate given.
    pub async fn debris_fields(
        &self,
        universe_id: i64,
        filter: DebrisFilter,
        after: Option<(i32, i32, i32)>,
        limit: i64,
    ) -> DbResult<Vec<DebrisFieldRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let (after_galaxy, after_system, after_position) = after.unwrap_or_default();
        let rows = client
            .query(
                "SELECT id, galaxy, system, position, COALESCE(metal, 0) AS metal,
                        COALESCE(crystal, 0) AS crystal, deuterium
                 FROM debris_fields
                 WHERE universe_id = $1
                   AND (metal > 0 OR crystal > 0 OR deuterium > 0)
                   AND ($2::INTEGER IS NULL OR id = $2)
                   AND ($3::INTEGER IS NULL OR galaxy = $3)
                   AND ($4::INTEGER IS NULL OR system = $4)
                   AND ($5::INTEGER IS NULL OR position = $5)
                   AND (galaxy, system, position) > ($6::INTEGER, $7::INTEGER, $8::INTEGER)
                 ORDER BY galaxy, system, position
                 LIMIT $9",
                &[
                    &universe_id,
                    &filter.id,
                    &filter.galaxy,
                    &filter.system,
                    &filter.position,
                    &after_galaxy,
                    &after_system,
                    &after_position,
                    &limit.clamp(1, MAX_DEBRIS_PAGE),
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .iter()
            .map(|row| DebrisFieldRow {
                id: row.get("id"),
                galaxy: row.get("galaxy"),
                system: row.get("system"),
                position: row.get("position"),
                metal: row.get("metal"),
                crystal: row.get("crystal"),
                deuterium: row.get("deuterium"),
            })
            .collect())
    }

    pub async fn debris_totals(&self, universe_id: i64) -> DbResult<DebrisTotalsRow> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT COUNT(*) AS fields,
                        COALESCE(SUM(metal), 0)::BIGINT AS metal,
                        COALESCE(SUM(crystal), 0)::BIGINT AS crystal,
                        COALESCE(SUM(deuterium), 0)::BIGINT AS deuterium
                 FROM debris_fields
                 WHERE universe_id = $1
                   AND (metal > 0 OR crystal > 0 OR deuterium > 0)",
                &[&universe_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(DebrisTotalsRow {
            fields: row.get("fields"),
            metal: row.get("metal"),
            crystal: row.get("crystal"),
            deuterium: row.get("deuterium"),
        })
    }
}

fn map_slot(row: &Row) -> GalaxySlotRow {
    let planet = row
        .get::<_, Option<String>>("name")
        .map(|name| GalaxyPlanetRow {
            name,
            visual_archetype: row.get("visual_archetype"),
            visual_seed: row.get("visual_seed"),
            owner: row.get("owner"),
            player_id: row.get("player_id"),
            alliance_tag: row.get("alliance_tag"),
            on_vacation: row.get("vacation_mode"),
            own: row.get("own"),
            moon: row
                .get::<_, Option<String>>("moon_name")
                .map(|name| GalaxyMoonRow {
                    name,
                    visual_seed: row.get("moon_seed"),
                    diameter: row.get("moon_diameter"),
                }),
        });
    GalaxySlotRow {
        position: row.get("position"),
        planet,
        debris_metal: row.get("debris_metal"),
        debris_crystal: row.get("debris_crystal"),
        debris_deuterium: row.get("debris_deuterium"),
    }
}
