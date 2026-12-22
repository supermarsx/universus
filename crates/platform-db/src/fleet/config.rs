//! Fleet settings read from the server configuration table.

use std::collections::BTreeMap;

use game_fleet::FleetPlanningConfig;
use tokio_postgres::Transaction;

use super::types::{map_fleet_db_error, FleetWriteError};

const DEFAULT_PLANET_FLEET_SLOTS: i64 = 16;

#[derive(Debug, Clone)]
pub(crate) struct FleetServerConfig {
    pub(crate) planning: FleetPlanningConfig,
    pub(crate) max_active_per_location: i64,
    pub(crate) noob_protection_enabled: bool,
    pub(crate) noob_protection_points: i64,
    pub(crate) noob_protection_multiplier_milli: i64,
}

pub(crate) async fn load_fleet_server_config(
    transaction: &Transaction<'_>,
    universe_id: i64,
) -> Result<FleetServerConfig, FleetWriteError> {
    let universe_speed = transaction
        .query_opt(
            "SELECT speed FROM universes WHERE id = $1 FOR SHARE",
            &[&universe_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?
        .get::<_, i32>("speed");
    let rows = transaction
        .query(
            "SELECT parameter_key, current_value
             FROM config_parameters
             WHERE parameter_key = ANY($1)",
            &[&&[
                "fleet.fuel_consumption_multiplier",
                "fleet.cargo_multiplier",
                "fleet.max_active_per_planet",
                "universe.max_galaxies",
                "universe.max_systems",
                "universe.max_planets",
                "combat.noob_protection_enabled",
                "combat.noob_protection_points",
                "combat.noob_protection_multiplier",
            ][..]],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let values = rows
        .iter()
        .map(|row| {
            (
                row.get::<_, String>("parameter_key"),
                row.get::<_, String>("current_value"),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let int = |key: &str, fallback: i64| -> Result<i64, FleetWriteError> {
        values
            .get(key)
            .map(|value| {
                value.parse::<i64>().map_err(|_| {
                    FleetWriteError::Invalid(format!("invalid persisted fleet config: {key}"))
                })
            })
            .transpose()
            .map(|value| value.unwrap_or(fallback))
    };
    let milli = |key: &str, fallback: i64| -> Result<i64, FleetWriteError> {
        values
            .get(key)
            .map(|value| parse_positive_decimal_milli(value, key))
            .transpose()
            .map(|value| value.unwrap_or(fallback))
    };
    let bool_value = |key: &str, fallback: bool| -> Result<bool, FleetWriteError> {
        values
            .get(key)
            .map(|value| match value.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Ok(true),
                "false" | "0" => Ok(false),
                _ => Err(FleetWriteError::Invalid(format!(
                    "invalid persisted fleet config: {key}"
                ))),
            })
            .transpose()
            .map(|value| value.unwrap_or(fallback))
    };
    let fuel_multiplier_milli = milli("fleet.fuel_consumption_multiplier", 1_000)?;
    let cargo_multiplier_milli = milli("fleet.cargo_multiplier", 1_000)?;
    let noob_multiplier = milli("combat.noob_protection_multiplier", 5_000)?;
    Ok(FleetServerConfig {
        planning: FleetPlanningConfig {
            universe_speed,
            speed_percent: 100,
            fuel_multiplier_milli: i32::try_from(fuel_multiplier_milli).map_err(|_| {
                FleetWriteError::Invalid("fleet fuel multiplier is too large".to_string())
            })?,
            cargo_multiplier_milli: i32::try_from(cargo_multiplier_milli).map_err(|_| {
                FleetWriteError::Invalid("fleet cargo multiplier is too large".to_string())
            })?,
            max_galaxies: i32::try_from(int("universe.max_galaxies", 9)?).map_err(|_| {
                FleetWriteError::Invalid("universe galaxy bound is too large".to_string())
            })?,
            max_systems: i32::try_from(int("universe.max_systems", 499)?).map_err(|_| {
                FleetWriteError::Invalid("universe system bound is too large".to_string())
            })?,
            max_positions: i32::try_from(int("universe.max_planets", 15)?).map_err(|_| {
                FleetWriteError::Invalid("universe position bound is too large".to_string())
            })?,
            hold_seconds: 0,
        },
        max_active_per_location: int("fleet.max_active_per_planet", DEFAULT_PLANET_FLEET_SLOTS)?,
        noob_protection_enabled: bool_value("combat.noob_protection_enabled", true)?,
        noob_protection_points: int("combat.noob_protection_points", 5_000)?,
        noob_protection_multiplier_milli: noob_multiplier,
    })
}

fn parse_positive_decimal_milli(value: &str, key: &str) -> Result<i64, FleetWriteError> {
    let value = value.trim();
    let mut parts = value.split('.');
    let whole = parts
        .next()
        .and_then(|part| part.parse::<i64>().ok())
        .ok_or_else(|| {
            FleetWriteError::Invalid(format!("invalid persisted fleet config: {key}"))
        })?;
    let fraction = parts.next().unwrap_or("");
    if parts.next().is_some()
        || whole < 0
        || fraction.len() > 3
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(FleetWriteError::Invalid(format!(
            "invalid persisted fleet config: {key}"
        )));
    }
    let padded = format!("{fraction:0<3}");
    whole
        .checked_mul(1_000)
        .and_then(|result| {
            padded
                .parse::<i64>()
                .ok()
                .and_then(|part| result.checked_add(part))
        })
        .filter(|result| *result > 0)
        .ok_or_else(|| FleetWriteError::Invalid(format!("invalid persisted fleet config: {key}")))
}
