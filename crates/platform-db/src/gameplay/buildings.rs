//! Building queue.
//!
//! One building is under construction on a planet; further orders wait and
//! start when the one before them ends. The price is taken when construction
//! starts (BLD-005); a waiting order that cannot be paid then is dropped.

use std::collections::BTreeMap;

use game_economy::{Building, Location};
use tokio_postgres::Transaction;

use super::defenses::rules_display_name;
use super::queue::{
    deduct_resources, ensure_affordable, has_open_order, map_queue_insert_error, map_queue_row,
    start_next_order, validate_queue_input, Hopeless, Order,
};
use super::settings::no_free_field;
use super::settle::{lock_planet, map_planet_row, planet_select_sql};
use super::types::{
    building_fits, lookup_column, map_write_db_error, parse_id, parse_optional_id,
    GameplayCompletionKind, GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
};
use crate::{Database, DbResult};

/// Open orders of one player. The time of a waiting order includes everything
/// before it.
const OPEN_ORDERS: &str = "
    SELECT q.id::TEXT AS id, q.planet_id::TEXT AS planet_id,
           q.building_type AS item_type, q.level AS target_level,
           NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
           CEIL(SUM(CASE WHEN q.status = 'waiting'
                         THEN EXTRACT(EPOCH FROM q.end_time - q.start_time)
                         ELSE GREATEST(0, EXTRACT(EPOCH FROM
                                  q.end_time - COALESCE(q.paused_at, now()::TIMESTAMP)))
                    END) OVER (PARTITION BY q.planet_id
                               ORDER BY q.status = 'waiting', q.id))::BIGINT
             AS finishes_in_seconds,
           CASE WHEN q.paused_at IS NULL THEN q.status ELSE 'paused' END AS status
    FROM construction_queue q
    JOIN planets p ON p.id = q.planet_id
    WHERE p.user_id = $1 AND q.location_type = 'planet'
      AND q.status IN ('queued', 'processing', 'waiting')
    ORDER BY q.planet_id, q.status = 'waiting', q.id";

impl Database {
    pub async fn gameplay_construction_queue_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(Vec::new());
        };
        self.query_gameplay_queue(OPEN_ORDERS, user_id).await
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
        planet.refuse_vacation()?;
        let open = transaction
            .query(
                "SELECT building_type, level FROM construction_queue
                 WHERE location_type = 'planet' AND planet_id = $1
                   AND status IN ('queued', 'processing', 'waiting')",
                &[&planet_id],
            )
            .await
            .map_err(map_write_db_error)?;
        // The same order sent twice, not a further level.
        if open.iter().any(|order| {
            order.get::<_, String>("building_type") == input.item_type
                && order.get::<_, i32>("level") >= target_level
        }) {
            return Err(GameplayWriteError::QueueBusy);
        }
        let limit = planet.economy.max_building_queue;
        if open.len() as i64 >= i64::from(limit) {
            return Err(GameplayWriteError::Conflict(format!(
                "The building queue of a planet holds at most {limit} orders"
            )));
        }
        // A facility in use cannot be rebuilt (BLD-010).
        let user = match input.item_type.as_str() {
            "shipyard" => Some((GameplayCompletionKind::Shipyard, "has unit orders")),
            "research_lab" => Some((GameplayCompletionKind::Research, "is in use")),
            _ => None,
        };
        if let Some((kind, reason)) = user {
            let in_use = has_open_order(&transaction, kind, planet_id, None).await?
                || (kind == GameplayCompletionKind::Research
                    && laboratory_is_linked(&transaction, user_id, planet_id).await?);
            if in_use {
                return Err(GameplayWriteError::Conflict(format!(
                    "The {} cannot be upgraded while it {reason}",
                    rules_display_name(&input.item_type).to_lowercase()
                )));
            }
        }
        let current_level = planet.current_level.ok_or_else(|| {
            GameplayWriteError::Database("building level was not selected".to_string())
        })?;
        let open_levels = open_building_levels(&transaction, planet_id).await?;
        let queued = open_levels.get(&input.item_type).copied().unwrap_or(0);
        if current_level.checked_add(queued + 1) != Some(target_level) {
            return Err(GameplayWriteError::StaleState);
        }
        let row = transaction
            .query_one(
                &format!("{} WHERE id = $1", planet_select_sql()),
                &[&planet_id],
            )
            .await
            .map_err(map_write_db_error)?;
        let state = map_planet_row(&row);
        let (used, total) = (state.used_fields(), state.total_fields());
        if !building_fits(used, total, &open_levels, &input.item_type) {
            return Err(GameplayWriteError::Conflict(no_free_field(total)));
        }
        let starts_now = open.is_empty();
        if starts_now {
            ensure_affordable(&planet, input)?;
            deduct_resources(&transaction, planet_id, input).await?;
        }

        let duration = input.duration_seconds as f64;
        let status = if starts_now { "queued" } else { "waiting" };
        let id = transaction
            .query_one(
                "INSERT INTO construction_queue
                    (planet_id, building_type, level, start_time, end_time, metal_cost,
                     crystal_cost, deuterium_cost, energy_required, status, paid)
                 VALUES ($1, $2, $3, now(),
                         now() + ($8::DOUBLE PRECISION * INTERVAL '1 second'),
                         $4, $5, $6, $7, $9, $10)
                 RETURNING id::TEXT AS id",
                &[
                    &planet_id,
                    &input.item_type,
                    &target_level,
                    &input.metal_cost,
                    &input.crystal_cost,
                    &input.deuterium_cost,
                    &input.energy_required,
                    &duration,
                    &status,
                    &starts_now,
                ],
            )
            .await
            .map_err(map_queue_insert_error)?
            .get::<_, String>("id");
        // Orders can wait behind one that ended outside this module.
        start_next_order(
            &transaction,
            GameplayCompletionKind::Building,
            planet_id,
            None,
        )
        .await?;
        let queued = transaction
            .query(OPEN_ORDERS, &[&user_id])
            .await
            .map_err(map_write_db_error)?
            .iter()
            .map(map_queue_row)
            .find(|order| order.id == id)
            // It was next in the queue and could not be paid.
            .ok_or(GameplayWriteError::InsufficientResources)?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(queued)
    }
}

/// Whether research running elsewhere uses this planet's laboratory (BLD-010).
/// The research row is locked, as it is while research starts.
async fn laboratory_is_linked(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
) -> Result<bool, GameplayWriteError> {
    transaction
        .query_opt(
            "SELECT user_id FROM research WHERE user_id = $1 FOR UPDATE",
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    transaction
        .query_one(
            "SELECT EXISTS (
                 SELECT 1 FROM research_queue
                 WHERE user_id = $1 AND status IN ('queued', 'processing')
                   AND $2 = ANY(linked_planet_ids)
             ) AS linked",
            &[&user_id, &planet_id],
        )
        .await
        .map(|row| row.get("linked"))
        .map_err(map_write_db_error)
}

/// Number of open orders for each building of a planet.
pub(crate) async fn open_building_levels(
    transaction: &Transaction<'_>,
    planet_id: i32,
) -> Result<BTreeMap<String, i32>, GameplayWriteError> {
    let rows = transaction
        .query(
            "SELECT building_type, COUNT(*)::INTEGER AS levels FROM construction_queue
             WHERE location_type = 'planet' AND planet_id = $1
               AND status IN ('queued', 'processing', 'waiting')
             GROUP BY building_type",
            &[&planet_id],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(rows
        .iter()
        .map(|row| (row.get("building_type"), row.get("levels")))
        .collect())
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
