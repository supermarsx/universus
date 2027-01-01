//! Server-side catalogue and prices.
//!
//! A request names an item and a quantity. Its level, prerequisites, price and
//! duration come from `platform_db::quotes`, which computer players use too.
//! No value of the rules tables is repeated in this crate.

use axum::response::Response;
use game_economy::{Building, Location, Technology, Unit};
pub(super) use platform_db::quotes::{current_level, unit_options, CatalogError};
use platform_db::{
    quotes, Database, GameplayCancelledOrder, GameplayOrderContext, GameplayPlanetRow,
    GameplayQueueInput, GameplayWriteError, OrderCommand,
};
use serde::Serialize;
use serde_json::Value;

use crate::response::{bad_request, conflict, service_unavailable, success};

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

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DemolitionRequest {
    building_type: String,
    expected_level: i32,
    command_id: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ScrapRequest {
    unit: String,
    quantity: i64,
    command_id: Option<String>,
    expected_owned: Option<i64>,
    percent: Option<i32>,
}

fn scrap_response(result: Result<Value, GameplayWriteError>) -> Response {
    match result.map_err(map_write_error) {
        Ok(data) => success(data),
        Err(GatewayGameplayError::NotFound) => crate::response::not_found("Planet not found"),
        Err(GatewayGameplayError::BadRequest(reason)) => bad_request(&reason),
        Err(GatewayGameplayError::Conflict(reason)) if reason.starts_with("scrap_") => {
            use axum::response::IntoResponse;
            (
                axum::http::StatusCode::CONFLICT,
                axum::Json(serde_json::json!({
                    "success":false,"error":reason,"code":reason
                })),
            )
                .into_response()
        }
        Err(GatewayGameplayError::Conflict(reason)) => conflict(&reason),
        Err(GatewayGameplayError::Unavailable) => {
            service_unavailable("Gameplay repository is unavailable")
        }
    }
}

pub(super) async fn scrap_rate(
    axum::extract::Path(site): axum::extract::Path<String>,
    crate::auth_guard::AuthUser(user): crate::auth_guard::AuthUser,
    axum::Extension(database): axum::Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return service_unavailable("Gameplay repository is unavailable");
    };
    scrap_response(
        database
            .scrap_percent(&user.user_id, &site)
            .await
            .map(|percent| serde_json::json!({"percent":percent})),
    )
}

pub(super) async fn scrap<const COMMIT: bool>(
    axum::extract::Path(site): axum::extract::Path<String>,
    crate::auth_guard::AuthUser(user): crate::auth_guard::AuthUser,
    axum::Extension(database): axum::Extension<Option<Database>>,
    payload: Result<axum::Json<ScrapRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(axum::Json(input)) = payload else {
        return bad_request("Invalid scrap order");
    };
    let Some(unit) = parse_unit(&input.unit) else {
        return bad_request("Invalid scrap unit");
    };
    let confirmation = match (
        COMMIT,
        input.command_id.as_deref(),
        input.expected_owned,
        input.percent,
    ) {
        (false, None, None, None) => None,
        (true, Some(id), Some(owned), Some(percent)) => Some((id, owned, percent)),
        _ => return bad_request("Invalid scrap confirmation"),
    };
    let Some(database) = database else {
        return service_unavailable("Gameplay repository is unavailable");
    };
    scrap_response(
        database
            .gameplay_scrap(&user.user_id, &site, unit, input.quantity, confirmation)
            .await,
    )
}

/// A separate endpoint prevents a downgrade from ever being read as a build.
pub(super) async fn demolish<const MOON: bool>(
    axum::extract::Path(site): axum::extract::Path<String>,
    crate::auth_guard::AuthUser(user): crate::auth_guard::AuthUser,
    axum::Extension(database): axum::Extension<Option<Database>>,
    payload: Result<axum::Json<DemolitionRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(axum::Json(input)) = payload else {
        return bad_request("Invalid demolition payload");
    };
    let building = if MOON {
        Building::parse(&input.building_type)
            .ok()
            .filter(|item| platform_db::moon_buildings().any(|allowed| allowed == *item))
    } else {
        parse_building(&input.building_type)
    };
    let Some(building) = building else {
        return bad_request("Building type not found");
    };
    let Some(database) = database else {
        return service_unavailable("Gameplay repository is unavailable");
    };
    let (planet, moon) = if MOON {
        ("", Some(site.as_str()))
    } else {
        (site.as_str(), None)
    };
    match database
        .gameplay_demolish_building(
            &user.user_id,
            planet,
            moon,
            building.key(),
            input.expected_level,
            &input.command_id,
        )
        .await
        .map_err(map_write_error)
    {
        Ok(order) => success(serde_json::json!({
            "buildingType": camel_case(building.key()),
            "level": order.target_level,
            "levelTarget": order.target_level,
            "finishesInSeconds": order.finishes_in_seconds,
            "queueId": order.id,
            "isDemolition": true,
            "status": order.status,
        })),
        Err(GatewayGameplayError::BadRequest(message)) => bad_request(&message),
        Err(GatewayGameplayError::NotFound) => crate::response::not_found(if MOON {
            "Moon not found"
        } else {
            "Planet not found"
        }),
        Err(GatewayGameplayError::Conflict(message)) => conflict(&message),
        Err(GatewayGameplayError::Unavailable) => {
            service_unavailable("Gameplay repository is unavailable")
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
    Ok(CanonicalQuote {
        input: quotes::building_quote(user_id, context, building)?,
        api_id: camel_case(building.key()),
    })
}

pub(super) fn research_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    technology: Technology,
) -> Result<CanonicalQuote, CatalogError> {
    Ok(CanonicalQuote {
        input: quotes::research_quote(user_id, context, technology)?,
        api_id: technology.key().to_string(),
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UnitLimits {
    max_per_order: i64,
    max_waiting_orders: i64,
    on_vacation: bool,
}

impl UnitLimits {
    pub(super) fn new(context: &GameplayOrderContext, seconds: Option<i64>) -> Self {
        Self {
            max_per_order: seconds.map_or(0, |time| context.max_unit_order(time)),
            max_waiting_orders: context.economy.max_waiting_unit_orders,
            on_vacation: context.on_vacation,
        }
    }
}

pub(super) fn unit_quote(
    user_id: &str,
    context: &GameplayOrderContext,
    unit: Unit,
    quantity: i64,
) -> Result<CanonicalQuote, CatalogError> {
    Ok(CanonicalQuote {
        input: quotes::unit_quote(user_id, context, unit, quantity)?,
        api_id: camel_case(unit.key()),
    })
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
pub(crate) fn camel_case(key: &str) -> String {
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

/// The key of an order that is still to be given (ARC-009). `Err` is the whole
/// response: the answer that an earlier request with this key got, or a refusal.
///
/// `order` is everything the player chose, so that a key is not used for
/// something else. Requests without a key are carried out each time.
pub(super) async fn new_order(
    database: &Database,
    user_id: &str,
    key: Option<&str>,
    order: &[&str],
) -> Result<Option<OrderCommand>, Response> {
    let known = async {
        let command = OrderCommand::new(user_id, key, order)?;
        let answer = database.order_answer(command.as_ref()).await?;
        Ok((command, answer))
    };
    match known.await.map_err(map_write_error) {
        Ok((command, None)) => Ok(command),
        Ok((_, Some(answer))) => Err(success(answer)),
        Err(GatewayGameplayError::BadRequest(message)) => Err(bad_request(&message)),
        Err(GatewayGameplayError::Conflict(message)) => Err(conflict(&message)),
        Err(_) => Err(service_unavailable("Gameplay repository is unavailable")),
    }
}

/// The payload of an order as [`Database::order_once`] stores it.
pub(super) fn stored(payload: impl Serialize) -> Value {
    serde_json::to_value(payload).expect("payloads have text keys")
}

/// As [`map_write_error`], and says what is short of the price.
pub(super) fn map_order_error(
    error: GameplayWriteError,
    planet: &GameplayPlanetRow,
    order: &GameplayQueueInput,
) -> GatewayGameplayError {
    if error != GameplayWriteError::InsufficientResources {
        return map_write_error(error);
    }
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
    if !missing.is_empty() {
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

pub(super) fn catalog_error(error: CatalogError) -> Response {
    match error {
        CatalogError::NotNow(reason) => conflict(&reason),
        error => bad_request(&error.to_string()),
    }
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
        assert_eq!(UnitLimits::new(&state, Some(1)).max_per_order, 3);
        assert_eq!(UnitLimits::new(&state, None).max_per_order, 0);
        assert_eq!(UnitLimits::new(&state, Some(200_000_000)).max_per_order, 1);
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
