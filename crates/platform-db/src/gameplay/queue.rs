//! Queue rules and processing shared by buildings, research and ships.

use tokio_postgres::error::SqlState;
use tokio_postgres::Transaction;

use super::buildings::process_due_buildings;
use super::research::process_due_research;
use super::settle::LockedPlanet;
use super::shipyard::process_due_ships;
use super::types::{
    map_process_db_error, map_write_db_error, GameplayProcessResult, GameplayQueueInput,
    GameplayQueueRow, GameplayWriteError,
};
use crate::{Database, DbResult};

const MAX_QUEUE_DURATION_SECONDS: i64 = 10 * 365 * 24 * 60 * 60;
const MAX_PROCESS_BATCH: usize = 1_000;
const STALE_PROCESSING_SECONDS: i64 = 15 * 60;

impl Database {
    pub(crate) async fn query_gameplay_queue(
        &self,
        sql: &str,
        user_id: i32,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(sql, &[&user_id])
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.iter().map(map_queue_row).collect())
    }

    /// Claim and apply at most `limit_per_queue` due rows from each of the
    /// building, research, and ship queues under `FOR UPDATE SKIP LOCKED`.
    /// Equal per-kind bounds prevent a busy building queue from starving the
    /// other two kinds; a call processes at most `3 * limit_per_queue` rows.
    /// Inventory changes and terminal statuses commit together, making retries
    /// and concurrent workers exactly-once from the database's perspective.
    /// PostgreSQL transaction conflicts abort without partial effects and are
    /// returned as retryable errors for a scheduler to retry safely.
    pub async fn process_due_gameplay_queues(
        &self,
        limit_per_queue: usize,
    ) -> DbResult<GameplayProcessResult> {
        let limit_per_queue = limit_per_queue.clamp(1, MAX_PROCESS_BATCH);
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client.transaction().await.map_err(map_process_db_error)?;
        let mut result = GameplayProcessResult::default();

        quarantine_stale_processing(&transaction).await?;
        process_due_buildings(&transaction, limit_per_queue, &mut result).await?;
        process_due_research(&transaction, limit_per_queue, &mut result).await?;
        process_due_ships(&transaction, limit_per_queue, &mut result).await?;

        transaction.commit().await.map_err(map_process_db_error)?;
        Ok(result)
    }
}

async fn quarantine_stale_processing(transaction: &Transaction<'_>) -> DbResult<()> {
    let stale_after = STALE_PROCESSING_SECONDS as f64;
    for table in ["construction_queue", "research_queue", "shipyard_queue"] {
        transaction
            .execute(
                &format!(
                    "UPDATE {table}
                     SET status = 'stale_processing', completed_at = COALESCE(completed_at, now())
                     WHERE status = 'processing'
                       AND COALESCE(processing_started_at, start_time) <=
                           now() - ($1::DOUBLE PRECISION * INTERVAL '1 second')"
                ),
                &[&stale_after],
            )
            .await
            .map_err(map_process_db_error)?;
    }
    Ok(())
}

pub(crate) async fn ensure_planet_queue_slot(
    transaction: &Transaction<'_>,
    table: &str,
    planet_id: i32,
    user_id: i32,
    lock_existing: bool,
) -> Result<(), GameplayWriteError> {
    // `table` is a private call-site constant, never request input. The first
    // check locks an existing queue row before planet state, matching the due
    // processor's queue -> state lock order. The post-state check is lock-free
    // to close the no-row insertion race without creating an inverse lock edge.
    let lock = if lock_existing { "FOR UPDATE OF q" } else { "" };
    let active = transaction
        .query_opt(
            &format!(
                "SELECT q.id FROM {table} q
                 JOIN planets p ON p.id = q.planet_id
                 WHERE q.location_type = 'planet' AND q.planet_id = $1
                   AND p.user_id = $2
                   AND q.status IN ('queued', 'processing')
                 {lock}
                 LIMIT 1"
            ),
            &[&planet_id, &user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    if active.is_some() {
        Err(GameplayWriteError::QueueBusy)
    } else {
        Ok(())
    }
}

pub(crate) async fn ensure_user_queue_slot(
    transaction: &Transaction<'_>,
    table: &str,
    user_id: i32,
    lock_existing: bool,
) -> Result<(), GameplayWriteError> {
    let lock = if lock_existing { "FOR UPDATE OF q" } else { "" };
    let active = transaction
        .query_opt(
            &format!(
                "SELECT q.id FROM {table} q
                 WHERE q.user_id = $1 AND q.status IN ('queued', 'processing')
                 {lock}
                 LIMIT 1"
            ),
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    if active.is_some() {
        Err(GameplayWriteError::QueueBusy)
    } else {
        Ok(())
    }
}

pub(crate) fn ensure_affordable(
    planet: &LockedPlanet,
    input: &GameplayQueueInput,
) -> Result<(), GameplayWriteError> {
    if planet.metal < input.metal_cost
        || planet.crystal < input.crystal_cost
        || planet.deuterium < input.deuterium_cost
        || planet.energy < input.energy_required
    {
        Err(GameplayWriteError::InsufficientResources)
    } else {
        Ok(())
    }
}

pub(crate) async fn deduct_resources(
    transaction: &Transaction<'_>,
    planet_id: i32,
    input: &GameplayQueueInput,
) -> Result<(), GameplayWriteError> {
    let updated = transaction
        .execute(
            "UPDATE planets
             SET metal = COALESCE(metal, 0) - $2,
                 crystal = COALESCE(crystal, 0) - $3,
                 deuterium = COALESCE(deuterium, 0) - $4
             WHERE id = $1",
            &[
                &planet_id,
                &input.metal_cost,
                &input.crystal_cost,
                &input.deuterium_cost,
            ],
        )
        .await
        .map_err(map_write_db_error)?;
    if updated == 1 {
        Ok(())
    } else {
        Err(GameplayWriteError::NotFound)
    }
}

pub(crate) fn validate_queue_input(input: &GameplayQueueInput) -> Result<(), GameplayWriteError> {
    if input.item_type.trim().is_empty() {
        return Err(GameplayWriteError::Invalid(
            "queue item type is required".to_string(),
        ));
    }
    if input.metal_cost < 0
        || input.crystal_cost < 0
        || input.deuterium_cost < 0
        || input.energy_required < 0
    {
        return Err(GameplayWriteError::Invalid(
            "queue costs cannot be negative".to_string(),
        ));
    }
    if !(0..=MAX_QUEUE_DURATION_SECONDS).contains(&input.duration_seconds) {
        return Err(GameplayWriteError::Invalid(
            "queue duration is outside the supported range".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn map_queue_insert_error(error: tokio_postgres::Error) -> GameplayWriteError {
    if error.code() == Some(&SqlState::UNIQUE_VIOLATION) {
        GameplayWriteError::QueueBusy
    } else {
        map_write_db_error(error)
    }
}

pub(crate) async fn mark_queue_completed(
    transaction: &Transaction<'_>,
    table: &str,
    id: i32,
) -> DbResult<()> {
    transaction
        .execute(
            &format!(
                "UPDATE {table}
                 SET status = 'completed', completed_at = now()
                 WHERE id = $1 AND status = 'queued'"
            ),
            &[&id],
        )
        .await
        .map(|_| ())
        .map_err(map_process_db_error)
}

pub(crate) async fn mark_queue_failed(
    transaction: &Transaction<'_>,
    table: &str,
    id: i32,
) -> DbResult<()> {
    transaction
        .execute(
            &format!(
                "UPDATE {table}
                 SET status = 'failed', completed_at = now()
                 WHERE id = $1 AND status = 'queued'"
            ),
            &[&id],
        )
        .await
        .map(|_| ())
        .map_err(map_process_db_error)
}

pub(crate) fn map_queue_row(row: &tokio_postgres::Row) -> GameplayQueueRow {
    GameplayQueueRow {
        id: row.get("id"),
        planet_id: row.get("planet_id"),
        item_type: row.get("item_type"),
        target_level: row.get("target_level"),
        quantity: row.get("quantity"),
        finishes_in_seconds: row.get("finishes_in_seconds"),
        status: row.get("status"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_validation_rejects_negative_costs_and_unbounded_duration() {
        let mut input = GameplayQueueInput {
            user_id: "1".to_string(),
            planet_id: "1".to_string(),
            item_type: "metal_mine".to_string(),
            target_level: Some(1),
            quantity: None,
            metal_cost: -1,
            crystal_cost: 0,
            deuterium_cost: 0,
            energy_required: 0,
            duration_seconds: 1,
        };
        assert!(matches!(
            validate_queue_input(&input),
            Err(GameplayWriteError::Invalid(_))
        ));
        input.metal_cost = 0;
        input.duration_seconds = MAX_QUEUE_DURATION_SECONDS + 1;
        assert!(matches!(
            validate_queue_input(&input),
            Err(GameplayWriteError::Invalid(_))
        ));
    }
}
