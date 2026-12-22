//! Rules and processing shared by the building, research and unit queues.
//!
//! # Life of an order
//!
//! `waiting` (buildings and units) -> `queued` -> `completed`, `cancelled` or `failed`.
//! Each order is settled in a transaction of its own, so a fault in one cannot
//! undo or delay another. An order that keeps failing is retried a few times
//! and then ends as `failed`, with its cost returned. If even that is
//! impossible, the refund is recorded as `owed` and retried.
//!
//! Research and units are paid with the order, a building when its construction
//! starts. Nothing is returned for an order that was not paid.
//!
//! `paused_at` stops an order while its owner is in vacation. Nothing here
//! touches such an order; `vacation` sets and clears the mark.
//!
//! Every transaction locks the planet before the queue row. That is what makes
//! completion and cancellation exclude each other.

use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, Transaction};

use super::defenses::rules_display_name;
use super::research::complete_research;
use super::settle::{materialize_planet, LockedPlanet};
use super::shipyard::deliver_units;
use super::types::{
    describe_db_error, map_write_db_error, parse_id, GameplayCancelledOrder, GameplayCompletion,
    GameplayCompletionKind, GameplayFailedOrder, GameplayProcessResult, GameplayQueueInput,
    GameplayQueueRow, GameplayWriteError,
};
use super::{buildings::complete_building, score::change_score};
use crate::{notify, Database, DbResult, NotificationInput};

const MAX_QUEUE_DURATION_SECONDS: i64 = 10 * 365 * 24 * 60 * 60;
const MAX_PROCESS_BATCH: usize = 1_000;
const STALE_PROCESSING_SECONDS: i64 = 15 * 60;
/// Tries before an order is given up. With the growing pauses between them,
/// a temporary fault has about five minutes to go away.
const MAX_ATTEMPTS: i32 = 6;
const RETRY_BASE_SECONDS: i64 = 10;
const RETRY_LIMIT_SECONDS: i64 = 60 * 60;
/// Pause after a waiting building could not be started because of a fault.
const START_RETRY_SECONDS: i64 = 5 * 60;
/// A planet that someone else keeps locked is left for the next pass.
const LOCK_WAIT: &str = "SET LOCAL lock_timeout = '2s'";
/// Queue times have no time zone, like `now()` stored into them.
const CLOCK: &str = "clock_timestamp()::TIMESTAMP";

impl GameplayCompletionKind {
    const ALL: [Self; 3] = [Self::Building, Self::Research, Self::Shipyard];

    pub(crate) const fn table(self) -> &'static str {
        match self {
            Self::Building => "construction_queue",
            Self::Research => "research_queue",
            Self::Shipyard => "shipyard_queue",
        }
    }

    /// Item, level, quantity and delivered quantity of a row called `q`.
    const fn columns(self) -> [&'static str; 4] {
        match self {
            Self::Building => ["q.building_type", "q.level", "1::BIGINT", "0::BIGINT"],
            Self::Research => ["q.research_type", "q.level", "1::BIGINT", "0::BIGINT"],
            Self::Shipyard => [
                "q.unit_type",
                "NULL::INTEGER",
                "q.quantity",
                "q.delivered_quantity",
            ],
        }
    }

    /// Restricts a row to the planets this repository handles.
    const fn on_planet(self) -> &'static str {
        match self {
            Self::Building | Self::Shipyard => {
                "q.location_type = 'planet' AND q.planet_id IS NOT NULL"
            }
            Self::Research => "TRUE",
        }
    }

    const fn due_at(self) -> &'static str {
        match self {
            Self::Building | Self::Research => "q.end_time",
            Self::Shipyard => "LEAST(q.end_time, q.next_unit_at)",
        }
    }

    fn only_units<T>(self, value: T) -> Option<T> {
        matches!(self, Self::Shipyard).then_some(value)
    }
}

/// A queue row, locked for the rest of the transaction.
pub(crate) struct Order {
    pub(crate) kind: GameplayCompletionKind,
    pub(crate) id: i32,
    pub(crate) planet_id: i32,
    pub(crate) user_id: i32,
    pub(crate) item: String,
    pub(crate) level: Option<i32>,
    pub(crate) quantity: i64,
    pub(crate) delivered: i64,
    /// Units whose time has come, including the delivered ones.
    due: i64,
    finished: bool,
    status: String,
    cost: [i64; 3],
    /// The cost was taken from the planet.
    paid: bool,
}

impl Order {
    /// The part of the cost that belongs to `units` of the order.
    fn cost_of(&self, units: i64) -> [i64; 3] {
        if self.quantity <= 0 {
            return self.cost;
        }
        let units = i128::from(units.clamp(0, self.quantity));
        self.cost
            .map(|cost| (i128::from(cost.max(0)) * units / i128::from(self.quantity)) as i64)
    }

    /// The cost of everything that was paid and not delivered.
    fn refund(&self) -> [i64; 3] {
        if !self.paid {
            return [0; 3];
        }
        let delivered = self.cost_of(self.delivered);
        if self.quantity <= 0 {
            return self.cost;
        }
        std::array::from_fn(|index| self.cost[index].max(0) - delivered[index])
    }

    /// How a closed order's refund stands; `None` if there is nothing to return.
    fn refund_state(&self, returned: bool) -> Option<&'static str> {
        self.paid.then_some(if returned { "paid" } else { "owed" })
    }

    /// The item with its level or quantity, for the player.
    fn describe_item(&self) -> String {
        let name = rules_display_name(&self.item);
        match self.level {
            Some(level) => format!("{name} level {level}"),
            None => format!("{} x {name}", self.quantity),
        }
    }

    fn resources_between(&self, from: i64, to: i64) -> i128 {
        let sum = |units| self.cost_of(units).map(i128::from).iter().sum::<i128>();
        sum(to) - sum(from)
    }
}

/// Why an order can never be completed, however often it is tried.
pub(crate) type Hopeless = String;

#[derive(Clone, Copy)]
struct OrderKey {
    kind: GameplayCompletionKind,
    id: i32,
    planet_id: i32,
    user_id: i32,
}

enum Settled {
    /// Someone else handled the row, or its time has not come.
    Nothing,
    Progress,
    Completed(GameplayCompletion),
    Failed,
}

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
            .map_err(|error| describe_db_error(&error))?;
        Ok(rows.iter().map(map_queue_row).collect())
    }

    /// Settle at most `limit_per_queue` due rows of each of the building,
    /// research and unit queues. Equal bounds prevent a busy queue from
    /// starving the others.
    ///
    /// Inventory, score, notice and status of a row commit together, so
    /// retries and concurrent workers apply it exactly once. A fault in one
    /// row is recorded on that row and does not affect any other. Only losing
    /// the database ends the pass early.
    pub async fn process_due_gameplay_queues(
        &self,
        limit_per_queue: usize,
    ) -> DbResult<GameplayProcessResult> {
        let limit = limit_per_queue.clamp(1, MAX_PROCESS_BATCH);
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let client: &mut Client = &mut client;
        let mut result = GameplayProcessResult::default();

        quarantine_stale_processing(client).await?;
        for kind in GameplayCompletionKind::ALL {
            process_queue(client, kind, limit, &mut result).await?;
        }
        start_stranded_orders(client, limit).await?;
        for kind in GameplayCompletionKind::ALL {
            pay_owed_refunds(client, kind, limit).await?;
        }
        Ok(result)
    }

    /// Cancel an order and return the cost of what it has not delivered.
    ///
    /// `planet_id` limits the search to one planet. An order that belongs to
    /// someone else is `NotFound`; one that is finished, failed or cancelled
    /// already is a `Conflict` and returns nothing.
    pub async fn gameplay_cancel_order(
        &self,
        kind: GameplayCompletionKind,
        user_id: &str,
        planet_id: Option<&str>,
        order_id: &str,
    ) -> Result<GameplayCancelledOrder, GameplayWriteError> {
        let user_id = parse_id(user_id)?;
        let id = parse_id(order_id)?;
        let expected_planet = planet_id.map(parse_id).transpose()?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let planet_id = transaction
            .query_opt(
                &format!(
                    "SELECT q.planet_id FROM {} q JOIN planets p ON p.id = q.planet_id
                     WHERE q.id = $1 AND p.user_id = $2 AND {}",
                    kind.table(),
                    kind.on_planet()
                ),
                &[&id, &user_id],
            )
            .await
            .map_err(map_write_db_error)?
            .map(|row| row.get::<_, i32>("planet_id"))
            .filter(|found| expected_planet.is_none_or(|expected| expected == *found))
            .ok_or(GameplayWriteError::NotFound)?;

        let (planet, _) = materialize_planet(&transaction, user_id, planet_id, None).await?;
        planet.refuse_vacation()?;
        let mut order = lock_order(
            &transaction,
            OrderKey {
                kind,
                id,
                planet_id,
                user_id,
            },
        )
        .await?
        .ok_or(GameplayWriteError::NotFound)?;
        let open = matches!(order.status.as_str(), "queued" | "waiting");
        if !open || (order.status == "queued" && order.finished) {
            return Err(GameplayWriteError::Conflict(
                "This order is already finished or cancelled".to_string(),
            ));
        }
        // Units finished by now are the player's, even if no pass has put
        // them on the planet yet. Any that do not fit are refunded.
        if order.status == "queued" && order.due > order.delivered {
            let _ = deliver_due_units(&transaction, &mut order).await?;
        }
        add_resources(&transaction, planet_id, order.refund()).await?;
        close_order(
            &transaction,
            &order,
            "cancelled",
            None,
            order.refund_state(true),
        )
        .await?;
        let later = drop_later_levels(&transaction, &order, true).await?;
        let refund = order.refund();
        let [metal, crystal, deuterium] =
            std::array::from_fn(|index| refund[index].saturating_add(later[index]));
        start_next_order(&transaction, kind, planet_id, None).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(GameplayCancelledOrder {
            id: order.id.to_string(),
            planet_id: planet_id.to_string(),
            item_type: order.item,
            metal,
            crystal,
            deuterium,
            delivered: kind.only_units(order.delivered),
        })
    }

    /// The latest orders that failed, newest first, for staff.
    pub async fn gameplay_failed_orders(&self, limit: i64) -> DbResult<Vec<GameplayFailedOrder>> {
        let limit = limit.clamp(1, 500);
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let mut failed = Vec::new();
        for kind in GameplayCompletionKind::ALL {
            let [item, level, quantity, delivered] = kind.columns();
            let rows = client
                .query(
                    &format!(
                        "SELECT q.id, q.planet_id, p.user_id, {item} AS item, {level} AS level,
                                {quantity} AS quantity, {delivered} AS delivered,
                                q.metal_cost, q.crystal_cost, q.deuterium_cost, q.status,
                                COALESCE(q.failure_reason, 'unknown') AS reason,
                                q.refund_state = 'paid' AS refunded,
                                EXTRACT(EPOCH FROM q.completed_at)::DOUBLE PRECISION AS failed_at
                         FROM {} q JOIN planets p ON p.id = q.planet_id
                         WHERE q.status = 'failed' AND q.refund_state IS NOT NULL
                         ORDER BY q.completed_at DESC, q.id DESC LIMIT $1",
                        kind.table()
                    ),
                    &[&limit],
                )
                .await
                .map_err(|error| describe_db_error(&error))?;
            for row in rows {
                let order = Order {
                    kind,
                    id: row.get("id"),
                    planet_id: row.get("planet_id"),
                    user_id: row.get("user_id"),
                    item: row.get("item"),
                    level: row.get("level"),
                    quantity: row.get("quantity"),
                    delivered: row.get("delivered"),
                    due: 0,
                    finished: true,
                    status: row.get("status"),
                    cost: order_cost(&row),
                    paid: true,
                };
                let [metal, crystal, deuterium] = order.refund();
                failed.push((
                    row.get::<_, Option<f64>>("failed_at").unwrap_or_default(),
                    GameplayFailedOrder {
                        kind,
                        id: order.id.to_string(),
                        user_id: order.user_id.to_string(),
                        planet_id: order.planet_id.to_string(),
                        item_type: order.item,
                        target_level: order.level,
                        quantity: kind.only_units(order.quantity),
                        delivered: kind.only_units(order.delivered),
                        reason: row.get("reason"),
                        metal,
                        crystal,
                        deuterium,
                        refunded: row.get("refunded"),
                    },
                ));
            }
        }
        failed.sort_by(|left, right| right.0.total_cmp(&left.0));
        failed.truncate(limit as usize);
        Ok(failed.into_iter().map(|(_, order)| order).collect())
    }
}

async fn process_queue(
    client: &mut Client,
    kind: GameplayCompletionKind,
    limit: usize,
    result: &mut GameplayProcessResult,
) -> DbResult<()> {
    // Finishing a unit order can start one that is itself due after downtime,
    // so look again until nothing new turns up.
    let mut handled = Vec::<i32>::new();
    while handled.len() < limit {
        let due = client
            .query(
                &format!(
                    "SELECT q.id, q.planet_id, p.user_id
                     FROM {} q JOIN planets p ON p.id = q.planet_id
                     WHERE {} AND q.status = 'queued' AND q.paused_at IS NULL AND {due_at} <= now()
                       AND (q.next_attempt_at IS NULL OR q.next_attempt_at <= now())
                       AND q.id <> ALL($2)
                       AND NOT universe_is_held(p.universe_id)
                     ORDER BY {due_at}, q.id
                     LIMIT $1",
                    kind.table(),
                    kind.on_planet(),
                    due_at = kind.due_at(),
                ),
                &[&((limit - handled.len()) as i64), &handled],
            )
            .await
            .map_err(|error| describe_db_error(&error))?;
        if due.is_empty() {
            break;
        }
        for row in due {
            let key = OrderKey {
                kind,
                id: row.get("id"),
                planet_id: row.get("planet_id"),
                user_id: row.get("user_id"),
            };
            handled.push(key.id);
            let settled = match settle_order(client, key).await {
                Ok(settled) => settled,
                Err(GameplayWriteError::Retryable(_)) => Settled::Nothing,
                Err(error) => {
                    let failed = recover_order(client, key, &describe(error)).await;
                    if client.is_closed() {
                        return Err("the database connection was lost".to_string());
                    }
                    failed.unwrap_or_else(|error| {
                        tracing::error!(
                            queue = kind.table(),
                            order_id = key.id,
                            error = %describe(error),
                            "a failing order could not be recorded"
                        );
                        Settled::Nothing
                    })
                }
            };
            match settled {
                Settled::Nothing | Settled::Progress => {}
                Settled::Failed => result.failed += 1,
                Settled::Completed(completion) => {
                    match kind {
                        GameplayCompletionKind::Building => result.buildings += 1,
                        GameplayCompletionKind::Research => result.research += 1,
                        GameplayCompletionKind::Shipyard => result.ships += 1,
                    }
                    result.completions.push(completion);
                }
            }
        }
    }
    Ok(())
}

/// Apply one due order in a transaction of its own.
async fn settle_order(client: &mut Client, key: OrderKey) -> Result<Settled, GameplayWriteError> {
    let transaction = begin(client).await?;
    // This also closes the production interval at the old levels.
    let (planet, _) = materialize_planet(&transaction, key.user_id, key.planet_id, None).await?;
    if planet.on_vacation {
        // It started after the row was found.
        return Ok(Settled::Nothing);
    }
    let Some(mut order) = lock_order(&transaction, key).await? else {
        return Ok(Settled::Nothing);
    };
    if order.status != "queued" || order.due <= order.delivered {
        return Ok(Settled::Nothing);
    }
    let settled = match deliver_due_units(&transaction, &mut order).await? {
        Err(reason) => {
            fail_order(&transaction, &order, &reason, true).await?;
            Settled::Failed
        }
        Ok(_) if !order.finished => {
            transaction
                .execute(
                    "UPDATE shipyard_queue
                     SET delivered_quantity = $2::BIGINT, attempts = 0, next_attempt_at = NULL,
                         next_unit_at = start_time
                             + (end_time - start_time) * (($2::BIGINT + 1)::DOUBLE PRECISION / quantity)
                     WHERE id = $1",
                    &[&order.id, &order.delivered],
                )
                .await
                .map_err(map_write_db_error)?;
            Settled::Progress
        }
        Ok(score_delta) => {
            close_order(&transaction, &order, "completed", None, None).await?;
            notify_player(&transaction, &order, true).await?;
            start_next_order(&transaction, key.kind, order.planet_id, Some(order.id)).await?;
            Settled::Completed(GameplayCompletion {
                kind: key.kind,
                queue_id: order.id.to_string(),
                user_id: order.user_id.to_string(),
                planet_id: order.planet_id.to_string(),
                item_type: order.item,
                target_level: order.level,
                quantity: key.kind.only_units(order.quantity),
                score_delta,
            })
        }
    };
    transaction.commit().await.map_err(map_write_db_error)?;
    Ok(settled)
}

/// Put everything that is due on the planet and in the score. The caller
/// stores the new `delivered`. Returns the points gained.
async fn deliver_due_units(
    transaction: &Transaction<'_>,
    order: &mut Order,
) -> Result<Result<i64, Hopeless>, GameplayWriteError> {
    let units = order.due - order.delivered;
    let applied = match order.kind {
        GameplayCompletionKind::Building => complete_building(transaction, order).await?,
        GameplayCompletionKind::Research => complete_research(transaction, order).await?,
        GameplayCompletionKind::Shipyard => deliver_units(transaction, order, units).await?,
    };
    if let Err(reason) = applied {
        return Ok(Err(reason));
    }
    let resources = order.resources_between(order.delivered, order.due);
    order.delivered = order.due;
    change_score(transaction, order.user_id, order.kind, resources)
        .await
        .map(Ok)
}

/// Record a failed try. After the last one, end the order and return its cost.
async fn recover_order(
    client: &mut Client,
    key: OrderKey,
    reason: &str,
) -> Result<Settled, GameplayWriteError> {
    let attempts = client
        .query_opt(
            &format!(
                "UPDATE {}
                 SET attempts = attempts + 1, failure_reason = $2,
                     next_attempt_at = now() + LEAST($3::DOUBLE PRECISION * power(2, attempts),
                                                     $4::DOUBLE PRECISION)
                                             * INTERVAL '1 second'
                 WHERE id = $1 AND status = 'queued'
                 RETURNING attempts",
                key.kind.table()
            ),
            &[
                &key.id,
                &reason,
                &(RETRY_BASE_SECONDS as f64),
                &(RETRY_LIMIT_SECONDS as f64),
            ],
        )
        .await
        .map_err(map_write_db_error)?
        .map(|row| row.get::<_, i32>("attempts"));
    let Some(attempts) = attempts else {
        return Ok(Settled::Nothing);
    };
    tracing::warn!(
        queue = key.kind.table(),
        order_id = key.id,
        attempts,
        reason,
        "an order could not be completed"
    );
    if attempts < MAX_ATTEMPTS {
        return Ok(Settled::Nothing);
    }
    match give_up_order(client, key, reason, true).await {
        // The planet row cannot be changed, so the refund has to wait.
        Err(GameplayWriteError::Database(_) | GameplayWriteError::NotFound)
            if !client.is_closed() =>
        {
            give_up_order(client, key, reason, false).await
        }
        settled => settled,
    }
}

async fn give_up_order(
    client: &mut Client,
    key: OrderKey,
    reason: &str,
    refund: bool,
) -> Result<Settled, GameplayWriteError> {
    let transaction = begin(client).await?;
    if refund {
        materialize_planet(&transaction, key.user_id, key.planet_id, None).await?;
    } else {
        lock_planet_row(&transaction, key.planet_id).await?;
    }
    let order = match lock_order(&transaction, key).await? {
        Some(order) if order.status == "queued" => order,
        _ => return Ok(Settled::Nothing),
    };
    fail_order(&transaction, &order, reason, refund).await?;
    transaction.commit().await.map_err(map_write_db_error)?;
    Ok(Settled::Failed)
}

async fn fail_order(
    transaction: &Transaction<'_>,
    order: &Order,
    reason: &str,
    refund: bool,
) -> Result<(), GameplayWriteError> {
    if refund {
        add_resources(transaction, order.planet_id, order.refund()).await?;
    }
    close_order(
        transaction,
        order,
        "failed",
        Some(reason),
        order.refund_state(refund),
    )
    .await?;
    notify_player(transaction, order, false).await?;
    drop_later_levels(transaction, order, refund).await?;
    start_next_order(transaction, order.kind, order.planet_id, None).await
}

/// End the waiting orders for higher levels of a building whose level will not
/// be built, and return their cost. Without `refund` it stays owed.
async fn drop_later_levels(
    transaction: &Transaction<'_>,
    order: &Order,
    refund: bool,
) -> Result<[i64; 3], GameplayWriteError> {
    let mut returned = [0_i64; 3];
    if order.kind != GameplayCompletionKind::Building {
        return Ok(returned);
    }
    let later = transaction
        .query(
            "SELECT id FROM construction_queue
             WHERE location_type = 'planet' AND planet_id = $1 AND building_type = $2
               AND status = 'waiting' AND id > $3
             ORDER BY id",
            &[&order.planet_id, &order.item, &order.id],
        )
        .await
        .map_err(map_write_db_error)?;
    for row in later {
        let key = OrderKey {
            kind: order.kind,
            id: row.get("id"),
            planet_id: order.planet_id,
            user_id: order.user_id,
        };
        let Some(dropped) = lock_order(transaction, key).await? else {
            continue;
        };
        if refund {
            add_resources(transaction, order.planet_id, dropped.refund()).await?;
        }
        for (sum, amount) in returned.iter_mut().zip(dropped.refund()) {
            *sum = sum.saturating_add(amount);
        }
        close_order(
            transaction,
            &dropped,
            "cancelled",
            Some("the level before it was not built"),
            dropped.refund_state(refund),
        )
        .await?;
    }
    Ok(returned)
}

/// Try again to return the cost of orders that failed without a refund.
async fn pay_owed_refunds(
    client: &mut Client,
    kind: GameplayCompletionKind,
    limit: usize,
) -> DbResult<()> {
    let owed = client
        .query(
            &format!(
                "SELECT q.id, q.planet_id, p.user_id
                 FROM {} q JOIN planets p ON p.id = q.planet_id
                 WHERE q.refund_state = 'owed'
                   AND (q.next_attempt_at IS NULL OR q.next_attempt_at <= now())
                 ORDER BY q.next_attempt_at NULLS FIRST, q.id LIMIT $1",
                kind.table()
            ),
            &[&(limit as i64)],
        )
        .await
        .map_err(|error| describe_db_error(&error))?;
    for row in owed {
        let key = OrderKey {
            kind,
            id: row.get("id"),
            planet_id: row.get("planet_id"),
            user_id: row.get("user_id"),
        };
        let Err(error) = pay_owed_refund(client, key).await else {
            continue;
        };
        let postponed = client
            .execute(
                &format!(
                    "UPDATE {} SET next_attempt_at = now() + $2::DOUBLE PRECISION * INTERVAL '1 second'
                     WHERE id = $1 AND refund_state = 'owed'",
                    kind.table()
                ),
                &[&key.id, &(RETRY_LIMIT_SECONDS as f64)],
            )
            .await;
        if client.is_closed() {
            return Err("the database connection was lost".to_string());
        }
        tracing::error!(
            queue = kind.table(),
            order_id = key.id,
            error = %describe(error),
            postponed = postponed.is_ok(),
            "a refund is still owed"
        );
    }
    Ok(())
}

async fn pay_owed_refund(client: &mut Client, key: OrderKey) -> Result<(), GameplayWriteError> {
    let transaction = begin(client).await?;
    materialize_planet(&transaction, key.user_id, key.planet_id, None).await?;
    let Some(order) = lock_order(&transaction, key).await? else {
        return Ok(());
    };
    let claimed = transaction
        .execute(
            &format!(
                "UPDATE {} SET refund_state = 'paid', refunded_at = now(), next_attempt_at = NULL
                 WHERE id = $1 AND refund_state = 'owed'",
                key.kind.table()
            ),
            &[&key.id],
        )
        .await
        .map_err(map_write_db_error)?;
    if claimed == 1 {
        add_resources(&transaction, key.planet_id, order.refund()).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
    }
    Ok(())
}

async fn begin(client: &mut Client) -> Result<Transaction<'_>, GameplayWriteError> {
    let transaction = client.transaction().await.map_err(map_write_db_error)?;
    transaction
        .batch_execute(LOCK_WAIT)
        .await
        .map_err(map_write_db_error)?;
    Ok(transaction)
}

/// Lock a planet without touching its stock.
async fn lock_planet_row(
    transaction: &Transaction<'_>,
    planet_id: i32,
) -> Result<(), GameplayWriteError> {
    transaction
        .query_opt(
            "SELECT id FROM planets WHERE id = $1 FOR UPDATE",
            &[&planet_id],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}

/// Lock and read an order. The caller already holds its planet.
async fn lock_order(
    transaction: &Transaction<'_>,
    key: OrderKey,
) -> Result<Option<Order>, GameplayWriteError> {
    let [item, level, quantity, delivered] = key.kind.columns();
    let row = transaction
        .query_opt(
            &format!(
                "SELECT {item} AS item, {level} AS level, {quantity} AS quantity,
                        {delivered} AS delivered, q.status,
                        q.metal_cost, q.crystal_cost, q.deuterium_cost,
                        q.end_time <= {CLOCK} AS finished,
                        CASE WHEN q.end_time <= {CLOCK} THEN {quantity}
                             ELSE LEAST({quantity}, GREATEST({delivered}, FLOOR(
                                 {quantity} * EXTRACT(EPOCH FROM {CLOCK} - q.start_time)
                                 / NULLIF(EXTRACT(EPOCH FROM q.end_time - q.start_time), 0)
                             )::BIGINT))
                        END AS due
                 FROM {} q WHERE q.id = $1 FOR UPDATE OF q",
                key.kind.table()
            ),
            &[&key.id],
        )
        .await
        .map_err(map_write_db_error)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let paid = match key.kind {
        GameplayCompletionKind::Building => transaction
            .query_one(
                "SELECT paid FROM construction_queue WHERE id = $1",
                &[&key.id],
            )
            .await
            .map_err(map_write_db_error)?
            .get("paid"),
        GameplayCompletionKind::Research | GameplayCompletionKind::Shipyard => true,
    };
    Ok(Some({
        let (finished, due, quantity) = (
            row.get::<_, bool>("finished"),
            row.get::<_, i64>("due"),
            row.get::<_, i64>("quantity"),
        );
        Order {
            kind: key.kind,
            id: key.id,
            planet_id: key.planet_id,
            user_id: key.user_id,
            item: row.get("item"),
            level: row.get("level"),
            quantity,
            delivered: row.get("delivered"),
            due,
            // The clock moves between the two expressions.
            finished: finished || due >= quantity,
            status: row.get("status"),
            cost: order_cost(&row),
            paid,
        }
    }))
}

fn order_cost(row: &tokio_postgres::Row) -> [i64; 3] {
    [
        row.get("metal_cost"),
        row.get("crystal_cost"),
        row.get("deuterium_cost"),
    ]
}

async fn close_order(
    transaction: &Transaction<'_>,
    order: &Order,
    status: &str,
    reason: Option<&str>,
    refund_state: Option<&str>,
) -> Result<(), GameplayWriteError> {
    let delivered = match order.kind {
        GameplayCompletionKind::Shipyard => format!("delivered_quantity = {},", order.delivered),
        _ => String::new(),
    };
    let closed = transaction
        .execute(
            &format!(
                "UPDATE {}
                 SET {delivered} status = $2, completed_at = now(), failure_reason = $3,
                     refund_state = $4::TEXT, next_attempt_at = NULL,
                     refunded_at = CASE WHEN $4::TEXT = 'paid' THEN now() END
                 WHERE id = $1 AND status IN ('queued', 'waiting')",
                order.kind.table()
            ),
            &[&order.id, &status, &reason, &refund_state],
        )
        .await
        .map_err(map_write_db_error)?;
    if closed == 1 {
        Ok(())
    } else {
        Err(GameplayWriteError::StaleState)
    }
}

/// Start the oldest waiting order of a planet if none is active. After a
/// completed order it starts when that one ended, so downtime costs nothing.
/// The caller holds the planet.
pub(crate) async fn start_next_order(
    transaction: &Transaction<'_>,
    kind: GameplayCompletionKind,
    planet_id: i32,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    match kind {
        // An account runs one research at a time; none waits.
        GameplayCompletionKind::Research => Ok(()),
        GameplayCompletionKind::Building => {
            start_next_building(transaction, planet_id, completed).await
        }
        GameplayCompletionKind::Shipyard => {
            start_next_units(transaction, planet_id, completed).await
        }
    }
}

/// A building that cannot be started must not undo the order that ended before
/// it. It stays waiting and a later pass tries again.
async fn start_next_building(
    transaction: &Transaction<'_>,
    planet_id: i32,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    let run = |command: &'static str| async move {
        transaction
            .batch_execute(command)
            .await
            .map_err(map_write_db_error)
    };
    run("SAVEPOINT next_building").await?;
    let error = match pay_and_start_building(transaction, planet_id, completed).await {
        Ok(()) => return run("RELEASE SAVEPOINT next_building").await,
        Err(error @ GameplayWriteError::Retryable(_)) => return Err(error),
        Err(error) => error,
    };
    run("ROLLBACK TO SAVEPOINT next_building").await?;
    tracing::error!(planet_id, error = %describe(error), "a waiting building did not start");
    transaction
        .execute(
            "UPDATE construction_queue
             SET next_attempt_at = now() + $2::DOUBLE PRECISION * INTERVAL '1 second'
             WHERE location_type = 'planet' AND planet_id = $1 AND status = 'waiting'",
            &[&planet_id, &(START_RETRY_SECONDS as f64)],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}

/// Take the cost of the oldest waiting building and start it. One that the
/// planet cannot pay for is dropped, and the next one gets its turn.
async fn pay_and_start_building(
    transaction: &Transaction<'_>,
    planet_id: i32,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    loop {
        let next = transaction
            .query_opt(
                "SELECT q.id, q.energy_required::BIGINT AS energy_required, p.user_id
                 FROM construction_queue q JOIN planets p ON p.id = q.planet_id
                 WHERE q.location_type = 'planet' AND q.planet_id = $1
                   AND q.status = 'waiting' AND q.paused_at IS NULL
                   AND NOT EXISTS (
                         SELECT 1 FROM construction_queue active
                         WHERE active.location_type = 'planet' AND active.planet_id = $1
                           AND active.status IN ('queued', 'processing')
                       )
                 ORDER BY q.id LIMIT 1",
                &[&planet_id],
            )
            .await
            .map_err(map_write_db_error)?;
        let Some(next) = next else {
            return Ok(());
        };
        let key = OrderKey {
            kind: GameplayCompletionKind::Building,
            id: next.get("id"),
            planet_id,
            user_id: next.get("user_id"),
        };
        // The building that just ended may have changed the energy.
        let (planet, _) = materialize_planet(transaction, key.user_id, planet_id, None).await?;
        let Some(order) = lock_order(transaction, key).await? else {
            return Ok(());
        };
        if planet.on_vacation {
            return Ok(());
        }
        if !order.paid {
            let missing = missing_for(
                &planet,
                order.cost,
                next.get::<_, Option<i64>>("energy_required").unwrap_or(0),
            );
            if let Some(missing) = missing {
                drop_unpaid_building(transaction, &order, &missing).await?;
                continue;
            }
            add_resources(transaction, planet_id, order.cost.map(|cost| -cost)).await?;
        }
        return transaction
            .execute(
                &format!(
                    "UPDATE construction_queue q
                     SET status = 'queued', paid = TRUE, attempts = 0, next_attempt_at = NULL,
                         start_time = started.at,
                         end_time = started.at + (q.end_time - q.start_time)
                     FROM (SELECT COALESCE(
                              (SELECT LEAST(end_time, {CLOCK}) FROM construction_queue
                               WHERE id = $2),
                              {CLOCK}
                           ) AS at) started
                     WHERE q.id = $1"
                ),
                &[&order.id, &completed],
            )
            .await
            .map(|_| ())
            .map_err(map_write_db_error);
    }
}

/// What a planet lacks for a price, in words.
fn missing_for(planet: &LockedPlanet, cost: [i64; 3], energy: i64) -> Option<String> {
    let missing = [
        (cost[0] - planet.metal, "metal"),
        (cost[1] - planet.crystal, "crystal"),
        (cost[2] - planet.deuterium, "deuterium"),
        (energy - planet.energy, "energy"),
    ]
    .into_iter()
    .filter(|(amount, _)| *amount > 0)
    .map(|(amount, name)| format!("{amount} {name}"))
    .collect::<Vec<_>>();
    (!missing.is_empty()).then(|| missing.join(", "))
}

/// Remove a building that could not be paid, and the higher levels that wait
/// for it, and tell the player.
async fn drop_unpaid_building(
    transaction: &Transaction<'_>,
    order: &Order,
    missing: &str,
) -> Result<(), GameplayWriteError> {
    close_order(
        transaction,
        order,
        "cancelled",
        Some(&format!("missing at the start: {missing}")),
        order.refund_state(true),
    )
    .await?;
    drop_later_levels(transaction, order, true).await?;
    let message = format!(
        "{} was not started. Missing: {missing}. It and any higher levels of it were removed from the queue. Nothing was charged for it.",
        order.describe_item()
    );
    store_notice(
        transaction,
        order,
        "order_failed",
        "Construction not started",
        &message,
    )
    .await
}

async fn start_next_units(
    transaction: &Transaction<'_>,
    planet_id: i32,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    transaction
        .execute(
            &format!(
                "UPDATE shipyard_queue q
                 SET status = 'queued', start_time = started.at,
                     end_time = started.at + (q.end_time - q.start_time),
                     next_unit_at = started.at
                         + (q.end_time - q.start_time) / q.quantity::DOUBLE PRECISION
                 FROM (SELECT COALESCE(
                          (SELECT LEAST(end_time, {CLOCK}) FROM shipyard_queue WHERE id = $2),
                          {CLOCK}
                       ) AS at) started
                 WHERE q.id = (
                         SELECT id FROM shipyard_queue
                         WHERE location_type = 'planet' AND planet_id = $1 AND status = 'waiting'
                         ORDER BY id LIMIT 1
                       )
                   AND NOT EXISTS (
                         SELECT 1 FROM shipyard_queue
                         WHERE location_type = 'planet' AND planet_id = $1
                           AND status IN ('queued', 'processing')
                       )"
            ),
            &[&planet_id, &completed],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}

/// Waiting orders whose active order ended outside this module.
async fn start_stranded_orders(client: &mut Client, limit: usize) -> DbResult<()> {
    let planets = client
        .query(
            "SELECT DISTINCT q.planet_id FROM shipyard_queue q
             JOIN planets p ON p.id = q.planet_id AND NOT universe_is_held(p.universe_id)
             WHERE q.location_type = 'planet' AND q.planet_id IS NOT NULL
               AND q.status = 'waiting' AND q.paused_at IS NULL
               AND NOT EXISTS (
                     SELECT 1 FROM shipyard_queue active
                     WHERE active.location_type = 'planet' AND active.planet_id = q.planet_id
                       AND active.status IN ('queued', 'processing')
                   )
             UNION
             SELECT DISTINCT q.planet_id FROM construction_queue q
             JOIN planets p ON p.id = q.planet_id AND NOT universe_is_held(p.universe_id)
             WHERE q.location_type = 'planet' AND q.planet_id IS NOT NULL
               AND q.status = 'waiting' AND q.paused_at IS NULL
               AND (q.next_attempt_at IS NULL OR q.next_attempt_at <= now())
               AND NOT EXISTS (
                     SELECT 1 FROM construction_queue active
                     WHERE active.location_type = 'planet' AND active.planet_id = q.planet_id
                       AND active.status IN ('queued', 'processing')
                   )
             LIMIT $1",
            &[&(limit as i64)],
        )
        .await
        .map_err(|error| describe_db_error(&error))?;
    for row in planets {
        let planet_id = row.get::<_, i32>("planet_id");
        let started = async {
            let transaction = begin(client).await?;
            lock_planet_row(&transaction, planet_id).await?;
            if planet_owner_is_on_vacation(&transaction, planet_id).await? {
                return Ok(());
            }
            for kind in GameplayCompletionKind::ALL {
                start_next_order(&transaction, kind, planet_id, None).await?;
            }
            transaction.commit().await.map_err(map_write_db_error)
        }
        .await;
        if let Err(error) = started {
            if client.is_closed() {
                return Err("the database connection was lost".to_string());
            }
            tracing::error!(planet_id, error = %describe(error), "a waiting order did not start");
        }
    }
    Ok(())
}

/// The caller holds the planet, so a vacation cannot start or end meanwhile.
async fn planet_owner_is_on_vacation(
    transaction: &Transaction<'_>,
    planet_id: i32,
) -> Result<bool, GameplayWriteError> {
    transaction
        .query_one(
            "SELECT u.vacation_mode FROM planets p JOIN users u ON u.id = p.user_id
             WHERE p.id = $1",
            &[&planet_id],
        )
        .await
        .map(|row| row.get("vacation_mode"))
        .map_err(map_write_db_error)
}

/// Return resources to a planet that was just brought up to date. The refund
/// may exceed the storage capacity.
async fn add_resources(
    transaction: &Transaction<'_>,
    planet_id: i32,
    [metal, crystal, deuterium]: [i64; 3],
) -> Result<(), GameplayWriteError> {
    let updated = transaction
        .execute(
            "UPDATE planets
             SET metal = COALESCE(metal, 0) + $2,
                 crystal = COALESCE(crystal, 0) + $3,
                 deuterium = COALESCE(deuterium, 0) + $4
             WHERE id = $1",
            &[&planet_id, &metal, &crystal, &deuterium],
        )
        .await
        .map_err(map_write_db_error)?;
    if updated == 1 {
        Ok(())
    } else {
        Err(GameplayWriteError::NotFound)
    }
}

/// Tell the player that an order completed or failed.
async fn notify_player(
    transaction: &Transaction<'_>,
    order: &Order,
    completed: bool,
) -> Result<(), GameplayWriteError> {
    let what = order.describe_item();
    let (notice_type, title, message) = match (completed, order.kind) {
        (false, _) => (
            "order_failed",
            "Order failed",
            format!("{what} could not be completed. The cost of what is missing is returned."),
        ),
        (true, GameplayCompletionKind::Building) => (
            "building_complete",
            "Construction completed",
            format!("{what} is finished."),
        ),
        (true, GameplayCompletionKind::Research) => (
            "research_complete",
            "Research completed",
            format!("{what} is finished."),
        ),
        (true, GameplayCompletionKind::Shipyard) => (
            "shipyard_complete",
            "Production completed",
            format!("{what} finished."),
        ),
    };
    store_notice(transaction, order, notice_type, title, &message).await
}

/// A type the player has switched off is not stored. The notice must not decide
/// over the order, so a fault here is logged and undone without affecting the
/// rest.
///
/// This is the only place where the queues write notifications.
async fn store_notice(
    transaction: &Transaction<'_>,
    order: &Order,
    notice_type: &str,
    title: &str,
    message: &str,
) -> Result<(), GameplayWriteError> {
    let savepoint = |command: &'static str| async move {
        transaction
            .batch_execute(command)
            .await
            .map_err(map_write_db_error)
    };
    savepoint("SAVEPOINT order_notice").await?;
    let stored = notify(
        transaction,
        &NotificationInput {
            reference: Some((order.kind.table(), order.id)),
            ..NotificationInput::new(order.user_id, notice_type, title, message)
        },
    )
    .await;
    match stored {
        Ok(_) => savepoint("RELEASE SAVEPOINT order_notice").await,
        Err(error) => {
            savepoint("ROLLBACK TO SAVEPOINT order_notice").await?;
            tracing::error!(
                queue = order.kind.table(),
                order_id = order.id,
                error = %error,
                "an order notice could not be stored"
            );
            Ok(())
        }
    }
}

fn describe(error: GameplayWriteError) -> String {
    match error {
        GameplayWriteError::Database(message)
        | GameplayWriteError::Retryable(message)
        | GameplayWriteError::Conflict(message)
        | GameplayWriteError::Invalid(message) => message,
        other => format!("{other:?}"),
    }
}

/// `processing` was set by a prototype worker that had no lease. Nothing here
/// uses it; such rows must only stop blocking their queue.
async fn quarantine_stale_processing(client: &Client) -> DbResult<()> {
    let stale_after = STALE_PROCESSING_SECONDS as f64;
    for kind in GameplayCompletionKind::ALL {
        let table = kind.table();
        let quarantined = client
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
            .await;
        if let Err(error) = quarantined {
            if client.is_closed() {
                return Err(describe_db_error(&error));
            }
            tracing::error!(
                queue = table,
                error = %describe_db_error(&error),
                "stale orders could not be set aside"
            );
        }
    }
    Ok(())
}

/// Whether a planet has an open order in `kind`'s queue, optionally only for
/// one item. The caller holds the planet, so the answer stays true.
pub(crate) async fn has_open_order(
    transaction: &Transaction<'_>,
    kind: GameplayCompletionKind,
    planet_id: i32,
    item: Option<&str>,
) -> Result<bool, GameplayWriteError> {
    let [item_column, ..] = kind.columns();
    transaction
        .query_one(
            &format!(
                "SELECT EXISTS (
                     SELECT 1 FROM {} q
                     WHERE {} AND q.planet_id = $1
                       AND q.status IN ('queued', 'processing', 'waiting')
                       AND ($2::TEXT IS NULL OR {item_column} = $2)
                 ) AS open",
                kind.table(),
                kind.on_planet()
            ),
            &[&planet_id, &item],
        )
        .await
        .map(|row| row.get("open"))
        .map_err(map_write_db_error)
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

pub(crate) fn map_queue_row(row: &tokio_postgres::Row) -> GameplayQueueRow {
    GameplayQueueRow {
        id: row.get("id"),
        planet_id: row.get("planet_id"),
        item_type: row.get("item_type"),
        target_level: row.get("target_level"),
        quantity: row.get("quantity"),
        delivered: row.get("delivered"),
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
