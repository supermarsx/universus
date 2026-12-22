//! Research levels and queue.

use tokio_postgres::Transaction;

use super::queue::{
    deduct_resources, ensure_affordable, ensure_user_queue_slot, map_queue_insert_error,
    map_queue_row, mark_queue_completed, mark_queue_failed, validate_queue_input,
};
use super::score::{apply_score_delta, queue_score_delta};
use super::settle::{lock_planet, materialize_planet, read_materialization_error};
use super::types::{
    lookup_column, map_process_db_error, map_write_db_error, parse_id, parse_optional_id,
    GameplayCompletion, GameplayCompletionKind, GameplayProcessResult, GameplayQueueInput,
    GameplayQueueRow, GameplayResearchRow, GameplayWriteError,
};
use crate::{Database, DbResult};

impl Database {
    pub async fn gameplay_research_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Option<GameplayResearchRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(&research_select_sql(), &[&user_id])
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.as_ref().map(map_research_row))
    }

    pub async fn gameplay_research_queue_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(Vec::new());
        };
        self.query_gameplay_queue(
            "SELECT q.id::TEXT AS id, q.planet_id::TEXT AS planet_id,
                    q.research_type AS item_type, q.level AS target_level,
                    NULL::BIGINT AS quantity,
                    GREATEST(0, CEIL(EXTRACT(EPOCH FROM q.end_time - now())))::BIGINT
                      AS finishes_in_seconds,
                    q.status
             FROM research_queue q
             WHERE q.user_id = $1 AND q.status IN ('queued', 'processing')
             ORDER BY q.end_time, q.id",
            user_id,
        )
        .await
    }

    pub async fn gameplay_enqueue_research(
        &self,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        validate_queue_input(input)?;
        let user_id = parse_id(&input.user_id)?;
        let planet_id = parse_id(&input.planet_id)?;
        let column = lookup_column(&research_columns(), &input.item_type).ok_or_else(|| {
            GameplayWriteError::Invalid(format!("unknown research type: {}", input.item_type))
        })?;
        let target_level = input.target_level.ok_or_else(|| {
            GameplayWriteError::Invalid("research target level is required".to_string())
        })?;
        if input.quantity.is_some() {
            return Err(GameplayWriteError::Invalid(
                "research queue cannot include quantity".to_string(),
            ));
        }

        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        ensure_user_queue_slot(&transaction, "research_queue", user_id, true).await?;
        let research_row = transaction
            .query_opt(
                &format!(
                    "SELECT COALESCE(r.{column}, 0) AS current_level
                     FROM research r
                     WHERE r.user_id = $1
                     FOR UPDATE OF r"
                ),
                &[&user_id],
            )
            .await
            .map_err(map_write_db_error)?
            .ok_or(GameplayWriteError::NotFound)?;
        let current_level = research_row.get::<_, i32>("current_level");
        if current_level.checked_add(1) != Some(target_level) {
            return Err(GameplayWriteError::StaleState);
        }
        let planet = lock_planet(&transaction, user_id, planet_id, None).await?;
        ensure_user_queue_slot(&transaction, "research_queue", user_id, false).await?;
        ensure_affordable(&planet, input)?;
        deduct_resources(&transaction, planet_id, input).await?;

        let duration = input.duration_seconds as f64;
        let row = transaction
            .query_one(
                "INSERT INTO research_queue
                    (user_id, planet_id, research_type, level, end_time,
                     metal_cost, crystal_cost, deuterium_cost, energy_required, status)
                 VALUES ($1, $2, $3, $4,
                         now() + ($9::DOUBLE PRECISION * INTERVAL '1 second'),
                         $5, $6, $7, $8, 'queued')
                 RETURNING id::TEXT AS id, planet_id::TEXT AS planet_id,
                           research_type AS item_type, level AS target_level,
                           NULL::BIGINT AS quantity,
                           GREATEST(0, CEIL(EXTRACT(EPOCH FROM end_time - now())))::BIGINT
                             AS finishes_in_seconds,
                           status",
                &[
                    &user_id,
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

pub(crate) async fn process_due_research(
    transaction: &Transaction<'_>,
    limit: usize,
    result: &mut GameplayProcessResult,
) -> DbResult<()> {
    if limit == 0 {
        return Ok(());
    }
    let rows = transaction
        .query(
            "SELECT id, user_id, planet_id, research_type, level,
                    metal_cost, crystal_cost, deuterium_cost
             FROM research_queue
             WHERE status = 'queued' AND end_time <= now()
             ORDER BY end_time, id
             FOR UPDATE SKIP LOCKED
             LIMIT $1",
            &[&(limit as i64)],
        )
        .await
        .map_err(map_process_db_error)?;
    for row in rows {
        let id = row.get::<_, i32>("id");
        let user_id = row.get::<_, i32>("user_id");
        let planet_id = row.get::<_, i32>("planet_id");
        let item = row.get::<_, String>("research_type");
        let target = row.get::<_, i32>("level");
        if target <= 0 {
            mark_queue_failed(transaction, "research_queue", id).await?;
            result.failed += 1;
            continue;
        }
        let Some(column) = lookup_column(&research_columns(), &item) else {
            mark_queue_failed(transaction, "research_queue", id).await?;
            result.failed += 1;
            continue;
        };
        // Accrue the preceding interval with the old research vector before
        // energy technology can change fusion output.
        materialize_planet(transaction, user_id, planet_id, None)
            .await
            .map_err(read_materialization_error)?;
        let updated = transaction
            .execute(
                &format!(
                    "UPDATE research SET {column} = GREATEST(COALESCE({column}, 0), $2)
                     WHERE user_id = $1"
                ),
                &[&user_id, &target],
            )
            .await
            .map_err(map_process_db_error)?;
        if updated == 1 {
            let score_delta = queue_score_delta(&row);
            apply_score_delta(
                transaction,
                user_id,
                GameplayCompletionKind::Research,
                score_delta,
            )
            .await?;
            mark_queue_completed(transaction, "research_queue", id).await?;
            result.research += 1;
            result.completions.push(GameplayCompletion {
                kind: GameplayCompletionKind::Research,
                queue_id: id.to_string(),
                user_id: user_id.to_string(),
                planet_id: planet_id.to_string(),
                item_type: item,
                target_level: Some(target),
                quantity: None,
                score_delta,
            });
        } else {
            mark_queue_failed(transaction, "research_queue", id).await?;
            result.failed += 1;
        }
    }
    Ok(())
}

fn research_select_sql() -> String {
    let levels = research_columns()
        .into_iter()
        .map(|(name, column)| format!("COALESCE({column}, 0) AS {name}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("SELECT user_id::TEXT AS user_id, {levels} FROM research WHERE user_id = $1")
}

fn map_research_row(row: &tokio_postgres::Row) -> GameplayResearchRow {
    let levels = research_columns()
        .into_iter()
        .map(|(name, _)| (name.to_string(), row.get::<_, i32>(name)))
        .collect();
    GameplayResearchRow {
        user_id: row.get("user_id"),
        levels,
    }
}

pub fn research_columns() -> [(&'static str, &'static str); 16] {
    [
        ("energy_technology", "energy_technology"),
        ("laser_technology", "laser_technology"),
        ("ion_technology", "ion_technology"),
        ("hyperspace_technology", "hyperspace_technology"),
        ("plasma_technology", "plasma_technology"),
        ("combustion_drive", "combustion_drive"),
        ("impulse_drive", "impulse_drive"),
        ("hyperspace_drive", "hyperspace_drive"),
        ("espionage_technology", "espionage_technology"),
        ("computer_technology", "computer_technology"),
        ("astrophysics", "astrophysics"),
        (
            "intergalactic_research_network",
            "intergalactic_research_network",
        ),
        ("graviton_technology", "graviton_technology"),
        ("weapons_technology", "weapons_technology"),
        ("shielding_technology", "shielding_technology"),
        ("armour_technology", "armor_technology"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::buildings::building_columns;
    use crate::gameplay::settle::planet_select_sql;
    use crate::gameplay::shipyard::ship_columns;
    use std::collections::BTreeSet;

    #[test]
    fn canonical_column_maps_are_complete_and_unique() {
        for entries in [
            building_columns().to_vec(),
            research_columns().to_vec(),
            ship_columns().to_vec(),
        ] {
            let names = entries.iter().map(|entry| entry.0).collect::<BTreeSet<_>>();
            let columns = entries.iter().map(|entry| entry.1).collect::<BTreeSet<_>>();
            assert_eq!(names.len(), entries.len());
            assert_eq!(columns.len(), entries.len());
        }
        assert_eq!(building_columns().len(), 16);
        assert_eq!(research_columns().len(), 16);
        assert_eq!(ship_columns().len(), 14);
    }

    #[test]
    fn read_queries_cover_every_canonical_column() {
        let planet_sql = planet_select_sql();
        for (_, column) in building_columns().into_iter().chain(ship_columns()) {
            assert!(
                planet_sql.contains(column),
                "missing planet column {column}"
            );
        }
        let research_sql = research_select_sql();
        for (_, column) in research_columns() {
            assert!(
                research_sql.contains(column),
                "missing research column {column}"
            );
        }
    }
}
