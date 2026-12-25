//! Fleet settings, as saved in the server configuration.

use super::types::FleetWriteError;
use crate::cached::Transaction;
use crate::config::kept_balance_settings;
use crate::{universe_flight_settings, FleetSettings, UniverseFlightError};
use game_fleet::MovementSettings;

#[derive(Debug, Clone)]
pub(crate) struct FleetServerConfig {
    universe_speed: i32,
    pub(crate) rules: FleetSettings,
}

impl FleetServerConfig {
    pub(crate) fn movement(&self, speed_percent: i32, hold_seconds: i64) -> MovementSettings {
        self.rules
            .movement(self.universe_speed, speed_percent, hold_seconds)
    }
}

/// For everything that begins a flight or prolongs one: refuses while nothing may
/// start. A missing or malformed setting is a fault of the server, not of the order.
pub(crate) async fn load_fleet_server_config(
    transaction: &Transaction<'_>,
    universe_id: i64,
) -> Result<FleetServerConfig, FleetWriteError> {
    let universe = universe_flight_settings(&**transaction, universe_id)
        .await
        .map_err(|error| match error {
            UniverseFlightError::NotFound => FleetWriteError::NotFound,
            UniverseFlightError::NotOnline(access) => {
                FleetWriteError::UniverseNotOnline(Box::new(access))
            }
            UniverseFlightError::Merging(merge) => FleetWriteError::UniverseMerging(merge),
            UniverseFlightError::Database(error) => FleetWriteError::Database(error),
        })?;
    let mut rules = kept_balance_settings(transaction, universe_id)
        .await
        .map_err(|error| FleetWriteError::Database(error.to_string()))?
        .fleet;
    rules.speed_multiplier_milli =
        universe.combined_fleet_speed_milli(rules.speed_multiplier_milli);
    Ok(FleetServerConfig {
        universe_speed: universe.speed,
        rules,
    })
}
