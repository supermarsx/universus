//! Moons: what their owner sees, what others see, and what their two special
//! buildings do.
//!
//! Moons are created and destroyed by fleet missions, in the transaction of the
//! battle (`fleet::combat`). Their orders are in `gameplay`, with those of
//! planets. A destroyed moon keeps its row for the reports that refer to it, and
//! no statement here finds it.

use std::collections::BTreeMap;

use game_economy::{Location, Unit, UnitClass};
use game_moon::mechanics::{
    gate_wait_seconds, moon_fields, scan_wait_seconds, Gate, MoonFields, MoonRules,
};
use tokio_postgres::{GenericClient, Row};

use crate::config::load_balance_for_user;
use crate::{
    describe_db_error, moon_buildings, Database, DbResult, FleetWriteError, GameplayWriteError,
};

mod jump_gate;
mod phalanx;

pub use jump_gate::*;
pub use phalanx::*;

/// A moon as its owner sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct MoonRow {
    pub id: i32,
    pub planet_id: i32,
    pub user_id: i32,
    pub universe_id: i64,
    pub name: String,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    pub diameter: i32,
    pub fields: MoonFields,
    /// What the moon looks like.
    pub visual_seed: i64,
    /// What its planet is, which can be seen from it.
    pub planet_archetype: String,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    /// By the key of the building, not the column.
    pub buildings: BTreeMap<String, i32>,
    /// Satellites included.
    pub ships: BTreeMap<String, i64>,
    pub defences: BTreeMap<String, i64>,
    /// 0 if ready; `None` without a phalanx.
    pub scan_ready_in_seconds: Option<i64>,
    /// 0 if ready; `None` without a gate.
    pub jump_ready_in_seconds: Option<i64>,
}

/// A moon as everyone in its universe sees it, as on the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicMoonRow {
    pub id: i32,
    pub name: String,
    pub owner: String,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    pub diameter: i32,
    pub visual_seed: i64,
}

/// Why a scan or a jump was refused. Nothing has been charged or moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoonActionError {
    NotFound,
    Invalid(String),
    /// Not possible in the present state.
    Conflict(String),
    Waiting {
        reason: String,
        seconds: i64,
    },
    Database(String),
}

impl From<GameplayWriteError> for MoonActionError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::NotFound => Self::NotFound,
            error => Self::Database(format!("{error:?}")),
        }
    }
}

impl From<FleetWriteError> for MoonActionError {
    fn from(error: FleetWriteError) -> Self {
        Self::Database(error.to_string())
    }
}

fn db_error(error: tokio_postgres::Error) -> MoonActionError {
    MoonActionError::Database(describe_db_error(&error))
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum MoonFilter {
    All,
    Moon(i32),
    Planet(i32),
}

/// Standing moons of one player.
pub(crate) async fn read_moons<C: GenericClient + Sync>(
    client: &C,
    user_id: i32,
    filter: MoonFilter,
    rules: &MoonRules,
) -> Result<Vec<MoonRow>, tokio_postgres::Error> {
    let columns = moon_buildings()
        .filter_map(|building| building.column(Location::Moon))
        .map(|column| format!("COALESCE(moon.{column}, 0) AS {column}"))
        .chain(stored_units().map(|unit| format!("COALESCE(moon.{unit}, 0)::BIGINT AS {unit}")))
        .collect::<Vec<_>>()
        .join(", ");
    let (moon_id, planet_id) = match filter {
        MoonFilter::All => (None, None),
        MoonFilter::Moon(id) => (Some(id), None),
        MoonFilter::Planet(id) => (None, Some(id)),
    };
    let rows = client
        .query(
            &format!(
                "SELECT moon.id, moon.planet_id, moon.user_id, moon.universe_id, moon.name,
                        planet.galaxy, planet.system, planet.position, moon.diameter,
                        COALESCE(moon.visual_seed, moon_visual_seed(moon.id, moon.planet_id))
                            AS visual_seed,
                        planet.visual_archetype AS planet_archetype,
                        moon.metal, moon.crystal, moon.deuterium,
                        FLOOR(EXTRACT(EPOCH FROM
                            clock_timestamp() AT TIME ZONE 'UTC' - moon.last_scan_time))::BIGINT
                          AS scan_age,
                        FLOOR(EXTRACT(EPOCH FROM
                            clock_timestamp() AT TIME ZONE 'UTC' - moon.last_jump_time))::BIGINT
                          AS jump_age,
                        {columns}
                 FROM moons AS moon
                 JOIN planets AS planet ON planet.id = moon.planet_id
                 WHERE moon.user_id = $1 AND moon.destroyed_at IS NULL
                   AND ($2::INTEGER IS NULL OR moon.id = $2)
                   AND ($3::INTEGER IS NULL OR moon.planet_id = $3)
                 ORDER BY planet.galaxy, planet.system, planet.position, moon.id"
            ),
            &[&user_id, &moon_id, &planet_id],
        )
        .await?;
    Ok(rows.iter().map(|row| map_moon(row, rules)).collect())
}

/// Units a moon has a column for.
fn stored_units() -> impl Iterator<Item = Unit> {
    Unit::ALL
        .iter()
        .copied()
        .filter(|unit| unit.class() != UnitClass::Missile && *unit != Unit::Excavator)
}

fn map_moon(row: &Row, rules: &MoonRules) -> MoonRow {
    let buildings = moon_buildings()
        .filter_map(|building| {
            let column = building.column(Location::Moon)?;
            Some((building.key().to_string(), row.get::<_, i32>(column)))
        })
        .collect::<BTreeMap<_, _>>();
    let units = |class: UnitClass| {
        stored_units()
            .filter(|unit| unit.class() == class)
            .map(|unit| (unit.key().to_string(), row.get(unit.key())))
            .collect()
    };
    let level = |key: &str| buildings.get(key).copied().unwrap_or_default();
    let id = row.get::<_, i32>("id");
    let user_id = row.get::<_, i32>("user_id");
    let gate = Gate {
        moon_id: i64::from(id),
        owner_id: i64::from(user_id),
        level: level("jump_gate"),
        last_used_at: last_use(row.get("jump_age")),
    };
    let used = buildings.values().sum();
    MoonRow {
        id,
        planet_id: row.get("planet_id"),
        user_id,
        universe_id: row.get("universe_id"),
        name: row.get("name"),
        galaxy: row.get("galaxy"),
        system: row.get("system"),
        position: row.get("position"),
        diameter: row.get("diameter"),
        fields: moon_fields(level("lunar_base"), used, rules),
        visual_seed: row.get("visual_seed"),
        planet_archetype: row.get("planet_archetype"),
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        ships: units(UnitClass::Ship),
        defences: units(UnitClass::Defence),
        scan_ready_in_seconds: (level("sensor_phalanx") > 0)
            .then(|| scan_wait_seconds(last_use(row.get("scan_age")), 0, rules)),
        jump_ready_in_seconds: (gate.level > 0).then(|| gate_wait_seconds(&gate, 0, rules)),
        buildings,
    }
}

/// The time of the last use for the rules, on a clock that shows 0 now. An age
/// is used, not two rounded times, so that a wait is never cut short.
fn last_use(age: Option<i64>) -> Option<i64> {
    age.map(|age| -age.max(0))
}

impl Database {
    /// All moons of the player.
    pub async fn moons_for_user(&self, user_id: &str) -> DbResult<Vec<MoonRow>> {
        self.own_moons(user_id, MoonFilter::All).await
    }

    /// `None` for a moon that is destroyed or belongs to someone else.
    pub async fn moon_for_user(&self, user_id: &str, moon_id: i32) -> DbResult<Option<MoonRow>> {
        self.own_moons(user_id, MoonFilter::Moon(moon_id))
            .await
            .map(|mut moons| moons.pop())
    }

    /// The moon of one of the player's planets.
    pub async fn moon_of_planet_for_user(
        &self,
        user_id: &str,
        planet_id: i32,
    ) -> DbResult<Option<MoonRow>> {
        self.own_moons(user_id, MoonFilter::Planet(planet_id))
            .await
            .map(|mut moons| moons.pop())
    }

    async fn own_moons(&self, user_id: &str, filter: MoonFilter) -> DbResult<Vec<MoonRow>> {
        let Ok(user_id) = user_id.parse::<i32>() else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rules = load_balance_for_user(&**client, user_id)
            .await
            .map_err(|error| error.to_string())?
            .moon;
        read_moons(&**client, user_id, filter, &rules)
            .await
            .map_err(|error| error.to_string())
    }

    /// What the map shows of any moon in the player's universe.
    pub async fn public_moon(
        &self,
        viewer_id: &str,
        moon_id: i32,
    ) -> DbResult<Option<PublicMoonRow>> {
        let Ok(viewer_id) = viewer_id.parse::<i32>() else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                "SELECT moon.id, moon.name, owner.username AS owner, planet.galaxy,
                        planet.system, planet.position, moon.diameter,
                        COALESCE(moon.visual_seed, moon_visual_seed(moon.id, moon.planet_id))
                            AS visual_seed
                 FROM moons AS moon
                 JOIN users AS viewer
                   ON viewer.id = $1 AND viewer.universe_id = moon.universe_id
                 JOIN planets AS planet ON planet.id = moon.planet_id
                 JOIN users AS owner ON owner.id = moon.user_id
                 WHERE moon.id = $2 AND moon.destroyed_at IS NULL",
                &[&viewer_id, &moon_id],
            )
            .await
            .map(|row| {
                row.map(|row| PublicMoonRow {
                    id: row.get("id"),
                    name: row.get("name"),
                    owner: row.get("owner"),
                    galaxy: row.get("galaxy"),
                    system: row.get("system"),
                    position: row.get("position"),
                    diameter: row.get("diameter"),
                    visual_seed: row.get("visual_seed"),
                })
            })
            .map_err(|error| error.to_string())
    }
}
