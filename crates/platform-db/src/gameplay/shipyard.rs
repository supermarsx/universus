//! The queue of ships, defences and missiles.
//!
//! A planet or moon builds one order at a time, unit after unit. Further orders wait
//! and start when the one before them ends.

use std::collections::BTreeMap;

use game_economy::{Unit, UnitClass};

use crate::cached::{Cached, Transaction};

use super::commands::{keep_answer, take_key, Remember};
use super::defenses::{check_unit_capacity, rules_display_name};
use super::queue::{
    deduct_resources, ensure_affordable, has_open_order, map_queue_insert_error, map_queue_row,
    start_next_order, validate_queue_input, Hopeless, Order,
};
use super::site::{lock_site, Site};
use super::types::{
    lookup_column, map_write_db_error, parse_id, parse_optional_id, GameplayCompletionKind,
    GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
};
use crate::{Database, DbResult};

/// Open orders of one player. The active order comes first; the time of a
/// waiting order includes everything before it.
const OPEN_ORDERS: &str = "
    SELECT q.id::TEXT AS id, q.planet_id::TEXT AS planet_id,
           q.unit_type AS item_type, NULL::INTEGER AS target_level, FALSE AS is_demolition,
           q.quantity::BIGINT AS quantity, q.delivered_quantity AS delivered,
           CASE WHEN q.status <> 'waiting' AND q.next_unit_at IS NOT NULL THEN
             CEIL(GREATEST(0,EXTRACT(EPOCH FROM LEAST(q.next_unit_at,q.end_time)
                         - COALESCE(q.paused_at, now()::TIMESTAMP))))::BIGINT
           END AS next_unit_in_seconds,
           CEIL(SUM(CASE WHEN q.status = 'waiting'
                         THEN EXTRACT(EPOCH FROM q.end_time - q.start_time)
                         ELSE GREATEST(0, EXTRACT(EPOCH FROM
                                  q.end_time - COALESCE(q.paused_at, now()::TIMESTAMP)))
                    END) OVER (PARTITION BY q.planet_id
                               ORDER BY q.status = 'waiting', q.ordered_at NULLS FIRST, q.id))::BIGINT
             AS finishes_in_seconds,
           CASE WHEN q.paused_at IS NULL THEN q.status ELSE 'paused' END AS status
    FROM shipyard_queue q
    JOIN planets p ON p.id = q.planet_id
    WHERE p.user_id = $1 AND q.location_type = 'planet'
      AND q.status IN ('queued', 'processing', 'waiting')
    ORDER BY q.planet_id, q.status = 'waiting', q.ordered_at NULLS FIRST, q.id";
const OPEN_MOON_ORDERS: &str = "
    SELECT q.id::TEXT AS id, m.planet_id::TEXT AS planet_id,
           q.unit_type AS item_type, NULL::INTEGER AS target_level, FALSE AS is_demolition,
           q.quantity::BIGINT AS quantity, q.delivered_quantity AS delivered,
           CASE WHEN q.status <> 'waiting' AND q.next_unit_at IS NOT NULL THEN
             CEIL(GREATEST(0,EXTRACT(EPOCH FROM LEAST(q.next_unit_at,q.end_time)
                         - COALESCE(q.paused_at, now()::TIMESTAMP))))::BIGINT
           END AS next_unit_in_seconds,
           CEIL(SUM(CASE WHEN q.status = 'waiting'
                         THEN EXTRACT(EPOCH FROM q.end_time - q.start_time)
                         ELSE GREATEST(0, EXTRACT(EPOCH FROM
                                  q.end_time - COALESCE(q.paused_at, now()::TIMESTAMP)))
                    END) OVER (ORDER BY q.status = 'waiting', q.ordered_at NULLS FIRST, q.id))::BIGINT
             AS finishes_in_seconds,
           CASE WHEN q.paused_at IS NULL THEN q.status ELSE 'paused' END AS status
    FROM shipyard_queue q
    JOIN moons m ON m.id = q.moon_id AND m.destroyed_at IS NULL
    WHERE m.user_id = $1 AND m.id = $2 AND q.location_type = 'moon'
      AND q.status IN ('queued', 'processing', 'waiting')
    ORDER BY q.status = 'waiting', q.ordered_at NULLS FIRST, q.id";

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

    /// Open unit orders of one moon of the player.
    pub async fn moon_shipyard_queue(
        &self,
        user_id: &str,
        moon_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let (Some(user_id), Some(moon_id)) =
            (parse_optional_id(user_id), parse_optional_id(moon_id))
        else {
            return Ok(Vec::new());
        };
        self.query_moon_queue(OPEN_MOON_ORDERS, user_id, moon_id)
            .await
    }

    /// Order ships, defences or missiles. The full price is taken now.
    pub async fn gameplay_enqueue_ships(
        &self,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        let site = Site::Planet(parse_id(&input.planet_id)?);
        self.enqueue_units(input, site, None).await
    }

    /// Order ships or defences on a moon. The planet of `input` is not looked
    /// at.
    pub async fn moon_enqueue_units(
        &self,
        moon_id: &str,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        let site = Site::Moon(parse_id(moon_id)?);
        self.enqueue_units(input, site, None).await
    }

    pub(super) async fn enqueue_units(
        &self,
        input: &GameplayQueueInput,
        site: Site,
        remember: Remember<'_>,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        take_key(&transaction, remember.map(|(command, _)| command)).await?;
        let mut rows = enqueue_unit_rows(&transaction, site, std::slice::from_ref(input)).await?;
        let queued = rows.remove(0);
        if let Some((command, answer)) = remember {
            keep_answer(&transaction, command, answer(queued.clone())).await?;
        }
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(queued)
    }
}

/// All requests in a batch share the same owner, stock, queue and site lock.
/// Reserve stock only after checking every line against the complete queue.
pub(super) async fn enqueue_unit_rows(
    transaction: &Transaction<'_>,
    site: Site,
    inputs: &[GameplayQueueInput],
) -> Result<Vec<GameplayQueueRow>, GameplayWriteError> {
    let first = inputs
        .first()
        .ok_or_else(|| GameplayWriteError::Invalid("Empty shipyard order".into()))?;
    let user_id = parse_id(&first.user_id)?;
    let silo = site.building_column("missile_silo");
    let stock = lock_site(transaction, user_id, site, silo).await?;
    stock.refuse_vacation()?;
    if has_open_order(
        transaction,
        GameplayCompletionKind::Building,
        site,
        Some("shipyard"),
    )
    .await?
    {
        return Err(GameplayWriteError::Conflict(
            "The shipyard is being upgraded".to_string(),
        ));
    }
    let held = held_units(transaction, site).await?;
    let mut total = first.clone();
    let mut unique = std::collections::BTreeSet::new();
    for (index, input) in inputs.iter().enumerate() {
        validate_queue_input(input)?;
        if input.planet_id != first.planet_id || input.user_id != first.user_id {
            return Err(GameplayWriteError::Invalid("Mixed shipyard sites".into()));
        }
        let unit = unit_by_key(&input.item_type).ok_or_else(|| {
            GameplayWriteError::Invalid(format!("unknown unit type: {}", input.item_type))
        })?;
        if !site.can_build(unit) {
            return Err(GameplayWriteError::Invalid(not_built_on_moons(unit)));
        }
        if input.target_level.is_some() {
            return Err(GameplayWriteError::Invalid(
                "shipyard queue cannot include target level".to_string(),
            ));
        }

        if !unique.insert(unit) {
            return Err(GameplayWriteError::Invalid("Invalid shipyard batch".into()));
        }
        let quantity = input
            .quantity
            .filter(|quantity| (1..=stock.economy.max_units_per_order).contains(quantity))
            .ok_or_else(|| {
                GameplayWriteError::Invalid(format!(
                    "Quantity must be between 1 and {}",
                    stock.economy.max_units_per_order
                ))
            })?;
        let held = |unit: Unit| held.get(unit.key()).copied().unwrap_or(0);
        if held(unit) > highest_count(unit).saturating_sub(quantity) {
            return Err(GameplayWriteError::Invalid(
                "unit inventory would overflow".to_string(),
            ));
        }
        check_unit_capacity(unit, quantity, stock.current_level.unwrap_or(0), held)
            .map_err(GameplayWriteError::Invalid)?;

        if index != 0 {
            let add = |a: i64, b| {
                a.checked_add(b)
                    .ok_or(GameplayWriteError::InsufficientResources)
            };
            total.metal_cost = add(total.metal_cost, input.metal_cost)?;
            total.crystal_cost = add(total.crystal_cost, input.crystal_cost)?;
            total.deuterium_cost = add(total.deuterium_cost, input.deuterium_cost)?;
            total.energy_required = total.energy_required.max(input.energy_required);
        }
    }
    let row = transaction
        .query_one(
            &format!(
                "SELECT COUNT(*) FILTER (WHERE status = 'waiting') AS waiting,
                            COUNT(*) FILTER (WHERE status <> 'waiting') > 0 AS active
                     FROM shipyard_queue
                     WHERE {here} AND status IN ('queued', 'processing', 'waiting')",
                here = site.orders()
            ),
            &[&site.id()],
        )
        .await
        .map_err(map_write_db_error)?;
    let waiting = row.get::<_, i64>("waiting");
    let must_wait = waiting > 0 || row.get::<_, bool>("active");
    if waiting + inputs.len() as i64 - i64::from(!must_wait) > stock.economy.max_waiting_unit_orders
    {
        return Err(GameplayWriteError::Conflict(format!(
            "Only {} orders can wait in the shipyard",
            stock.economy.max_waiting_unit_orders
        )));
    }
    ensure_affordable(&stock, &total)?;
    deduct_resources(transaction, site, &total).await?;

    let mut ids = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let quantity = input.quantity.expect("validated quantity");
        let duration = input.duration_seconds as f64;
        let status = if must_wait || index > 0 {
            "waiting"
        } else {
            "queued"
        };
        let (planet_id, moon_id, location) = site.order_location();
        let id = transaction
            .query_one(
                "INSERT INTO shipyard_queue
                    (planet_id, unit_type, quantity, start_time, end_time, next_unit_at,
                     metal_cost, crystal_cost, deuterium_cost, energy_required, status,
                     moon_id, location_type)
                 VALUES ($1, $2, $3::BIGINT, now(),
                         now() + ($8::DOUBLE PRECISION * INTERVAL '1 second'),
                         now() + ($8::DOUBLE PRECISION / $3::BIGINT * INTERVAL '1 second'),
                         $4, $5, $6, $7, $9, $10, $11)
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
                    &moon_id,
                    &location,
                ],
            )
            .await
            .map_err(map_queue_insert_error)?
            .get::<_, String>("id");
        ids.push(id);
    }
    // Orders can wait behind one that ended outside this module.
    start_next_order(transaction, GameplayCompletionKind::Shipyard, site, None).await?;
    let queued = match site {
        Site::Planet(_) => transaction.query(OPEN_ORDERS, &[&user_id]).await,
        Site::Moon(moon_id) => {
            transaction
                .query(OPEN_MOON_ORDERS, &[&user_id, &moon_id])
                .await
        }
    };
    let mut orders = queued
        .map_err(map_write_db_error)?
        .iter()
        .map(map_queue_row)
        .map(|row| (row.id.clone(), row))
        .collect::<BTreeMap<_, _>>();
    ids.into_iter()
        .map(|id| {
            orders.remove(&id).ok_or_else(|| {
                GameplayWriteError::Database("the new order was not found".to_string())
            })
        })
        .collect()
}

/// Units on the site plus those ordered and not yet delivered.
async fn held_units(
    transaction: &Transaction<'_>,
    site: Site,
) -> Result<BTreeMap<String, i64>, GameplayWriteError> {
    let table = site.table();
    let columns = site
        .stored_units()
        .map(|unit| format!("COALESCE({unit}, 0)::BIGINT AS {unit}"))
        .collect::<Vec<_>>()
        .join(", ");
    let counts = transaction
        .query_one(
            &format!("SELECT {columns} FROM {table} WHERE id = $1"),
            &[&site.id()],
        )
        .await
        .map_err(map_write_db_error)?;
    let mut held = site
        .stored_units()
        .map(|unit| (unit.key().to_string(), counts.get::<_, i64>(unit.key())))
        .collect::<BTreeMap<_, _>>();
    let ordered = transaction
        .query(
            &format!(
                "SELECT unit_type, SUM(quantity - delivered_quantity)::BIGINT AS open
                 FROM shipyard_queue
                 WHERE {here} AND status IN ('queued', 'processing', 'waiting')
                 GROUP BY unit_type",
                here = site.orders()
            ),
            &[&site.id()],
        )
        .await
        .map_err(map_write_db_error)?;
    for row in ordered {
        let count = held.entry(row.get("unit_type")).or_insert(0);
        *count = count.saturating_add(row.get("open"));
    }
    Ok(held)
}

/// Add finished units to the site, which is locked and up to date, so new
/// solar satellites and excavators count only from now on.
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
    if !order.site.can_build(unit) {
        return Ok(Err(not_built_on_moons(unit)));
    }
    let table = order.site.table();
    let updated = transaction
        .execute(
            &format!(
                "UPDATE {table} SET {unit} = COALESCE({unit}, 0) + $2::BIGINT
                 WHERE id = $1 AND COALESCE({unit}, 0) <= $3::BIGINT"
            ),
            &[
                &order.site.id(),
                &units,
                &highest_count(unit).saturating_sub(units),
            ],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(if updated == 1 {
        Ok(())
    } else {
        Err(format!(
            "the {} cannot hold more units of this type",
            order.site.noun()
        ))
    })
}

fn not_built_on_moons(unit: Unit) -> String {
    format!(
        "{} cannot be built on a moon",
        rules_display_name(unit.key())
    )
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
