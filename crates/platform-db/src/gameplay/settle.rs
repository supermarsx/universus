//! Planet reads and resource accrual.

use tokio_postgres::Transaction;

use super::buildings::building_columns;
use super::shipyard::ship_columns;
use super::types::{
    map_write_db_error, parse_id, parse_optional_id, GameplayPlanetRow,
    GameplayResourceProjectionRow, GameplayResourcesRow, GameplayWriteError,
};
use crate::{Database, DbResult};

impl Database {
    pub async fn gameplay_universe_speed(&self, universe_id: i64) -> DbResult<Option<i32>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt("SELECT speed FROM universes WHERE id = $1", &[&universe_id])
            .await
            .map(|row| row.map(|row| row.get::<_, i32>("speed")))
            .map_err(|error| error.to_string())
    }

    pub async fn gameplay_account_resources(
        &self,
        user_id: &str,
    ) -> DbResult<Option<GameplayResourcesRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(None);
        };
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        if !materialize_owned_planets(&transaction, user_id)
            .await
            .map_err(read_materialization_error)?
        {
            return Ok(None);
        }
        let row = transaction
            .query_opt(
                "SELECT COALESCE(SUM(p.metal), 0)::BIGINT AS metal,
                        COALESCE(SUM(p.crystal), 0)::BIGINT AS crystal,
                        COALESCE(SUM(p.deuterium), 0)::BIGINT AS deuterium,
                        COALESCE(SUM(p.energy), 0)::BIGINT AS energy,
                        COALESCE(u.dark_matter, 0)::BIGINT AS dark_matter
                 FROM users u
                 LEFT JOIN planets p ON p.user_id = u.id
                 WHERE u.id = $1
                 GROUP BY u.id, u.dark_matter",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let resources = row.map(|row| GameplayResourcesRow {
            metal: row.get("metal"),
            crystal: row.get("crystal"),
            deuterium: row.get("deuterium"),
            energy: row.get("energy"),
            dark_matter: row.get("dark_matter"),
        });
        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
        Ok(resources)
    }

    pub async fn gameplay_planets_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayPlanetRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(Vec::new());
        };
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        if !materialize_owned_planets(&transaction, user_id)
            .await
            .map_err(read_materialization_error)?
        {
            return Ok(Vec::new());
        }
        let rows = transaction
            .query(
                &format!("{} WHERE user_id = $1 ORDER BY id", planet_select_sql()),
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let planets = rows.iter().map(map_planet_row).collect();
        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
        Ok(planets)
    }

    pub async fn gameplay_planet_for_user(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> DbResult<Option<GameplayPlanetRow>> {
        let (Some(user_id), Some(planet_id)) =
            (parse_optional_id(user_id), parse_optional_id(planet_id))
        else {
            return Ok(None);
        };
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        match lock_planet(&transaction, user_id, planet_id, None).await {
            Ok(_) => {}
            Err(GameplayWriteError::NotFound) => return Ok(None),
            Err(error) => return Err(read_materialization_error(error)),
        }
        let row = transaction
            .query_opt(
                &format!("{} WHERE user_id = $1 AND id = $2", planet_select_sql()),
                &[&user_id, &planet_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let planet = row.as_ref().map(map_planet_row);
        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
        Ok(planet)
    }

    /// Materialize an owned planet and return the same production/energy
    /// vector used for persistence. This prevents API projections from
    /// drifting away from affordability state or hiding fusion fuel burn.
    pub async fn gameplay_resource_projection_for_user(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> DbResult<Option<GameplayResourceProjectionRow>> {
        let (Some(user_id), Some(planet_id)) =
            (parse_optional_id(user_id), parse_optional_id(planet_id))
        else {
            return Ok(None);
        };
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        let materialized = match materialize_planet(&transaction, user_id, planet_id, None).await {
            Ok((_, materialized)) => materialized,
            Err(GameplayWriteError::NotFound) => return Ok(None),
            Err(error) => return Err(read_materialization_error(error)),
        };
        let projection = resource_projection_row(materialized)?;
        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
        Ok(Some(projection))
    }

    pub async fn gameplay_rename_planet(
        &self,
        user_id: &str,
        planet_id: &str,
        new_name: &str,
    ) -> Result<(String, String), GameplayWriteError> {
        let user_id = parse_id(user_id)?;
        let planet_id = parse_id(planet_id)?;
        let new_name = new_name.trim();
        if new_name.is_empty() || new_name.chars().count() > 100 {
            return Err(GameplayWriteError::Invalid(
                "planet name must contain 1-100 characters".to_string(),
            ));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let row = client
            .query_opt(
                "WITH existing AS (
                    SELECT id, name FROM planets
                    WHERE id = $1 AND user_id = $2
                    FOR UPDATE
                 ), updated AS (
                    UPDATE planets p SET name = $3
                    FROM existing e WHERE p.id = e.id
                    RETURNING e.name AS old_name, p.name AS new_name
                 )
                 SELECT old_name, new_name FROM updated",
                &[&planet_id, &user_id, &new_name],
            )
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?
            .ok_or(GameplayWriteError::NotFound)?;
        Ok((row.get("old_name"), row.get("new_name")))
    }
}

#[derive(Debug)]
pub(crate) struct LockedPlanet {
    pub(crate) metal: i64,
    pub(crate) crystal: i64,
    pub(crate) deuterium: i64,
    pub(crate) energy: i64,
    pub(crate) current_level: Option<i32>,
}

#[derive(Debug, Clone, Copy)]
struct ResourceAccrualSnapshot {
    elapsed_seconds: i64,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    metal_remainder: f64,
    crystal_remainder: f64,
    deuterium_remainder: f64,
    metal_mine: i32,
    crystal_mine: i32,
    deuterium_synthesizer: i32,
    solar_plant: i32,
    fusion_reactor: i32,
    metal_storage: i32,
    crystal_storage: i32,
    deuterium_tank: i32,
    solar_satellites: i64,
    max_temperature: i32,
    energy_technology: i32,
    universe_speed: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MaterializedAmount {
    pub(crate) units: i64,
    pub(crate) remainder: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ResourceMaterialization {
    pub(crate) metal: MaterializedAmount,
    pub(crate) crystal: MaterializedAmount,
    pub(crate) deuterium: MaterializedAmount,
    pub(crate) energy: i64,
    pub(crate) fusion_hours: f64,
    pub(crate) solar_only_hours: f64,
    pub(crate) production_factor: f64,
    pub(crate) metal_per_hour: f64,
    pub(crate) crystal_per_hour: f64,
    pub(crate) deuterium_per_hour: f64,
    pub(crate) deuterium_gross_per_hour: f64,
    pub(crate) fusion_fuel_per_hour: f64,
    pub(crate) energy_supply: f64,
    pub(crate) energy_demand: f64,
    pub(crate) fusion_online: bool,
    pub(crate) metal_storage: i64,
    pub(crate) crystal_storage: i64,
    pub(crate) deuterium_storage: i64,
}

fn calculate_resource_materialization(
    snapshot: ResourceAccrualSnapshot,
) -> Result<ResourceMaterialization, String> {
    if snapshot.elapsed_seconds < 0 {
        return Err("resource accrual elapsed time cannot be negative".to_string());
    }
    if snapshot.universe_speed <= 0 {
        return Err("resource accrual universe speed must be positive".to_string());
    }
    for (name, remainder) in [
        ("metal", snapshot.metal_remainder),
        ("crystal", snapshot.crystal_remainder),
        ("deuterium", snapshot.deuterium_remainder),
    ] {
        if !remainder.is_finite() || !(0.0..1.0).contains(&remainder) {
            return Err(format!("invalid {name} resource remainder"));
        }
    }

    let elapsed_hours = snapshot.elapsed_seconds as f64 / 3600.0;
    let metal_start = exact_resource(snapshot.metal, snapshot.metal_remainder)?;
    let crystal_start = exact_resource(snapshot.crystal, snapshot.crystal_remainder)?;
    let deuterium_start = exact_resource(snapshot.deuterium, snapshot.deuterium_remainder)?;

    let metal_rate = finite_nonnegative(
        "metal production",
        game_economy::metal_production(snapshot.metal_mine, snapshot.universe_speed),
    )?;
    let crystal_rate = finite_nonnegative(
        "crystal production",
        game_economy::crystal_production(snapshot.crystal_mine, snapshot.universe_speed),
    )?;
    let deuterium_rate = finite_nonnegative(
        "deuterium production",
        game_economy::deuterium_production(
            snapshot.deuterium_synthesizer,
            snapshot.max_temperature,
            snapshot.universe_speed,
        )
        .max(0.0),
    )?;

    let solar_energy = finite_nonnegative(
        "solar energy",
        (game_economy::solar_plant_energy(snapshot.solar_plant)
            + game_economy::solar_satellite_energy_for_count(
                snapshot.solar_satellites,
                snapshot.max_temperature,
            ))
        .max(0.0),
    )?;
    let fusion_energy = finite_nonnegative(
        "fusion energy",
        game_economy::fusion_reactor_energy(snapshot.fusion_reactor, snapshot.energy_technology),
    )?;
    let fusion_fuel_rate = finite_nonnegative(
        "fusion deuterium consumption",
        game_economy::fusion_reactor_deuterium_consumption(snapshot.fusion_reactor),
    )?;
    let energy_demand = finite_nonnegative(
        "mine energy demand",
        game_economy::metal_mine_energy_consumption(snapshot.metal_mine)
            + game_economy::crystal_mine_energy_consumption(snapshot.crystal_mine)
            + game_economy::deuterium_synthesizer_energy_consumption(
                snapshot.deuterium_synthesizer,
            ),
    )?;
    let solar_factor = production_factor(solar_energy, energy_demand);
    let fusion_factor = production_factor(solar_energy + fusion_energy, energy_demand);

    // Fusion is intentionally piecewise. It runs at full configured output
    // only while a positive stockpile exists. If its net burn drains the
    // stock mid-interval, all remaining production is recalculated with the
    // reactor offline; no negative fuel or post-depletion fusion output is
    // possible. A synthesizer that starts with zero fuel can create stock for
    // the next materialization but cannot bootstrap a reactor retroactively.
    let fusion_net_deuterium_rate = deuterium_rate * fusion_factor - fusion_fuel_rate;
    let fusion_hours = if elapsed_hours > 0.0
        && deuterium_start > 0.0
        && fusion_energy > 0.0
        && fusion_fuel_rate > 0.0
    {
        if fusion_net_deuterium_rate < 0.0 {
            elapsed_hours.min(deuterium_start / -fusion_net_deuterium_rate)
        } else {
            elapsed_hours
        }
    } else {
        0.0
    };
    let solar_only_hours = (elapsed_hours - fusion_hours).max(0.0);

    let metal_storage = game_economy::storage_capacity(snapshot.metal_storage);
    let crystal_storage = game_economy::storage_capacity(snapshot.crystal_storage);
    let deuterium_storage = game_economy::storage_capacity(snapshot.deuterium_tank);

    let weighted_production_hours = fusion_factor * fusion_hours + solar_factor * solar_only_hours;
    let metal = apply_capped_delta(
        metal_start,
        metal_rate * weighted_production_hours,
        metal_storage,
    )?;
    let crystal = apply_capped_delta(
        crystal_start,
        crystal_rate * weighted_production_hours,
        crystal_storage,
    )?;

    let after_fusion = apply_capped_delta(
        deuterium_start,
        fusion_net_deuterium_rate * fusion_hours,
        deuterium_storage,
    )?;
    let deuterium = apply_capped_delta(
        after_fusion,
        deuterium_rate * solar_factor * solar_only_hours,
        deuterium_storage,
    )?;

    // Energy is a current capacity snapshot rather than a stored resource.
    // Once the interval has materialized, any positive final fuel stock can
    // power the reactor for the next instant; an empty stock cannot.
    let fusion_online = fusion_energy > 0.0 && fusion_fuel_rate > 0.0 && deuterium > 0.0;
    let current_supply = solar_energy + if fusion_online { fusion_energy } else { 0.0 };
    let current_factor = production_factor(current_supply, energy_demand);
    let available_energy = split_resource((current_supply - energy_demand).max(0.0))?.units;
    let current_fuel_rate = if fusion_online { fusion_fuel_rate } else { 0.0 };

    Ok(ResourceMaterialization {
        metal: split_resource(metal)?,
        crystal: split_resource(crystal)?,
        deuterium: split_resource(deuterium)?,
        energy: available_energy,
        fusion_hours,
        solar_only_hours,
        production_factor: current_factor,
        metal_per_hour: metal_rate * current_factor,
        crystal_per_hour: crystal_rate * current_factor,
        deuterium_per_hour: deuterium_rate * current_factor - current_fuel_rate,
        deuterium_gross_per_hour: deuterium_rate * current_factor,
        fusion_fuel_per_hour: current_fuel_rate,
        energy_supply: current_supply,
        energy_demand,
        fusion_online,
        metal_storage,
        crystal_storage,
        deuterium_storage,
    })
}

fn exact_resource(units: i64, remainder: f64) -> Result<f64, String> {
    if units < 0 {
        return Err("resource stock cannot be negative".to_string());
    }
    let exact = units as f64 + remainder;
    finite_nonnegative("resource stock", exact)
}

fn finite_nonnegative(name: &str, value: f64) -> Result<f64, String> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(format!("{name} is not finite and non-negative"))
    }
}

fn production_factor(supply: f64, demand: f64) -> f64 {
    if demand <= 0.0 {
        1.0
    } else {
        (supply / demand).clamp(0.0, 1.0)
    }
}

fn apply_capped_delta(current: f64, delta: f64, cap: i64) -> Result<f64, String> {
    if !current.is_finite() || !delta.is_finite() || current < 0.0 {
        return Err("resource accrual produced an invalid value".to_string());
    }
    let next = if delta >= 0.0 {
        // Never destroy a legacy/admin-granted over-cap stockpile. Capacity
        // only limits new production.
        if cap > 0 && current >= cap as f64 {
            current
        } else {
            let produced = current + delta;
            if cap > 0 {
                produced.min(cap as f64)
            } else {
                produced
            }
        }
    } else {
        (current + delta).max(0.0)
    };
    finite_nonnegative("materialized resource stock", next)
}

fn split_resource(value: f64) -> Result<MaterializedAmount, String> {
    let value = finite_nonnegative("materialized resource stock", value)?;
    if value >= i64::MAX as f64 {
        return Ok(MaterializedAmount {
            units: i64::MAX,
            remainder: 0.0,
        });
    }
    let units = value.floor() as i64;
    let mut remainder = value - units as f64;
    if remainder < 0.0 || !remainder.is_finite() {
        return Err("materialized resource remainder is invalid".to_string());
    }
    // Floating-point arithmetic can land microscopically above the constraint
    // boundary. Carry it into the integer component before persistence.
    if remainder >= 1.0 {
        return units
            .checked_add(1)
            .map(|units| MaterializedAmount {
                units,
                remainder: 0.0,
            })
            .ok_or_else(|| "materialized resource stock overflowed".to_string());
    }
    if remainder < f64::EPSILON {
        remainder = 0.0;
    }
    Ok(MaterializedAmount { units, remainder })
}

fn finite_floor_to_i64(value: f64) -> Result<i64, String> {
    if !value.is_finite() {
        return Err("gameplay projection is not finite".to_string());
    }
    if value >= i64::MAX as f64 {
        Ok(i64::MAX)
    } else if value <= i64::MIN as f64 {
        Ok(i64::MIN)
    } else {
        Ok(value.floor() as i64)
    }
}

fn resource_projection_row(
    materialized: ResourceMaterialization,
) -> Result<GameplayResourceProjectionRow, String> {
    Ok(GameplayResourceProjectionRow {
        metal_per_hour: finite_floor_to_i64(materialized.metal_per_hour)?,
        crystal_per_hour: finite_floor_to_i64(materialized.crystal_per_hour)?,
        deuterium_per_hour: finite_floor_to_i64(materialized.deuterium_per_hour)?,
        deuterium_gross_per_hour: finite_floor_to_i64(materialized.deuterium_gross_per_hour)?,
        fusion_fuel_per_hour: finite_floor_to_i64(materialized.fusion_fuel_per_hour)?,
        metal_storage: materialized.metal_storage,
        crystal_storage: materialized.crystal_storage,
        deuterium_storage: materialized.deuterium_storage,
        energy_supply: finite_floor_to_i64(materialized.energy_supply)?,
        energy_demand: finite_floor_to_i64(materialized.energy_demand)?,
        energy_net: finite_floor_to_i64(materialized.energy_supply - materialized.energy_demand)?,
        production_factor: materialized.production_factor,
        fusion_online: materialized.fusion_online,
    })
}

pub(crate) async fn materialize_planet(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
    level_column: Option<&str>,
) -> Result<(LockedPlanet, ResourceMaterialization), GameplayWriteError> {
    let level = level_column
        .map(|column| format!("COALESCE(p.{column}, 0) AS current_level,"))
        .unwrap_or_default();
    let row = transaction
        .query_opt(
            &format!(
                "SELECT {level}
                        COALESCE(p.metal, 0)::BIGINT AS metal,
                        COALESCE(p.crystal, 0)::BIGINT AS crystal,
                        COALESCE(p.deuterium, 0)::BIGINT AS deuterium,
                        COALESCE(p.metal_production_remainder, 0)::DOUBLE PRECISION
                            AS metal_remainder,
                        COALESCE(p.crystal_production_remainder, 0)::DOUBLE PRECISION
                            AS crystal_remainder,
                        COALESCE(p.deuterium_production_remainder, 0)::DOUBLE PRECISION
                            AS deuterium_remainder,
                        COALESCE(p.metal_mine, 0) AS metal_mine,
                        COALESCE(p.crystal_mine, 0) AS crystal_mine,
                        COALESCE(p.deuterium_synthesizer, 0) AS deuterium_synthesizer,
                        COALESCE(p.solar_plant, 0) AS solar_plant,
                        COALESCE(p.fusion_reactor, 0) AS fusion_reactor,
                        COALESCE(p.metal_storage, 0) AS metal_storage,
                        COALESCE(p.crystal_storage, 0) AS crystal_storage,
                        COALESCE(p.deuterium_tank, 0) AS deuterium_tank,
                        COALESCE(p.solar_satellite, 0)::BIGINT AS solar_satellites,
                        COALESCE(p.temperature, 20) AS max_temperature,
                        COALESCE(r.energy_technology, 0) AS energy_technology,
                        u.speed AS universe_speed,
                        GREATEST(
                            0,
                            FLOOR(EXTRACT(EPOCH FROM (
                                clock_timestamp()
                                - COALESCE(
                                    p.last_resource_update,
                                    clock_timestamp()
                                )
                            )))
                        )::BIGINT AS elapsed_seconds
                 FROM planets p
                 JOIN universes u ON u.id = p.universe_id
                 LEFT JOIN research r ON r.user_id = p.user_id
                 WHERE p.id = $1 AND p.user_id = $2
                 FOR UPDATE OF p"
            ),
            &[&planet_id, &user_id],
        )
        .await
        .map_err(map_write_db_error)?
        .ok_or(GameplayWriteError::NotFound)?;
    let current_level = level_column.map(|_| row.get::<_, i32>("current_level"));
    let elapsed_seconds = row.get::<_, i64>("elapsed_seconds");
    let materialized = calculate_resource_materialization(ResourceAccrualSnapshot {
        elapsed_seconds,
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        metal_remainder: row.get("metal_remainder"),
        crystal_remainder: row.get("crystal_remainder"),
        deuterium_remainder: row.get("deuterium_remainder"),
        metal_mine: row.get("metal_mine"),
        crystal_mine: row.get("crystal_mine"),
        deuterium_synthesizer: row.get("deuterium_synthesizer"),
        solar_plant: row.get("solar_plant"),
        fusion_reactor: row.get("fusion_reactor"),
        metal_storage: row.get("metal_storage"),
        crystal_storage: row.get("crystal_storage"),
        deuterium_tank: row.get("deuterium_tank"),
        solar_satellites: row.get("solar_satellites"),
        max_temperature: row.get("max_temperature"),
        energy_technology: row.get("energy_technology"),
        universe_speed: row.get("universe_speed"),
    })
    .map_err(GameplayWriteError::Database)?;

    transaction
        .execute(
            "UPDATE planets
             SET metal = $2,
                 crystal = $3,
                 deuterium = $4,
                 metal_production_remainder = $5,
                 crystal_production_remainder = $6,
                 deuterium_production_remainder = $7,
                 energy = $8,
                 last_resource_update = CASE
                     WHEN $9::BIGINT > 0 THEN
                         last_resource_update
                         + ($9::DOUBLE PRECISION * INTERVAL '1 second')
                     ELSE last_resource_update
                 END
             WHERE id = $1",
            &[
                &planet_id,
                &materialized.metal.units,
                &materialized.crystal.units,
                &materialized.deuterium.units,
                &materialized.metal.remainder,
                &materialized.crystal.remainder,
                &materialized.deuterium.remainder,
                &materialized.energy,
                &elapsed_seconds,
            ],
        )
        .await
        .map_err(map_write_db_error)?;

    Ok((
        LockedPlanet {
            metal: materialized.metal.units,
            crystal: materialized.crystal.units,
            deuterium: materialized.deuterium.units,
            energy: materialized.energy,
            current_level,
        },
        materialized,
    ))
}

pub(crate) async fn lock_planet(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
    level_column: Option<&str>,
) -> Result<LockedPlanet, GameplayWriteError> {
    materialize_planet(transaction, user_id, planet_id, level_column)
        .await
        .map(|(planet, _)| planet)
}

async fn materialize_owned_planets(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<bool, GameplayWriteError> {
    let owner = transaction
        .query_opt(
            "SELECT id FROM users WHERE id = $1 FOR KEY SHARE",
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    if owner.is_none() {
        return Ok(false);
    }
    let planet_ids = transaction
        .query(
            "SELECT id FROM planets WHERE user_id = $1 ORDER BY id",
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    for row in planet_ids {
        let planet_id = row.get::<_, i32>("id");
        lock_planet(transaction, user_id, planet_id, None).await?;
    }
    Ok(true)
}

pub(crate) fn read_materialization_error(error: GameplayWriteError) -> String {
    match error {
        GameplayWriteError::Database(message) | GameplayWriteError::Retryable(message) => message,
        other => format!("resource materialization failed: {other:?}"),
    }
}

pub(crate) fn planet_select_sql() -> &'static str {
    "SELECT id::TEXT AS id, user_id::TEXT AS user_id, universe_id::BIGINT AS universe_id,
            name, galaxy, system,
            position, COALESCE(temperature, 20) AS temperature,
            COALESCE(metal, 0)::BIGINT AS metal,
            COALESCE(crystal, 0)::BIGINT AS crystal,
            COALESCE(deuterium, 0)::BIGINT AS deuterium,
            COALESCE(energy, 0)::BIGINT AS energy,
            COALESCE(metal_mine, 0) AS metal_mine,
            COALESCE(crystal_mine, 0) AS crystal_mine,
            COALESCE(deuterium_synthesizer, 0) AS deuterium_synthesizer,
            COALESCE(solar_plant, 0) AS solar_plant,
            COALESCE(fusion_reactor, 0) AS fusion_reactor,
            COALESCE(metal_storage, 0) AS metal_storage,
            COALESCE(crystal_storage, 0) AS crystal_storage,
            COALESCE(deuterium_tank, 0) AS deuterium_tank,
            COALESCE(robotics_factory, 0) AS robotics_factory,
            COALESCE(shipyard, 0) AS shipyard,
            COALESCE(research_lab, 0) AS research_lab,
            COALESCE(nanite_factory, 0) AS nanite_factory,
            COALESCE(terraformer, 0) AS terraformer,
            COALESCE(missile_silo, 0) AS missile_silo,
            COALESCE(alliance_depot, 0) AS alliance_depot,
            COALESCE(space_dock, 0) AS space_dock,
            COALESCE(small_cargo, 0)::BIGINT AS small_cargo,
            COALESCE(large_cargo, 0)::BIGINT AS large_cargo,
            COALESCE(light_fighter, 0)::BIGINT AS light_fighter,
            COALESCE(heavy_fighter, 0)::BIGINT AS heavy_fighter,
            COALESCE(cruiser, 0)::BIGINT AS cruiser,
            COALESCE(battleship, 0)::BIGINT AS battleship,
            COALESCE(battlecruiser, 0)::BIGINT AS battlecruiser,
            COALESCE(bomber, 0)::BIGINT AS bomber,
            COALESCE(destroyer, 0)::BIGINT AS destroyer,
            COALESCE(deathstar, 0)::BIGINT AS deathstar,
            COALESCE(recycler, 0)::BIGINT AS recycler,
            COALESCE(espionage_probe, 0)::BIGINT AS espionage_probe,
            COALESCE(solar_satellite, 0)::BIGINT AS solar_satellite,
            COALESCE(colony_ship, 0)::BIGINT AS colony_ship
     FROM planets"
}

pub(crate) fn map_planet_row(row: &tokio_postgres::Row) -> GameplayPlanetRow {
    let buildings = building_columns()
        .into_iter()
        .map(|(name, column)| (name.to_string(), row.get::<_, i32>(column)))
        .collect();
    let ships = ship_columns()
        .into_iter()
        .map(|(name, column)| (name.to_string(), row.get::<_, i64>(column)))
        .collect();
    GameplayPlanetRow {
        id: row.get("id"),
        user_id: row.get("user_id"),
        universe_id: row.get("universe_id"),
        name: row.get("name"),
        galaxy: row.get("galaxy"),
        system: row.get("system"),
        position: row.get("position"),
        temperature: row.get("temperature"),
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        energy: row.get("energy"),
        buildings,
        ships,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accrual_snapshot() -> ResourceAccrualSnapshot {
        ResourceAccrualSnapshot {
            elapsed_seconds: 3600,
            metal: 1_000,
            crystal: 1_000,
            deuterium: 1_000,
            metal_remainder: 0.0,
            crystal_remainder: 0.0,
            deuterium_remainder: 0.0,
            metal_mine: 1,
            crystal_mine: 1,
            deuterium_synthesizer: 1,
            solar_plant: 1,
            fusion_reactor: 0,
            metal_storage: 5,
            crystal_storage: 5,
            deuterium_tank: 5,
            solar_satellites: 0,
            max_temperature: 20,
            energy_technology: 0,
            universe_speed: 1,
        }
    }

    fn exact(amount: MaterializedAmount) -> f64 {
        amount.units as f64 + amount.remainder
    }

    fn approx(left: f64, right: f64) {
        assert!((left - right).abs() < 1e-6, "expected {right}, got {left}");
    }

    #[test]
    fn offline_accrual_is_energy_throttled_and_keeps_fractional_units() {
        let output = calculate_resource_materialization(accrual_snapshot()).unwrap();
        // Level-one mines demand 44 energy while the solar plant supplies 22,
        // so every mine runs at exactly 50% for the one-hour interval.
        approx(output.production_factor, 0.5);
        approx(exact(output.metal), 1_016.5);
        approx(exact(output.crystal), 1_011.0);
        approx(exact(output.deuterium), 1_006.82);
        assert_eq!(output.energy, 0);
    }

    #[test]
    fn storage_caps_new_production_without_destroying_existing_overflow() {
        let mut snapshot = accrual_snapshot();
        snapshot.metal = 9_995;
        snapshot.metal_storage = 0;
        snapshot.metal_mine = 10;
        snapshot.solar_plant = 20;
        let capped = calculate_resource_materialization(snapshot).unwrap();
        assert_eq!(capped.metal.units, 10_000);
        assert_eq!(capped.metal.remainder, 0.0);

        snapshot.metal = 10_123;
        let preserved = calculate_resource_materialization(snapshot).unwrap();
        assert_eq!(preserved.metal.units, 10_123);
        assert_eq!(preserved.metal.remainder, 0.0);
    }

    #[test]
    fn zero_elapsed_time_never_accrues_or_loses_remainders() {
        let mut snapshot = accrual_snapshot();
        snapshot.elapsed_seconds = 0;
        snapshot.metal_remainder = 0.25;
        snapshot.crystal_remainder = 0.5;
        snapshot.deuterium_remainder = 0.75;
        let output = calculate_resource_materialization(snapshot).unwrap();
        approx(exact(output.metal), 1_000.25);
        approx(exact(output.crystal), 1_000.5);
        approx(exact(output.deuterium), 1_000.75);
    }

    #[test]
    fn energy_deficit_clamps_mine_output_to_available_generation() {
        let mut snapshot = accrual_snapshot();
        snapshot.metal = 0;
        snapshot.crystal_mine = 0;
        snapshot.deuterium_synthesizer = 0;
        snapshot.metal_mine = 10;
        snapshot.solar_plant = 1;
        let output = calculate_resource_materialization(snapshot).unwrap();
        let full_rate = game_economy::metal_production(10, 1);
        let demand = game_economy::metal_mine_energy_consumption(10);
        approx(output.production_factor, 22.0 / demand);
        approx(exact(output.metal), full_rate * 22.0 / demand);
        assert!(output.production_factor > 0.0 && output.production_factor < 1.0);
    }

    #[test]
    fn fusion_stays_online_when_synthesis_outproduces_fuel_burn() {
        let mut snapshot = accrual_snapshot();
        snapshot.deuterium = 1;
        snapshot.deuterium_synthesizer = 10;
        snapshot.solar_plant = 20;
        snapshot.fusion_reactor = 1;
        let output = calculate_resource_materialization(snapshot).unwrap();
        approx(output.fusion_hours, 1.0);
        approx(output.solar_only_hours, 0.0);
        assert!(exact(output.deuterium) > 1.0);
        assert!(output.energy > 0);
    }

    #[test]
    fn fusion_depletion_splits_the_interval_and_never_grants_post_fuel_output() {
        let mut snapshot = accrual_snapshot();
        snapshot.metal = 0;
        snapshot.deuterium = 100;
        snapshot.metal_mine = 20;
        snapshot.crystal_mine = 0;
        snapshot.deuterium_synthesizer = 0;
        snapshot.solar_plant = 0;
        snapshot.fusion_reactor = 10;
        let output = calculate_resource_materialization(snapshot).unwrap();
        let burn = game_economy::fusion_reactor_deuterium_consumption(10);
        approx(output.fusion_hours, 100.0 / burn);
        approx(output.solar_only_hours, 1.0 - 100.0 / burn);
        approx(exact(output.deuterium), 0.0);
        let fusion_factor = production_factor(
            game_economy::fusion_reactor_energy(10, 0),
            game_economy::metal_mine_energy_consumption(20),
        );
        approx(
            exact(output.metal),
            game_economy::metal_production(20, 1) * fusion_factor * (100.0 / burn),
        );
        assert_eq!(output.energy, 0);
    }

    #[test]
    fn fusion_with_zero_starting_fuel_is_off_for_the_interval() {
        let mut snapshot = accrual_snapshot();
        snapshot.metal = 0;
        snapshot.deuterium = 0;
        snapshot.metal_mine = 20;
        snapshot.crystal_mine = 0;
        snapshot.deuterium_synthesizer = 0;
        snapshot.solar_plant = 0;
        snapshot.fusion_reactor = 10;
        let output = calculate_resource_materialization(snapshot).unwrap();
        assert_eq!(output.fusion_hours, 0.0);
        assert_eq!(exact(output.metal), 0.0);
        assert_eq!(exact(output.deuterium), 0.0);
        assert_eq!(output.energy, 0);
    }

    #[test]
    fn projection_preserves_negative_fusion_net_and_energy_explanation() {
        let mut snapshot = accrual_snapshot();
        snapshot.deuterium = 1_000;
        snapshot.metal_mine = 20;
        snapshot.crystal_mine = 0;
        snapshot.deuterium_synthesizer = 0;
        snapshot.solar_plant = 0;
        snapshot.fusion_reactor = 10;
        let output = calculate_resource_materialization(snapshot).unwrap();
        assert!(output.fusion_online);
        assert!(output.deuterium_per_hour < 0.0);
        let projection = resource_projection_row(output).unwrap();
        assert!(projection.deuterium_per_hour < 0);
        assert_eq!(projection.deuterium_gross_per_hour, 0);
        assert!(projection.fusion_fuel_per_hour > 0);
        assert!(projection.energy_supply > 0);
        assert!(projection.energy_demand > projection.energy_supply);
        assert!(projection.energy_net < 0);
        assert!(projection.production_factor > 0.0);
        assert!(projection.production_factor < 1.0);
    }

    #[test]
    fn deuterium_cap_applies_after_net_positive_fusion_production() {
        let mut snapshot = accrual_snapshot();
        snapshot.deuterium = 9_999;
        snapshot.deuterium_tank = 0;
        snapshot.deuterium_synthesizer = 10;
        snapshot.solar_plant = 20;
        snapshot.fusion_reactor = 1;
        let output = calculate_resource_materialization(snapshot).unwrap();
        assert_eq!(output.deuterium.units, 10_000);
        assert_eq!(output.deuterium.remainder, 0.0);
        assert_eq!(output.fusion_hours, 1.0);
    }
}
