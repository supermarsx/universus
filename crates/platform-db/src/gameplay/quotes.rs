//! Prices and durations of orders.
//!
//! An order names an item and a quantity. Its level, prerequisites, price and
//! duration are worked out here from the rules tables of `game-economy` and the
//! stored state, for people (over HTTP) and for computer players alike.

use std::fmt;

use game_economy::{
    building_construction_time, missing_requirements, research_time, shipyard_construction_time,
    Building, Cost, Requirement, RulesError, Technology, Unit,
};

use super::*;

const MAX_ORDER_SECONDS: i64 = 10 * 365 * 24 * 60 * 60;

impl GameplayOrderContext {
    /// Maximum batch that fits both the universe limit and the order duration.
    pub fn max_unit_order(&self, seconds_per_unit: i64) -> i64 {
        self.economy
            .max_units_per_order
            .min(MAX_ORDER_SECONDS / seconds_per_unit.max(1))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitOption {
    pub unit: Unit,
    pub cost: Cost,
    pub build_time_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    UnknownBuilding,
    UnknownResearch,
    UnknownUnit,
    MissingPrerequisites(Vec<(Requirement, i32)>),
    InvalidQuantity {
        max: i64,
    },
    NoRoom(String),
    /// Vacation, or no free building field.
    NotNow(String),
    Overflow,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownBuilding => write!(formatter, "Building type not found"),
            Self::UnknownResearch => write!(formatter, "Research technology not found"),
            Self::UnknownUnit => write!(formatter, "Unit type not found"),
            Self::MissingPrerequisites(missing) => {
                let missing = missing
                    .iter()
                    .map(|(requirement, current)| {
                        let (key, level) = match requirement {
                            Requirement::Building(building, level) => (building.key(), level),
                            Requirement::Technology(technology, level) => (technology.key(), level),
                        };
                        let name = rules_display_name(key);
                        format!("{name} level {level} (current {current})")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(formatter, "Missing prerequisite: {missing}")
            }
            Self::InvalidQuantity { max } => {
                write!(formatter, "Quantity must be between 1 and {max}")
            }
            Self::NoRoom(reason) | Self::NotNow(reason) => formatter.write_str(reason),
            Self::Overflow => write!(formatter, "Calculated order exceeds supported limits"),
        }
    }
}

impl From<RulesError> for CatalogError {
    fn from(error: RulesError) -> Self {
        match error {
            RulesError::UnknownBuilding(_) => Self::UnknownBuilding,
            RulesError::UnknownTechnology(_) => Self::UnknownResearch,
            RulesError::UnknownUnit(_) => Self::UnknownUnit,
            RulesError::InvalidLevel(_) | RulesError::Overflow => Self::Overflow,
        }
    }
}

pub fn building_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    building: Building,
) -> Result<GameplayQueueInput, CatalogError> {
    ensure_requirements(context, building.requirements())?;
    if let Some(reason) = context.building_refusal(building) {
        return Err(CatalogError::NotNow(reason));
    }
    let target_level = context
        .next_building_level(building)
        .ok_or(CatalogError::Overflow)?;
    let (cost, seconds) = level_price(context, building, target_level)?;
    Ok(queue_input(
        user_id,
        &context.planet,
        building.key(),
        Some(target_level),
        None,
        cost,
        seconds,
    ))
}

/// Half the time to rebuild the level being removed, including all current
/// speed settings and bonuses. Always leave at least 30 seconds to cancel.
pub fn demolition_seconds(
    context: &GameplayOrderContext,
    building: Building,
) -> Result<i64, CatalogError> {
    let (_, seconds) = level_price(context, building, context.building_level(building))?;
    Ok(((seconds + 1) / 2).max(30))
}

/// Price and seconds of one level, whether it can be ordered now or not.
pub(super) fn level_price(
    context: &GameplayOrderContext,
    building: Building,
    level: i32,
) -> Result<(Cost, i64), CatalogError> {
    let cost = building.cost(level)?;
    let duration = context.building_seconds(building_construction_time(
        cost.metal as f64,
        cost.crystal as f64,
        context.building_level(Building::RoboticsFactory),
        context.building_level(Building::NaniteFactory),
        context.universe_speed,
    ));
    Ok((context.building_price(cost), whole_seconds(duration)?))
}

pub fn research_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    technology: Technology,
) -> Result<GameplayQueueInput, CatalogError> {
    ensure_requirements(context, technology.requirements())?;
    refuse_vacation(context)?;
    let target_level = next_level(context.research_level(technology))?;
    let (cost, seconds) = research_level_price(context, technology, target_level)?;
    Ok(queue_input(
        user_id,
        &context.planet,
        technology.key(),
        Some(target_level),
        None,
        cost,
        seconds,
    ))
}

/// What one research level would cost with the current labs and bonuses.
/// Eligibility checks belong to the order, never to the comparison table.
pub fn research_level_price(
    context: &GameplayOrderContext,
    technology: Technology,
    level: i32,
) -> Result<(Cost, i64), CatalogError> {
    let cost = technology.cost(level)?;
    let duration = context.research_seconds(research_time(
        cost.metal as f64,
        cost.crystal as f64,
        context.laboratory_level(technology),
        context.universe_speed,
    ));
    Ok((context.research_price(cost), whole_seconds(duration)?))
}

/// Quote for ships, defences and missiles. Room for domes and missiles is
/// checked against what stands on the planet; the repository checks again and
/// also counts open orders.
pub fn unit_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    unit: Unit,
    quantity: i64,
) -> Result<GameplayQueueInput, CatalogError> {
    let planet = &context.planet;
    let max_quantity = context.economy.max_units_per_order;
    if !(1..=max_quantity).contains(&quantity) {
        return Err(CatalogError::InvalidQuantity { max: max_quantity });
    }
    ensure_requirements(context, unit.spec().requirements)?;
    refuse_vacation(context)?;
    check_unit_capacity(
        unit,
        quantity,
        context.building_level(Building::MissileSilo),
        |held| unit_count(planet, held),
    )
    .map_err(CatalogError::NoRoom)?;
    let duration = unit_build_seconds(context, unit)?
        .checked_mul(quantity)
        .filter(|total| *total <= MAX_ORDER_SECONDS)
        .ok_or(CatalogError::Overflow)?;
    Ok(queue_input(
        user_id,
        planet,
        unit.key(),
        None,
        Some(quantity),
        unit.spec().cost.times(quantity)?,
        duration,
    ))
}

/// Every unit whose prerequisites the planet meets.
pub fn unit_options(context: &GameplayOrderContext) -> Result<Vec<UnitOption>, CatalogError> {
    Unit::ALL
        .iter()
        .copied()
        .filter(|unit| ensure_requirements(context, unit.spec().requirements).is_ok())
        .map(|unit| {
            Ok(UnitOption {
                unit,
                cost: unit.spec().cost,
                build_time_seconds: unit_build_seconds(context, unit)?,
            })
        })
        .collect()
}

fn unit_build_seconds(context: &GameplayOrderContext, unit: Unit) -> Result<i64, CatalogError> {
    let cost = unit.spec().cost;
    whole_seconds(context.unit_seconds(shipyard_construction_time(
        cost.metal as f64,
        cost.crystal as f64,
        context.building_level(Building::Shipyard),
        context.building_level(Building::NaniteFactory),
        context.universe_speed,
    )))
}

fn refuse_vacation(context: &GameplayOrderContext) -> Result<(), CatalogError> {
    if context.on_vacation {
        return Err(CatalogError::NotNow(
            "This is not possible in vacation mode".to_string(),
        ));
    }
    Ok(())
}

fn queue_input(
    user_id: &str,
    planet: &GameplayPlanetRow,
    key: &str,
    target_level: Option<i32>,
    quantity: Option<i64>,
    cost: Cost,
    duration_seconds: i64,
) -> GameplayQueueInput {
    GameplayQueueInput {
        user_id: user_id.to_string(),
        planet_id: planet.id.clone(),
        item_type: key.to_string(),
        target_level,
        quantity,
        metal_cost: cost.metal,
        crystal_cost: cost.crystal,
        deuterium_cost: cost.deuterium,
        energy_required: cost.energy,
        duration_seconds,
    }
}

fn unit_count(planet: &GameplayPlanetRow, unit: Unit) -> i64 {
    [&planet.ships, &planet.defences, &planet.missiles]
        .into_iter()
        .find_map(|units| units.get(unit.key()))
        .copied()
        .unwrap_or_default()
}

/// The one list of prerequisites behind quotes, catalogues and the tech tree.
fn ensure_requirements(
    context: &GameplayOrderContext,
    requirements: &[Requirement],
) -> Result<(), CatalogError> {
    let missing = missing_requirements(
        requirements,
        |building| context.building_level(building),
        |technology| context.research_level(technology),
    );
    if missing.is_empty() {
        return Ok(());
    }
    Err(CatalogError::MissingPrerequisites(
        missing
            .into_iter()
            .map(|requirement| (requirement, current_level(context, requirement)))
            .collect(),
    ))
}

pub fn current_level(context: &GameplayOrderContext, requirement: Requirement) -> i32 {
    match requirement {
        Requirement::Building(building, _) => context.building_level(building),
        Requirement::Technology(technology, _) => context.research_level(technology),
    }
}

fn next_level(current: i32) -> Result<i32, CatalogError> {
    current.checked_add(1).ok_or(CatalogError::Overflow)
}

fn whole_seconds(value: f64) -> Result<i64, CatalogError> {
    if !value.is_finite() || value < 0.0 || value > MAX_ORDER_SECONDS as f64 {
        return Err(CatalogError::Overflow);
    }
    Ok((value.ceil() as i64).clamp(1, MAX_ORDER_SECONDS))
}
