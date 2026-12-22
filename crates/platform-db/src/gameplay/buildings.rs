//! Building queue.

use game_economy::{Building, Location};
use tokio_postgres::Transaction;

use super::defenses::rules_display_name;
use super::queue::{
    deduct_resources, ensure_affordable, has_open_order, map_queue_insert_error, map_queue_row,
    validate_queue_input, Hopeless, Order,
};
use super::settle::lock_planet;
use super::types::{
    lookup_column, map_write_db_error, parse_id, parse_optional_id, GameplayCompletionKind,
    GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
};
use crate::{Database, DbResult};

impl Database {
    pub async fn gameplay_construction_queue_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(Vec::new());
        };
        self.query_gameplay_queue(
            "SELECT q.id::TEXT AS id, q.planet_id::TEXT AS planet_id,
                    q.building_type AS item_type, q.level AS target_level,
                    NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
                    GREATEST(0, CEIL(EXTRACT(EPOCH FROM q.end_time - now())))::BIGINT
                      AS finishes_in_seconds,
                    q.status
             FROM construction_queue q
             JOIN planets p ON p.id = q.planet_id
             WHERE p.user_id = $1 AND q.location_type = 'planet'
               AND q.status IN ('queued', 'processing')
             ORDER BY q.end_time, q.id",
            user_id,
        )
        .await
    }

    pub async fn gameplay_enqueue_building(
        &self,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        validate_queue_input(input)?;
        let user_id = parse_id(&input.user_id)?;
        let planet_id = parse_id(&input.planet_id)?;
        let column = lookup_column(&building_columns(), &input.item_type).ok_or_else(|| {
            GameplayWriteError::Invalid(format!("unknown building type: {}", input.item_type))
        })?;
        let target_level = input.target_level.ok_or_else(|| {
            GameplayWriteError::Invalid("building target level is required".to_string())
        })?;
        if input.quantity.is_some() {
            return Err(GameplayWriteError::Invalid(
                "building queue cannot include quantity".to_string(),
            ));
        }

        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let planet = lock_planet(&transaction, user_id, planet_id, Some(column)).await?;
        if has_open_order(
            &transaction,
            GameplayCompletionKind::Building,
            planet_id,
            None,
        )
        .await?
        {
            return Err(GameplayWriteError::QueueBusy);
        }
        // A facility in use cannot be rebuilt (BLD-010).
        let user = match input.item_type.as_str() {
            "shipyard" => Some((GameplayCompletionKind::Shipyard, "has unit orders")),
            "research_lab" => Some((GameplayCompletionKind::Research, "is in use")),
            _ => None,
        };
        if let Some((kind, reason)) = user {
            if has_open_order(&transaction, kind, planet_id, None).await? {
                return Err(GameplayWriteError::Conflict(format!(
                    "The {} cannot be upgraded while it {reason}",
                    rules_display_name(&input.item_type).to_lowercase()
                )));
            }
        }
        let current_level = planet.current_level.ok_or_else(|| {
            GameplayWriteError::Database("building level was not selected".to_string())
        })?;
        if current_level.checked_add(1) != Some(target_level) {
            return Err(GameplayWriteError::StaleState);
        }
        ensure_affordable(&planet, input)?;
        deduct_resources(&transaction, planet_id, input).await?;

        let duration = input.duration_seconds as f64;
        let row = transaction
            .query_one(
                "INSERT INTO construction_queue
                    (planet_id, building_type, level, end_time, metal_cost,
                     crystal_cost, deuterium_cost, energy_required, status)
                 VALUES ($1, $2, $3,
                         now() + ($8::DOUBLE PRECISION * INTERVAL '1 second'),
                         $4, $5, $6, $7, 'queued')
                 RETURNING id::TEXT AS id, planet_id::TEXT AS planet_id,
                           building_type AS item_type, level AS target_level,
                           NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
                           GREATEST(0, CEIL(EXTRACT(EPOCH FROM end_time - now())))::BIGINT
                             AS finishes_in_seconds,
                           status",
                &[
                    &planet_id,
                    &input.item_type,
                    &target_level,
                    &input.metal_cost,
                    &input.crystal_cost,
                    &input.deuterium_cost,
                    &input.energy_required,
                    &duration,
                ],
            )
            .await
            .map_err(map_queue_insert_error)?;
        let queued = map_queue_row(&row);
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(queued)
    }
}

/// Raise the building's level. The planet is locked and up to date.
pub(crate) async fn complete_building(
    transaction: &Transaction<'_>,
    order: &Order,
) -> Result<Result<(), Hopeless>, GameplayWriteError> {
    let Some(level) = order.level.filter(|level| *level > 0) else {
        return Ok(Err("the level must be at least 1".to_string()));
    };
    let Some(column) = lookup_column(&building_columns(), &order.item) else {
        return Ok(Err(format!("unknown building: {}", order.item)));
    };
    transaction
        .execute(
            &format!(
                "UPDATE planets SET {column} = GREATEST(COALESCE({column}, 0), $2)
                 WHERE id = $1"
            ),
            &[&order.planet_id, &level],
        )
        .await
        .map(|_| Ok(()))
        .map_err(map_write_db_error)
}

/// Name and `planets` column of every building that can stand on a planet.
pub fn building_columns() -> Vec<(&'static str, &'static str)> {
    Building::ALL
        .iter()
        .filter_map(|building| Some((building.key(), building.column(Location::Planet)?)))
        .collect()
}
