//! The queue of ships, defences and missiles.
//!
//! A planet builds one order at a time, unit after unit. Further orders wait
//! and start when the one before them ends.

use std::collections::BTreeMap;

use game_economy::{Unit, UnitClass};
use tokio_postgres::Transaction;

use super::defenses::check_unit_capacity;
use super::queue::{
    deduct_resources, ensure_affordable, has_open_order, map_queue_insert_error, map_queue_row,
    start_next_order, validate_queue_input, Hopeless, Order,
};
use super::settle::lock_planet;
use super::types::{
    lookup_column, map_write_db_error, parse_id, parse_optional_id, GameplayCompletionKind,
    GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
};
use crate::{Database, DbResult};

/// Open orders of one player. The active order comes first; the time of a
/// waiting order includes everything before it.
const OPEN_ORDERS: &str = "
    SELECT q.id::TEXT AS id, q.planet_id::TEXT AS planet_id,
           q.unit_type AS item_type, NULL::INTEGER AS target_level,
           q.quantity::BIGINT AS quantity, q.delivered_quantity AS delivered,
           CEIL(SUM(CASE WHEN q.status = 'waiting'
                         THEN EXTRACT(EPOCH FROM q.end_time - q.start_time)
                         ELSE GREATEST(0, EXTRACT(EPOCH FROM
                                  q.end_time - COALESCE(q.paused_at, now()::TIMESTAMP)))
                    END) OVER (PARTITION BY q.planet_id
                               ORDER BY q.status = 'waiting', q.id))::BIGINT
             AS finishes_in_seconds,
           CASE WHEN q.paused_at IS NULL THEN q.status ELSE 'paused' END AS status
    FROM shipyard_queue q
    JOIN planets p ON p.id = q.planet_id
    WHERE p.user_id = $1 AND q.location_type = 'planet'
      AND q.status IN ('queued', 'processing', 'waiting')
    ORDER BY q.planet_id, q.status = 'waiting', q.id";

impl Database {
    pub async fn gameplay_shipyard_queue_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(Vec::new());
        };
        self.query_gameplay_queue(OPEN_ORDERS, user_id).await
    }

    /// Order ships, defences or missiles. The full price is taken now.
    pub async fn gameplay_enqueue_ships(
        &self,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        validate_queue_input(input)?;
        let user_id = parse_id(&input.user_id)?;
        let planet_id = parse_id(&input.planet_id)?;
        let unit = unit_by_key(&input.item_type).ok_or_else(|| {
            GameplayWriteError::Invalid(format!("unknown unit type: {}", input.item_type))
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
        let planet = lock_planet(&transaction, user_id, planet_id, Some("missile_silo")).await?;
        planet.refuse_vacation()?;
        let quantity = input
            .quantity
            .filter(|quantity| (1..=planet.economy.max_units_per_order).contains(quantity))
            .ok_or_else(|| {
                GameplayWriteError::Invalid(format!(
                    "Quantity must be between 1 and {}",
                    planet.economy.max_units_per_order
                ))
            })?;
        if has_open_order(
            &transaction,
            GameplayCompletionKind::Building,
            planet_id,
            Some("shipyard"),
        )
        .await?
        {
            return Err(GameplayWriteError::Conflict(
                "The shipyard is being upgraded".to_string(),
            ));
        }
        let held = held_units(&transaction, planet_id).await?;
        let held = |unit: Unit| held.get(unit.key()).copied().unwrap_or(0);
        if held(unit) > highest_count(unit).saturating_sub(quantity) {
            return Err(GameplayWriteError::Invalid(
                "unit inventory would overflow".to_string(),
            ));
        }
        check_unit_capacity(unit, quantity, planet.current_level.unwrap_or(0), held)
            .map_err(GameplayWriteError::Invalid)?;

        let row = transaction
            .query_one(
                "SELECT COUNT(*) FILTER (WHERE status = 'waiting') AS waiting,
                        COUNT(*) FILTER (WHERE status <> 'waiting') > 0 AS active
                 FROM shipyard_queue
                 WHERE location_type = 'planet' AND planet_id = $1
                   AND status IN ('queued', 'processing', 'waiting')",
                &[&planet_id],
            )
            .await
            .map_err(map_write_db_error)?;
        let waiting = row.get::<_, i64>("waiting");
        let must_wait = waiting > 0 || row.get::<_, bool>("active");
        if must_wait && waiting >= planet.economy.max_waiting_unit_orders {
            return Err(GameplayWriteError::Conflict(format!(
                "Only {} orders can wait in the shipyard",
                planet.economy.max_waiting_unit_orders
            )));
        }
        ensure_affordable(&planet, input)?;
        deduct_resources(&transaction, planet_id, input).await?;

        let duration = input.duration_seconds as f64;
        let status = if must_wait { "waiting" } else { "queued" };
        let id = transaction
            .query_one(
                "INSERT INTO shipyard_queue
                    (planet_id, unit_type, quantity, start_time, end_time, next_unit_at,
                     metal_cost, crystal_cost, deuterium_cost, energy_required, status)
                 VALUES ($1, $2, $3::BIGINT, now(),
                         now() + ($8::DOUBLE PRECISION * INTERVAL '1 second'),
                         now() + ($8::DOUBLE PRECISION / $3::BIGINT * INTERVAL '1 second'),
                         $4, $5, $6, $7, $9)
                 RETURNING id::TEXT AS id",
                &[
                    &planet_id,
                    &input.item_type,
                    &quantity,
                    &input.metal_cost,
                    &input.crystal_cost,
                    &input.deuterium_cost,
                    &input.energy_required,
                    &duration,
                    &status,
                ],
            )
            .await
            .map_err(map_queue_insert_error)?
            .get::<_, String>("id");
        // Orders can wait behind one that ended outside this module.
        start_next_order(
            &transaction,
            GameplayCompletionKind::Shipyard,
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
            .ok_or_else(|| {
                GameplayWriteError::Database("the new order was not found".to_string())
            })?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(queued)
    }
}

/// Units on the planet plus those ordered and not yet delivered.
async fn held_units(
    transaction: &Transaction<'_>,
    planet_id: i32,
) -> Result<BTreeMap<String, i64>, GameplayWriteError> {
    let columns = Unit::ALL
        .iter()
        .map(|unit| format!("COALESCE({unit}, 0)::BIGINT AS {unit}"))
        .collect::<Vec<_>>()
        .join(", ");
    let planet = transaction
        .query_one(
            &format!("SELECT {columns} FROM planets WHERE id = $1"),
            &[&planet_id],
        )
        .await
        .map_err(map_write_db_error)?;
    let mut held = Unit::ALL
        .iter()
        .map(|unit| (unit.key().to_string(), planet.get::<_, i64>(unit.key())))
        .collect::<BTreeMap<_, _>>();
    let ordered = transaction
        .query(
            "SELECT unit_type, SUM(quantity - delivered_quantity)::BIGINT AS open
             FROM shipyard_queue
             WHERE location_type = 'planet' AND planet_id = $1
               AND status IN ('queued', 'processing', 'waiting')
             GROUP BY unit_type",
            &[&planet_id],
        )
        .await
        .map_err(map_write_db_error)?;
    for row in ordered {
        let count = held.entry(row.get("unit_type")).or_insert(0);
        *count = count.saturating_add(row.get("open"));
    }
    Ok(held)
}

/// Add finished units to the planet, which is locked and up to date, so new
/// solar satellites count only from now on.
pub(crate) async fn deliver_units(
    transaction: &Transaction<'_>,
    order: &Order,
    units: i64,
) -> Result<Result<(), Hopeless>, GameplayWriteError> {
    if order.quantity <= 0 {
        return Ok(Err("the quantity must be at least 1".to_string()));
    }
    let Some(unit) = unit_by_key(&order.item) else {
        return Ok(Err(format!("unknown unit: {}", order.item)));
    };
    let updated = transaction
        .execute(
            &format!(
                "UPDATE planets SET {unit} = COALESCE({unit}, 0) + $2::BIGINT
                 WHERE id = $1 AND COALESCE({unit}, 0) <= $3::BIGINT"
            ),
            &[
                &order.planet_id,
                &units,
                &highest_count(unit).saturating_sub(units),
            ],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(if updated == 1 {
        Ok(())
    } else {
        Err("the planet cannot hold more units of this type".to_string())
    })
}

/// Largest number the unit's column can hold. Defences are `INTEGER`.
fn highest_count(unit: Unit) -> i64 {
    match unit.class() {
        UnitClass::Defence => i64::from(i32::MAX),
        UnitClass::Ship | UnitClass::Missile => i64::MAX,
    }
}

fn unit_by_key(key: &str) -> Option<Unit> {
    lookup_column(&unit_columns(), key)?;
    Unit::parse(key).ok()
}

/// Name and `planets` column of every ship, defence and missile.
pub fn unit_columns() -> Vec<(&'static str, &'static str)> {
    Unit::ALL
        .iter()
        .map(|unit| (unit.key(), unit.key()))
        .collect()
}
