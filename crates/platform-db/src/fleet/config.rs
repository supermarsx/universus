//! Fleet settings, as saved in the server configuration.

use game_fleet::FleetPlanningConfig;
use tokio_postgres::Transaction;

use super::types::{map_fleet_db_error, FleetWriteError};
use crate::load_balance_settings;

#[derive(Debug, Clone)]
pub(crate) struct FleetServerConfig {
    pub(crate) planning: FleetPlanningConfig,
    pub(crate) max_active_per_location: i64,
    pub(crate) noob_protection_enabled: bool,
    pub(crate) noob_protection_points: i64,
    pub(crate) noob_protection_multiplier_milli: i64,
}

/// A missing or malformed setting is a fault of the server, not of the order.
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
    let fleet = load_balance_settings(transaction)
        .await
        .map_err(|error| FleetWriteError::Database(error.to_string()))?
        .fleet;
    Ok(FleetServerConfig {
        planning: fleet.movement(universe_speed, 100, 0).planning,
        max_active_per_location: fleet.max_active_per_location,
        noob_protection_enabled: fleet.noob_protection_enabled,
        noob_protection_points: fleet.noob_protection_points,
        noob_protection_multiplier_milli: fleet.noob_protection_multiplier_milli,
    })
}
