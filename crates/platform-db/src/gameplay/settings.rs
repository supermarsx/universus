//! Balance settings used by registration and the order queues.
//!
//! Everything the gameplay module reads from the saved settings goes through
//! this file.

use tokio_postgres::GenericClient;

use crate::{load_balance_settings, Database, DbResult};

/// Resources of a new home planet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameplayStartingStock {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

/// Limits of the unit queue (SHP-009).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameplayOrderLimits {
    pub max_units_per_order: i64,
    /// Orders waiting behind the active one, for each location.
    pub max_waiting_orders: i64,
}

impl Database {
    pub async fn gameplay_order_limits(&self) -> DbResult<GameplayOrderLimits> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        load_order_limits(&**client).await
    }
}

/// A missing or malformed setting is an error, never a silent default.
pub(crate) async fn load_starting_stock<C: GenericClient + Sync>(
    client: &C,
) -> DbResult<GameplayStartingStock> {
    let economy = load_balance_settings(client)
        .await
        .map_err(|error| error.to_string())?
        .economy;
    Ok(GameplayStartingStock {
        metal: economy.starting_metal,
        crystal: economy.starting_crystal,
        deuterium: economy.starting_deuterium,
    })
}

pub(crate) async fn load_order_limits<C: GenericClient + Sync>(
    client: &C,
) -> DbResult<GameplayOrderLimits> {
    let economy = load_balance_settings(client)
        .await
        .map_err(|error| error.to_string())?
        .economy;
    Ok(GameplayOrderLimits {
        max_units_per_order: economy.max_units_per_order,
        max_waiting_orders: economy.max_waiting_unit_orders,
    })
}
