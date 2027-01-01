//! Balance settings, stored in `config_parameters`.
//!
//! Nothing is cached: a saved change is in force for the next read of every
//! service. Rules that must agree with each other read one
//! [`BalanceSettings`] and use it for the whole operation.

use std::collections::BTreeMap;
use std::fmt;

use game_fleet::{FleetPlanningConfig, MovementSettings};
use game_moon::mechanics::MoonRules;
use tokio_postgres::{error::SqlState, GenericClient, Row, Transaction};

mod branding;
pub use branding::branding_js_allowed;
mod funding;
pub(crate) use funding::load as load_funding_settings;
pub use funding::{FundingLink, FundingSettings};
mod universe;

const GALAXY_SHAPES: &[&str] = &[
    "flocculent",
    "spiral",
    "barred",
    "elliptical",
    "irregular",
    "lenticular",
    "ring",
    "interacting",
    "polar",
    "observed",
];
pub use universe::event_eligible;
pub(crate) use universe::{apply_universe_setting, validate_event_rules};

use crate::cached::Cached;
use crate::{Database, ExpeditionWeights};

const RELOCATION_KEYS: [&str; 5] = [
    "planets.relocation_enabled",
    "planets.relocation_cost",
    "planets.relocation_hours",
    "planets.relocation_limit",
    "planets.relocation_cooldown_hours",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelocationSettings {
    pub enabled: bool,
    pub cost: i32,
    pub hours: i32,
    pub limit: i32,
    pub cooldown_hours: i32,
}

/// Read all five values in one snapshot inside the caller's transaction.
/// An incomplete or invalid catalogue must never result in a free move.
pub async fn relocation_settings(
    transaction: &Transaction<'_>,
    universe_id: i64,
) -> crate::DbResult<RelocationSettings> {
    let rows = transaction.query(
        "SELECT parameter_key, data_type, min_value::text AS min_value, max_value::text AS max_value,
                COALESCE((validation_rules->>'integer')::boolean,FALSE) AS is_integer,
                COALESCE(world.game_settings ->> parameter_key, current_value) AS value
         FROM universes world CROSS JOIN config_parameters
         WHERE world.id=$1 AND parameter_key=ANY($2) AND retired_at IS NULL",
        &[&universe_id,&RELOCATION_KEYS.as_slice()]).await.map_err(|error| error.to_string())?;
    let mut values = BTreeMap::new();
    for row in &rows {
        let key: &str = row.get("parameter_key");
        let value = SettingRule::from_row(row)?.accept(row.get("value"))?;
        values.insert(key, value);
    }
    let get = |key: &str| values.get(key).ok_or_else(|| format!("missing {key}"));
    let number = |key: &str| {
        get(key)?
            .parse::<i32>()
            .map_err(|_| format!("invalid {key}"))
    };
    Ok(RelocationSettings {
        enabled: get("planets.relocation_enabled")? == "true",
        cost: number("planets.relocation_cost")?,
        hours: number("planets.relocation_hours")?,
        limit: number("planets.relocation_limit")?,
        cooldown_hours: number("planets.relocation_cooldown_hours")?,
    })
}

/// Decimal settings have at most this many places, so they are exact in
/// thousandths.
const DECIMAL_PLACES: usize = 3;
const MAX_TEXT_LENGTH: usize = 2_000;
const MAX_JSON_LENGTH: usize = 200_000;
const MAX_REASON_LENGTH: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    /// A stored value is missing or breaks its own rule.
    Invalid(String),
    Database(String),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(formatter, "invalid stored setting: {message}"),
            Self::Database(message) => write!(formatter, "settings are unavailable: {message}"),
        }
    }
}

impl std::error::Error for SettingsError {}

#[derive(Debug, Clone, PartialEq)]
pub struct CombatSettings {
    pub max_rounds: i32,
    pub rapid_fire_enabled: bool,
    pub damage_multiplier: f64,
    pub shield_multiplier: f64,
    pub hull_multiplier: f64,
    /// Share of the metal and crystal cost of destroyed ships.
    pub debris_fraction: f64,
    pub defense_rebuild_chance: f64,
    /// Share of each resource on the planet.
    pub loot_fraction: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetSettings {
    /// Divides flight time.
    pub speed_multiplier_milli: i32,
    /// Multiplies ship speed.
    pub ship_speed_multiplier_milli: i32,
    pub fuel_multiplier_milli: i32,
    pub cargo_multiplier_milli: i32,
    pub max_galaxies: i32,
    pub max_systems: i32,
    pub max_positions: i32,
    pub max_active_per_location: i64,
    pub min_destroy_flight_seconds: i64,
    pub noob_protection_enabled: bool,
    pub noob_protection_points: i64,
    pub noob_protection_multiplier_milli: i64,
    /// Espionage launches of one player in 60 seconds.
    pub espionage_launches_per_minute: i64,
    /// Espionage launches of one player at one other in 24 hours; 0 is no limit.
    pub espionage_launches_per_target: i64,
    /// Controls new ACS actions. Already launched fleets continue to resolve.
    pub acs_enabled: bool,
    pub acs_attack_enabled: bool,
    pub acs_defend_enabled: bool,
    pub acs_pacts_enabled: bool,
    /// Maximum total stay, including depot extensions.
    pub acs_max_hold_seconds: i64,
    /// Counts both inbound guests and fleets already defending.
    pub acs_max_holding_fleets: i64,
    /// Maximum total invitations sent for one attack group.
    pub acs_max_invitations: i64,
    /// Players in a new joint attack (ACS-002).
    pub acs_max_participants: i32,
    /// Part of the remaining time by which a joining fleet may delay (ACS-004).
    pub acs_max_delay_percent: i64,
    /// What one level of an alliance depot hands out in an hour (ACS-011).
    pub depot_deuterium_per_hour: i64,
    pub expedition_weights: ExpeditionWeights,
    pub expedition_alien_percent: i64,
    pub expedition_max_crystal: i64,
    pub expedition_max_deuterium: i64,
    pub expedition_pirate_percent: i64,
    pub expedition_hourly_bonus: i64,
    pub expedition_max_dark_matter: i64,
    pub expedition_max_ships: i64,
    pub expedition_max_metal: i64,
}

impl FleetSettings {
    /// The settings for one flight. The universe speed belongs to the universe,
    /// the other two to the order.
    pub fn movement(
        &self,
        universe_speed: i32,
        speed_percent: i32,
        hold_seconds: i64,
    ) -> MovementSettings {
        MovementSettings {
            planning: FleetPlanningConfig {
                universe_speed,
                speed_percent,
                fuel_multiplier_milli: self.fuel_multiplier_milli,
                cargo_multiplier_milli: self.cargo_multiplier_milli,
                max_galaxies: self.max_galaxies,
                max_systems: self.max_systems,
                max_positions: self.max_positions,
                hold_seconds,
            },
            fleet_speed_multiplier_milli: self.speed_multiplier_milli,
            ship_speed_multiplier_milli: self.ship_speed_multiplier_milli,
            min_destroy_flight_seconds: self.min_destroy_flight_seconds,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EconomySettings {
    pub starting_metal: i64,
    pub starting_crystal: i64,
    pub starting_deuterium: i64,
    pub production_multiplier: f64,
    pub metal_multiplier: f64,
    pub crystal_multiplier: f64,
    pub deuterium_multiplier: f64,
    pub building_cost_multiplier: f64,
    pub building_time_multiplier: f64,
    pub research_cost_multiplier: f64,
    pub research_time_multiplier: f64,
    pub max_building_queue: i32,
    pub max_units_per_order: i64,
    pub max_waiting_unit_orders: i64,
}

/// Limits on what players do with moons. The rules themselves are [`MoonRules`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoonLimits {
    /// Phalanx scans of one moon in a UTC day; 0 is no limit.
    pub daily_scans: i64,
    /// Time between two launches of destroy missions by a player at the same
    /// moon; 0 turns the limit off.
    pub destroy_launch_pause_seconds: i64,
}

/// Range and speed of interplanetary missiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissileSettings {
    pub range_per_drive_level: i64,
    pub range_reduction: i64,
    pub flight_base_seconds: i64,
    pub flight_seconds_per_system: i64,
}

/// All rule settings as they were at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct BalanceSettings {
    /// Id of the last recorded change, 0 before the first.
    pub revision: i64,
    pub building_demolition_enabled: bool,
    pub attack_window_minutes: i32,
    pub max_pending_minutes: i32,
    pub combat: CombatSettings,
    pub fleet: FleetSettings,
    pub economy: EconomySettings,
    // Preserve independent components for replay of changes and event expiry.
    pub(crate) production_before_overall: f64,
    pub(crate) overall_multiplier: f64,
    pub(crate) overall_production: bool,
    pub moon: MoonRules,
    pub moon_limits: MoonLimits,
    pub missiles: MissileSettings,
}

const BUILDING_DEMOLITION_ENABLED: &str = "buildings.demolition_enabled";

pub(crate) const BALANCE_KEYS: &[&str] = &[
    "buildings.cost_multiplier",
    BUILDING_DEMOLITION_ENABLED,
    "buildings.max_queue_size",
    "buildings.time_multiplier",
    "combat.armor_reduction",
    "combat.damage_multiplier",
    "combat.debris_field_percentage",
    "combat.loot_percentage",
    "combat.max_battle_rounds",
    "combat.noob_protection_enabled",
    "combat.noob_protection_multiplier",
    "combat.noob_protection_points",
    "combat.rapid_fire_enabled",
    "combat.shield_absorption",
    "defense.rebuild_chance",
    "fleet.acs_attack_enabled",
    "fleet.acs_defend_enabled",
    "fleet.acs_enabled",
    "fleet.acs_max_delay_percent",
    "fleet.acs_max_hold_seconds",
    "fleet.acs_max_holding_fleets",
    "fleet.acs_max_invitations",
    "fleet.acs_max_participants",
    "fleet.acs_pacts_enabled",
    "fleet.cargo_multiplier",
    "fleet.depot_deuterium_per_hour",
    "fleet.espionage_launches_per_minute",
    "fleet.espionage_launches_per_target",
    "fleet.expedition_alien_percent",
    "fleet.expedition_max_crystal",
    "fleet.expedition_max_deuterium",
    "fleet.expedition_pirate_percent",
    "fleet.expedition_hourly_bonus",
    "fleet.expedition_max_dark_matter",
    "fleet.expedition_max_ships",
    "fleet.expedition_max_metal",
    "fleet.expedition_outcomes",
    "fleet.fuel_consumption_multiplier",
    "fleet.max_active_per_planet",
    "fleet.min_destroy_flight_seconds",
    "fleet.ship_speed_multiplier",
    "fleet.speed_multiplier",
    "gameplay.overall_construction",
    "gameplay.overall_fleet",
    "gameplay.overall_multiplier",
    "gameplay.overall_production",
    "gameplay.overall_research",
    "missiles.flight_base_seconds",
    "missiles.flight_seconds_per_system",
    "missiles.range_per_drive_level",
    "missiles.range_reduction",
    "moon.base_diameter",
    "moon.base_fields",
    "moon.chance_cap_percent",
    "moon.chance_unit",
    "moon.daily_scan_limit",
    "moon.deathstar_loss_factor",
    "moon.destroy_factor",
    "moon.destroy_launch_pause_seconds",
    "moon.diameter_jitter",
    "moon.diameter_per_percent",
    "moon.fields_per_lunar_base",
    "moon.jump_gate_cooldown_seconds",
    "moon.max_diameter",
    "moon.max_lunar_base",
    "moon.min_diameter",
    "moon.scan_cooldown_seconds",
    "moon.scan_cost_deuterium",
    "research.cost_multiplier",
    "research.time_multiplier",
    "resources.crystal_multiplier",
    "resources.deuterium_multiplier",
    "resources.metal_multiplier",
    "resources.production_multiplier",
    "resources.starting_crystal",
    "resources.starting_deuterium",
    "resources.starting_metal",
    "ships.max_units_per_order",
    "ships.max_waiting_orders",
    "universe.max_galaxies",
    "universe.max_planets",
    "universe.max_systems",
    "vacation.attack_window_minutes",
    "vacation.max_pending_minutes",
];

/// Read all rule settings with one statement, which makes them one consistent
/// snapshot. Pass the open transaction when the operation has one: `&*transaction`
/// for one from the pool, `transaction` for a borrowed `tokio_postgres::Transaction`.
pub async fn load_balance_settings<C>(client: &C) -> Result<BalanceSettings, SettingsError>
where
    C: GenericClient + Sync,
{
    load_balance_for(client, None).await
}

pub(crate) async fn load_balance_for<C: GenericClient + Sync>(
    client: &C,
    universe_id: Option<i64>,
) -> Result<BalanceSettings, SettingsError> {
    let rows = client
        .query(
            BALANCE_SETTINGS,
            &[&BALANCE_KEYS, &universe_id, &None::<i32>],
        )
        .await
        .map_err(|error| SettingsError::Database(error.to_string()))?;
    balance_settings_of(&rows)
}

/// Resolve the universe in the same statement as the rules.
pub async fn load_balance_for_user<C: GenericClient + Sync>(
    client: &C,
    user_id: i32,
) -> Result<BalanceSettings, SettingsError> {
    let rows = client
        .query(BALANCE_SETTINGS, &[&BALANCE_KEYS, &None::<i64>, &user_id])
        .await
        .map_err(|error| SettingsError::Database(error.to_string()))?;
    balance_settings_of(&rows)
}

/// [`load_balance_settings`] with a statement that the connection keeps.
pub(crate) async fn kept_balance_settings(
    transaction: &crate::cached::Transaction<'_>,
    universe_id: i64,
) -> Result<BalanceSettings, SettingsError> {
    let rows = Cached::query(
        transaction,
        BALANCE_SETTINGS,
        &[&BALANCE_KEYS, &universe_id, &None::<i32>],
    )
    .await
    .map_err(|error| SettingsError::Database(error.to_string()))?;
    balance_settings_of(&rows)
}

/// The question of [`load_balance_settings`], for [`BALANCE_KEYS`]. Whoever asks it
/// together with others gives the rows to [`balance_settings_of`].
pub(crate) const BALANCE_SETTINGS: &str = "WITH scope AS MATERIALIZED (
        SELECT game_settings, scheduled_multiplier_rules(id,$3) || active_event_rules(id) AS overrides,
               game_settings_revision + event_rule_revision(id) AS game_settings_revision
        FROM universes WHERE id = COALESCE($2::BIGINT, (SELECT universe_id FROM users WHERE id=$3))
     )
     SELECT parameter_key, data_type,
            COALESCE(scope.game_settings ->> parameter_key, current_value) AS base_value,
            COALESCE(scope.overrides ->> parameter_key, scope.game_settings ->> parameter_key, current_value) AS current_value,
            min_value::TEXT AS min_value, max_value::TEXT AS max_value,
            COALESCE((validation_rules->>'integer')::BOOLEAN, FALSE) AS is_integer,
            (SELECT COALESCE(MAX(change_id), 0)::BIGINT FROM config_change_history)
                + COALESCE(scope.game_settings_revision, 0) AS revision
     FROM config_parameters
     LEFT JOIN scope ON TRUE
     WHERE parameter_key = ANY($1)";

pub(crate) fn balance_settings_of(rows: &[Row]) -> Result<BalanceSettings, SettingsError> {
    let revision = rows.first().map_or(0, |row| row.get("revision"));
    let mut values = BTreeMap::new();
    for row in rows {
        let key = row.get::<_, String>("parameter_key");
        let value = SettingRule::from_row(row)
            .and_then(|rule| rule.accept(&row.get::<_, String>("current_value")))
            .map_err(|message| SettingsError::Invalid(format!("{key}: {message}")))?;
        values.insert(key, value);
    }
    BalanceValues(values).build(revision)
}

/// Accepted values by key.
struct BalanceValues(BTreeMap<String, String>);

impl BalanceValues {
    fn get<T: std::str::FromStr>(&self, key: &str) -> Result<T, SettingsError> {
        let value = self
            .0
            .get(key)
            .ok_or_else(|| SettingsError::Invalid(format!("{key} is missing")))?;
        value
            .parse()
            .map_err(|_| SettingsError::Invalid(format!("{key}: unexpected value {value}")))
    }

    fn milli<T: TryFrom<i64>>(&self, key: &str) -> Result<T, SettingsError> {
        let value = self.get::<String>(key)?;
        parse_milli(&value)
            .and_then(|milli| T::try_from(milli).ok())
            .ok_or_else(|| SettingsError::Invalid(format!("{key}: unexpected value {value}")))
    }

    fn build(&self, revision: i64) -> Result<BalanceSettings, SettingsError> {
        let overall_milli = self.milli::<i64>("gameplay.overall_multiplier")?;
        let overall_multiplier = overall_milli as f64 / 1000.0;
        let overall_production = self.get::<bool>("gameplay.overall_production")?;
        let production_before_overall = self.get::<f64>("resources.production_multiplier")?;
        let time = |key, switch| -> Result<f64, SettingsError> {
            let duration = self.get::<f64>(key)?;
            Ok(if self.get::<bool>(switch)? {
                duration / overall_multiplier
            } else {
                duration
            })
        };
        let mut fleet_speed = self.milli::<i64>("fleet.speed_multiplier")?;
        if self.get::<bool>("gameplay.overall_fleet")? {
            fleet_speed = (fleet_speed * overall_milli + 500) / 1000;
        }
        let settings = BalanceSettings {
            production_before_overall,
            overall_multiplier,
            overall_production,
            revision,
            building_demolition_enabled: self.get(BUILDING_DEMOLITION_ENABLED)?,
            attack_window_minutes: self.get("vacation.attack_window_minutes")?,
            max_pending_minutes: self.get("vacation.max_pending_minutes")?,
            combat: CombatSettings {
                max_rounds: self.get("combat.max_battle_rounds")?,
                rapid_fire_enabled: self.get("combat.rapid_fire_enabled")?,
                damage_multiplier: self.get("combat.damage_multiplier")?,
                shield_multiplier: self.get("combat.shield_absorption")?,
                hull_multiplier: self.get("combat.armor_reduction")?,
                debris_fraction: self.get("combat.debris_field_percentage")?,
                defense_rebuild_chance: self.get("defense.rebuild_chance")?,
                loot_fraction: self.get("combat.loot_percentage")?,
            },
            fleet: FleetSettings {
                speed_multiplier_milli: fleet_speed.clamp(1, 1_000_000) as i32,
                ship_speed_multiplier_milli: self.milli("fleet.ship_speed_multiplier")?,
                fuel_multiplier_milli: self.milli("fleet.fuel_consumption_multiplier")?,
                cargo_multiplier_milli: self.milli("fleet.cargo_multiplier")?,
                max_galaxies: self.get("universe.max_galaxies")?,
                max_systems: self.get("universe.max_systems")?,
                max_positions: self.get("universe.max_planets")?,
                max_active_per_location: self.get("fleet.max_active_per_planet")?,
                min_destroy_flight_seconds: self.get("fleet.min_destroy_flight_seconds")?,
                noob_protection_enabled: self.get("combat.noob_protection_enabled")?,
                noob_protection_points: self.get("combat.noob_protection_points")?,
                noob_protection_multiplier_milli: self
                    .milli("combat.noob_protection_multiplier")?,
                espionage_launches_per_minute: self.get("fleet.espionage_launches_per_minute")?,
                espionage_launches_per_target: self.get("fleet.espionage_launches_per_target")?,
                acs_enabled: self.get("fleet.acs_enabled")?,
                acs_attack_enabled: self.get("fleet.acs_attack_enabled")?,
                acs_defend_enabled: self.get("fleet.acs_defend_enabled")?,
                acs_pacts_enabled: self.get("fleet.acs_pacts_enabled")?,
                acs_max_hold_seconds: self.get("fleet.acs_max_hold_seconds")?,
                acs_max_holding_fleets: self.get("fleet.acs_max_holding_fleets")?,
                acs_max_invitations: self.get("fleet.acs_max_invitations")?,
                acs_max_participants: self.get("fleet.acs_max_participants")?,
                acs_max_delay_percent: self.get("fleet.acs_max_delay_percent")?,
                depot_deuterium_per_hour: self.get("fleet.depot_deuterium_per_hour")?,
                expedition_weights: ExpeditionWeights::parse(
                    &self.get::<String>("fleet.expedition_outcomes")?,
                )
                .map_err(|message| {
                    SettingsError::Invalid(format!("fleet.expedition_outcomes: {message}"))
                })?,
                expedition_alien_percent: self.get("fleet.expedition_alien_percent")?,
                expedition_max_crystal: self.get("fleet.expedition_max_crystal")?,
                expedition_max_deuterium: self.get("fleet.expedition_max_deuterium")?,
                expedition_pirate_percent: self.get("fleet.expedition_pirate_percent")?,
                expedition_hourly_bonus: self.get("fleet.expedition_hourly_bonus")?,
                expedition_max_dark_matter: self.get("fleet.expedition_max_dark_matter")?,
                expedition_max_ships: self.get("fleet.expedition_max_ships")?,
                expedition_max_metal: self.get("fleet.expedition_max_metal")?,
            },
            economy: EconomySettings {
                starting_metal: self.get("resources.starting_metal")?,
                starting_crystal: self.get("resources.starting_crystal")?,
                starting_deuterium: self.get("resources.starting_deuterium")?,
                production_multiplier: production_before_overall
                    * if overall_production {
                        overall_multiplier
                    } else {
                        1.0
                    },
                metal_multiplier: self.get("resources.metal_multiplier")?,
                crystal_multiplier: self.get("resources.crystal_multiplier")?,
                deuterium_multiplier: self.get("resources.deuterium_multiplier")?,
                building_cost_multiplier: self.get("buildings.cost_multiplier")?,
                building_time_multiplier: time(
                    "buildings.time_multiplier",
                    "gameplay.overall_construction",
                )?,
                research_cost_multiplier: self.get("research.cost_multiplier")?,
                research_time_multiplier: time(
                    "research.time_multiplier",
                    "gameplay.overall_research",
                )?,
                max_building_queue: self.get("buildings.max_queue_size")?,
                max_units_per_order: self.get("ships.max_units_per_order")?,
                max_waiting_unit_orders: self.get("ships.max_waiting_orders")?,
            },
            moon: MoonRules {
                chance_unit: self.get("moon.chance_unit")?,
                chance_cap_percent: self.get("moon.chance_cap_percent")?,
                base_diameter: self.get("moon.base_diameter")?,
                diameter_per_percent: self.get("moon.diameter_per_percent")?,
                diameter_jitter: self.get("moon.diameter_jitter")?,
                min_diameter: self.get("moon.min_diameter")?,
                max_diameter: self.get("moon.max_diameter")?,
                base_fields: self.get("moon.base_fields")?,
                fields_per_lunar_base: self.get("moon.fields_per_lunar_base")?,
                max_lunar_base: self.get("moon.max_lunar_base")?,
                scan_cost_deuterium: self.get("moon.scan_cost_deuterium")?,
                scan_cooldown_seconds: self.get("moon.scan_cooldown_seconds")?,
                jump_gate_cooldown_seconds: self.get("moon.jump_gate_cooldown_seconds")?,
                destroy_factor: self.get("moon.destroy_factor")?,
                deathstar_loss_factor: self.get("moon.deathstar_loss_factor")?,
            },
            moon_limits: MoonLimits {
                daily_scans: self.get("moon.daily_scan_limit")?,
                destroy_launch_pause_seconds: self.get("moon.destroy_launch_pause_seconds")?,
            },
            missiles: MissileSettings {
                range_per_drive_level: self.get("missiles.range_per_drive_level")?,
                range_reduction: self.get("missiles.range_reduction")?,
                flight_base_seconds: self.get("missiles.flight_base_seconds")?,
                flight_seconds_per_system: self.get("missiles.flight_seconds_per_system")?,
            },
        };
        if settings.moon.min_diameter > settings.moon.max_diameter {
            return Err(SettingsError::Invalid(
                "moon.min_diameter must not exceed moon.max_diameter".to_string(),
            ));
        }
        Ok(settings)
    }
}

/// What a setting accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SettingRule {
    order_timing: bool,
    fair_exceptions: bool,
    data_type: String,
    chat_filter: bool,
    notification_preset: bool,
    keyboard_keys: bool,
    multiplier_schedule: bool,
    paid_boosts: bool,
    bonus_dates: bool,
    legal_document: bool,
    is_integer: bool,
    min_milli: Option<i64>,
    max_milli: Option<i64>,
}

fn valid_bonus_day(date: &str) -> bool {
    if date.len() != 10
        || !date.bytes().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let year = date[..4].parse::<u32>().unwrap_or_default();
    let month = date[5..7].parse::<u32>().unwrap_or_default();
    let day = date[8..].parse::<u32>().unwrap_or_default();
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day)
}

fn multiplier_schedule(raw: &str) -> Result<String, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Step {
        key: String,
        by: String,
        at: u64,
        value: serde_json::Number,
    }
    let steps: Vec<Step> = serde_json::from_str(raw)
        .map_err(|_| "use an array of key, by, at and value entries".to_string())?;
    if steps.len() > 64 {
        return Err("at most 64 multiplier steps".into());
    }
    let mut axes = BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    for step in &steps {
        let maximum = match step.key.as_str() {
            "resources.production_multiplier"
            | "resources.metal_multiplier"
            | "resources.crystal_multiplier"
            | "resources.deuterium_multiplier" => 100_000,
            "buildings.time_multiplier"
            | "buildings.cost_multiplier"
            | "research.time_multiplier"
            | "research.cost_multiplier" => 10_000,
            _ => return Err("unsupported multiplier".into()),
        };
        let limit = match step.by.as_str() {
            "days" => 365_000,
            "total" | "economy" | "research" | "military" => 9_007_199_254_740_991,
            _ => return Err("unsupported threshold type".into()),
        };
        if step.at > limit
            || !parse_milli(&step.value.to_string()).is_some_and(|n| (100..=maximum).contains(&n))
        {
            return Err("threshold or multiplier outside the accepted range".into());
        }
        if axes
            .insert(&step.key, &step.by)
            .is_some_and(|axis| axis != &step.by)
            || !seen.insert((&step.key, step.at))
        {
            return Err("use one threshold type and distinct thresholds per multiplier".into());
        }
    }
    Ok(raw.to_owned())
}

impl SettingRule {
    fn from_row(row: &Row) -> Result<Self, String> {
        let bound = |column: &str| {
            row.get::<_, Option<String>>(column)
                .map(|value| {
                    parse_milli(&value).ok_or_else(|| format!("unusable {column} {value}"))
                })
                .transpose()
        };
        Ok(Self {
            data_type: row.get("data_type"),
            order_timing: row.get::<_, &str>("parameter_key") == "buildings.order_end_time",
            fair_exceptions: row.get::<_, &str>("parameter_key") == "fair_play.exceptions",
            chat_filter: matches!(
                row.get::<_, &str>("parameter_key"),
                "chat.filter_action" | "chat.blocked_words"
            ),
            paid_boosts: row.get::<_, &str>("parameter_key") == "gameplay.paid_boosts",
            bonus_dates: row.get::<_, &str>("parameter_key") == "gameplay.daily_bonus_dates",
            keyboard_keys: row.get::<_, &str>("parameter_key") == "navigation.keyboard_keys",
            multiplier_schedule: row.get::<_, &str>("parameter_key")
                == "gameplay.multiplier_schedule",
            notification_preset: row.get::<_, &str>("parameter_key")
                == "notifications.default_preset",
            legal_document: matches!(
                row.get::<_, &str>("parameter_key"),
                "legal.terms_text"
                    | "legal.privacy_text"
                    | "legal.returns_text"
                    | "legal.footer_links"
                    | "funding.links"
                    | "funding.message"
            ),
            is_integer: row.get("is_integer"),
            min_milli: bound("min_value")?,
            max_milli: bound("max_value")?,
        })
    }

    /// The value in its stored form, or why it is refused.
    fn accept(&self, value: &str) -> Result<String, String> {
        match self.data_type.as_str() {
            "number" => {
                let milli = parse_milli(value).ok_or_else(|| {
                    format!("must be a number with at most {DECIMAL_PLACES} decimal places")
                })?;
                if self.is_integer && milli % 1_000 != 0 {
                    return Err("must be a whole number".to_string());
                }
                if let Some(min) = self.min_milli.filter(|min| milli < *min) {
                    return Err(format!("must be at least {}", format_milli(min)));
                }
                if let Some(max) = self.max_milli.filter(|max| milli > *max) {
                    return Err(format!("must be at most {}", format_milli(max)));
                }
                Ok(format_milli(milli))
            }
            "boolean" => match value.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Ok("true".to_string()),
                "false" | "0" => Ok("false".to_string()),
                _ => Err("must be true or false".to_string()),
            },
            "string" if self.order_timing => match value.trim() {
                mode @ ("true" | "false" | "both" | "total") => Ok(mode.to_string()),
                _ => Err("choose a supported order time display".into()),
            },
            "string" if self.fair_exceptions => {
                if value.trim().is_empty() {
                    return Ok(String::new());
                }
                let mut entries: Vec<_> = value.split(',').map(str::trim).collect();
                if value.len()>MAX_TEXT_LENGTH || !entries.iter().all(|item|{
                    let parts=item.split(':').collect::<Vec<_>>();
                    matches!(parts.as_slice(),[rule,user,date] if matches!(*rule,"bash"|"transfer"|"language") && user.parse::<i32>().is_ok_and(|n|n>=0 && n.to_string()==*user) && valid_bonus_day(date))
                }){return Err("Use rule:playerID:YYYY-MM-DD, separated by commas".into());}
                entries.sort_unstable();
                entries.dedup();
                Ok(entries.join(","))
            }
            "string" if self.chat_filter => game_chat::FilterAction::parse(value)
                .map(|_| value.to_string())
                .ok_or_else(|| "use hide, refuse or report".to_string()),
            "string" if self.bonus_dates => {
                if value.trim().is_empty() {
                    return Ok(String::new());
                }
                let mut dates: Vec<_> = value.split(',').map(str::trim).collect();
                if value.len() > MAX_TEXT_LENGTH || !dates.iter().all(|day| valid_bonus_day(day)) {
                    return Err("use comma-separated UTC dates in YYYY-MM-DD format".into());
                }
                dates.sort_unstable();
                dates.dedup();
                Ok(dates.join(","))
            }
            "string" if self.paid_boosts => match value {
                "all" | "none" | "boosters" | "officers" | "no_packs" => Ok(value.to_string()),
                _ => Err("unknown paid boosts policy".into()),
            },
            "string" if self.keyboard_keys => serde_json::from_str::<serde_json::Value>(value)
                .ok()
                .filter(crate::themes::valid_keyboard_keys)
                .map(|keys| keys.to_string())
                .ok_or_else(|| {
                    "Use distinct lowercase letters or digits, or leave destinations blank"
                        .to_string()
                }),
            "string" if self.notification_preset => {
                if crate::notifications::PRESETS.contains(&value) {
                    Ok(value.to_string())
                } else {
                    Err("unknown notification preset".into())
                }
            }
            "string" if self.legal_document => {
                let text = value.replace("\r\n", "\n").replace('\r', "\n");
                if text.chars().count() > 50_000 {
                    Err("must have at most 50000 characters".to_string())
                } else if text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
                {
                    Err("contains an unsupported control character".to_string())
                } else {
                    Ok(text.trim().to_owned())
                }
            }
            "string" => {
                if value.chars().count() > MAX_TEXT_LENGTH {
                    Err(format!("must have at most {MAX_TEXT_LENGTH} characters"))
                } else if value.chars().any(char::is_control) {
                    Err("must not contain control characters".to_string())
                } else {
                    Ok(value.to_string())
                }
            }
            "json" => {
                if value.len() > MAX_JSON_LENGTH {
                    Err(format!("must have at most {MAX_JSON_LENGTH} bytes"))
                } else if self.multiplier_schedule {
                    multiplier_schedule(value)
                } else if self.chat_filter {
                    // Universe overrides don't pass through the global SQL constraint.
                    serde_json::from_str::<BTreeMap<String, Vec<String>>>(value)
                        .map(|_| value.to_string())
                        .map_err(|_| "use an object of word lists by language".to_string())
                } else if serde_json::from_str::<serde_json::Value>(value).is_err() {
                    Err("must be valid JSON".to_string())
                } else {
                    Ok(value.to_string())
                }
            }
            other => Err(format!("has the unsupported type {other}")),
        }
    }
}

/// Thousandths of a plain decimal number. Exponents and further decimal places
/// other than zeros are refused.
fn parse_milli(value: &str) -> Option<i64> {
    let value = value.trim();
    let (negative, digits) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    let all_digits =
        |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !all_digits(whole) || !all_digits(fraction) {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > DECIMAL_PLACES {
        return None;
    }
    let milli = whole
        .parse::<i64>()
        .ok()?
        .checked_mul(1_000)?
        .checked_add(format!("{fraction:0<DECIMAL_PLACES$}").parse().ok()?)?;
    Some(if negative { -milli } else { milli })
}

fn format_milli(milli: i64) -> String {
    let sign = if milli < 0 { "-" } else { "" };
    let absolute = milli.unsigned_abs();
    let text = format!("{sign}{}.{:03}", absolute / 1_000, absolute % 1_000);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A setting as an administrator sees it. The values of a secret are left out.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingRow {
    pub key: String,
    pub category: String,
    pub name: String,
    pub description: String,
    pub data_type: String,
    pub value: Option<String>,
    pub default_value: Option<String>,
    pub min_value: Option<String>,
    pub max_value: Option<String>,
    pub is_integer: bool,
    pub is_modified: bool,
    pub is_editable: bool,
    pub is_public: bool,
    pub is_secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingCategoryRow {
    pub category: String,
    pub display_name: String,
    pub description: String,
    pub setting_count: i64,
    pub modified_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingChangeRow {
    pub change_id: i64,
    pub key: String,
    /// `set` or `reset`.
    pub kind: String,
    /// `None` for a secret.
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub changed_by: Option<i64>,
    pub changed_by_username: Option<String>,
    pub reason: Option<String>,
    pub changed_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingChangeError {
    NotFound,
    /// The value is refused and the old one stays in force.
    Invalid(String),
    NotEditable,
    Database(String),
}

impl fmt::Display for SettingChangeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("setting not found"),
            Self::Invalid(message) => write!(formatter, "setting refused: {message}"),
            Self::NotEditable => formatter.write_str("setting cannot be changed"),
            Self::Database(message) => write!(formatter, "settings are unavailable: {message}"),
        }
    }
}

impl std::error::Error for SettingChangeError {}

fn change_database_error(error: impl fmt::Display) -> SettingChangeError {
    SettingChangeError::Database(error.to_string())
}

pub(crate) enum SettingChange<'a> {
    Set(&'a str),
    Reset,
}

pub struct AiPolicy {
    pub help_model: String,
    pub help_timeout: i64,
    pub review_enabled: bool,
    pub review_model: String,
    pub review_limit: i64,
    pub review_tokens: i64,
    pub review_timeout: i64,
}

impl Database {
    /// The rule settings in force, for an operation without a transaction.
    pub async fn balance_settings(&self) -> Result<BalanceSettings, SettingsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| SettingsError::Database(error.to_string()))?;
        load_balance_settings(&**client).await
    }

    /// All settings, or those of one category, in display order.
    pub async fn settings(
        &self,
        category: Option<&str>,
    ) -> Result<Vec<SettingRow>, SettingChangeError> {
        let client = self.pool.get().await.map_err(change_database_error)?;
        read_settings(&**client, category, None).await
    }

    /// Live limits for the two operator-configured providers.
    pub async fn ai_policy(&self) -> Result<AiPolicy, SettingChangeError> {
        let rows = self.settings(Some("ai")).await?;
        let text = |key: &str| {
            rows.iter()
                .find(|r| r.key == key)
                .and_then(|r| r.value.clone())
                .unwrap_or_default()
        };
        let number = |key: &str| text(key).parse::<i64>().unwrap_or(1);
        Ok(AiPolicy {
            help_model: text("ai.help_model"),
            help_timeout: number("ai.help_timeout"),
            review_enabled: text("ai.review_enabled") == "true",
            review_model: text("ai.review_model"),
            review_limit: number("ai.review_limit"),
            review_tokens: number("ai.review_tokens"),
            review_timeout: number("ai.review_timeout"),
        })
    }

    pub async fn public_settings(&self) -> Result<Vec<SettingRow>, SettingChangeError> {
        let mut settings = self.settings(None).await?;
        settings.retain(|setting| setting.is_public && !setting.is_secret);
        Ok(settings)
    }

    /// Id of the last recorded change, 0 before the first.
    pub async fn settings_revision(&self) -> Result<i64, SettingChangeError> {
        let client = self.pool.get().await.map_err(change_database_error)?;
        client
            .query_one(
                "SELECT COALESCE(MAX(change_id), 0)::BIGINT FROM config_change_history",
                &[],
            )
            .await
            .map(|row| row.get(0))
            .map_err(change_database_error)
    }

    pub async fn setting(&self, key: &str) -> Result<SettingRow, SettingChangeError> {
        let client = self.pool.get().await.map_err(change_database_error)?;
        read_settings(&**client, None, Some(key))
            .await?
            .pop()
            .ok_or(SettingChangeError::NotFound)
    }

    pub async fn setting_categories(&self) -> Result<Vec<SettingCategoryRow>, SettingChangeError> {
        let client = self.pool.get().await.map_err(change_database_error)?;
        let settings = read_settings(&**client, None, None).await?;
        let rows = client
            .query(
                "SELECT category_name, display_name, COALESCE(description, '') AS description
                 FROM config_categories
                 WHERE is_active
                 ORDER BY sort_order, category_name",
                &[],
            )
            .await
            .map_err(change_database_error)?;
        Ok(rows
            .iter()
            .map(|row| {
                let category = row.get::<_, String>("category_name");
                let members = || settings.iter().filter(|row| row.category == category);
                SettingCategoryRow {
                    setting_count: members().count() as i64,
                    modified_count: members().filter(|row| row.is_modified).count() as i64,
                    display_name: row.get("display_name"),
                    description: row.get("description"),
                    category,
                }
            })
            .collect())
    }

    /// Changes, newest first, optionally of one setting.
    pub async fn setting_history(
        &self,
        key: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SettingChangeRow>, SettingChangeError> {
        let client = self.pool.get().await.map_err(change_database_error)?;
        let rows = client
            .query(
                "SELECT change.change_id::BIGINT AS change_id, setting.parameter_key,
                        change.change_kind,
                        CASE WHEN NOT setting.is_secret THEN change.old_value END AS old_value,
                        CASE WHEN NOT setting.is_secret THEN change.new_value END AS new_value,
                        change.changed_by::BIGINT AS changed_by, users.username,
                        change.change_reason,
                        EXTRACT(EPOCH FROM change.applied_at::TIMESTAMPTZ)::BIGINT
                            AS changed_at_unix
                 FROM config_change_history AS change
                 JOIN config_parameters AS setting USING (parameter_id)
                 LEFT JOIN users ON users.id = change.changed_by
                 WHERE $1::TEXT IS NULL OR setting.parameter_key = $1
                 ORDER BY change.change_id DESC
                 LIMIT $2",
                &[&key, &limit.clamp(1, 500)],
            )
            .await
            .map_err(change_database_error)?;
        Ok(rows
            .iter()
            .map(|row| SettingChangeRow {
                change_id: row.get("change_id"),
                key: row.get("parameter_key"),
                kind: row.get("change_kind"),
                old_value: row.get("old_value"),
                new_value: row.get("new_value"),
                changed_by: row.get("changed_by"),
                changed_by_username: row.get("username"),
                reason: row.get("change_reason"),
                changed_at_unix: row.get("changed_at_unix"),
            })
            .collect())
    }

    /// Save a value and record who changed it. A value equal to the one in
    /// force changes nothing and is not recorded.
    pub async fn set_setting(
        &self,
        key: &str,
        value: &str,
        changed_by: i32,
        reason: Option<&str>,
    ) -> Result<SettingRow, SettingChangeError> {
        self.change_settings(
            None,
            Some(key),
            SettingChange::Set(value),
            changed_by,
            reason,
        )
        .await?
        .pop()
        .ok_or(SettingChangeError::NotFound)
    }

    /// "Use Default" for one setting.
    pub async fn reset_setting(
        &self,
        key: &str,
        changed_by: i32,
        reason: Option<&str>,
    ) -> Result<SettingRow, SettingChangeError> {
        self.change_settings(None, Some(key), SettingChange::Reset, changed_by, reason)
            .await?
            .pop()
            .ok_or(SettingChangeError::NotFound)
    }

    /// "Use Default" for a category, all or nothing. Settings that cannot be
    /// edited keep their value. Returns the whole category.
    pub async fn reset_setting_category(
        &self,
        category: &str,
        changed_by: i32,
        reason: Option<&str>,
    ) -> Result<Vec<SettingRow>, SettingChangeError> {
        self.change_settings(
            Some(category),
            None,
            SettingChange::Reset,
            changed_by,
            reason,
        )
        .await
    }

    async fn change_settings(
        &self,
        category: Option<&str>,
        key: Option<&str>,
        change: SettingChange<'_>,
        changed_by: i32,
        reason: Option<&str>,
    ) -> Result<Vec<SettingRow>, SettingChangeError> {
        // Branding requires an audited, interactive staff session.
        if matches!(category, Some("branding" | "content"))
            || key.is_some_and(|k| k.starts_with("branding.") || k.starts_with("content."))
        {
            return Err(SettingChangeError::NotEditable);
        }
        let mut client = self.pool.get().await.map_err(change_database_error)?;
        let transaction = client.transaction().await.map_err(change_database_error)?;
        let settings =
            apply_setting_change(&transaction, category, key, change, changed_by, reason).await?;
        transaction.commit().await.map_err(change_database_error)?;
        Ok(settings)
    }
}

/// Changes settings as part of the caller's transaction, and records it.
pub(crate) async fn apply_setting_change(
    transaction: &Transaction<'_>,
    category: Option<&str>,
    key: Option<&str>,
    change: SettingChange<'_>,
    changed_by: i32,
    reason: Option<&str>,
) -> Result<Vec<SettingRow>, SettingChangeError> {
    let reason = reason.map(str::trim).filter(|reason| !reason.is_empty());
    if reason.is_some_and(|reason| reason.chars().count() > MAX_REASON_LENGTH) {
        return Err(SettingChangeError::Invalid(format!(
            "the reason must have at most {MAX_REASON_LENGTH} characters"
        )));
    }
    // One writer at a time: rules that span two settings are checked below,
    // and change ids then follow the order in which changes take effect.
    transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended('universus:settings', 0))",
            &[],
        )
        .await
        .map_err(change_database_error)?;
    let consistent_before = load_balance_settings(transaction).await.is_ok();
    let rows = transaction
        .query(
            "SELECT setting.parameter_id, setting.parameter_key, setting.data_type,
                    setting.current_value, setting.default_value,
                    setting.min_value::TEXT AS min_value, setting.max_value::TEXT AS max_value,
                    COALESCE((setting.validation_rules->>'integer')::BOOLEAN, FALSE)
                        AS is_integer,
                    COALESCE(setting.is_editable, TRUE) AS is_editable, setting.is_secret
             FROM config_parameters AS setting
             JOIN config_categories AS category USING (category_id)
             WHERE ($1::TEXT IS NULL OR category.category_name = $1)
               AND ($2::TEXT IS NULL OR setting.parameter_key = $2)
               AND setting.retired_at IS NULL
             ORDER BY setting.parameter_id
             FOR UPDATE OF setting",
            &[&category, &key],
        )
        .await
        .map_err(change_database_error)?;
    if rows.is_empty() {
        return Err(SettingChangeError::NotFound);
    }
    for row in &rows {
        if !row.get::<_, bool>("is_editable") {
            if key.is_some() {
                return Err(SettingChangeError::NotEditable);
            }
            continue;
        }
        change_one(transaction, row, &change, changed_by, reason).await?;
    }
    if rows.iter().any(|row| {
        row.get::<_, &str>("parameter_key")
            .starts_with("flex_shop.")
    }) && !transaction
        .query_one("SELECT valid_flex_settings()", &[])
        .await
        .map_err(change_database_error)?
        .get::<_, bool>(0)
    {
        return Err(SettingChangeError::Invalid(
            "Shop minimum cannot exceed maximum in any universe".into(),
        ));
    }
    if rows
        .iter()
        .any(|row| row.get::<_, &str>("parameter_key").starts_with("funding."))
    {
        load_funding_settings(transaction)
            .await
            .map_err(|error| match error {
                SettingsError::Invalid(message) => SettingChangeError::Invalid(message),
                SettingsError::Database(message) => SettingChangeError::Database(message),
            })?;
    }
    if consistent_before {
        match load_balance_settings(transaction).await {
            Ok(_) => {}
            Err(SettingsError::Invalid(message)) => {
                return Err(SettingChangeError::Invalid(message));
            }
            Err(SettingsError::Database(message)) => {
                return Err(SettingChangeError::Database(message));
            }
        }
    }
    // A valid global diameter range can conflict with one pinned endpoint.
    if rows.iter().any(|row| {
        matches!(
            row.get::<_, &str>("parameter_key"),
            "moon.min_diameter" | "moon.max_diameter"
        )
    }) {
        let scoped = transaction.query("SELECT id FROM universes WHERE game_settings ?| ARRAY['moon.min_diameter', 'moon.max_diameter']", &[]).await.map_err(change_database_error)?;
        for universe in scoped {
            load_balance_for(transaction, Some(universe.get("id")))
                .await
                .map_err(|error| match error {
                    SettingsError::Invalid(message) => SettingChangeError::Invalid(message),
                    SettingsError::Database(message) => SettingChangeError::Database(message),
                })?;
        }
    }
    read_settings(transaction, category, key).await
}

async fn change_one(
    transaction: &Transaction<'_>,
    row: &Row,
    change: &SettingChange<'_>,
    changed_by: i32,
    reason: Option<&str>,
) -> Result<(), SettingChangeError> {
    let key = row.get::<_, String>("parameter_key");
    let refused = |message: String| SettingChangeError::Invalid(format!("{key}: {message}"));
    let rule = SettingRule::from_row(row).map_err(refused)?;
    let default_value = row.get::<_, String>("default_value");
    let (kind, wanted) = match change {
        SettingChange::Set(value) => ("set", *value),
        SettingChange::Reset => ("reset", default_value.as_str()),
    };
    let new_value = if key.starts_with("branding.") || key == "content.blocks" {
        branding::validate(&key, wanted)
    } else {
        rule.accept(wanted)
    }
    .map_err(refused)?;
    if matches!(key.as_str(), "ai.review_model" | "ai.help_model")
        && (new_value.len() > 120
            || !new_value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:_/".contains(&b)))
    {
        return Err(refused("invalid model identifier".into()));
    }
    if key.starts_with("security.scanner_geo_")
        && !new_value.is_empty()
        && !new_value
            .split(',')
            .map(str::trim)
            .all(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        return Err(refused(
            "use comma-separated two-letter country codes".into(),
        ));
    }
    if key == "gameplay.galaxy_shape" && !GALAXY_SHAPES.contains(&new_value.as_str()) {
        return Err(refused("unknown galaxy shape".into()));
    }
    if key == "chat.floating_position" && !crate::CHAT_POSITIONS.contains(&new_value.as_str()) {
        return Err(refused("must be left or right".into()));
    }
    if key == "legal.footer_links" {
        let links = new_value.lines().filter(|line| !line.trim().is_empty());
        if links.clone().count() > 16
            || !links.into_iter().all(|line| {
                line.split_once('|').is_some_and(|(label, url)| {
                    (1..=80).contains(&label.trim().chars().count())
                        && crate::https_host(url.trim()).is_some()
                })
            })
        {
            return Err(refused(
                "use up to 16 lines of Label | https://example.org".into(),
            ));
        }
    }
    if matches!(
        key.as_str(),
        "legal.terms_url" | "legal.privacy_url" | "legal.returns_url" | "legal.complaints_url"
    ) && !new_value.is_empty()
        && crate::https_host(&new_value).is_none()
    {
        return Err(refused("must be an HTTPS URL".into()));
    }
    let old_value = row.get::<_, String>("current_value");
    if old_value == new_value || rule.accept(&old_value).as_ref() == Ok(&new_value) {
        return Ok(());
    }
    let parameter_id = row.get::<_, i32>("parameter_id");
    transaction
        .execute(
            "UPDATE config_parameters SET current_value = $2 WHERE parameter_id = $1",
            &[&parameter_id, &new_value],
        )
        .await
        .map_err(|error| match error.as_db_error() {
            // The map does not shrink past what lies on it.
            Some(fault) if *fault.code() == SqlState::CHECK_VIOLATION => {
                refused(fault.message().to_string())
            }
            _ => change_database_error(error),
        })?;
    let recorded = !row.get::<_, bool>("is_secret");
    transaction
        .execute(
            "INSERT INTO config_change_history
                (parameter_id, change_kind, old_value, new_value, changed_by, change_reason)
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[
                &parameter_id,
                &kind,
                &recorded.then_some(&old_value),
                &recorded.then_some(&new_value),
                &changed_by,
                &reason,
            ],
        )
        .await
        .map_err(change_database_error)?;
    Ok(())
}

pub(crate) async fn read_settings<C>(
    client: &C,
    category: Option<&str>,
    key: Option<&str>,
) -> Result<Vec<SettingRow>, SettingChangeError>
where
    C: GenericClient + Sync,
{
    Ok(read_effective_settings(client, category, key, None, false)
        .await?
        .1)
}

/// Read the revision and the effective settings from one snapshot.
async fn read_effective_settings<C: GenericClient + Sync>(
    client: &C,
    category: Option<&str>,
    key: Option<&str>,
    scope: Option<i64>,
    with_events: bool,
) -> Result<(i64, Vec<SettingRow>), SettingChangeError> {
    let rows = client
        .query(
            "WITH scope AS MATERIALIZED (
                SELECT id,game_settings,
                    CASE WHEN $4::boolean THEN active_event_rules(id) END AS overrides,
                    game_settings_revision + CASE WHEN $4 THEN event_rule_revision(id) ELSE 0 END AS game_settings_revision
                FROM universes WHERE id=$3
             )
             SELECT setting.parameter_key, category.category_name, setting.parameter_name,
                    COALESCE(setting.description, '') AS description, setting.data_type,
                    COALESCE(u.overrides ->> setting.parameter_key, u.game_settings ->> setting.parameter_key, setting.current_value) AS current_value,
                    CASE WHEN u.id IS NULL THEN setting.default_value ELSE setting.current_value END AS default_value,
                    u.game_settings ? setting.parameter_key AS pinned,
                    CASE WHEN u.id IS NOT NULL THEN u.game_settings_revision +
                        (SELECT COALESCE(MAX(change_id), 0)::BIGINT FROM config_change_history) ELSE 0 END AS revision,
                    setting.min_value::TEXT AS min_value, setting.max_value::TEXT AS max_value,
                    COALESCE((setting.validation_rules->>'integer')::BOOLEAN, FALSE) AS is_integer,
                    COALESCE(setting.is_editable, TRUE) AS is_editable,
                    setting.is_public, setting.is_secret
             FROM config_parameters AS setting
             JOIN config_categories AS category USING (category_id)
             LEFT JOIN scope AS u ON u.id = $3
             WHERE ($3::BIGINT IS NULL OR u.id IS NOT NULL)
               AND ($1::TEXT IS NULL OR category.category_name = $1)
               AND ($2::TEXT IS NULL OR setting.parameter_key = $2)
               AND setting.retired_at IS NULL
             ORDER BY category.sort_order, category.category_name,
                      setting.sort_order, setting.parameter_key",
            &[&category, &key, &scope, &with_events],
        )
        .await
        .map_err(change_database_error)?;
    if scope.is_some() && rows.is_empty() {
        return Err(SettingChangeError::NotFound);
    }
    let revision = rows.first().map_or(0, |row| row.get("revision"));
    Ok((revision, rows.iter().map(map_setting_row).collect()))
}

fn map_setting_row(row: &Row) -> SettingRow {
    let value = row.get::<_, String>("current_value");
    let default_value = row.get::<_, String>("default_value");
    let is_secret = row.get::<_, bool>("is_secret");
    // "1.0" and "1" are the same number. A stored value that breaks its rule is
    // shown as it is.
    let stored = |value: &str| {
        SettingRule::from_row(row)
            .and_then(|rule| rule.accept(value))
            .unwrap_or_else(|_| value.to_string())
    };
    let (value, default_value) = (stored(&value), stored(&default_value));
    SettingRow {
        key: row.get("parameter_key"),
        category: row.get("category_name"),
        name: row.get("parameter_name"),
        description: row.get("description"),
        data_type: row.get("data_type"),
        is_modified: row
            .get::<_, Option<bool>>("pinned")
            .unwrap_or(value != default_value),
        value: (!is_secret).then_some(value),
        default_value: (!is_secret).then_some(default_value),
        min_value: row.get("min_value"),
        max_value: row.get("max_value"),
        is_integer: row.get("is_integer"),
        is_editable: row.get("is_editable"),
        is_public: row.get("is_public"),
        is_secret,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(is_integer: bool, min: Option<i64>, max: Option<i64>) -> SettingRule {
        SettingRule {
            data_type: "number".to_string(),
            order_timing: false,
            fair_exceptions: false,
            chat_filter: false,
            paid_boosts: false,
            bonus_dates: false,
            notification_preset: false,
            keyboard_keys: false,
            multiplier_schedule: false,
            legal_document: false,
            is_integer,
            min_milli: min,
            max_milli: max,
        }
    }

    #[test]
    fn bonus_dates_are_calendar_dates() {
        let mut rule = number(false, None, None);
        rule.data_type = "string".into();
        rule.bonus_dates = true;
        assert_eq!(
            rule.accept("2028-03-01, 2028-02-29,2028-03-01").unwrap(),
            "2028-02-29,2028-03-01"
        );
        for date in [
            "2100-02-29",
            "2027-04-31",
            "2028-13-01",
            "2028-02-00",
            "2028-02-29,",
        ] {
            assert!(rule.accept(date).is_err());
        }
    }

    #[test]
    fn decimals_are_exact_and_written_one_way() {
        for (text, milli, stored) in [
            ("1", 1_000, "1"),
            ("1.0", 1_000, "1"),
            (" 0.300 ", 300, "0.3"),
            ("2.5000", 2_500, "2.5"),
            ("-0.5", -500, "-0.5"),
            ("0", 0, "0"),
            ("-0", 0, "0"),
            ("1000000000000", 1_000_000_000_000_000, "1000000000000"),
        ] {
            assert_eq!(parse_milli(text), Some(milli), "{text}");
            assert_eq!(format_milli(milli), stored);
        }
        for text in [
            "",
            ".",
            "1.",
            ".5",
            "1e3",
            "NaN",
            "inf",
            "+1",
            "--1",
            "1,5",
            "0.0001",
            "1 000",
            "9223372036854775807",
        ] {
            assert_eq!(parse_milli(text), None, "{text}");
        }
    }

    #[test]
    fn set_002_values_outside_type_or_bounds_are_refused() {
        let fraction = number(false, Some(0), Some(1_000));
        assert_eq!(fraction.accept("1.0"), Ok("1".to_string()));
        assert_eq!(
            fraction.accept("1.001"),
            Err("must be at most 1".to_string())
        );
        assert_eq!(
            fraction.accept("-0.001"),
            Err("must be at least 0".to_string())
        );
        let whole = number(true, None, None);
        assert_eq!(whole.accept("6.0"), Ok("6".to_string()));
        assert_eq!(
            whole.accept("6.5"),
            Err("must be a whole number".to_string())
        );

        let typed = |data_type: &str| SettingRule {
            data_type: data_type.to_string(),
            ..number(false, None, None)
        };
        assert_eq!(typed("boolean").accept("TRUE"), Ok("true".to_string()));
        assert!(typed("boolean").accept("yes").is_err());
        assert!(typed("string").accept("line\nbreak").is_err());
        assert!(typed("json").accept("{").is_err());
        assert!(typed("formula").accept("1").is_err());
    }
}
