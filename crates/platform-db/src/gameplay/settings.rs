//! What an order depends on: settings, modifiers and the player's state.
//!
//! Everything the gameplay module reads from the saved settings goes through
//! this file, except production, which `settle` reads with the planet.

use std::collections::BTreeMap;

use game_economy::{Building, Cost, Requirement, Technology};
use tokio_postgres::GenericClient;

use crate::cached::{Cached, Transaction};

use super::buildings::open_building_levels;
use super::effects::{load_work_speeds, GameplayWorkSpeeds};
use super::research::{map_research_row, network_laboratories, research_select_sql, Laboratory};
use super::settle::{
    finish_read, map_planet_row, materialize_planet, planet_select_sql, read_materialization_error,
    ON_VACATION,
};
use super::site::Site;
use super::types::{
    building_fits, map_write_db_error, parse_optional_id, GameplayPlanetRow, GameplayResearchRow,
    GameplayWriteError,
};
use crate::{Database, DbResult, EconomySettings};

/// Resources of a new home planet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameplayStartingStock {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

/// A missing or malformed setting is an error, never a silent default.
pub(crate) async fn load_starting_stock<C: GenericClient + Sync>(
    client: &C,
    universe_id: i64,
) -> DbResult<GameplayStartingStock> {
    let economy = crate::config::load_balance_for(client, Some(universe_id))
        .await
        .map_err(|error| error.to_string())?
        .economy;
    Ok(GameplayStartingStock {
        metal: economy.starting_metal,
        crystal: economy.starting_crystal,
        deuterium: economy.starting_deuterium,
    })
}

/// One consistent view of everything that decides price, time and
/// admissibility of an order on one planet.
#[derive(Debug, Clone, PartialEq)]
pub struct GameplayOrderContext {
    pub planet: GameplayPlanetRow,
    pub research: GameplayResearchRow,
    pub universe_speed: i32,
    pub economy: EconomySettings,
    pub speeds: GameplayWorkSpeeds,
    /// Levels in the planet's building queue, by building.
    pub open_buildings: BTreeMap<String, i32>,
    /// Laboratories of the player's other planets, highest first.
    pub other_laboratories: Vec<Laboratory>,
    pub on_vacation: bool,
}

impl GameplayOrderContext {
    pub fn building_level(&self, building: Building) -> i32 {
        self.planet
            .buildings
            .get(building.key())
            .copied()
            .unwrap_or_default()
    }

    pub fn research_level(&self, technology: Technology) -> i32 {
        self.research
            .levels
            .get(technology.key())
            .copied()
            .unwrap_or_default()
    }

    /// The level the next order of `building` is for.
    pub fn next_building_level(&self, building: Building) -> Option<i32> {
        let open = self.open_buildings.get(building.key()).copied();
        self.building_level(building)
            .checked_add(open.unwrap_or(0))?
            .checked_add(1)
    }

    /// Why no order can be given for `building`, whatever it costs.
    pub fn building_refusal(&self, building: Building) -> Option<String> {
        if self.on_vacation {
            return Some(ON_VACATION.to_string());
        }
        let (used, total) = (self.planet.used_fields(), self.planet.total_fields());
        if !building_fits(used, total, &self.open_buildings, building.key()) {
            return Some(no_free_field(total));
        }
        None
    }

    /// The laboratory level that research works with (RES-005).
    pub fn laboratory_level(&self, technology: Technology) -> i32 {
        let linked = network_laboratories(
            technology,
            self.research_level(Technology::IntergalacticResearchNetwork),
            &self.other_laboratories,
        );
        linked.fold(
            self.building_level(Building::ResearchLab),
            |sum, laboratory| sum.saturating_add(laboratory.level),
        )
    }

    pub fn building_price(&self, cost: Cost) -> Cost {
        scale_price(cost, self.economy.building_cost_multiplier)
    }

    pub fn research_price(&self, cost: Cost) -> Cost {
        scale_price(cost, self.economy.research_cost_multiplier)
    }

    /// Seconds a building takes, from those of the rules.
    pub fn building_seconds(&self, seconds: f64) -> f64 {
        seconds * self.economy.building_time_multiplier / self.speeds.building
    }

    pub fn research_seconds(&self, seconds: f64) -> f64 {
        seconds * self.economy.research_time_multiplier / self.speeds.research
    }

    /// Units have no time setting of their own.
    pub fn unit_seconds(&self, seconds: f64) -> f64 {
        seconds / self.speeds.units
    }
}

pub(crate) fn no_free_field(total: i32) -> String {
    format!("All {total} building fields of this planet are in use. A terraformer adds more")
}

/// Laboratory level a technology itself asks for.
pub(crate) fn required_laboratory(technology: Technology) -> i32 {
    technology
        .requirements()
        .iter()
        .find_map(|requirement| match requirement {
            Requirement::Building(Building::ResearchLab, level) => Some(*level),
            _ => None,
        })
        .unwrap_or(1)
}

/// The energy requirement is a capacity, not a price, and stays.
pub(crate) fn scale_price(cost: Cost, multiplier: f64) -> Cost {
    let scale = |amount: i64| {
        if amount <= 0 {
            return amount;
        }
        // The conversion ends at the largest number, which nobody can pay.
        ((amount as f64 * multiplier).round() as i64).max(1)
    };
    if multiplier == 1.0 {
        return cost;
    }
    Cost {
        metal: scale(cost.metal),
        crystal: scale(cost.crystal),
        deuterium: scale(cost.deuterium),
        energy: cost.energy,
    }
}

impl Database {
    /// Bring a planet up to date and read what its orders depend on. `None` if
    /// the player has no such planet.
    pub async fn gameplay_order_context(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> DbResult<Option<GameplayOrderContext>> {
        Ok(self
            .gameplay_building_context(user_id, planet_id)
            .await?
            .map(|ctx| ctx.orders))
    }

    /// Capture production rules and prices in the same transaction.
    pub async fn gameplay_building_context(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> DbResult<Option<super::PlanetBuildingContext>> {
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
        let context = match read_building_context(&transaction, user_id, planet_id).await {
            Ok(context) => context,
            Err(GameplayWriteError::NotFound) => return Ok(None),
            Err(error) => return Err(read_materialization_error(error)),
        };
        finish_read(transaction).await?;
        Ok(Some(context))
    }

    /// As [`Self::gameplay_order_context`], for the planet research runs on:
    /// the one with the highest laboratory.
    pub async fn gameplay_research_context(
        &self,
        user_id: &str,
    ) -> DbResult<Option<GameplayOrderContext>> {
        let Some(owner) = parse_optional_id(user_id) else {
            return Ok(None);
        };
        let planet = {
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            client
                .query_opt(
                    "SELECT id::TEXT AS id FROM planets WHERE user_id = $1
                     ORDER BY COALESCE(research_lab, 0) DESC, id LIMIT 1",
                    &[&owner],
                )
                .await
                .map_err(|error| error.to_string())?
        };
        match planet {
            Some(planet) => {
                self.gameplay_order_context(user_id, &planet.get::<_, String>("id"))
                    .await
            }
            None => Ok(None),
        }
    }
}

pub(super) async fn read_order_context(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
) -> Result<GameplayOrderContext, GameplayWriteError> {
    Ok(read_building_context(transaction, user_id, planet_id)
        .await?
        .orders)
}

async fn read_building_context(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
) -> Result<super::PlanetBuildingContext, GameplayWriteError> {
    let (locked, now) = materialize_planet(transaction, user_id, planet_id, None).await?;
    let planet = transaction
        .query_one(
            &format!("{} WHERE user_id = $1 AND id = $2", planet_select_sql()),
            &[&user_id, &planet_id],
        )
        .await
        .map(|row| map_planet_row(&row))
        .map_err(map_write_db_error)?;
    let research = transaction
        .query_opt(&research_select_sql(), &[&user_id])
        .await
        .map_err(map_write_db_error)?
        .map(|row| map_research_row(&row))
        .ok_or_else(|| {
            GameplayWriteError::Database("the player has no research record".to_string())
        })?;
    let universe_speed = transaction
        .query_one(
            "SELECT speed FROM universes WHERE id = $1",
            &[&planet.universe_id],
        )
        .await
        .map_err(map_write_db_error)?
        .get("speed");
    let orders = GameplayOrderContext {
        universe_speed,
        speeds: load_work_speeds(transaction, user_id).await?,
        open_buildings: open_building_levels(transaction, Site::Planet(planet_id)).await?,
        other_laboratories: super::research::other_laboratories(transaction, user_id, planet_id)
            .await?,
        on_vacation: locked.on_vacation,
        economy: locked.economy,
        planet,
        research,
    };
    Ok(super::PlanetBuildingContext {
        orders,
        snapshot: now.settled,
        depot_per_hour: locked.depot_per_hour,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_scales_without_becoming_free() {
        let cost = Cost {
            metal: 60,
            crystal: 4,
            deuterium: 0,
            energy: 50,
        };
        assert_eq!(scale_price(cost, 1.0), cost);
        let half = scale_price(cost, 0.1);
        assert_eq!((half.metal, half.crystal), (6, 1));
        assert_eq!((half.deuterium, half.energy), (0, 50));
        assert_eq!(scale_price(Cost::new(i64::MAX, 0, 0), 10.0).metal, i64::MAX);
    }
}
