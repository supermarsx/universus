//! Server-side catalogue and prices.
//!
//! A request names an item and a quantity. Its level, prerequisites, price and
//! duration are worked out here from the rules tables of `game-economy` and the
//! stored state. No value of those tables is repeated in this crate.

use std::fmt;

use axum::response::Response;
use game_economy::{
    missing_requirements, Building, Cost, Location, Requirement, RulesError, Technology, Unit,
};
use platform_db::{
    check_unit_capacity, rules_display_name, GameplayCancelledOrder, GameplayOrderContext,
    GameplayPlanetRow, GameplayQueueInput, GameplayWriteError,
};
use serde::Serialize;

use crate::response::{bad_request, conflict};

const MAX_QUEUE_DURATION_SECONDS: i64 = 10 * 365 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CanonicalQuote {
    pub input: GameplayQueueInput,
    pub api_id: String,
}

/// Answer to a cancelled building, research or unit order.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CancelledOrderPayload {
    order_id: String,
    planet_id: String,
    cancelled: bool,
    refunded_metal: i64,
    refunded_crystal: i64,
    refunded_deuterium: i64,
    /// Units finished before the cancellation, which the player keeps.
    #[serde(skip_serializing_if = "Option::is_none")]
    delivered: Option<i64>,
}

impl From<GameplayCancelledOrder> for CancelledOrderPayload {
    fn from(order: GameplayCancelledOrder) -> Self {
        Self {
            order_id: order.id,
            planet_id: order.planet_id,
            cancelled: true,
            refunded_metal: order.metal,
            refunded_crystal: order.crystal,
            refunded_deuterium: order.deuterium,
            delivered: order.delivered,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UnitOption {
    pub unit: Unit,
    pub cost: Cost,
    pub build_time_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CatalogError {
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

/// Buildings that can stand on a planet, in catalogue order.
pub(super) fn planet_buildings() -> impl Iterator<Item = Building> {
    Building::ALL
        .iter()
        .copied()
        .filter(|building| building.allowed_on(Location::Planet))
}

pub(super) fn building_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    building: Building,
) -> Result<CanonicalQuote, CatalogError> {
    ensure_requirements(context, building.requirements())?;
    if let Some(reason) = context.building_refusal(building) {
        return Err(CatalogError::NotNow(reason));
    }
    let target_level = context
        .next_building_level(building)
        .ok_or(CatalogError::Overflow)?;
    let cost = building.cost(target_level)?;
    let duration = context.building_seconds(game_economy::building_construction_time(
        cost.metal as f64,
        cost.crystal as f64,
        context.building_level(Building::RoboticsFactory),
        context.building_level(Building::NaniteFactory),
        context.universe_speed,
    ));
    let planet = &context.planet;
    let cost = context.building_price(cost);
    Ok(CanonicalQuote {
        input: queue_input(
            user_id,
            planet,
            building.key(),
            Some(target_level),
            None,
            cost,
            whole_seconds(duration)?,
        ),
        api_id: camel_case(building.key()),
    })
}

pub(super) fn research_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    technology: Technology,
) -> Result<CanonicalQuote, CatalogError> {
    ensure_requirements(context, technology.requirements())?;
    refuse_vacation(context)?;
    let target_level = next_level(context.research_level(technology))?;
    let cost = technology.cost(target_level)?;
    let duration = context.research_seconds(game_economy::research_time(
        cost.metal as f64,
        cost.crystal as f64,
        context.laboratory_level(technology),
        context.universe_speed,
    ));
    let planet = &context.planet;
    let cost = context.research_price(cost);
    Ok(CanonicalQuote {
        input: queue_input(
            user_id,
            planet,
            technology.key(),
            Some(target_level),
            None,
            cost,
            whole_seconds(duration)?,
        ),
        api_id: technology.key().to_string(),
    })
}

/// Quote for ships, defences and missiles. Room for domes and missiles is
/// checked against what stands on the planet; the repository checks again and
/// also counts open orders.
pub(super) fn unit_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    unit: Unit,
    quantity: i64,
) -> Result<CanonicalQuote, CatalogError> {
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
        .filter(|total| *total <= MAX_QUEUE_DURATION_SECONDS)
        .ok_or(CatalogError::Overflow)?;
    Ok(CanonicalQuote {
        input: queue_input(
            user_id,
            planet,
            unit.key(),
            None,
            Some(quantity),
            unit.spec().cost.times(quantity)?,
            duration,
        ),
        api_id: camel_case(unit.key()),
    })
}

/// Every unit whose prerequisites the planet meets.
pub(super) fn unit_options(
    context: &GameplayOrderContext,
) -> Result<Vec<UnitOption>, CatalogError> {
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
    whole_seconds(
        context.unit_seconds(game_economy::shipyard_construction_time(
            cost.metal as f64,
            cost.crystal as f64,
            context.building_level(Building::Shipyard),
            context.building_level(Building::NaniteFactory),
            context.universe_speed,
        )),
    )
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

pub(super) fn parse_building(value: &str) -> Option<Building> {
    Building::parse(value)
        .ok()
        .filter(|building| building.allowed_on(Location::Planet))
}

pub(super) fn parse_research(value: &str) -> Option<Technology> {
    Technology::parse(value).ok()
}

pub(super) fn parse_unit(value: &str) -> Option<Unit> {
    Unit::parse(value).ok()
}

/// `metal_mine` as `metalMine`, the form the API uses for buildings and units.
pub(super) fn camel_case(key: &str) -> String {
    let mut upper = false;
    key.chars()
        .filter_map(|character| {
            if character == '_' {
                upper = true;
                return None;
            }
            Some(if std::mem::take(&mut upper) {
                character.to_ascii_uppercase()
            } else {
                character
            })
        })
        .collect()
}

pub(super) fn map_write_error(error: GameplayWriteError) -> GatewayGameplayError {
    match error {
        GameplayWriteError::NotFound => GatewayGameplayError::NotFound,
        GameplayWriteError::UniverseFull => {
            GatewayGameplayError::BadRequest("Universe has no free coordinates".to_string())
        }
        GameplayWriteError::QueueBusy | GameplayWriteError::StaleState => {
            GatewayGameplayError::Conflict("A conflicting gameplay order is active".to_string())
        }
        GameplayWriteError::Conflict(message) => GatewayGameplayError::Conflict(message),
        GameplayWriteError::InsufficientResources => GatewayGameplayError::BadRequest(
            "Insufficient resources or available energy".to_string(),
        ),
        GameplayWriteError::Invalid(message) => GatewayGameplayError::BadRequest(message),
        GameplayWriteError::Retryable(_) => GatewayGameplayError::Unavailable,
        GameplayWriteError::Database(_) => GatewayGameplayError::Unavailable,
    }
}

/// As [`map_write_error`], and says what is short of the price.
pub(super) fn map_order_error(
    error: GameplayWriteError,
    planet: &GameplayPlanetRow,
    order: &GameplayQueueInput,
) -> GatewayGameplayError {
    let missing = [
        (order.metal_cost - planet.metal, "metal"),
        (order.crystal_cost - planet.crystal, "crystal"),
        (order.deuterium_cost - planet.deuterium, "deuterium"),
        (order.energy_required - planet.energy, "energy"),
    ]
    .into_iter()
    .filter(|(amount, _)| *amount > 0)
    .map(|(amount, name)| format!("{amount} {name}"))
    .collect::<Vec<_>>()
    .join(", ");
    if error == GameplayWriteError::InsufficientResources && !missing.is_empty() {
        return GatewayGameplayError::BadRequest(format!(
            "Insufficient resources or available energy. Missing: {missing}"
        ));
    }
    map_write_error(error)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GatewayGameplayError {
    BadRequest(String),
    NotFound,
    Conflict(String),
    Unavailable,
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

pub(super) fn current_level(context: &GameplayOrderContext, requirement: Requirement) -> i32 {
    match requirement {
        Requirement::Building(building, _) => context.building_level(building),
        Requirement::Technology(technology, _) => context.research_level(technology),
    }
}

pub(super) fn catalog_error(error: CatalogError) -> Response {
    match error {
        CatalogError::NotNow(reason) => conflict(&reason),
        error => bad_request(&error.to_string()),
    }
}

fn next_level(current: i32) -> Result<i32, CatalogError> {
    current.checked_add(1).ok_or(CatalogError::Overflow)
}

fn whole_seconds(value: f64) -> Result<i64, CatalogError> {
    if !value.is_finite() || value < 0.0 || value > MAX_QUEUE_DURATION_SECONDS as f64 {
        return Err(CatalogError::Overflow);
    }
    Ok((value.ceil() as i64).clamp(1, MAX_QUEUE_DURATION_SECONDS))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use platform_db::{EconomySettings, GameplayResearchRow, GameplayWorkSpeeds, Laboratory};

    use super::*;

    const MAX: i64 = 100_000;

    /// Everything built and researched to level 20, with neutral settings.
    fn context() -> GameplayOrderContext {
        GameplayOrderContext {
            planet: planet(),
            research: research(),
            universe_speed: 1,
            economy: EconomySettings {
                starting_metal: 0,
                starting_crystal: 0,
                starting_deuterium: 0,
                production_multiplier: 1.0,
                metal_multiplier: 1.0,
                crystal_multiplier: 1.0,
                deuterium_multiplier: 1.0,
                building_cost_multiplier: 1.0,
                building_time_multiplier: 1.0,
                research_cost_multiplier: 1.0,
                research_time_multiplier: 1.0,
                max_building_queue: 5,
                max_units_per_order: MAX,
                max_waiting_unit_orders: 10,
            },
            speeds: GameplayWorkSpeeds {
                building: 1.0,
                research: 1.0,
                units: 1.0,
            },
            open_buildings: Default::default(),
            other_laboratories: Vec::new(),
            on_vacation: false,
        }
    }

    fn set_building(context: &mut GameplayOrderContext, building: Building, level: i32) {
        context
            .planet
            .buildings
            .insert(building.key().to_string(), level);
    }

    fn planet() -> GameplayPlanetRow {
        GameplayPlanetRow {
            id: "7".to_string(),
            user_id: "3".to_string(),
            universe_id: 1,
            name: "Test".to_string(),
            galaxy: 1,
            system: 1,
            position: 1,
            temperature: 20,
            temperature_min: -20,
            fields_base: 1_000,
            diameter: 31_622,
            planet_type: "rocky".to_string(),
            visual_archetype: "catalog.archetype.mercury-like".to_string(),
            visual_seed: 1,
            metal: 1_000_000_000,
            crystal: 1_000_000_000,
            deuterium: 1_000_000_000,
            energy: 1_000_000,
            buildings: planet_buildings()
                .map(|building| (building.key().to_string(), 20))
                .collect(),
            ships: Default::default(),
            defences: Default::default(),
            missiles: Default::default(),
        }
    }

    fn research() -> GameplayResearchRow {
        GameplayResearchRow {
            user_id: "3".to_string(),
            levels: Technology::ALL
                .iter()
                .map(|technology| (technology.key().to_string(), 20))
                .collect(),
        }
    }

    fn unit(
        context: &GameplayOrderContext,
        unit: Unit,
        quantity: i64,
    ) -> Result<CanonicalQuote, CatalogError> {
        unit_quote("3", context, unit, quantity)
    }

    #[test]
    fn aliases_collapse_to_rules_types_and_database_keys() {
        assert_eq!(parse_building("metalMine"), Some(Building::MetalMine));
        assert_eq!(parse_building("metal_mine"), Some(Building::MetalMine));
        assert_eq!(parse_building("lunarBase"), None, "not on a planet");
        assert_eq!(
            parse_research("energy_tech"),
            Some(Technology::EnergyTechnology)
        );
        assert_eq!(parse_unit("smallCargo"), Some(Unit::SmallCargo));
        assert_eq!(parse_unit("rocketLauncher"), Some(Unit::RocketLauncher));
        let quote = building_quote("3", &context(), Building::MetalMine).unwrap();
        assert_eq!(quote.input.item_type, "metal_mine");
        assert_eq!(quote.api_id, "metalMine");
    }

    #[test]
    fn quotes_use_economy_formulas() {
        let mut state = context();
        for building in [
            Building::MetalMine,
            Building::RoboticsFactory,
            Building::NaniteFactory,
        ] {
            set_building(&mut state, building, 0);
        }
        let quote = building_quote("3", &state, Building::MetalMine).unwrap();
        assert_eq!(quote.input.target_level, Some(1));
        assert_eq!(quote.input.metal_cost, 60);
        assert_eq!(quote.input.crystal_cost, 15);
        assert_eq!(quote.input.duration_seconds, 108);

        let ships = unit(&context(), Unit::SmallCargo, 2).unwrap();
        assert_eq!(ships.input.metal_cost, 4_000);
        assert_eq!(ships.input.crystal_cost, 4_000);
        assert_eq!(ships.input.quantity, Some(2));
    }

    #[test]
    fn values_that_used_to_differ_come_from_the_rules_table() {
        let cannon = unit(&context(), Unit::IonCannon, 1).unwrap().input;
        assert_eq!((cannon.metal_cost, cannon.crystal_cost), (5_000, 3_000));

        let mut levels = context();
        levels
            .research
            .levels
            .insert("hyperspace_drive".to_string(), 6);
        assert!(unit(&levels, Unit::Deathstar, 1).is_ok());

        levels
            .research
            .levels
            .insert("graviton_technology".to_string(), 1);
        let graviton = research_quote("3", &levels, Technology::GravitonTechnology).unwrap();
        assert_eq!(graviton.input.target_level, Some(2));
        assert_eq!(graviton.input.energy_required, 900_000);
    }

    #[test]
    fn prerequisites_and_limits_are_enforced_before_persistence() {
        let mut state = context();
        set_building(&mut state, Building::Shipyard, 0);
        let error = unit(&state, Unit::SmallCargo, 1).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Missing prerequisite: Shipyard level 2 (current 0)"
        );
        for quantity in [0, -1, MAX + 1] {
            assert_eq!(
                unit(&context(), Unit::SmallCargo, quantity),
                Err(CatalogError::InvalidQuantity { max: MAX })
            );
        }

        let mut state = context();
        assert!(unit(&state, Unit::SmallShieldDome, 2).is_err());
        assert!(unit(&state, Unit::SmallShieldDome, 1).is_ok());
        state
            .planet
            .defences
            .insert("small_shield_dome".to_string(), 1);
        assert!(matches!(
            unit(&state, Unit::SmallShieldDome, 1),
            Err(CatalogError::NoRoom(_))
        ));
    }

    #[test]
    fn a_refused_order_names_what_is_missing() {
        let mut state = planet();
        state.metal = 10;
        let order = unit(&context(), Unit::RocketLauncher, 1).unwrap().input;
        assert_eq!(
            map_order_error(GameplayWriteError::InsufficientResources, &state, &order),
            GatewayGameplayError::BadRequest(
                "Insufficient resources or available energy. Missing: 1990 metal".to_string()
            )
        );
    }

    #[test]
    fn settings_and_bonuses_change_price_and_time() {
        let mut state = context();
        let base = building_quote("3", &state, Building::ResearchLab)
            .unwrap()
            .input;
        let research = research_quote("3", &state, Technology::LaserTechnology)
            .unwrap()
            .input;
        state.economy.building_cost_multiplier = 2.0;
        state.economy.research_cost_multiplier = 3.0;
        let dear = building_quote("3", &state, Building::ResearchLab)
            .unwrap()
            .input;
        assert_eq!(dear.metal_cost, base.metal_cost * 2);
        assert_eq!(
            dear.duration_seconds, base.duration_seconds,
            "a price is not a time"
        );
        let dear = research_quote("3", &state, Technology::LaserTechnology)
            .unwrap()
            .input;
        assert_eq!(dear.metal_cost, research.metal_cost * 3);

        let near = |left: i64, right: f64| assert!((left as f64 - right).abs() <= 1.0);
        state.economy.building_time_multiplier = 4.0;
        state.speeds.building = 2.0;
        let slow = building_quote("3", &state, Building::ResearchLab)
            .unwrap()
            .input;
        near(slow.duration_seconds, base.duration_seconds as f64 * 2.0);
        state.economy.research_time_multiplier = 0.5;
        let fast = research_quote("3", &state, Technology::LaserTechnology)
            .unwrap()
            .input;
        near(
            fast.duration_seconds,
            research.duration_seconds as f64 * 0.5,
        );
        let ship = unit(&state, Unit::Deathstar, 1).unwrap().input;
        state.speeds.units = 2.0;
        let faster = unit(&state, Unit::Deathstar, 1).unwrap().input;
        near(faster.duration_seconds, ship.duration_seconds as f64 / 2.0);
        state.economy.max_units_per_order = 3;
        assert_eq!(
            unit(&state, Unit::SmallCargo, 4),
            Err(CatalogError::InvalidQuantity { max: 3 })
        );
    }

    #[test]
    fn linked_laboratories_shorten_research() {
        let mut state = context();
        state
            .research
            .levels
            .insert("intergalactic_research_network".to_string(), 0);
        state
            .research
            .levels
            .insert("plasma_technology".to_string(), 0);
        state.other_laboratories = vec![Laboratory {
            planet_id: 9,
            level: 20,
        }];
        let seconds = |state: &GameplayOrderContext| {
            research_quote("3", state, Technology::PlasmaTechnology)
                .unwrap()
                .input
                .duration_seconds as f64
        };
        let alone = seconds(&state);
        state
            .research
            .levels
            .insert("intergalactic_research_network".to_string(), 1);
        // 1 + 20 against 1 + 20 + 20 laboratory levels.
        assert!((seconds(&state) - alone * 21.0 / 41.0).abs() <= 1.0);
    }

    #[test]
    fn a_full_planet_and_vacation_are_conflicts() {
        let mut state = context();
        state.planet.fields_base = 220; // 16 buildings of level 20, 100 from terraformers
        assert_eq!(state.planet.used_fields(), state.planet.total_fields());
        assert!(matches!(
            building_quote("3", &state, Building::MetalMine),
            Err(CatalogError::NotNow(reason)) if reason.contains("terraformer")
        ));
        assert!(building_quote("3", &state, Building::Terraformer).is_ok());
        state.on_vacation = true;
        assert!(matches!(
            building_quote("3", &state, Building::Terraformer),
            Err(CatalogError::NotNow(_))
        ));
        assert!(matches!(
            research_quote("3", &state, Technology::LaserTechnology),
            Err(CatalogError::NotNow(_))
        ));
        assert!(matches!(
            unit(&state, Unit::SmallCargo, 1),
            Err(CatalogError::NotNow(_))
        ));
    }

    #[test]
    fn external_ids_are_unique_and_lead_back_to_the_item() {
        assert_eq!(planet_buildings().count(), 16);
        let buildings = planet_buildings()
            .map(|building| {
                let id = camel_case(building.key());
                assert_eq!(parse_building(&id), Some(building));
                id
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(buildings.len(), 16);
        for unit in Unit::ALL {
            assert_eq!(parse_unit(&camel_case(unit.key())), Some(*unit));
        }
    }
}
