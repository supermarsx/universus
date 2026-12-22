//! Ship queue.

use tokio_postgres::Transaction;

use super::queue::{
    deduct_resources, ensure_affordable, ensure_planet_queue_slot, map_queue_insert_error,
    map_queue_row, mark_queue_completed, mark_queue_failed, validate_queue_input,
};
use super::score::{apply_score_delta, queue_score_delta};
use super::settle::{lock_planet, materialize_planet, read_materialization_error};
use super::types::{
    lookup_column, map_process_db_error, map_write_db_error, parse_id, parse_optional_id,
    GameplayCompletion, GameplayCompletionKind, GameplayProcessResult, GameplayQueueInput,
    GameplayQueueRow, GameplayWriteError,
};
use crate::{Database, DbResult};

const MAX_SHIP_QUEUE_QUANTITY: i64 = 1_000_000_000;

impl Database {
    pub async fn gameplay_shipyard_queue_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(Vec::new());
        };
        self.query_gameplay_queue(
            "SELECT q.id::TEXT AS id, q.planet_id::TEXT AS planet_id,
                    q.unit_type AS item_type, NULL::INTEGER AS target_level,
                    q.quantity::BIGINT AS quantity,
                    GREATEST(0, CEIL(EXTRACT(EPOCH FROM q.end_time - now())))::BIGINT
                      AS finishes_in_seconds,
                    q.status
             FROM shipyard_queue q
             JOIN planets p ON p.id = q.planet_id
             WHERE p.user_id = $1 AND q.location_type = 'planet'
               AND q.status IN ('queued', 'processing')
             ORDER BY q.end_time, q.id",
            user_id,
        )
        .await
    }

    pub async fn gameplay_enqueue_ships(
        &self,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        validate_queue_input(input)?;
        let user_id = parse_id(&input.user_id)?;
        let planet_id = parse_id(&input.planet_id)?;
        let ship_column = lookup_column(&ship_columns(), &input.item_type).ok_or_else(|| {
            GameplayWriteError::Invalid(format!("unknown ship type: {}", input.item_type))
        })?;
        let quantity = input
            .quantity
            .filter(|quantity| (1..=MAX_SHIP_QUEUE_QUANTITY).contains(quantity))
            .ok_or_else(|| {
                GameplayWriteError::Invalid(format!(
                    "ship quantity must be between 1 and {MAX_SHIP_QUEUE_QUANTITY}"
                ))
            })?;
        if input.target_level.is_some() {
            return Err(GameplayWriteError::Invalid(
                "shipyard queue cannot include target level".to_string(),
            ));
        }

        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        ensure_planet_queue_slot(&transaction, "shipyard_queue", planet_id, user_id, true).await?;
        let planet = lock_planet(&transaction, user_id, planet_id, None).await?;
        let inventory = transaction
            .query_one(
                &format!(
                    "SELECT COALESCE({ship_column}, 0)::BIGINT AS inventory
                     FROM planets WHERE id = $1"
                ),
                &[&planet_id],
            )
            .await
            .map_err(map_write_db_error)?
            .get::<_, i64>("inventory");
        if inventory > i64::MAX - quantity {
            return Err(GameplayWriteError::Invalid(
                "ship inventory would overflow".to_string(),
            ));
        }
        ensure_planet_queue_slot(&transaction, "shipyard_queue", planet_id, user_id, false).await?;
        ensure_affordable(&planet, input)?;
        deduct_resources(&transaction, planet_id, input).await?;

        let duration = input.duration_seconds as f64;
        let row = transaction
            .query_one(
                "INSERT INTO shipyard_queue
                    (planet_id, unit_type, quantity, end_time, metal_cost,
                     crystal_cost, deuterium_cost, energy_required, status)
                 VALUES ($1, $2, $3,
                         now() + ($8::DOUBLE PRECISION * INTERVAL '1 second'),
                         $4, $5, $6, $7, 'queued')
                 RETURNING id::TEXT AS id, planet_id::TEXT AS planet_id,
                           unit_type AS item_type, NULL::INTEGER AS target_level,
                           quantity::BIGINT AS quantity,
                           GREATEST(0, CEIL(EXTRACT(EPOCH FROM end_time - now())))::BIGINT
                             AS finishes_in_seconds,
                           status",
                &[
                    &planet_id,
                    &input.item_type,
                    &quantity,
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

pub(crate) async fn process_due_ships(
    transaction: &Transaction<'_>,
    limit: usize,
    result: &mut GameplayProcessResult,
) -> DbResult<()> {
    if limit == 0 {
        return Ok(());
    }
    let rows = transaction
        .query(
            "SELECT q.id, q.planet_id, p.user_id, q.unit_type,
                    q.quantity::BIGINT AS quantity,
                    q.metal_cost, q.crystal_cost, q.deuterium_cost
             FROM shipyard_queue q
             JOIN planets p ON p.id = q.planet_id
             WHERE q.location_type = 'planet' AND q.planet_id IS NOT NULL
               AND q.status = 'queued' AND q.end_time <= now()
             ORDER BY q.end_time, q.id
             FOR UPDATE OF q SKIP LOCKED
             LIMIT $1",
            &[&(limit as i64)],
        )
        .await
        .map_err(map_process_db_error)?;
    for row in rows {
        let id = row.get::<_, i32>("id");
        let planet_id = row.get::<_, i32>("planet_id");
        let user_id = row.get::<_, i32>("user_id");
        let item = row.get::<_, String>("unit_type");
        let quantity = row.get::<_, i64>("quantity");
        if quantity <= 0 {
            mark_queue_failed(transaction, "shipyard_queue", id).await?;
            result.failed += 1;
            continue;
        }
        let Some(column) = lookup_column(&ship_columns(), &item) else {
            mark_queue_failed(transaction, "shipyard_queue", id).await?;
            result.failed += 1;
            continue;
        };
        // Solar satellites affect energy supply, so close the old interval
        // before inventory completion can bring new satellites online.
        materialize_planet(transaction, user_id, planet_id, None)
            .await
            .map_err(read_materialization_error)?;
        let updated = transaction
            .execute(
                &format!(
                    "UPDATE planets SET {column} = COALESCE({column}, 0) + $2
                     WHERE id = $1 AND COALESCE({column}, 0) <= $3"
                ),
                &[&planet_id, &quantity, &(i64::MAX - quantity)],
            )
            .await
            .map_err(map_process_db_error)?;
        if updated == 1 {
            let score_delta = queue_score_delta(&row);
            apply_score_delta(
                transaction,
                user_id,
                GameplayCompletionKind::Shipyard,
                score_delta,
            )
            .await?;
            mark_queue_completed(transaction, "shipyard_queue", id).await?;
            result.ships += 1;
            result.completions.push(GameplayCompletion {
                kind: GameplayCompletionKind::Shipyard,
                queue_id: id.to_string(),
                user_id: user_id.to_string(),
                planet_id: planet_id.to_string(),
                item_type: item,
                target_level: None,
                quantity: Some(quantity),
                score_delta,
            });
        } else {
            mark_queue_failed(transaction, "shipyard_queue", id).await?;
            result.failed += 1;
        }
    }
    Ok(())
}

pub fn ship_columns() -> [(&'static str, &'static str); 14] {
    [
        ("small_cargo", "small_cargo"),
        ("large_cargo", "large_cargo"),
        ("light_fighter", "light_fighter"),
        ("heavy_fighter", "heavy_fighter"),
        ("cruiser", "cruiser"),
        ("battleship", "battleship"),
        ("battlecruiser", "battlecruiser"),
        ("bomber", "bomber"),
        ("destroyer", "destroyer"),
        ("deathstar", "deathstar"),
        ("recycler", "recycler"),
        ("espionage_probe", "espionage_probe"),
        ("solar_satellite", "solar_satellite"),
        ("colony_ship", "colony_ship"),
    ]
}
