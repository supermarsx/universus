//! Research levels and queue.

use game_economy::Technology;
use tokio_postgres::Transaction;

use super::queue::{
    deduct_resources, ensure_affordable, has_open_order, map_queue_insert_error, map_queue_row,
    validate_queue_input, Hopeless, Order,
};
use super::settle::lock_planet;
use super::types::{
    lookup_column, map_write_db_error, parse_id, parse_optional_id, GameplayCompletionKind,
    GameplayQueueInput, GameplayQueueRow, GameplayResearchRow, GameplayWriteError,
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
                    NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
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
        let planet = lock_planet(&transaction, user_id, planet_id, None).await?;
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
        // The research row is locked, so no other planet can start one now.
        let busy = transaction
            .query_one(
                "SELECT EXISTS (
                     SELECT 1 FROM research_queue
                     WHERE user_id = $1 AND status IN ('queued', 'processing')
                 ) AS busy",
                &[&user_id],
            )
            .await
            .map_err(map_write_db_error)?
            .get::<_, bool>("busy");
        if busy {
            return Err(GameplayWriteError::QueueBusy);
        }
        if has_open_order(
            &transaction,
            GameplayCompletionKind::Building,
            planet_id,
            Some("research_lab"),
        )
        .await?
        {
            return Err(GameplayWriteError::Conflict(
                "The research lab is being upgraded".to_string(),
            ));
        }
        let current_level = research_row.get::<_, i32>("current_level");
        if current_level.checked_add(1) != Some(target_level) {
            return Err(GameplayWriteError::StaleState);
        }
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
                           NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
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

/// Raise the technology's level. The laboratory's planet is locked and up to
/// date, so production until now used the old levels.
pub(crate) async fn complete_research(
    transaction: &Transaction<'_>,
    order: &Order,
) -> Result<Result<(), Hopeless>, GameplayWriteError> {
    let Some(level) = order.level.filter(|level| *level > 0) else {
        return Ok(Err("the level must be at least 1".to_string()));
    };
    let Some(column) = lookup_column(&research_columns(), &order.item) else {
        return Ok(Err(format!("unknown technology: {}", order.item)));
    };
    let updated = transaction
        .execute(
            &format!(
                "UPDATE research SET {column} = GREATEST(COALESCE({column}, 0), $2)
                 WHERE user_id = $1"
            ),
            &[&order.user_id, &level],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(if updated == 1 {
        Ok(())
    } else {
        Err("the player has no research record".to_string())
    })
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

/// Name and `research` column of every technology.
pub fn research_columns() -> Vec<(&'static str, &'static str)> {
    Technology::ALL
        .iter()
        .map(|technology| (technology.key(), technology.column()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::buildings::building_columns;
    use crate::gameplay::settle::planet_select_sql;
    use crate::gameplay::shipyard::unit_columns;
    use std::collections::BTreeSet;

    #[test]
    fn canonical_column_maps_are_complete_and_unique() {
        for entries in [building_columns(), research_columns(), unit_columns()] {
            let names = entries.iter().map(|entry| entry.0).collect::<BTreeSet<_>>();
            let columns = entries.iter().map(|entry| entry.1).collect::<BTreeSet<_>>();
            assert_eq!(names.len(), entries.len());
            assert_eq!(columns.len(), entries.len());
        }
        assert_eq!(building_columns().len(), 16);
        assert_eq!(research_columns().len(), 16);
        assert_eq!(unit_columns().len(), 24);
    }

    #[test]
    fn read_queries_cover_every_canonical_column() {
        let planet_sql = planet_select_sql();
        for (_, column) in building_columns().into_iter().chain(unit_columns()) {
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
