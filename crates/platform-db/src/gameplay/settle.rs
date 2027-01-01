//! Planet reads and resource accrual.

mod queue_estimates;
pub use queue_estimates::*;

use std::cell::OnceCell;
use std::collections::BTreeMap;

use game_economy::{Building, Unit, UnitClass};

use super::buildings::building_columns;
use super::effects::{
    active_production_bonuses, current_production_bonuses, production_history_of, BonusSums,
    ProductionBonuses, ProductionHistory, ProductionRate, TimedBonus, EVENT_RATES, HISTORY_LIMIT,
    RATE_CHANGES, TIMED_BONUSES,
};
use super::production::Percentages;
use super::types::{
    map_write_db_error, parse_id, parse_optional_id, ExactResources, GameplayPlanetRow,
    GameplayResourceProjectionRow, GameplayResourcesRow, GameplayWriteError, ResourceForecast,
};
use crate::cached::{Cached, Transaction};
use crate::config::{balance_settings_of, BALANCE_KEYS, BALANCE_SETTINGS};
use crate::{Database, DbResult, EconomySettings, SettingsError};

/// Longest name a player can give a planet (PLN-008).
pub(crate) const MAX_PLANET_NAME: usize = 32;

/// Hourly income of a planet without mines, at universe speed 1 (PLN-004).
pub const BASE_METAL_PER_HOUR: f64 = 30.0;
pub const BASE_CRYSTAL_PER_HOUR: f64 = 15.0;

tokio::task_local! {
    static LOOKING_ONLY: ();
}

/// Within `reads` a planet that is read is shown up to date, but nothing of it
/// is stored. For staff who look at a player: the production would otherwise
/// be counted for achievements at the time of the look (ACT-011).
pub async fn looking_only<F: std::future::Future>(reads: F) -> F::Output {
    LOOKING_ONLY.scope((), reads).await
}

pub(super) async fn finish_read(transaction: deadpool_postgres::Transaction<'_>) -> DbResult<()> {
    let only_looking = LOOKING_ONLY.try_with(|()| ()).is_ok();
    if only_looking {
        transaction.rollback().await
    } else {
        transaction.commit().await
    }
    .map_err(|error| error.to_string())
}

/// One owner-only snapshot. Resources are the values already calculated
/// while settling the planets, in the same transaction as the stocks.
#[derive(Default)]
pub struct GameplayPlanetRead {
    pub planets: Vec<GameplayPlanetRow>,
    pub resources: BTreeMap<String, GameplayResourceProjectionRow>,
    pub dark_matter: i64,
}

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
        finish_read(transaction).await?;
        Ok(resources)
    }

    pub async fn gameplay_planets_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayPlanetRow>> {
        Ok(self.read_owned_planets(user_id, false).await?.planets)
    }

    pub async fn gameplay_planets_with_resources(
        &self,
        user_id: &str,
    ) -> DbResult<GameplayPlanetRead> {
        self.read_owned_planets(user_id, true).await
    }

    async fn read_owned_planets(
        &self,
        user_id: &str,
        with_resources: bool,
    ) -> DbResult<GameplayPlanetRead> {
        let mut read = GameplayPlanetRead::default();
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(read);
        };
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        if !settle_owned_planets(&transaction, user_id, with_resources.then_some(&mut read))
            .await
            .map_err(read_materialization_error)?
        {
            return Ok(read);
        }
        let rows = transaction
            .query(
                &format!(
                    "{} WHERE user_id = $1 ORDER BY planets.created_at, planets.id",
                    planet_select_sql()
                ),
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        read.planets = rows.iter().map(map_planet_row).collect();
        finish_read(transaction).await?;
        Ok(read)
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
        finish_read(transaction).await?;
        Ok(planet)
    }

    /// Brings the stock of a planet up to date, if this player owns it.
    pub(crate) async fn settle_planet(&self, user_id: i32, planet_id: i32) -> DbResult<()> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        match lock_planet(&transaction, user_id, planet_id, None).await {
            Ok(_) => finish_read(transaction).await,
            Err(GameplayWriteError::NotFound) => Ok(()),
            Err(error) => Err(read_materialization_error(error)),
        }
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
        let (planet, materialized) =
            match materialize_planet(&transaction, user_id, planet_id, None).await {
                Ok(settled) => settled,
                Err(GameplayWriteError::NotFound) => return Ok(None),
                Err(error) => return Err(read_materialization_error(error)),
            };
        let projection = GameplayResourceProjectionRow {
            loot_fraction: planet.loot_fraction,
            ..resource_projection_row(materialized, planet.on_vacation)?
        };
        finish_read(transaction).await?;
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
        game_messaging::check_player_text(new_name).map_err(GameplayWriteError::Invalid)?;
        if !(1..=MAX_PLANET_NAME).contains(&new_name.chars().count())
            || new_name.chars().any(char::is_control)
        {
            return Err(GameplayWriteError::Invalid(format!(
                "planet name must contain 1-{MAX_PLANET_NAME} characters and no control characters"
            )));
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
    pub(crate) on_vacation: bool,
    /// The settings this planet was brought up to date with.
    pub(crate) economy: EconomySettings,
    /// From the same settings. Not read for a moon.
    pub(super) depot_per_hour: i64,
    pub(crate) loot_fraction: Option<f64>,
}

impl LockedPlanet {
    /// VAC-004: a player in vacation cannot give orders.
    pub(crate) fn refuse_vacation(&self) -> Result<(), GameplayWriteError> {
        if self.on_vacation {
            Err(GameplayWriteError::Conflict(ON_VACATION.to_string()))
        } else {
            Ok(())
        }
    }
}

pub(crate) const ON_VACATION: &str = "This is not possible in vacation mode";

/// What the settings make of production: the first applies to everything a
/// planet earns, the others to the mine of one resource.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ProductionSettings {
    all: f64,
    overall: f64,
    scale_production: bool,
    metal: f64,
    crystal: f64,
    deuterium: f64,
}

impl From<&EconomySettings> for ProductionSettings {
    fn from(economy: &EconomySettings) -> Self {
        Self {
            // For a current snapshot the economy already includes the factor.
            all: economy.production_multiplier,
            overall: 1.0,
            scale_production: true,
            metal: economy.metal_multiplier,
            crystal: economy.crystal_multiplier,
            deuterium: economy.deuterium_multiplier,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ResourceAccrualSnapshot {
    pub(super) percentages: Percentages,
    elapsed_seconds: f64,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    metal_remainder: f64,
    crystal_remainder: f64,
    deuterium_remainder: f64,
    pub(super) metal_mine: i32,
    pub(super) crystal_mine: i32,
    pub(super) deuterium_synthesizer: i32,
    solar_plant: i32,
    fusion_reactor: i32,
    metal_storage: i32,
    crystal_storage: i32,
    deuterium_tank: i32,
    pub(super) solar_satellites: i64,
    excavators: i64,
    pub(super) min_temperature: i32,
    pub(super) max_temperature: i32,
    pub(super) energy_technology: i32,
    universe_speed: i32,
    settings: ProductionSettings,
    bonuses: ProductionBonuses,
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
    /// The mines alone, with enough energy.
    pub(crate) full_per_hour: ExactResources,
    /// The planet at the end of the interval, to look ahead from.
    pub(crate) settled: ResourceAccrualSnapshot,
    pub(crate) base_metal_per_hour: f64,
    pub(crate) base_crystal_per_hour: f64,
    pub(crate) metal_per_hour: f64,
    pub(crate) crystal_per_hour: f64,
    pub(crate) deuterium_per_hour: f64,
    pub(crate) deuterium_gross_per_hour: f64,
    pub(crate) fusion_fuel_per_hour: f64,
    pub(crate) energy_supply: f64,
    // Plant, satellites and fuel-limited fusion, after active energy modifiers.
    energy_sources: [f64; 3],
    pub(crate) energy_demand: f64,
    pub(crate) fusion_online: bool,
    /// The rates after the reactor has emptied the stock, if it is about to.
    pub(crate) drained_per_hour: Option<ExactResources>,
    pub(crate) metal_storage: i64,
    pub(crate) crystal_storage: i64,
    pub(crate) deuterium_storage: i64,
}

impl ResourceAccrualSnapshot {
    pub(super) fn crawler_steps(mut self) -> Result<Vec<super::CrawlerStep>, String> {
        // A preview never advances the production clock or changes inventory.
        self.elapsed_seconds = 0.0;
        self.excavators = i64::MAX;
        let capacity = self.active_excavators();
        self.excavators = 0;
        let baseline = self.mine_demand().iter().sum::<f64>();
        (0..=capacity)
            .map(|active| {
                self.excavators = active;
                let output = calculate_resource_materialization(self)?;
                Ok(super::CrawlerStep {
                    active,
                    bonus: (active * game_economy::EXCAVATOR_BONUS_PERCENT) as f64
                        * self.bonuses.crawler,
                    power: (self.mine_demand().iter().sum::<f64>() - baseline).max(0.0),
                    net_energy: finite_floor_to_i64(output.energy_supply - output.energy_demand)?,
                    metal: finite_floor_to_i64(output.metal_per_hour)?,
                    crystal: finite_floor_to_i64(output.crystal_per_hour)?,
                    deuterium: finite_floor_to_i64(output.deuterium_per_hour)?,
                })
            })
            .collect()
    }

    fn active_excavators(self) -> i64 {
        game_economy::active_excavators(
            self.excavators,
            self.metal_mine,
            self.crystal_mine,
            self.deuterium_synthesizer,
        )
    }

    pub(super) fn mine_demand(self) -> [f64; 3] {
        let [metal, crystal, deuterium, ..] = self.percentages.factors();
        // Share support work by mine level. Each slider throttles its own share.
        let levels = [
            self.metal_mine,
            self.crystal_mine,
            self.deuterium_synthesizer,
        ]
        .map(|level| f64::from(level.max(0)));
        let total = levels.iter().sum::<f64>().max(1.0);
        let power = (self.active_excavators() * game_economy::EXCAVATOR_ENERGY) as f64;
        let [m, c, d] = levels.map(|level| power * level / total);
        [
            (game_economy::metal_mine_energy_consumption(self.metal_mine) + m) * metal,
            (game_economy::crystal_mine_energy_consumption(self.crystal_mine) + c) * crystal,
            (game_economy::deuterium_synthesizer_energy_consumption(self.deuterium_synthesizer)
                + d)
                * deuterium,
        ]
    }

    fn set_rate(&mut self, rate: ProductionRate, value: f64) {
        match rate {
            ProductionRate::UniverseSpeed => self.universe_speed = value as i32,
            ProductionRate::Overall => self.settings.overall = value,
            ProductionRate::OverallProduction => self.settings.scale_production = value != 0.0,
            ProductionRate::All => self.settings.all = value,
            ProductionRate::Metal => self.settings.metal = value,
            ProductionRate::Crystal => self.settings.crystal = value,
            ProductionRate::Deuterium => self.settings.deuterium = value,
        }
    }

    /// Nameplate figures use full sliders. Isolate a single generator and
    // provide enough fuel to measure a reactor even on an empty planet.
    pub(super) fn at_capacity(mut self, building: Building, level: i32) -> Self {
        self.percentages = Percentages::FULL;
        self.solar_satellites = 0;
        self.solar_plant = 0;
        self.fusion_reactor = 0;
        self.deuterium = 1;
        self.elapsed_seconds = 0.0;
        self.with_level(building, level)
    }

    /// The same planet with one building at another level.
    pub(super) fn with_level(mut self, building: Building, level: i32) -> Self {
        match building {
            Building::MetalMine => self.metal_mine = level,
            Building::CrystalMine => self.crystal_mine = level,
            Building::DeuteriumSynthesizer => self.deuterium_synthesizer = level,
            Building::SolarPlant => self.solar_plant = level,
            Building::FusionReactor => self.fusion_reactor = level,
            Building::MetalStorage => self.metal_storage = level,
            Building::CrystalStorage => self.crystal_storage = level,
            Building::DeuteriumTank => self.deuterium_tank = level,
            // Nothing else changes production or its caps.
            _ => {}
        }
        self
    }
}

/// Only valid for one accrual. Rate changes and timed bonuses never alter
/// buildings, sliders, temperatures, technology or stationed units. Compute
/// their contributions once, at the same points in validation as before.
#[derive(Default)]
struct FacilityCache {
    output: OnceCell<FacilityOutput>,
    capacities: OnceCell<[i64; 3]>,
}

struct FacilityOutput {
    mines: [f64; 3],
    solar: f64,
    satellites: f64,
    fusion: f64,
    fuel: f64,
    demand: f64,
}

impl ResourceAccrualSnapshot {
    fn facility_output(self) -> FacilityOutput {
        let [_, _, _, solar, fusion, satellites] = self.percentages.factors();
        // Speed is the last factor in each mine formula. Apply it separately
        // per interval, before the sliders, without regrouping the products.
        FacilityOutput {
            mines: [
                game_economy::metal_production(self.metal_mine, 1),
                game_economy::crystal_production(self.crystal_mine, 1),
                game_economy::deuterium_production(
                    self.deuterium_synthesizer,
                    self.max_temperature,
                    1,
                ),
            ],
            solar: game_economy::solar_plant_energy(self.solar_plant) * solar,
            satellites: game_economy::solar_satellite_energy_in_range(
                self.solar_satellites,
                self.min_temperature,
                self.max_temperature,
            ) * satellites,
            fusion: game_economy::fusion_reactor_energy(
                self.fusion_reactor,
                self.energy_technology,
            ) * fusion,
            fuel: game_economy::fusion_reactor_deuterium_consumption(self.fusion_reactor) * fusion,
            demand: self.mine_demand().into_iter().sum(),
        }
    }

    /// Move the stock to the end of the interval.
    fn settle(&mut self, facilities: &FacilityCache) -> Result<(), String> {
        let settled = materialize_interval(*self, facilities)?;
        (self.metal, self.metal_remainder) = (settled.metal.units, settled.metal.remainder);
        (self.crystal, self.crystal_remainder) = (settled.crystal.units, settled.crystal.remainder);
        (self.deuterium, self.deuterium_remainder) =
            (settled.deuterium.units, settled.deuterium.remainder);
        Ok(())
    }
}

enum Step<'a> {
    Rate(ProductionRate, f64),
    Start(&'a TimedBonus),
    End(&'a TimedBonus),
}

/// Production over the whole interval, at the rates that were in force at each
/// moment of it. It is settled in parts between the changes, so the stock does
/// not depend on when the planet is read (ECO-008).
///
/// The snapshot holds the present rates. The rates in the result are present
/// ones too, whatever part of a second was not settled.
fn accrue(
    mut snapshot: ResourceAccrualSnapshot,
    history: &ProductionHistory,
) -> Result<ResourceMaterialization, String> {
    let elapsed = snapshot.elapsed_seconds;
    let facilities = FacilityCache::default();
    // Going back in time leaves the values from before the first change.
    for change in history.changes.iter().rev() {
        snapshot.set_rate(change.rate, change.before);
    }
    let mut steps = history
        .changes
        .iter()
        .map(|change| (change.at_seconds, Step::Rate(change.rate, change.after)))
        .chain(history.bonuses.iter().flat_map(|bonus| {
            [
                (bonus.from_seconds, Step::Start(bonus)),
                (bonus.to_seconds, Step::End(bonus)),
            ]
        }))
        .collect::<Vec<_>>();
    // Changes of the same moment keep their order.
    steps.sort_by(|left, right| left.0.total_cmp(&right.0));

    let mut sums = BonusSums::default();
    let mut start = 0.0;
    for (time, step) in steps {
        let end = time.clamp(start, elapsed);
        if end > start {
            snapshot.elapsed_seconds = end - start;
            snapshot.bonuses = sums.factors();
            snapshot.settle(&facilities)?;
            start = end;
        }
        match step {
            Step::Rate(rate, value) => snapshot.set_rate(rate, value),
            Step::Start(bonus) => sums.add(bonus),
            Step::End(bonus) => sums.remove(bonus),
        }
    }
    if elapsed > start {
        snapshot.elapsed_seconds = elapsed - start;
        snapshot.bonuses = sums.factors();
        snapshot.settle(&facilities)?;
    }
    snapshot.elapsed_seconds = 0.0;
    snapshot.bonuses = current_production_bonuses(&history.bonuses);
    materialize_interval(snapshot, &facilities)
}

pub(super) fn calculate_resource_materialization(
    snapshot: ResourceAccrualSnapshot,
) -> Result<ResourceMaterialization, String> {
    materialize_interval(snapshot, &FacilityCache::default())
}

fn materialize_interval(
    snapshot: ResourceAccrualSnapshot,
    facilities: &FacilityCache,
) -> Result<ResourceMaterialization, String> {
    if !snapshot.elapsed_seconds.is_finite() || snapshot.elapsed_seconds < 0.0 {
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

    let elapsed_hours = snapshot.elapsed_seconds / 3600.0;
    let metal_start = exact_resource(snapshot.metal, snapshot.metal_remainder)?;
    let crystal_start = exact_resource(snapshot.crystal, snapshot.crystal_remainder)?;
    let deuterium_start = exact_resource(snapshot.deuterium, snapshot.deuterium_remainder)?;

    let settings = snapshot.settings;
    let bonuses = snapshot.bonuses;
    // Base income needs no energy, so the production factor leaves it alone.
    let production = settings.all
        * if settings.scale_production {
            settings.overall
        } else {
            1.0
        };
    let base_multiplier = f64::from(snapshot.universe_speed) * production;
    let base_metal_rate =
        finite_nonnegative("base metal income", BASE_METAL_PER_HOUR * base_multiplier)?;
    let base_crystal_rate = finite_nonnegative(
        "base crystal income",
        BASE_CRYSTAL_PER_HOUR * base_multiplier,
    )?;
    let [metal, crystal, deuterium, ..] = snapshot.percentages.factors();
    let output = facilities.output.get_or_init(|| snapshot.facility_output());
    let [metal_mine, crystal_mine, synthesizer] = output.mines;
    let speed = f64::from(snapshot.universe_speed);
    let mining = 1.0
        + (snapshot.active_excavators() * game_economy::EXCAVATOR_BONUS_PERCENT) as f64
            * bonuses.crawler
            / 100.0;
    let metal_rate = finite_nonnegative(
        "metal production",
        metal_mine * speed * metal * mining * production * settings.metal * bonuses.metal,
    )?;
    let crystal_rate = finite_nonnegative(
        "crystal production",
        crystal_mine * speed * crystal * mining * production * settings.crystal * bonuses.crystal,
    )?;
    let deuterium_rate = finite_nonnegative(
        "deuterium production",
        (synthesizer * speed).max(0.0)
            * deuterium
            * mining
            * production
            * settings.deuterium
            * bonuses.deuterium,
    )?;

    let solar_energy = finite_nonnegative(
        "solar energy",
        (output.solar + output.satellites).max(0.0) * bonuses.energy,
    )?;
    let fusion_energy = finite_nonnegative("fusion energy", output.fusion * bonuses.energy)?;
    let fusion_fuel_rate = finite_nonnegative("fusion deuterium consumption", output.fuel)?;
    let energy_demand = finite_nonnegative("mine energy demand", output.demand)?;
    let solar_factor = production_factor(solar_energy, energy_demand);
    let fusion_factor = production_factor(solar_energy + fusion_energy, energy_demand);

    // The reactor runs at full output while there is deuterium. When its net
    // burn has emptied the stock, it can only burn what the synthesizer makes:
    // it runs for that share of the time and the stock stays at zero. This is
    // what reading the planet at every moment would give, so the result does
    // not depend on the readings.
    let fusion_net_deuterium_rate = deuterium_rate * fusion_factor - fusion_fuel_rate;
    let has_reactor = fusion_energy > 0.0 && fusion_fuel_rate > 0.0;
    let solar_deuterium_rate = deuterium_rate * solar_factor;
    let empty_share = if !has_reactor || solar_deuterium_rate <= 0.0 {
        0.0
    } else if fusion_net_deuterium_rate >= 0.0 {
        1.0
    } else {
        solar_deuterium_rate / (solar_deuterium_rate - fusion_net_deuterium_rate)
    };
    let stocked_hours = if !has_reactor || deuterium_start <= 0.0 {
        0.0
    } else if fusion_net_deuterium_rate < 0.0 {
        elapsed_hours.min(deuterium_start / -fusion_net_deuterium_rate)
    } else {
        elapsed_hours
    };
    let empty_hours = elapsed_hours - stocked_hours;
    let fusion_hours = stocked_hours + empty_share * empty_hours;
    let solar_only_hours = (elapsed_hours - fusion_hours).max(0.0);

    let [metal_storage, crystal_storage, deuterium_storage] =
        *facilities.capacities.get_or_init(|| {
            [
                snapshot.metal_storage,
                snapshot.crystal_storage,
                snapshot.deuterium_tank,
            ]
            .map(game_economy::storage_capacity)
        });

    let weighted_production_hours = fusion_factor * fusion_hours + solar_factor * solar_only_hours;
    let metal = apply_capped_delta(
        metal_start,
        base_metal_rate * elapsed_hours + metal_rate * weighted_production_hours,
        metal_storage,
    )?;
    let crystal = apply_capped_delta(
        crystal_start,
        base_crystal_rate * elapsed_hours + crystal_rate * weighted_production_hours,
        crystal_storage,
    )?;

    // The reactor empties the stock and keeps it empty.
    let deuterium = if has_reactor && fusion_net_deuterium_rate < 0.0 && empty_hours > 0.0 {
        0.0
    } else {
        apply_capped_delta(
            deuterium_start,
            fusion_net_deuterium_rate * fusion_hours + solar_deuterium_rate * solar_only_hours,
            deuterium_storage,
        )?
    };

    // Energy is a current capacity rather than a stored resource.
    let fusion_share = if has_reactor && deuterium > 0.0 {
        1.0
    } else {
        empty_share
    };
    let fusion_online = fusion_share > 0.0;
    let current_supply = solar_energy + fusion_share * fusion_energy;
    let current_factor = fusion_share * fusion_factor + (1.0 - fusion_share) * solar_factor;
    let available_energy = split_resource((current_supply - energy_demand).max(0.0))?.units;
    let current_fuel_rate = fusion_share * fusion_fuel_rate;
    let runs_down = has_reactor && fusion_net_deuterium_rate < 0.0;
    let drained_factor = empty_share * fusion_factor + (1.0 - empty_share) * solar_factor;
    let (metal, crystal, deuterium_left) = (
        split_resource(metal)?,
        split_resource(crystal)?,
        split_resource(deuterium)?,
    );
    let settled = ResourceAccrualSnapshot {
        elapsed_seconds: 0.0,
        metal: metal.units,
        metal_remainder: metal.remainder,
        crystal: crystal.units,
        crystal_remainder: crystal.remainder,
        deuterium: deuterium_left.units,
        deuterium_remainder: deuterium_left.remainder,
        ..snapshot
    };

    Ok(ResourceMaterialization {
        metal,
        crystal,
        deuterium: deuterium_left,
        energy: available_energy,
        fusion_hours,
        solar_only_hours,
        production_factor: current_factor,
        full_per_hour: ExactResources {
            metal: metal_rate,
            crystal: crystal_rate,
            deuterium: deuterium_rate,
        },
        settled,
        base_metal_per_hour: base_metal_rate,
        base_crystal_per_hour: base_crystal_rate,
        metal_per_hour: base_metal_rate + metal_rate * current_factor,
        crystal_per_hour: base_crystal_rate + crystal_rate * current_factor,
        // An empty stock stays empty; rounding must not make that a loss.
        deuterium_per_hour: if runs_down && deuterium <= 0.0 {
            0.0
        } else {
            deuterium_rate * current_factor - current_fuel_rate
        },
        deuterium_gross_per_hour: deuterium_rate * current_factor,
        fusion_fuel_per_hour: current_fuel_rate,
        energy_supply: current_supply,
        energy_sources: [
            output.solar * bonuses.energy,
            output.satellites * bonuses.energy,
            fusion_share * fusion_energy,
        ],
        energy_demand,
        fusion_online,
        drained_per_hour: (runs_down && deuterium > 0.0).then_some(ExactResources {
            metal: base_metal_rate + metal_rate * drained_factor,
            crystal: base_crystal_rate + crystal_rate * drained_factor,
            deuterium: 0.0,
        }),
        metal_storage,
        crystal_storage,
        deuterium_storage,
    })
}

impl ResourceMaterialization {
    fn stop_production(&mut self) {
        for rate in [
            &mut self.base_metal_per_hour,
            &mut self.base_crystal_per_hour,
            &mut self.metal_per_hour,
            &mut self.crystal_per_hour,
            &mut self.deuterium_per_hour,
            &mut self.deuterium_gross_per_hour,
            &mut self.fusion_fuel_per_hour,
        ] {
            *rate = 0.0;
        }
        self.full_per_hour = ExactResources {
            metal: 0.0,
            crystal: 0.0,
            deuterium: 0.0,
        };
        self.fusion_online = false;
        self.drained_per_hour = None;
    }

    /// What the mines would make more with enough energy. The base income needs
    /// none, and the reactor burns as much in both cases.
    fn lost_to_energy(&self) -> ExactResources {
        let idle = 1.0 - self.production_factor;
        ExactResources {
            metal: self.full_per_hour.metal * idle,
            crystal: self.full_per_hour.crystal * idle,
            deuterium: self.full_per_hour.deuterium * idle,
        }
    }

    fn forecast(&self) -> ResourceForecast {
        let exact = |amount: MaterializedAmount| amount.units as f64 + amount.remainder;
        ResourceForecast {
            stock: ExactResources {
                metal: exact(self.metal),
                crystal: exact(self.crystal),
                deuterium: exact(self.deuterium),
            },
            per_hour: ExactResources {
                metal: self.metal_per_hour,
                crystal: self.crystal_per_hour,
                deuterium: self.deuterium_per_hour,
            },
            drained_per_hour: self.drained_per_hour,
        }
    }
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

pub(super) fn finite_floor_to_i64(value: f64) -> Result<i64, String> {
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

/// Apportion the displayed whole units by largest remainder. Keep the
/// unrounded production calculation untouched, including partial reactor duty.
fn source_totals(sources: [f64; 3], supply: i64) -> super::types::GameplayEnergySources {
    let mut left = supply;
    let mut values = sources.map(|value| {
        let whole = (value as i64).clamp(0, left);
        left -= whole;
        whole
    });
    if left > 0 {
        let mut order = [0_usize, 1, 2];
        order.sort_unstable_by(|&a, &b| sources[b].fract().total_cmp(&sources[a].fract()));
        for index in order {
            if left == 0 {
                break;
            }
            if sources[index] > 0.0 {
                values[index] += 1;
                left -= 1;
            }
        }
    }
    super::types::GameplayEnergySources {
        solar_plant: values[0],
        solar_satellite: values[1],
        fusion_reactor: values[2],
    }
}

pub(super) fn resource_projection_row(
    materialized: ResourceMaterialization,
    on_vacation: bool,
) -> Result<GameplayResourceProjectionRow, String> {
    let energy_supply = finite_floor_to_i64(materialized.energy_supply)?;
    Ok(GameplayResourceProjectionRow {
        percentages: materialized.settled.percentages.named(),
        base_metal_per_hour: finite_floor_to_i64(materialized.base_metal_per_hour)?,
        base_crystal_per_hour: finite_floor_to_i64(materialized.base_crystal_per_hour)?,
        metal_per_hour: finite_floor_to_i64(materialized.metal_per_hour)?,
        crystal_per_hour: finite_floor_to_i64(materialized.crystal_per_hour)?,
        deuterium_per_hour: finite_floor_to_i64(materialized.deuterium_per_hour)?,
        deuterium_gross_per_hour: finite_floor_to_i64(materialized.deuterium_gross_per_hour)?,
        fusion_fuel_per_hour: finite_floor_to_i64(materialized.fusion_fuel_per_hour)?,
        metal_storage: materialized.metal_storage,
        crystal_storage: materialized.crystal_storage,
        deuterium_storage: materialized.deuterium_storage,
        energy_supply,
        energy_sources: source_totals(materialized.energy_sources, energy_supply),
        energy_demand: finite_floor_to_i64(materialized.energy_demand)?,
        energy_net: finite_floor_to_i64(materialized.energy_supply - materialized.energy_demand)?,
        production_factor: materialized.production_factor,
        lost_to_energy: materialized.lost_to_energy(),
        fusion_online: materialized.fusion_online,
        on_vacation,
        loot_fraction: None,
        forecast: materialized.forecast(),
    })
}

/// Lock a planet and bring its stock up to date.
///
/// Call it before anything that reads or changes the stock, the buildings or
/// the solar satellites: what was produced until now used the old state.
pub(crate) async fn materialize_planet(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
    level_column: Option<&str>,
) -> Result<(LockedPlanet, ResourceMaterialization), GameplayWriteError> {
    let (planet, materialized, elapsed_seconds, _) =
        planet_accrual(transaction, user_id, planet_id, level_column, true).await?;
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
    Ok((planet, materialized))
}

/// Simulate settlement in a read-only repeatable snapshot. No planet lock,
/// resource update, event, or command reservation is needed for a preview.
pub(super) async fn preview_snapshot(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
) -> Result<(ResourceAccrualSnapshot, Option<f64>), GameplayWriteError> {
    let (planet, current, _, _) =
        planet_accrual(transaction, user_id, planet_id, None, false).await?;
    planet.refuse_vacation()?;
    Ok((current.settled, planet.loot_fraction))
}

pub(super) async fn planet_accrual(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
    level_column: Option<&str>,
    lock: bool,
) -> Result<
    (
        LockedPlanet,
        ResourceMaterialization,
        i64,
        ProductionHistory,
    ),
    GameplayWriteError,
> {
    let lock_clause = if lock { "FOR UPDATE OF p" } else { "" };
    let level = level_column
        .map(|column| format!("COALESCE(p.{column}, 0) AS current_level,"))
        .unwrap_or_default();
    // A statement that waited for the planet still sees other tables as they
    // were before the wait, so the rest is read by new ones after it.
    let [planet, owner, settings, changes, bonuses, event_rates] = transaction
        .query_together([
            (
                &format!(
                    "SELECT {level} p.production_percentages,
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
                        COALESCE(p.excavator, 0)::BIGINT AS excavators,
                        p.temperature_min,p.temperature AS max_temperature,
                        GREATEST(0, FLOOR(EXTRACT(EPOCH FROM play_elapsed(
                            p.universe_id, p.last_resource_update, statement_timestamp()
                        ))))::BIGINT AS active_seconds,
                        GREATEST(
                            0,
                            FLOOR(EXTRACT(EPOCH FROM (
                                statement_timestamp()
                                - COALESCE(
                                    p.last_resource_update,
                                    statement_timestamp()
                                )
                            )))
                        )::BIGINT AS elapsed_seconds
                 FROM planets p
                 WHERE p.id = $1 AND p.user_id = $2
                 {lock_clause}"
                ),
                &[&planet_id, &user_id],
            ),
            (
                "SELECT u.vacation_mode, COALESCE(r.energy_technology, 0) AS energy_technology,
                    universe.speed AS universe_speed
             FROM users u LEFT JOIN research r ON r.user_id = u.id
             JOIN planets p ON p.id = $2
             JOIN universes universe ON universe.id = p.universe_id
             WHERE u.id = $1",
                &[&user_id, &planet_id],
            ),
            (BALANCE_SETTINGS, &[&BALANCE_KEYS, &None::<i64>, &user_id]),
            // Read last: a change that the present rates miss must be in the history.
            (RATE_CHANGES, &[&planet_id, &HISTORY_LIMIT]),
            (TIMED_BONUSES, &[&planet_id, &HISTORY_LIMIT]),
            (EVENT_RATES, &[&planet_id, &HISTORY_LIMIT]),
        ])
        .await
        .map_err(map_write_db_error)?;
    let (Some(row), Some(owner)) = (planet.first(), owner.first()) else {
        return Err(GameplayWriteError::NotFound);
    };
    let current_level = level_column.map(|_| row.get::<_, i32>("current_level"));
    let elapsed_seconds = row.get::<_, i64>("elapsed_seconds");
    let on_vacation = owner.get::<_, bool>("vacation_mode");
    let balance = balance_settings_of(&settings)
        .map_err(|error| GameplayWriteError::Retryable(error.to_string()))?;
    let loot_fraction = Some(balance.combat.loot_fraction);
    let economy = balance.economy;
    let mut history = production_history_of(&changes, &bonuses)?;
    let expiries = history.apply_rate_periods(&event_rates, &settings)?;
    let mut materialized = accrue(
        ResourceAccrualSnapshot {
            percentages: Percentages::read(row)?,
            // Time in vacation passes without production (VAC-002).
            elapsed_seconds: if on_vacation {
                0.0
            } else {
                row.get::<_, i64>("active_seconds") as f64
            },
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
            excavators: row.get("excavators"),
            min_temperature: row.get("temperature_min"),
            max_temperature: row.get("max_temperature"),
            energy_technology: owner.get("energy_technology"),
            universe_speed: owner.get("universe_speed"),
            // Replay changes to the underlying rate, factor and opt-in
            // independently, including simultaneous event boundaries.
            settings: ProductionSettings {
                all: balance.production_before_overall,
                overall: balance.overall_multiplier,
                scale_production: balance.overall_production,
                ..ProductionSettings::from(&economy)
            },
            bonuses: ProductionBonuses::NONE,
        },
        &history,
    )
    .map_err(GameplayWriteError::Database)?;
    if on_vacation {
        materialized.stop_production();
    }

    // Only the forward queue projection needs this history after settlement.
    history.changes = expiries;
    history.bonuses.retain(|bonus| bonus.active);
    for bonus in &mut history.bonuses {
        bonus.from_seconds = 0.0;
        bonus.to_seconds -= row.get::<_, i64>("active_seconds") as f64;
    }
    Ok((
        LockedPlanet {
            metal: materialized.metal.units,
            crystal: materialized.crystal.units,
            deuterium: materialized.deuterium.units,
            energy: materialized.energy,
            current_level,
            on_vacation,
            economy,
            depot_per_hour: balance.fleet.depot_deuterium_per_hour,
            loot_fraction,
        },
        materialized,
        elapsed_seconds,
        history,
    ))
}

/// What the planets of each of these players earn in an hour, by the state in
/// which they were last updated: metal, crystal and deuterium. `None` in
/// vacation. Reads only, and locks nothing, so it says nothing about the stock.
pub(crate) async fn hourly_income(
    transaction: &Transaction<'_>,
    user_ids: &[i32],
) -> Result<BTreeMap<i32, Option<[i64; 3]>>, GameplayWriteError> {
    let mut income = BTreeMap::new();
    if user_ids.is_empty() {
        return Ok(income);
    }
    let bonuses = active_production_bonuses(transaction, user_ids).await?;
    let mut by_scope = BTreeMap::new();
    let rows = transaction
        .query(
            "SELECT planet.id, planet.user_id, planet.universe_id, owner.vacation_mode,
                    COALESCE(universe.game_settings->>'gameplay.multiplier_schedule',
                       (SELECT current_value FROM config_parameters
                        WHERE parameter_key='gameplay.multiplier_schedule' AND retired_at IS NULL),
                       '[]') <> '[]' AS scheduled,
                    planet.production_percentages,
                    COALESCE(planet.deuterium, 0)::BIGINT AS deuterium,
                    COALESCE(planet.metal_mine, 0) AS metal_mine,
                    COALESCE(planet.crystal_mine, 0) AS crystal_mine,
                    COALESCE(planet.deuterium_synthesizer, 0) AS deuterium_synthesizer,
                    COALESCE(planet.solar_plant, 0) AS solar_plant,
                    COALESCE(planet.fusion_reactor, 0) AS fusion_reactor,
                    COALESCE(planet.solar_satellite, 0)::BIGINT AS solar_satellites,
                    COALESCE(planet.excavator, 0)::BIGINT AS excavators,
                    planet.temperature_min,planet.temperature AS max_temperature,
                    COALESCE(research.energy_technology, 0) AS energy_technology,
                    universe.speed AS universe_speed
             FROM planets AS planet
             JOIN users AS owner ON owner.id = planet.user_id
             JOIN universes AS universe ON universe.id = planet.universe_id
             LEFT JOIN research ON research.user_id = planet.user_id
             WHERE planet.user_id = ANY($1)",
            &[&user_ids],
        )
        .await
        .map_err(map_write_db_error)?;
    for row in rows {
        let user_id = row.get("user_id");
        if row.get("vacation_mode") {
            income.insert(user_id, None);
            continue;
        }
        // Keep one lookup per universe in the common unscheduled case.
        let universe_id: i64 = row.get("universe_id");
        let scope = (
            universe_id,
            row.get::<_, bool>("scheduled").then_some(user_id),
        );
        let settings = match by_scope.entry(scope) {
            std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::btree_map::Entry::Vacant(entry) => *entry.insert(
                ProductionSettings::from(&load_economy_settings(transaction, user_id).await?),
            ),
        };
        let rates = calculate_resource_materialization(ResourceAccrualSnapshot {
            percentages: Percentages::read(&row)?,
            elapsed_seconds: 0.0,
            metal: 0,
            crystal: 0,
            deuterium: row.get("deuterium"),
            metal_remainder: 0.0,
            crystal_remainder: 0.0,
            deuterium_remainder: 0.0,
            metal_mine: row.get("metal_mine"),
            crystal_mine: row.get("crystal_mine"),
            deuterium_synthesizer: row.get("deuterium_synthesizer"),
            solar_plant: row.get("solar_plant"),
            fusion_reactor: row.get("fusion_reactor"),
            metal_storage: 0,
            crystal_storage: 0,
            deuterium_tank: 0,
            solar_satellites: row.get("solar_satellites"),
            excavators: row.get("excavators"),
            min_temperature: row.get("temperature_min"),
            max_temperature: row.get("max_temperature"),
            energy_technology: row.get("energy_technology"),
            universe_speed: row.get("universe_speed"),
            settings,
            bonuses: bonuses
                .get(&row.get("id"))
                .copied()
                .unwrap_or(ProductionBonuses::NONE),
        })
        .map_err(GameplayWriteError::Database)?;
        if let Some(sum) = income.entry(user_id).or_insert(Some([0; 3])) {
            for (total, rate) in sum.iter_mut().zip([
                rates.metal_per_hour,
                rates.crystal_per_hour,
                rates.deuterium_per_hour,
            ]) {
                let rate = finite_floor_to_i64(rate).map_err(GameplayWriteError::Database)?;
                *total = i64::saturating_add(*total, rate);
            }
        }
    }
    Ok(income)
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

/// The economy settings now in force. A broken setting stops the operation. It
/// is not the fault of the order at hand, so that must not count as a failed try.
pub(crate) async fn load_economy_settings(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<EconomySettings, GameplayWriteError> {
    crate::config::load_balance_for_user(&**transaction, user_id)
        .await
        .map(|settings| settings.economy)
        .map_err(|error: SettingsError| GameplayWriteError::Retryable(error.to_string()))
}

/// Bring all planets of a player up to date, in the order of their ids.
/// Returns false if the player does not exist.
///
/// The list is read before the rows are locked. A planet that its owner gave up
/// while this waited for it is no longer theirs, and the rest go on without it.
pub(crate) async fn materialize_owned_planets(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<bool, GameplayWriteError> {
    settle_owned_planets(transaction, user_id, None).await
}

async fn settle_owned_planets(
    transaction: &Transaction<'_>,
    user_id: i32,
    mut read: Option<&mut GameplayPlanetRead>,
) -> Result<bool, GameplayWriteError> {
    let [owner, planet_ids] = transaction
        .query_together([
            (
                "SELECT COALESCE(dark_matter,0)::BIGINT FROM users WHERE id = $1 FOR KEY SHARE",
                &[&user_id],
            ),
            (
                "SELECT id FROM planets WHERE user_id = $1 ORDER BY id",
                &[&user_id],
            ),
        ])
        .await
        .map_err(map_write_db_error)?;
    let Some(owner) = owner.first() else {
        return Ok(false);
    };
    if let Some(read) = read.as_deref_mut() {
        read.dark_matter = owner.get(0);
    }
    // Keep the lock order and per-planet history reads. Only the writes can
    // be combined: each successful accrual holds its row until commit.
    let batch = planet_ids.len() > 1;
    let mut stocks = StockUpdates::default();
    for row in planet_ids {
        let planet_id = row.get::<_, i32>("id");
        let settlement = if batch {
            planet_accrual(transaction, user_id, planet_id, None, true)
                .await
                .map(|(planet, stock, seconds, _)| {
                    stocks.push(planet_id, &stock, seconds);
                    (planet, stock)
                })
        } else {
            materialize_planet(transaction, user_id, planet_id, None).await
        };
        match settlement {
            Ok((planet, materialized)) => {
                if let Some(read) = read.as_deref_mut() {
                    let mut projection = resource_projection_row(materialized, planet.on_vacation)
                        .map_err(GameplayWriteError::Database)?;
                    projection.loot_fraction = planet.loot_fraction;
                    read.resources.insert(planet_id.to_string(), projection);
                }
            }
            Err(GameplayWriteError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    if !stocks.ids.is_empty() {
        stocks.write(transaction, user_id).await?;
    }
    Ok(true)
}

/// Typed columns for one UPDATE, including each planet's fractional carry and
/// wall-clock offset. Row triggers still see the individual production deltas.
#[derive(Default)]
struct StockUpdates {
    ids: Vec<i32>,
    metal: Vec<i64>,
    crystal: Vec<i64>,
    deuterium: Vec<i64>,
    metal_carry: Vec<f64>,
    crystal_carry: Vec<f64>,
    deuterium_carry: Vec<f64>,
    energy: Vec<i64>,
    seconds: Vec<i64>,
}

impl StockUpdates {
    fn push(&mut self, id: i32, stock: &ResourceMaterialization, seconds: i64) {
        self.ids.push(id);
        self.metal.push(stock.metal.units);
        self.crystal.push(stock.crystal.units);
        self.deuterium.push(stock.deuterium.units);
        self.metal_carry.push(stock.metal.remainder);
        self.crystal_carry.push(stock.crystal.remainder);
        self.deuterium_carry.push(stock.deuterium.remainder);
        self.energy.push(stock.energy);
        self.seconds.push(seconds);
    }

    async fn write(
        self,
        transaction: &Transaction<'_>,
        user_id: i32,
    ) -> Result<(), GameplayWriteError> {
        let written = transaction
            .execute(
                "UPDATE planets p
                 SET metal = s.metal, crystal = s.crystal, deuterium = s.deuterium,
                     metal_production_remainder = s.metal_carry,
                     crystal_production_remainder = s.crystal_carry,
                     deuterium_production_remainder = s.deuterium_carry,
                     energy = s.energy,
                     last_resource_update = CASE WHEN s.elapsed > 0 THEN
                         p.last_resource_update + s.elapsed * INTERVAL '1 second'
                         ELSE p.last_resource_update END
                 FROM unnest($1::INT[], $2::BIGINT[], $3::BIGINT[], $4::BIGINT[],
                      $5::FLOAT8[], $6::FLOAT8[], $7::FLOAT8[], $8::BIGINT[], $9::BIGINT[])
                      AS s(id,metal,crystal,deuterium,metal_carry,crystal_carry,deuterium_carry,energy,elapsed)
                 WHERE p.id = s.id AND p.user_id = $10",
                &[
                    &self.ids, &self.metal, &self.crystal, &self.deuterium,
                    &self.metal_carry, &self.crystal_carry, &self.deuterium_carry,
                    &self.energy, &self.seconds, &user_id,
                ],
            )
            .await
            .map_err(map_write_db_error)?;
        if written != self.ids.len() as u64 {
            return Err(GameplayWriteError::Database(
                "could not settle all locked planets".into(),
            ));
        }
        Ok(())
    }
}

pub(crate) fn read_materialization_error(error: GameplayWriteError) -> String {
    match error {
        GameplayWriteError::Database(message) | GameplayWriteError::Retryable(message) => message,
        other => format!("resource materialization failed: {other:?}"),
    }
}

pub(crate) fn planet_select_sql() -> String {
    let levels = building_columns()
        .into_iter()
        .map(|(_, column)| format!("COALESCE({column}, 0) AS {column}"));
    let units = Unit::ALL
        .iter()
        .map(|unit| format!("COALESCE({unit}, 0)::BIGINT AS {unit}"));
    let columns = levels.chain(units).collect::<Vec<_>>().join(", ");
    format!(
        "SELECT id::TEXT AS id, user_id::TEXT AS user_id, universe_id::BIGINT AS universe_id,
                name, galaxy, system,
                position, temperature, temperature_min, fields_base, diameter,
                planet_type, visual_archetype, visual_seed,
                COALESCE(metal, 0)::BIGINT AS metal,
                COALESCE(crystal, 0)::BIGINT AS crystal,
                COALESCE(deuterium, 0)::BIGINT AS deuterium,
                COALESCE(energy, 0)::BIGINT AS energy,
                {columns}
         FROM planets"
    )
}

pub(crate) fn map_planet_row(row: &tokio_postgres::Row) -> GameplayPlanetRow {
    let buildings = building_columns()
        .into_iter()
        .map(|(name, column)| (name.to_string(), row.get::<_, i32>(column)))
        .collect();
    let units = |class: UnitClass| {
        Unit::of_class(class)
            .map(|unit| (unit.key().to_string(), row.get::<_, i64>(unit.key())))
            .collect()
    };
    GameplayPlanetRow {
        id: row.get("id"),
        user_id: row.get("user_id"),
        universe_id: row.get("universe_id"),
        name: row.get("name"),
        galaxy: row.get("galaxy"),
        system: row.get("system"),
        position: row.get("position"),
        temperature: row.get("temperature"),
        temperature_min: row.get("temperature_min"),
        fields_base: row.get("fields_base"),
        diameter: row.get("diameter"),
        planet_type: row.get("planet_type"),
        visual_archetype: row.get("visual_archetype"),
        visual_seed: row.get("visual_seed"),
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        energy: row.get("energy"),
        buildings,
        ships: units(UnitClass::Ship),
        defences: units(UnitClass::Defence),
        missiles: units(UnitClass::Missile),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{json, Value};

    use super::super::effects::{ModifierEffect, RateChange};
    use super::*;

    pub(in super::super) fn accrual_snapshot() -> ResourceAccrualSnapshot {
        ResourceAccrualSnapshot {
            percentages: Percentages::FULL,
            elapsed_seconds: 3600.0,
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
            excavators: 0,
            min_temperature: -20,
            max_temperature: 20,
            energy_technology: 0,
            universe_speed: 1,
            settings: SETTINGS,
            bonuses: ProductionBonuses::NONE,
        }
    }

    const SETTINGS: ProductionSettings = ProductionSettings {
        all: 1.0,
        overall: 1.0,
        scale_production: true,
        metal: 1.0,
        crystal: 1.0,
        deuterium: 1.0,
    };

    #[test]
    fn excavators_boost_only_mines_and_can_leave_them_short_of_power() {
        let mut snapshot = accrual_snapshot();
        snapshot.solar_plant = 2;
        let plain = calculate_resource_materialization(snapshot).unwrap();
        approx(plain.production_factor, 1.0);
        snapshot.excavators = i64::MAX;
        let supported = calculate_resource_materialization(snapshot).unwrap();
        approx(supported.energy_demand, plain.energy_demand + 30.0);
        let steps = snapshot.crawler_steps().unwrap();
        assert_eq!(steps.len(), 4);
        for (i, step) in steps.iter().enumerate() {
            snapshot.excavators = i as i64;
            let actual = calculate_resource_materialization(snapshot).unwrap();
            approx(step.power, i as f64 * 10.0);
            assert_eq!(step.bonus, i as f64);
            assert_eq!(step.metal, actual.metal_per_hour.floor() as i64);
            assert_eq!(step.crystal, actual.crystal_per_hour.floor() as i64);
            assert_eq!(step.deuterium, actual.deuterium_per_hour.floor() as i64);
            assert_eq!(
                step.net_energy,
                (actual.energy_supply - actual.energy_demand).floor() as i64
            );
        }
        approx(
            supported.full_per_hour.metal,
            plain.full_per_hour.metal * 1.03,
        );
        approx(
            supported.full_per_hour.crystal,
            plain.full_per_hour.crystal * 1.03,
        );
        approx(
            supported.full_per_hour.deuterium,
            plain.full_per_hour.deuterium * 1.03,
        );
        let factor = plain.energy_supply / supported.energy_demand;
        assert!(factor < 1.0);
        approx(supported.production_factor, factor);
        approx(
            exact(supported.metal),
            1_000.0 + plain.base_metal_per_hour + supported.full_per_hour.metal * factor,
        );
    }

    #[test]
    fn a_planet_without_mines_earns_the_base_income() {
        let mut snapshot = accrual_snapshot();
        snapshot.excavators = 100;
        snapshot.metal_mine = 0;
        snapshot.crystal_mine = 0;
        snapshot.deuterium_synthesizer = 0;
        snapshot.solar_plant = 0;
        snapshot.universe_speed = 3;
        snapshot.settings.all = 2.0;
        // A setting for mines does not change it.
        snapshot.settings.metal = 5.0;
        let output = calculate_resource_materialization(snapshot).unwrap();
        approx(output.energy_demand, 0.0);
        approx(exact(output.metal), 1_000.0 + 30.0 * 3.0 * 2.0);
        approx(exact(output.crystal), 1_000.0 + 15.0 * 3.0 * 2.0);
        approx(exact(output.deuterium), 1_000.0);
        approx(output.metal_per_hour, 180.0);
    }

    /// `history` as seen `seconds` later.
    fn later(history: &ProductionHistory, seconds: f64) -> ProductionHistory {
        ProductionHistory {
            changes: history
                .changes
                .iter()
                .map(|change| RateChange {
                    at_seconds: change.at_seconds - seconds,
                    ..*change
                })
                .filter(|change| change.at_seconds > 0.0)
                .collect(),
            bonuses: history
                .bonuses
                .iter()
                .map(|bonus| TimedBonus {
                    from_seconds: bonus.from_seconds - seconds,
                    to_seconds: bonus.to_seconds - seconds,
                    ..*bonus
                })
                .collect(),
        }
    }

    #[test]
    fn a_bonus_counts_only_while_it_lasts() {
        let mut snapshot = accrual_snapshot();
        snapshot.solar_plant = 20;
        let history = ProductionHistory {
            bonuses: vec![TimedBonus {
                effect: ModifierEffect::Metal,
                bonus_percent: 50.0,
                from_seconds: 600.0,
                to_seconds: 2_400.0,
                active: false,
            }],
            ..ProductionHistory::default()
        };
        let output = accrue(snapshot, &history).unwrap();
        // 33 an hour from the mine, half as much again for half an hour.
        approx(
            exact(output.metal),
            1_000.0 + 30.0 + 33.0 + 33.0 * 0.5 * 0.5,
        );
        approx(output.metal_per_hour, 63.0);
    }

    #[test]
    fn schedule_steps_inside_temporary_events_resume_at_the_latest_threshold() {
        use super::super::effects::RatePeriod;
        let mut history = ProductionHistory::default();
        let span = |begins, ends, value| RatePeriod {
            begins,
            ends,
            value,
            remaining: None,
        };
        history.overlay_rate(
            ProductionRate::All,
            1.0,
            [span(600.0, 1800.0, 2.0), span(1800.0, 3000.0, 3.0)].into_iter(),
        );
        history.overlay_rate(
            ProductionRate::All,
            1.0,
            std::iter::once(span(1200.0, 2400.0, 5.0)),
        );
        let mut snapshot = accrual_snapshot();
        snapshot.metal_mine = 0;
        let output = accrue(snapshot, &history).unwrap();
        // Six ten-minute slices. At 30/hour an unmodified slice earns five.
        approx(
            exact(output.metal),
            1000.0 + 5.0 * (1.0 + 2.0 + 5.0 + 5.0 + 3.0 + 1.0),
        );
        approx(output.metal_per_hour, 30.0);
    }

    #[test]
    fn event_rate_masks_underlying_changes_and_reactivation_only_credits_active_time() {
        use super::super::effects::RatePeriod;
        let mut history = ProductionHistory::default();
        history.changes.push(RateChange {
            rate: ProductionRate::All,
            at_seconds: 1200.0,
            before: 1.0,
            after: 2.0,
        });
        let expiry = history
            .overlay_rate(
                ProductionRate::All,
                2.0,
                [
                    RatePeriod {
                        begins: 900.0,
                        ends: 1800.0,
                        value: 4.0,
                        remaining: None,
                    },
                    RatePeriod {
                        begins: 2700.0,
                        ends: 5400.0,
                        value: 4.0,
                        remaining: Some(1800.0),
                    },
                ]
                .into_iter(),
            )
            .unwrap();
        assert_eq!(
            expiry,
            RateChange {
                rate: ProductionRate::All,
                at_seconds: 1800.0,
                before: 4.0,
                after: 2.0,
            }
        );
        let mut snapshot = accrual_snapshot();
        snapshot.metal_mine = 0;
        snapshot.settings.all = 4.0;
        let output = accrue(snapshot, &history).unwrap();
        approx(
            exact(output.metal),
            1000.0 + 30.0 * (1.0 + 4.0 + 2.0 + 4.0) / 4.0,
        );
        approx(output.metal_per_hour, 120.0);
    }

    #[test]
    fn ended_override_only_affects_its_mine_and_stacks_with_an_officer() {
        use super::super::effects::RatePeriod;
        let mut history = ProductionHistory::default();
        assert!(history
            .overlay_rate(
                ProductionRate::Metal,
                1.0,
                std::iter::once(RatePeriod {
                    begins: -3600.0,
                    ends: 1800.0,
                    value: 3.0,
                    remaining: None
                })
            )
            .is_none());
        history.bonuses.push(TimedBonus {
            effect: ModifierEffect::Metal,
            bonus_percent: 50.0,
            from_seconds: 0.0,
            to_seconds: 1800.0,
            active: false,
        });
        let mut snapshot = accrual_snapshot();
        snapshot.solar_plant = 20;
        let output = accrue(snapshot, &history).unwrap();
        approx(
            exact(output.metal),
            1000.0 + 30.0 + 33.0 * (3.0 * 1.5 + 1.0) / 2.0,
        );
        approx(output.metal_per_hour, 63.0);
        let plain = calculate_resource_materialization(snapshot).unwrap();
        approx(exact(output.crystal), exact(plain.crystal));
    }

    #[test]
    fn a_change_does_not_act_on_the_time_before_it() {
        let mut snapshot = accrual_snapshot();
        snapshot.metal_mine = 0;
        snapshot.settings.all = 4.0;
        snapshot.universe_speed = 5;
        let change = |rate, at_seconds, before, after| RateChange {
            rate,
            at_seconds,
            before,
            after,
        };
        let history = ProductionHistory {
            changes: vec![
                change(ProductionRate::All, 900.0, 1.0, 2.0),
                change(ProductionRate::UniverseSpeed, 1_800.0, 1.0, 5.0),
                change(ProductionRate::All, 2_700.0, 2.0, 4.0),
                // After the last whole second: not settled yet, but shown.
                change(ProductionRate::All, 3_600.5, 4.0, 8.0),
            ],
            ..ProductionHistory::default()
        };
        let output = accrue(snapshot, &history).unwrap();
        approx(
            exact(output.metal),
            1_000.0 + 30.0 * 0.25 * (1.0 + 2.0 + 10.0 + 20.0),
        );
        approx(output.metal_per_hour, 30.0 * 5.0 * 8.0);
    }

    /// One reading after 100 hours against readings at every hour and at odd
    /// times, on planets that reach a limit on the way.
    #[test]
    fn the_stock_does_not_depend_on_the_readings() {
        const HOUR: f64 = 3_600.0;
        let change = |rate, hours: f64, before, after| RateChange {
            rate,
            at_seconds: hours * HOUR,
            before,
            after,
        };
        let bonus = |effect, bonus_percent, from: f64, to: f64| TimedBonus {
            effect,
            bonus_percent,
            from_seconds: from * HOUR,
            to_seconds: to * HOUR,
            active: false,
        };
        let history = ProductionHistory {
            changes: vec![
                change(ProductionRate::All, 20.3, 1.0, 3.0),
                change(ProductionRate::Deuterium, 35.0, 1.0, 0.2),
                change(ProductionRate::UniverseSpeed, 50.7, 1.0, 2.0),
                change(ProductionRate::All, 70.1, 3.0, 0.5),
            ],
            bonuses: vec![
                bonus(ModifierEffect::Metal, 20.0, 10.5, 40.25),
                bonus(ModifierEffect::Energy, 50.0, 30.0, 60.0),
                bonus(ModifierEffect::Deuterium, -30.0, 5.0, f64::INFINITY),
            ],
        };
        let mut base = accrual_snapshot();
        (base.metal_mine, base.crystal_mine) = (12, 10);
        (base.settings.all, base.settings.deuterium) = (0.5, 0.2);
        base.universe_speed = 2;
        let planet = |solar, synthesizer, reactor, storage, deuterium| ResourceAccrualSnapshot {
            solar_plant: solar,
            deuterium_synthesizer: synthesizer,
            fusion_reactor: reactor,
            metal_storage: storage,
            crystal_storage: storage,
            deuterium_tank: storage,
            deuterium,
            ..base
        };
        for (name, snapshot) in [
            ("plenty", planet(20, 10, 0, 10, 1_000)),
            ("full storage", planet(20, 14, 0, 0, 9_000)),
            ("energy shortage", planet(8, 10, 0, 10, 1_000)),
            ("no energy", planet(0, 10, 0, 10, 1_000)),
            ("reactor runs dry", planet(8, 6, 9, 10, 1_000)),
            ("reactor starts empty", planet(8, 6, 9, 10, 0)),
            ("reactor without sun", planet(0, 6, 9, 10, 1_000)),
            ("reactor feeds itself", planet(5, 16, 3, 10, 0)),
        ] {
            let mut once = snapshot;
            once.elapsed_seconds = 100.0 * HOUR;
            let once = accrue(once, &history).unwrap();
            for interval in [HOUR, 977.0] {
                let mut planet = snapshot;
                let mut passed = 0.0;
                while passed < 100.0 * HOUR {
                    planet.elapsed_seconds = interval.min(100.0 * HOUR - passed);
                    let read = accrue(planet, &later(&history, passed)).unwrap();
                    passed += planet.elapsed_seconds;
                    (planet.metal, planet.metal_remainder) =
                        (read.metal.units, read.metal.remainder);
                    (planet.crystal, planet.crystal_remainder) =
                        (read.crystal.units, read.crystal.remainder);
                    (planet.deuterium, planet.deuterium_remainder) =
                        (read.deuterium.units, read.deuterium.remainder);
                }
                for (resource, left, right) in [
                    (
                        "metal",
                        exact(once.metal),
                        planet.metal as f64 + planet.metal_remainder,
                    ),
                    (
                        "crystal",
                        exact(once.crystal),
                        planet.crystal as f64 + planet.crystal_remainder,
                    ),
                    (
                        "deuterium",
                        exact(once.deuterium),
                        planet.deuterium as f64 + planet.deuterium_remainder,
                    ),
                ] {
                    assert!(
                        (left - right).abs() < 1e-5,
                        "{name}, every {interval} s: {resource} {left} against {right}"
                    );
                }
            }
        }
    }

    #[test]
    fn cached_facilities_match_fresh_intervals_across_speed_and_energy_changes() {
        let snapshot = ResourceAccrualSnapshot {
            elapsed_seconds: 5432.5,
            universe_speed: 7,
            metal_mine: 13,
            crystal_mine: 11,
            deuterium_synthesizer: 1,
            metal_storage: 0,
            solar_plant: 3,
            solar_satellites: 2,
            fusion_reactor: 7,
            energy_technology: 5,
            excavators: 6,
            deuterium: 5,
            deuterium_remainder: 0.125,
            metal_remainder: 0.625,
            ..accrual_snapshot()
        };
        let history = ProductionHistory {
            changes: vec![RateChange {
                rate: ProductionRate::UniverseSpeed,
                at_seconds: 1700.0,
                before: 3.0,
                after: 7.0,
            }],
            bonuses: vec![TimedBonus {
                effect: ModifierEffect::Energy,
                bonus_percent: 50.0,
                from_seconds: 500.0,
                to_seconds: 3200.0,
                active: false,
            }],
        };
        let mut fresh = snapshot;
        for (elapsed, speed, energy) in [
            (500.0, 3, 1.0),
            (1200.0, 3, 1.5),
            (1500.0, 7, 1.5),
            (2232.5, 7, 1.0),
        ] {
            fresh.elapsed_seconds = elapsed;
            fresh.universe_speed = speed;
            fresh.bonuses.energy = energy;
            let interval = calculate_resource_materialization(fresh).unwrap();
            assert_eq!(
                interval.full_per_hour.metal,
                game_economy::metal_production(fresh.metal_mine, speed) * 1.06
            );
            fresh = interval.settled;
        }
        // Include the zero-time projection, not just displayed integer stocks.
        assert_eq!(
            accrue(snapshot, &history).unwrap(),
            calculate_resource_materialization(fresh).unwrap()
        );
    }

    #[test]
    fn ten_thousand_changes_are_settled_quickly() {
        let mut snapshot = accrual_snapshot();
        let year = 365.0 * 86_400.0;
        snapshot.elapsed_seconds = year;
        let count = 10_000;
        let history = ProductionHistory {
            changes: (0..count)
                .map(|index| RateChange {
                    rate: ProductionRate::All,
                    at_seconds: year * f64::from(index) / f64::from(count),
                    before: 1.0 + f64::from(index % 2),
                    after: 2.0 - f64::from(index % 2),
                })
                .collect(),
            bonuses: (0..count)
                .map(|index| TimedBonus {
                    effect: ModifierEffect::Metal,
                    bonus_percent: 1.0,
                    from_seconds: year * f64::from(index) / f64::from(count) + 7.0,
                    to_seconds: year,
                    active: false,
                })
                .collect(),
        };
        let started = std::time::Instant::now();
        accrue(snapshot, &history).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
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
        approx(exact(output.metal), 1_046.5);
        approx(exact(output.crystal), 1_026.0);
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
        snapshot.elapsed_seconds = 0.0;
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
        approx(
            exact(output.metal),
            BASE_METAL_PER_HOUR + full_rate * 22.0 / demand,
        );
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
    fn energy_sources_include_modifiers_and_available_fuel() {
        let mut snapshot = accrual_snapshot();
        snapshot.solar_satellites = 2;
        snapshot.fusion_reactor = 5;
        snapshot.bonuses.energy = 1.5;
        snapshot.elapsed_seconds = 0.0;
        let generation = calculate_resource_materialization(snapshot).unwrap();
        let [plant, satellites, reactor] = generation.energy_sources;
        approx(plant, game_economy::solar_plant_energy(1) * 1.5);
        approx(
            satellites,
            game_economy::solar_satellite_energy_in_range(2, -20, 20) * 1.5,
        );
        approx(reactor, game_economy::fusion_reactor_energy(5, 0) * 1.5);
        let projection = resource_projection_row(generation, false).unwrap();
        let s = projection.energy_sources;
        assert_eq!(
            s.solar_plant + s.solar_satellite + s.fusion_reactor,
            projection.energy_supply
        );
        snapshot.deuterium = 0;
        let partial = calculate_resource_materialization(snapshot).unwrap();
        assert!(partial.energy_sources[2] > 0.0 && partial.energy_sources[2] < reactor);
        snapshot.deuterium_synthesizer = 0;
        let empty = calculate_resource_materialization(snapshot).unwrap();
        assert_eq!(empty.energy_sources[2], 0.0);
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
            BASE_METAL_PER_HOUR
                + game_economy::metal_production(20, 1) * fusion_factor * (100.0 / burn),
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
        // Only the base income, which needs no energy.
        assert_eq!(exact(output.metal), BASE_METAL_PER_HOUR);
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
        let projection = resource_projection_row(output, false).unwrap();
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

    /// What the pages work out from a forecast must be what the server credits
    /// (ECO-010). This writes down the server's side; `forecast.test.mjs` of the
    /// player site reads it. After a change of the rules run this test with
    /// `UPDATE_FORECAST_CASES=1`.
    #[test]
    fn the_cases_for_the_forecast_of_the_pages_are_up_to_date() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../app-web-frontend/tests/client/forecast.cases.json"
        );
        let cases = forecast_cases();
        if std::env::var_os("UPDATE_FORECAST_CASES").is_some() {
            let text = serde_json::to_string_pretty(&cases).unwrap() + "\n";
            std::fs::write(path, text).unwrap();
        }
        let written = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_alike(&cases, &written, "cases");
    }

    /// Numbers may differ in the last digits from one computer to the next.
    fn assert_alike(left: &Value, right: &Value, at: &str) {
        match (left, right) {
            (Value::Number(a), Value::Number(b)) => {
                let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
                assert!((a - b).abs() <= 1e-9 * a.abs().max(1.0), "{at}: {a}, {b}");
            }
            (Value::Array(a), Value::Array(b)) => {
                assert_eq!(a.len(), b.len(), "{at}");
                for (index, (a, b)) in a.iter().zip(b).enumerate() {
                    assert_alike(a, b, &format!("{at}[{index}]"));
                }
            }
            (Value::Object(a), Value::Object(b)) => {
                assert!(a.keys().eq(b.keys()), "{at}");
                for (key, value) in a {
                    assert_alike(value, &b[key], &format!("{at}.{key}"));
                }
            }
            _ => assert_eq!(left, right, "{at}"),
        }
    }

    fn forecast_cases() -> Value {
        let base = ResourceAccrualSnapshot {
            elapsed_seconds: 0.0,
            metal: 1_200,
            crystal: 800,
            deuterium: 300,
            metal_remainder: 0.25,
            metal_mine: 12,
            crystal_mine: 10,
            deuterium_synthesizer: 6,
            solar_plant: 16,
            metal_storage: 2,
            crystal_storage: 2,
            deuterium_tank: 1,
            ..accrual_snapshot()
        };
        let officer = TimedBonus {
            effect: ModifierEffect::Metal,
            bonus_percent: 10.0,
            from_seconds: -1_000.0,
            to_seconds: f64::INFINITY,
            active: true,
        };
        let booster = TimedBonus {
            effect: ModifierEffect::Energy,
            bonus_percent: 25.0,
            ..officer
        };
        let reactor = ResourceAccrualSnapshot {
            deuterium: 5_000,
            solar_plant: 6,
            fusion_reactor: 9,
            energy_technology: 5,
            ..base
        };
        let cases = [
            ("enough energy", base, vec![]),
            (
                "energy shortage",
                ResourceAccrualSnapshot {
                    solar_plant: 8,
                    ..base
                },
                vec![],
            ),
            (
                "fast universe with own settings",
                ResourceAccrualSnapshot {
                    universe_speed: 5,
                    settings: ProductionSettings {
                        all: 1.5,
                        crystal: 0.5,
                        ..SETTINGS
                    },
                    ..base
                },
                vec![],
            ),
            (
                "officer and booster",
                ResourceAccrualSnapshot {
                    solar_plant: 8,
                    ..base
                },
                vec![officer, booster],
            ),
            ("reactor empties the tank", reactor, vec![]),
            (
                "reactor with an empty tank",
                ResourceAccrualSnapshot {
                    deuterium: 0,
                    ..reactor
                },
                vec![],
            ),
            (
                "loot above the storage",
                ResourceAccrualSnapshot {
                    metal: 90_000,
                    ..base
                },
                vec![],
            ),
            (
                "no mines",
                ResourceAccrualSnapshot {
                    metal_mine: 0,
                    crystal_mine: 0,
                    deuterium_synthesizer: 0,
                    ..base
                },
                vec![],
            ),
        ];
        let written = cases.map(|(name, snapshot, bonuses)| {
            let history = ProductionHistory {
                bonuses,
                ..ProductionHistory::default()
            };
            let at = |seconds: i64| {
                accrue(
                    ResourceAccrualSnapshot {
                        elapsed_seconds: seconds as f64,
                        ..snapshot
                    },
                    &history,
                )
                .unwrap()
            };
            let now = at(0);
            let later = [1, 59, 3_600, 20_000, 86_400, 400_000, 5_000_000].map(|seconds| {
                let stock = at(seconds).forecast().stock;
                json!({ "seconds": seconds, "stock": stock })
            });
            // The first whole second at which the server would take the price.
            let prices = [
                (1_500, 0, 0),
                (9_000, 4_000, 0),
                (6_000, 2_000, 250),
                (12_000, 9_000, 1_000),
                (0, 5_000, 4_500),
            ]
            .map(|(metal, crystal, deuterium)| {
                const YEAR: i64 = 365 * 86_400;
                let pays = |seconds| {
                    let stock = at(seconds);
                    stock.metal.units >= metal
                        && stock.crystal.units >= crystal
                        && stock.deuterium.units >= deuterium
                };
                let first = (metal.max(crystal).max(deuterium) > 0).then(|| {
                    // Deuterium may fall, so the paying time can be an interval:
                    // look at every resource alone for the earliest moment.
                    let alone = |enough: &dyn Fn(&ResourceMaterialization) -> bool| {
                        if enough(&at(0)) {
                            return Some(0);
                        }
                        let (mut too_early, mut paid) = (0, YEAR);
                        if !enough(&at(paid)) {
                            return None;
                        }
                        while paid - too_early > 1 {
                            let middle = (paid + too_early) / 2;
                            if enough(&at(middle)) {
                                paid = middle;
                            } else {
                                too_early = middle;
                            }
                        }
                        Some(paid)
                    };
                    let latest = alone(&|stock| stock.metal.units >= metal)?
                        .max(alone(&|stock| stock.crystal.units >= crystal)?)
                        .max(alone(&|stock| stock.deuterium.units >= deuterium)?);
                    pays(latest).then_some(latest)
                });
                json!({
                    "cost": { "metal": metal, "crystal": crystal, "deuterium": deuterium },
                    "seconds": first.flatten(),
                })
            });
            json!({
                "name": name,
                "resources": {
                    "forecast": now.forecast(),
                    "storageCap": {
                        "metal": now.metal_storage,
                        "crystal": now.crystal_storage,
                        "deuterium": now.deuterium_storage,
                    },
                },
                "later": later,
                "prices": prices,
            })
        });
        json!({
            "storage": (0..=30).map(game_economy::storage_capacity).collect::<Vec<_>>(),
            "cases": written,
        })
    }
}
