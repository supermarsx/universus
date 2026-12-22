//! Building queue.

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
                    NULL::BIGINT AS quantity,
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
        ensure_planet_queue_slot(&transaction, "construction_queue", planet_id, user_id, true)
            .await?;
        let planet = lock_planet(&transaction, user_id, planet_id, Some(column)).await?;
        let current_level = planet.current_level.ok_or_else(|| {
            GameplayWriteError::Database("building level was not selected".to_string())
        })?;
        if current_level.checked_add(1) != Some(target_level) {
            return Err(GameplayWriteError::StaleState);
        }
        ensure_planet_queue_slot(
            &transaction,
            "construction_queue",
            planet_id,
            user_id,
            false,
        )
        .await?;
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
                           NULL::BIGINT AS quantity,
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

pub(crate) async fn process_due_buildings(
    transaction: &Transaction<'_>,
    limit: usize,
    result: &mut GameplayProcessResult,
) -> DbResult<()> {
    if limit == 0 {
        return Ok(());
    }
    let rows = transaction
        .query(
            "SELECT q.id, q.planet_id, p.user_id, q.building_type, q.level,
                    q.metal_cost, q.crystal_cost, q.deuterium_cost
             FROM construction_queue q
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
        let item = row.get::<_, String>("building_type");
        let target = row.get::<_, i32>("level");
        if target <= 0 {
            mark_queue_failed(transaction, "construction_queue", id).await?;
            result.failed += 1;
            continue;
        }
        let Some(column) = lookup_column(&building_columns(), &item) else {
            mark_queue_failed(transaction, "construction_queue", id).await?;
            result.failed += 1;
            continue;
        };
        materialize_planet(transaction, user_id, planet_id, None)
            .await
            .map_err(read_materialization_error)?;
        let updated = transaction
            .execute(
                &format!(
                    "UPDATE planets SET {column} = GREATEST(COALESCE({column}, 0), $2)
                     WHERE id = $1"
                ),
                &[&planet_id, &target],
            )
            .await
            .map_err(map_process_db_error)?;
        if updated == 1 {
            let score_delta = queue_score_delta(&row);
            apply_score_delta(
                transaction,
                user_id,
                GameplayCompletionKind::Building,
                score_delta,
            )
            .await?;
            mark_queue_completed(transaction, "construction_queue", id).await?;
            result.buildings += 1;
            result.completions.push(GameplayCompletion {
                kind: GameplayCompletionKind::Building,
                queue_id: id.to_string(),
                user_id: user_id.to_string(),
                planet_id: planet_id.to_string(),
                item_type: item,
                target_level: Some(target),
                quantity: None,
                score_delta,
            });
        } else {
            mark_queue_failed(transaction, "construction_queue", id).await?;
            result.failed += 1;
        }
    }
    Ok(())
}

pub fn building_columns() -> [(&'static str, &'static str); 16] {
    [
        ("metal_mine", "metal_mine"),
        ("crystal_mine", "crystal_mine"),
        ("deuterium_synthesizer", "deuterium_synthesizer"),
        ("solar_plant", "solar_plant"),
        ("fusion_reactor", "fusion_reactor"),
        ("metal_storage", "metal_storage"),
        ("crystal_storage", "crystal_storage"),
        ("deuterium_tank", "deuterium_tank"),
        ("robotics_factory", "robotics_factory"),
        ("shipyard", "shipyard"),
        ("research_lab", "research_lab"),
        ("nanite_factory", "nanite_factory"),
        ("terraformer", "terraformer"),
        ("missile_silo", "missile_silo"),
        ("alliance_depot", "alliance_depot"),
        ("space_dock", "space_dock"),
    ]
}
