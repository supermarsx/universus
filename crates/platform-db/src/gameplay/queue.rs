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
//! An order belongs to a [`Site`], a planet or a moon. Orders of a destroyed moon
//! are closed with it and never looked at again.
//!
//! Every transaction locks the site before the queue row. That is what makes
//! completion and cancellation exclude each other.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use futures_util::stream::{self, StreamExt};
use tokio_postgres::error::SqlState;

use crate::cached::{Cached, Client, Transaction};

use super::research::complete_research;
use super::settle::LockedPlanet;
use super::shipyard::deliver_units;
use super::site::{lock_site, lock_site_row, Site};
use super::types::{
    describe_db_error, map_write_db_error, parse_id, GameplayCancelledOrder, GameplayCompletion,
    GameplayCompletionKind, GameplayDelayedOrder, GameplayFailedOrder, GameplayProcessResult,
    GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
};
use super::{buildings::complete_building, score::change_score};
use crate::{notify, Database, DbResult, NotificationInput};

const MAX_QUEUE_DURATION_SECONDS: i64 = 10 * 365 * 24 * 60 * 60;
const MAX_PROCESS_BATCH: usize = 1_000;
/// Whose orders are settled side by side. Each takes one connection.
const PLAYERS_AT_ONCE: usize = 6;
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
/// The same, but never before the moment `$2` at which the order was found due.
/// The clock of the server can step back a little in between.
const CLOCK_SINCE_FOUND: &str = "GREATEST(clock_timestamp(), $2::TIMESTAMPTZ)::TIMESTAMP";

const BUILDING_SOURCE: &str = "construction_queue q
     LEFT JOIN moons m
       ON q.location_type = 'moon' AND m.id = q.moon_id AND m.destroyed_at IS NULL
     JOIN planets p
       ON p.id = CASE q.location_type WHEN 'moon' THEN m.planet_id ELSE q.planet_id END";
const SHIPYARD_SOURCE: &str = "shipyard_queue q
     LEFT JOIN moons m
       ON q.location_type = 'moon' AND m.id = q.moon_id AND m.destroyed_at IS NULL
     JOIN planets p
       ON p.id = CASE q.location_type WHEN 'moon' THEN m.planet_id ELSE q.planet_id END";
const RESEARCH_SOURCE: &str = "research_queue q
     LEFT JOIN moons m ON FALSE
     JOIN planets p ON p.id = q.planet_id";

/// Shared by the deadline probe and the regular worker pass.
const RECOVERY: &str = "
    SELECT EXISTS (SELECT FROM construction_queue WHERE status='processing')
        OR EXISTS (SELECT FROM research_queue WHERE status='processing')
        OR EXISTS (SELECT FROM shipyard_queue WHERE status='processing') AS legacy,
           EXISTS (SELECT FROM construction_queue WHERE status='waiting' AND paused_at IS NULL)
        OR EXISTS (SELECT FROM shipyard_queue WHERE status='waiting' AND paused_at IS NULL) AS waiting,
           EXISTS (SELECT FROM construction_queue WHERE refund_state='owed')
        OR EXISTS (SELECT FROM research_queue WHERE refund_state='owed')
        OR EXISTS (SELECT FROM shipyard_queue WHERE refund_state='owed') AS owed";

/// The columns of a source that [`OrderKey::from_row`] reads.
const ORDER_KEY: &str = "q.id, p.id AS planet_id, m.id AS moon_id,
     COALESCE(m.user_id, p.user_id) AS user_id";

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

    const fn demolition(self) -> &'static str {
        match self {
            Self::Building => "q.is_demolition",
            _ => "FALSE",
        }
    }

    /// The queue as `q`, with the planet it belongs to as `p` and, for an order
    /// on a moon, that moon as `m`. Orders without a standing site drop out.
    const fn source(self) -> &'static str {
        match self {
            Self::Building => BUILDING_SOURCE,
            Self::Research => RESEARCH_SOURCE,
            Self::Shipyard => SHIPYARD_SOURCE,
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
    pub(crate) site: Site,
    /// The site itself, or the planet below the moon.
    pub(crate) planet_id: i32,
    pub(crate) user_id: i32,
    pub(crate) item: String,
    pub(crate) level: Option<i32>,
    is_demolition: bool,
    pub(crate) quantity: i64,
    pub(crate) delivered: i64,
    /// Units whose time has come, including the delivered ones.
    due: i64,
    finished: bool,
    status: String,
    cost: [i64; 3],
    /// The cost was taken from the site.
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
    site: Site,
    planet_id: i32,
    user_id: i32,
}

impl OrderKey {
    fn from_row(kind: GameplayCompletionKind, row: &tokio_postgres::Row) -> Self {
        Self {
            kind,
            id: row.get("id"),
            site: Site::from_row(row),
            planet_id: row.get("planet_id"),
            user_id: row.get("user_id"),
        }
    }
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

    /// For a statement about one moon, `$2`, of the player `$1`.
    pub(crate) async fn query_moon_queue(
        &self,
        sql: &str,
        user_id: i32,
        moon_id: i32,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(sql, &[&user_id, &moon_id])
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
        let mut result = GameplayProcessResult::default();

        self.process_queue_batch(limit, None, &mut result).await?;
        Ok(result)
    }

    /// Delay until the next eligible order across this shard, using the
    /// database clock. Overdue work and pending regular-pass housekeeping
    /// keep the worker polling, even if there is no timed order to settle.
    pub async fn gameplay_queue_deadline(&self) -> DbResult<Option<Duration>> {
        static DEADLINE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            let queues = GameplayCompletionKind::ALL.map(|kind| {
                let source = kind.source();
                let due = kind.due_at();
                // Use the same partial (due, id) indexes as settlement. Only
                // when the first row is deferred can another row overtake it,
                // and then only rows due before that retry need checking.
                let eligible = "q.status = 'queued' AND q.paused_at IS NULL
                                AND NOT universe_is_held(p.universe_id)";
                format!(
                    "(SELECT CASE WHEN head.retry > head.due THEN LEAST(head.retry, (
                         SELECT MIN(GREATEST({due}, q.next_attempt_at))
                         FROM {source} WHERE {eligible} AND {due} < head.retry
                     )) ELSE head.due::TIMESTAMPTZ END AS deadline
                     FROM (
                         SELECT {due} AS due, q.next_attempt_at AS retry
                         FROM {source} WHERE {eligible}
                         ORDER BY {due}, q.id LIMIT 1
                     ) AS head)"
                )
            });
            format!(
                "SELECT CASE WHEN legacy OR waiting OR owed THEN 0::BIGINT ELSE (
                     SELECT (EXTRACT(EPOCH FROM (MIN(deadline) - clock_timestamp())) * 1000000)::BIGINT
                     FROM ({}) AS deadlines
                 ) END FROM ({RECOVERY}) AS recovery",
                queues.join(" UNION ALL ")
            )
        });
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(DEADLINE.as_str(), &[])
            .await
            .map_err(|error| describe_db_error(&error))?;
        Ok(row
            .get::<_, Option<i64>>(0)
            .map(|micros| Duration::from_micros(micros.max(0) as u64)))
    }

    /// One policy snapshot per game-loop job. Missing settings keep the
    /// standard cadence, including during a rolling upgrade.
    pub async fn precise_queue_intervals(&self) -> DbResult<Vec<(i64, u64)>> {
        use crate::cached::Cached;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT u.id::BIGINT, COALESCE(u.game_settings->>i.parameter_key, i.current_value)
                 FROM universes u CROSS JOIN config_parameters c
                 LEFT JOIN config_parameters i ON i.parameter_key = 'gameplay.queue_interval_ms'
                   AND i.retired_at IS NULL
                 WHERE c.parameter_key = 'gameplay.precise_queue_timing'
                   AND c.retired_at IS NULL
                   AND COALESCE(u.game_settings->>c.parameter_key, c.current_value) = 'true'
                 ORDER BY u.id",
                &[],
            )
            .await
            .map_err(|error| describe_db_error(&error))?;
        Ok(rows
            .iter()
            .map(|row| {
                let ms = row
                    .get::<_, Option<&str>>(1)
                    .and_then(|value| value.parse::<u64>().ok())
                    .filter(|ms| (10..=250).contains(ms))
                    .unwrap_or(25);
                (row.get(0), ms)
            })
            .collect())
    }

    /// The extra checks only settle due orders. Recovery, refunds and
    /// quarantining still run on the standard schedule for every universe.
    pub async fn process_precise_gameplay_queues(
        &self,
        limit_per_queue: usize,
        universes: &[i64],
    ) -> DbResult<GameplayProcessResult> {
        let mut result = GameplayProcessResult::default();
        if !universes.is_empty() {
            self.process_queue_batch(
                limit_per_queue.clamp(1, MAX_PROCESS_BATCH),
                Some(universes),
                &mut result,
            )
            .await?;
        }
        Ok(result)
    }

    /// Pipeline the three indexed reads on one connection. Release it before
    /// settlement, which rechecks eligibility under each order's normal locks.
    async fn process_queue_batch(
        &self,
        limit: usize,
        universes: Option<&[i64]>,
        result: &mut GameplayProcessResult,
    ) -> DbResult<()> {
        static DUE: std::sync::LazyLock<[String; 3]> = std::sync::LazyLock::new(|| {
            GameplayCompletionKind::ALL.map(|kind| {
                format!(
                    "SELECT {ORDER_KEY}, now() AS found_at FROM {source}
                 WHERE q.status = 'queued' AND q.paused_at IS NULL AND {due_at} <= now()
                   AND (q.next_attempt_at IS NULL OR q.next_attempt_at <= now())
                   AND q.id <> ALL($2)
                   AND ($3::BIGINT[] IS NULL OR p.universe_id = ANY($3))
                   AND NOT universe_is_held(p.universe_id)
                 ORDER BY {due_at}, q.id LIMIT $1",
                    source = kind.source(),
                    due_at = kind.due_at(),
                )
            })
        });
        // A regular idle tick used to issue three UPDATEs and run recovery
        // joins even on empty queues. Probe the partial indexes alongside the
        // due reads. Never reuse a negative result on another tick.
        let mut waiting = false;
        let mut owed = false;
        let initial = {
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            let n = limit as i64;
            let handled = Vec::<i32>::new();
            let args: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[&n, &handled, &universes];
            let queries = DUE.each_ref().map(|sql| (sql.as_str(), args));
            if universes.is_some() {
                client
                    .query_together(queries)
                    .await
                    .map_err(|error| describe_db_error(&error))?
            } else {
                let [build, research, units, flags] = client
                    .query_together([queries[0], queries[1], queries[2], (RECOVERY, &[])])
                    .await
                    .map_err(|error| describe_db_error(&error))?;
                let row = &flags[0];
                if row.get("legacy") {
                    quarantine_stale_processing(&client).await?;
                }
                waiting = row.get("waiting");
                owed = row.get("owed");
                [build, research, units]
            }
        };
        // Settlement can unblock a waiting order or create a refund. Keep
        // same-pass recovery even if the earlier probe saw neither.
        let settled = initial.iter().any(|rows| !rows.is_empty());
        for ((kind, sql), rows) in GameplayCompletionKind::ALL
            .into_iter()
            .zip(DUE.iter())
            .zip(initial)
        {
            if !rows.is_empty() {
                self.process_queue(kind, limit, result, sql, rows, universes)
                    .await?;
            }
        }
        if universes.is_none() && (settled || waiting || owed) {
            let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
            if settled || waiting {
                start_stranded_orders(&mut client, limit).await?;
            }
            if settled || owed {
                for kind in GameplayCompletionKind::ALL {
                    pay_owed_refunds(&mut client, kind, limit).await?;
                }
            }
        }
        Ok(())
    }

    /// Orders of different players have nothing in common, so they are settled
    /// side by side. Those of one player keep their order.
    async fn process_queue(
        &self,
        kind: GameplayCompletionKind,
        limit: usize,
        result: &mut GameplayProcessResult,
        sql: &str,
        mut due: Vec<tokio_postgres::Row>,
        universes: Option<&[i64]>,
    ) -> DbResult<()> {
        // Finishing a unit order can start one that is itself due after downtime,
        // so look again until nothing new turns up.
        let mut handled = Vec::<i32>::new();
        while !due.is_empty() {
            let mut players = BTreeMap::<i32, Vec<(usize, OrderKey, SystemTime)>>::new();
            for (place, row) in due.iter().enumerate() {
                let key = OrderKey::from_row(kind, row);
                handled.push(key.id);
                players
                    .entry(key.user_id)
                    .or_default()
                    .push((place, key, row.get("found_at")));
            }
            let ends = stream::iter(players.into_values())
                .map(|orders| self.settle_orders_of_a_player(orders))
                .buffer_unordered(PLAYERS_AT_ONCE)
                .collect::<Vec<_>>()
                .await;
            let mut settled = ends
                .into_iter()
                .collect::<DbResult<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            settled.sort_by_key(|(place, _)| *place);
            for (_, settled) in settled {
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
            if handled.len() >= limit {
                break;
            }
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            due = client
                .query(
                    sql,
                    &[&((limit - handled.len()) as i64), &handled, &universes],
                )
                .await
                .map_err(|error| describe_db_error(&error))?;
        }
        Ok(())
    }

    async fn settle_orders_of_a_player(
        &self,
        orders: Vec<(usize, OrderKey, SystemTime)>,
    ) -> DbResult<Vec<(usize, Settled)>> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let client: &mut Client = &mut client;
        let mut ends = Vec::with_capacity(orders.len());
        for (place, key, found_at) in orders {
            let settled = match settle_order(client, key, found_at).await {
                Ok(settled) => settled,
                Err(GameplayWriteError::Retryable(reason)) => {
                    // Someone else held the site. The next pass tries again.
                    tracing::warn!(
                        queue = key.kind.table(),
                        order_id = key.id,
                        reason,
                        "a due order waits for the next pass"
                    );
                    Settled::Nothing
                }
                Err(error) => {
                    let failed = recover_order(client, key, &describe(error)).await;
                    if client.is_closed() {
                        return Err("the database connection was lost".to_string());
                    }
                    failed.unwrap_or_else(|error| {
                        tracing::error!(
                            queue = key.kind.table(),
                            order_id = key.id,
                            error = %describe(error),
                            "a failing order could not be recorded"
                        );
                        Settled::Nothing
                    })
                }
            };
            ends.push((place, settled));
        }
        Ok(ends)
    }

    /// Cancel an order and return the cost of what it has not delivered.
    ///
    /// `planet_id` limits the search to one planet. An order that belongs to
    /// someone else or to a moon is `NotFound`; one that is finished, failed or
    /// cancelled already is a `Conflict` and returns nothing.
    pub async fn gameplay_cancel_order(
        &self,
        kind: GameplayCompletionKind,
        user_id: &str,
        planet_id: Option<&str>,
        order_id: &str,
    ) -> Result<GameplayCancelledOrder, GameplayWriteError> {
        let planet_id = planet_id.map(parse_id).transpose()?;
        self.cancel_order(kind, user_id, order_id, |site| match site {
            Site::Planet(found) => planet_id.is_none_or(|expected| expected == found),
            Site::Moon(_) => false,
        })
        .await
    }

    /// As [`Self::gameplay_cancel_order`], for an order on one moon.
    pub async fn moon_cancel_order(
        &self,
        kind: GameplayCompletionKind,
        user_id: &str,
        moon_id: &str,
        order_id: &str,
    ) -> Result<GameplayCancelledOrder, GameplayWriteError> {
        let moon = Site::Moon(parse_id(moon_id)?);
        self.cancel_order(kind, user_id, order_id, |site| site == moon)
            .await
    }

    async fn cancel_order(
        &self,
        kind: GameplayCompletionKind,
        user_id: &str,
        order_id: &str,
        expected: impl Fn(Site) -> bool,
    ) -> Result<GameplayCancelledOrder, GameplayWriteError> {
        let user_id = parse_id(user_id)?;
        let id = parse_id(order_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let answer = Self::cancel_order_in(&transaction, kind, user_id, id, expected).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(answer)
    }

    pub(crate) async fn cancel_order_in(
        transaction: &Transaction<'_>,
        kind: GameplayCompletionKind,
        user_id: i32,
        id: i32,
        expected: impl Fn(Site) -> bool,
    ) -> Result<GameplayCancelledOrder, GameplayWriteError> {
        let key = transaction
            .query_opt(
                &format!(
                    "SELECT {ORDER_KEY} FROM {source}
                     WHERE q.id = $1 AND COALESCE(m.user_id, p.user_id) = $2",
                    source = kind.source()
                ),
                &[&id, &user_id],
            )
            .await
            .map_err(map_write_db_error)?
            .map(|row| OrderKey::from_row(kind, &row))
            .filter(|key| expected(key.site))
            .ok_or(GameplayWriteError::NotFound)?;
        let (site, planet_id) = (key.site, key.planet_id);

        let planet = lock_site(transaction, user_id, site, None).await?;
        planet.refuse_vacation()?;
        let mut order = lock_order(transaction, key)
            .await?
            .ok_or(GameplayWriteError::NotFound)?;
        let open = matches!(order.status.as_str(), "queued" | "waiting");
        if !open || (order.status == "queued" && order.finished) {
            return Err(GameplayWriteError::Conflict(
                "This order is already finished or cancelled".to_string(),
            ));
        }
        // Units finished by now are the player's, even if no pass has put
        // them there yet. Any that do not fit are refunded.
        if order.status == "queued" && order.due > order.delivered {
            let _ = deliver_due_units(transaction, &mut order).await?;
        }
        add_resources(transaction, site, order.refund()).await?;
        close_order(
            transaction,
            &order,
            "cancelled",
            None,
            order.refund_state(true),
        )
        .await?;
        let later = drop_later_levels(transaction, &order, true).await?;
        let refund = order.refund();
        let [metal, crystal, deuterium] =
            std::array::from_fn(|index| refund[index].saturating_add(later[index]));
        start_next_order(transaction, kind, site, None).await?;
        Ok(GameplayCancelledOrder {
            id: order.id.to_string(),
            planet_id: planet_id.to_string(),
            moon_id: site.moon_id().map(|id| id.to_string()),
            item_type: order.item,
            metal,
            crystal,
            deuterium,
            delivered: kind.only_units(order.delivered),
        })
    }

    /// The latest orders that failed, newest first, for staff.
    pub async fn gameplay_failed_orders(&self, limit: i64) -> DbResult<Vec<GameplayFailedOrder>> {
        self.failed_orders_of(None, limit).await
    }

    /// Open orders that went wrong and are tried again, for staff: the one
    /// due first comes first. `None` for all universes.
    pub async fn delayed_orders_of(
        &self,
        universes: Option<&[i64]>,
        limit: i64,
    ) -> DbResult<Vec<GameplayDelayedOrder>> {
        let limit = limit.clamp(1, 500);
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let mut delayed = Vec::new();
        for kind in GameplayCompletionKind::ALL {
            let [item, ..] = kind.columns();
            let rows = client
                .query(
                    &format!(
                        "SELECT {ORDER_KEY}, {item} AS item, q.attempts, {demolition} AS is_demolition,
                                COALESCE(q.failure_reason, 'unknown') AS reason,
                                EXTRACT(EPOCH FROM q.next_attempt_at)::BIGINT AS next_attempt_at
                         FROM {source}
                         WHERE q.status IN ('queued', 'waiting')
                           AND (q.attempts > 0 OR q.next_attempt_at IS NOT NULL)
                           AND ($2::BIGINT[] IS NULL
                                OR COALESCE(m.universe_id, p.universe_id) = ANY($2))
                         ORDER BY {due_at}, q.id LIMIT $1",
                        demolition = kind.demolition(),
                        source = kind.source(),
                        due_at = kind.due_at(),
                    ),
                    &[&limit, &universes],
                )
                .await
                .map_err(|error| describe_db_error(&error))?;
            delayed.extend(rows.iter().map(|row| {
                let key = OrderKey::from_row(kind, row);
                GameplayDelayedOrder {
                    kind,
                    is_demolition: row.get("is_demolition"),
                    id: key.id.to_string(),
                    user_id: key.user_id.to_string(),
                    planet_id: key.planet_id.to_string(),
                    moon_id: key.site.moon_id().map(|id| id.to_string()),
                    item_type: row.get("item"),
                    attempts: row.get("attempts"),
                    next_attempt_at_unix: row.get("next_attempt_at"),
                    reason: row.get("reason"),
                }
            }));
        }
        Ok(delayed)
    }

    /// The failed orders of some universes. `None` for all.
    pub async fn failed_orders_of(
        &self,
        universes: Option<&[i64]>,
        limit: i64,
    ) -> DbResult<Vec<GameplayFailedOrder>> {
        let limit = limit.clamp(1, 500);
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let mut failed = Vec::new();
        for kind in GameplayCompletionKind::ALL {
            let [item, level, quantity, delivered] = kind.columns();
            let rows = client
                .query(
                    &format!(
                        "SELECT {ORDER_KEY}, {item} AS item, {level} AS level,
                                {quantity} AS quantity, {delivered} AS delivered,
                                q.metal_cost, q.crystal_cost, q.deuterium_cost, q.status,
                                COALESCE(q.failure_reason, 'unknown') AS reason,
                                COALESCE(q.refund_state = 'paid', FALSE) AS refunded,
                                {demolition} AS is_demolition,
                                EXTRACT(EPOCH FROM q.completed_at)::DOUBLE PRECISION AS failed_at
                         FROM {source}
                         WHERE q.status = 'failed' AND (q.refund_state IS NOT NULL OR {demolition})
                           AND ($2::BIGINT[] IS NULL
                                OR COALESCE(m.universe_id, p.universe_id) = ANY($2))
                         ORDER BY q.completed_at DESC, q.id DESC LIMIT $1",
                        demolition = kind.demolition(),
                        source = kind.source()
                    ),
                    &[&limit, &universes],
                )
                .await
                .map_err(|error| describe_db_error(&error))?;
            for row in rows {
                let key = OrderKey::from_row(kind, &row);
                let order = Order {
                    kind,
                    id: key.id,
                    site: key.site,
                    planet_id: key.planet_id,
                    user_id: key.user_id,
                    item: row.get("item"),
                    level: row.get("level"),
                    quantity: row.get("quantity"),
                    delivered: row.get("delivered"),
                    due: 0,
                    finished: true,
                    status: row.get("status"),
                    cost: order_cost(&row),
                    paid: true,
                    is_demolition: row.get("is_demolition"),
                };
                let [metal, crystal, deuterium] = order.refund();
                failed.push((
                    row.get::<_, Option<f64>>("failed_at").unwrap_or_default(),
                    GameplayFailedOrder {
                        kind,
                        is_demolition: order.is_demolition,
                        id: order.id.to_string(),
                        user_id: order.user_id.to_string(),
                        planet_id: order.planet_id.to_string(),
                        moon_id: order.site.moon_id().map(|id| id.to_string()),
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

/// Apply one order that was due at `found_at` in a transaction of its own.
async fn settle_order(
    client: &mut Client,
    key: OrderKey,
    found_at: SystemTime,
) -> Result<Settled, GameplayWriteError> {
    let transaction = begin(client).await?;
    // This also closes the production interval at the old levels.
    let planet = lock_site(&transaction, key.user_id, key.site, None).await?;
    if planet.on_vacation {
        // It started after the row was found.
        return Ok(Settled::Nothing);
    }
    let Some(mut order) = lock_order_since(&transaction, key, Some(found_at)).await? else {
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
            start_next_order(&transaction, key.kind, order.site, Some(order.id)).await?;
            Settled::Completed(GameplayCompletion {
                kind: key.kind,
                is_demolition: order.is_demolition,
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

/// Put everything that is due on the site and in the score. The caller
/// stores the new `delivered`. Returns the points gained.
async fn deliver_due_units(
    transaction: &Transaction<'_>,
    order: &mut Order,
) -> Result<Result<i64, Hopeless>, GameplayWriteError> {
    let units = order.due - order.delivered;
    if order.is_demolition {
        return super::demolition::complete_demolition(transaction, order).await;
    }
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
    tracing::error!(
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
        // The row of the site cannot be changed, so the refund has to wait.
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
        lock_site(&transaction, key.user_id, key.site, None).await?;
    } else {
        lock_site_row(&transaction, key.site).await?;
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
        add_resources(transaction, order.site, order.refund()).await?;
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
    start_next_order(transaction, order.kind, order.site, None).await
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
            &format!(
                "SELECT id FROM construction_queue
                 WHERE {here} AND building_type = $2 AND status = 'waiting' AND level > $3
                 ORDER BY level",
                here = order.site.orders()
            ),
            &[&order.site.id(), &order.item, &order.level],
        )
        .await
        .map_err(map_write_db_error)?;
    for row in later {
        let key = OrderKey {
            kind: order.kind,
            id: row.get("id"),
            site: order.site,
            planet_id: order.planet_id,
            user_id: order.user_id,
        };
        let Some(dropped) = lock_order(transaction, key).await? else {
            continue;
        };
        if refund {
            add_resources(transaction, order.site, dropped.refund()).await?;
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
                "SELECT {ORDER_KEY} FROM {source}
                 WHERE q.refund_state = 'owed'
                   AND (q.next_attempt_at IS NULL OR q.next_attempt_at <= now())
                 ORDER BY q.next_attempt_at NULLS FIRST, q.id LIMIT $1",
                source = kind.source()
            ),
            &[&(limit as i64)],
        )
        .await
        .map_err(|error| describe_db_error(&error))?;
    for row in owed {
        let key = OrderKey::from_row(kind, &row);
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
    if pay_refund(&transaction, key).await?.is_some() {
        transaction.commit().await.map_err(map_write_db_error)?;
    }
    Ok(())
}

/// Returns what was paid, or `None` if nothing is owed.
async fn pay_refund(
    transaction: &Transaction<'_>,
    key: OrderKey,
) -> Result<Option<[i64; 3]>, GameplayWriteError> {
    lock_site(transaction, key.user_id, key.site, None).await?;
    let Some(order) = lock_order(transaction, key).await? else {
        return Ok(None);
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
    if claimed != 1 {
        return Ok(None);
    }
    add_resources(transaction, key.site, order.refund()).await?;
    Ok(Some(order.refund()))
}

/// Pays now what a failed order of this player is still owed.
pub(crate) async fn pay_failed_order(
    transaction: &Transaction<'_>,
    kind: GameplayCompletionKind,
    user_id: i32,
    order_id: i32,
) -> Result<Option<[i64; 3]>, GameplayWriteError> {
    let key = transaction
        .query_opt(
            &format!(
                "SELECT {ORDER_KEY} FROM {source}
                 WHERE q.id = $1 AND COALESCE(m.user_id, p.user_id) = $2",
                source = kind.source()
            ),
            &[&order_id, &user_id],
        )
        .await
        .map_err(map_write_db_error)?
        .map(|row| OrderKey::from_row(kind, &row))
        .ok_or(GameplayWriteError::NotFound)?;
    pay_refund(transaction, key).await
}

async fn begin(client: &mut Client) -> Result<Transaction<'_>, GameplayWriteError> {
    let transaction = client.transaction().await.map_err(map_write_db_error)?;
    transaction
        .batch_execute(LOCK_WAIT)
        .await
        .map_err(map_write_db_error)?;
    Ok(transaction)
}

/// Lock and read an order. The caller already holds its site.
async fn lock_order(
    transaction: &Transaction<'_>,
    key: OrderKey,
) -> Result<Option<Order>, GameplayWriteError> {
    lock_order_since(transaction, key, None).await
}

/// The same for an order that was already seen due at `found_at`.
async fn lock_order_since(
    transaction: &Transaction<'_>,
    key: OrderKey,
    found_at: Option<SystemTime>,
) -> Result<Option<Order>, GameplayWriteError> {
    let [item, level, quantity, delivered] = key.kind.columns();
    let row = transaction
        .query_opt(
            &format!(
                "SELECT {item} AS item, {level} AS level, {quantity} AS quantity,
                        {delivered} AS delivered, q.status,
                        q.metal_cost, q.crystal_cost, q.deuterium_cost,
                        q.end_time <= {CLOCK_SINCE_FOUND} AS finished,
                        CASE WHEN q.end_time <= {CLOCK_SINCE_FOUND} THEN {quantity}
                             ELSE LEAST({quantity}, GREATEST({delivered}, FLOOR(
                                 {quantity} * EXTRACT(EPOCH FROM play_elapsed(
                                     play_queue_world(to_jsonb(q)), q.start_time, {CLOCK_SINCE_FOUND}))
                                 / NULLIF(EXTRACT(EPOCH FROM play_elapsed(
                                     play_queue_world(to_jsonb(q)), q.start_time, q.end_time)), 0)
                             )::BIGINT))
                        END AS due
                 FROM {} q WHERE q.id = $1 FOR UPDATE OF q",
                key.kind.table()
            ),
            &[&key.id, &found_at],
        )
        .await
        .map_err(map_write_db_error)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let (paid, is_demolition) = match key.kind {
        GameplayCompletionKind::Building => {
            let flags = transaction
                .query_one(
                    "SELECT paid, is_demolition FROM construction_queue WHERE id = $1",
                    &[&key.id],
                )
                .await
                .map_err(map_write_db_error)?;
            (flags.get("paid"), flags.get("is_demolition"))
        }
        GameplayCompletionKind::Research | GameplayCompletionKind::Shipyard => (true, false),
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
            site: key.site,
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
            is_demolition,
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

/// End all orders of a site that is being destroyed. Nothing is returned, not
/// even a refund that is still owed. The caller holds the site.
pub(crate) async fn drop_site_orders(
    transaction: &Transaction<'_>,
    site: Site,
    reason: &str,
) -> Result<(), GameplayWriteError> {
    for kind in [
        GameplayCompletionKind::Building,
        GameplayCompletionKind::Shipyard,
    ] {
        transaction
            .execute(
                &format!(
                    "UPDATE {table} SET status = 'cancelled', completed_at = now(),
                            failure_reason = $2, next_attempt_at = NULL, paused_at = NULL
                     WHERE {here} AND status IN ('queued', 'processing', 'waiting')",
                    table = kind.table(),
                    here = site.orders()
                ),
                &[&site.id(), &reason],
            )
            .await
            .map_err(map_write_db_error)?;
        transaction
            .execute(
                &format!(
                    "UPDATE {table} SET refund_state = NULL, next_attempt_at = NULL
                     WHERE {here} AND refund_state = 'owed'",
                    table = kind.table(),
                    here = site.orders()
                ),
                &[&site.id()],
            )
            .await
            .map_err(map_write_db_error)?;
    }
    Ok(())
}

/// Start the oldest waiting order of a site if none is active. After a
/// completed order it starts when that one ended, so downtime costs nothing.
/// The caller holds the site.
pub(crate) async fn start_next_order(
    transaction: &Transaction<'_>,
    kind: GameplayCompletionKind,
    site: Site,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    match kind {
        // An account runs one research at a time; none waits.
        GameplayCompletionKind::Research => Ok(()),
        GameplayCompletionKind::Building => start_next_building(transaction, site, completed).await,
        GameplayCompletionKind::Shipyard => start_next_units(transaction, site, completed).await,
    }
}

/// A building that cannot be started must not undo the order that ended before
/// it. It stays waiting and a later pass tries again.
async fn start_next_building(
    transaction: &Transaction<'_>,
    site: Site,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    let run = |command: &'static str| async move {
        transaction
            .batch_execute(command)
            .await
            .map_err(map_write_db_error)
    };
    run("SAVEPOINT next_building").await?;
    let error = match pay_and_start_building(transaction, site, completed).await {
        Ok(()) => return run("RELEASE SAVEPOINT next_building").await,
        Err(error @ GameplayWriteError::Retryable(_)) => return Err(error),
        Err(error) => error,
    };
    run("ROLLBACK TO SAVEPOINT next_building").await?;
    let reason = describe(error);
    tracing::error!(?site, error = %reason, "a waiting building did not start");
    transaction
        .execute(
            &format!(
                "UPDATE construction_queue
                 SET next_attempt_at = now() + $2::DOUBLE PRECISION * INTERVAL '1 second',
                     failure_reason = $3
                 WHERE {here} AND status = 'waiting'",
                here = site.orders()
            ),
            &[&site.id(), &(START_RETRY_SECONDS as f64), &reason],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}

/// Take the cost of the oldest waiting building and start it. One that the
/// site cannot pay for is dropped, and the next one gets its turn.
async fn pay_and_start_building(
    transaction: &Transaction<'_>,
    site: Site,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    loop {
        let next = transaction
            .query_opt(
                &format!(
                    "SELECT {ORDER_KEY}, q.energy_required::BIGINT AS energy_required
                     FROM {BUILDING_SOURCE}
                     WHERE q.id = (
                         SELECT id FROM construction_queue
                         WHERE {here} AND status = 'waiting' AND paused_at IS NULL
                         ORDER BY ordered_at NULLS FIRST, id LIMIT 1
                       )
                       AND NOT EXISTS (
                         SELECT 1 FROM construction_queue
                         WHERE {here} AND status IN ('queued', 'processing')
                       )",
                    here = site.orders()
                ),
                &[&site.id()],
            )
            .await
            .map_err(map_write_db_error)?;
        let Some(next) = next else {
            return Ok(());
        };
        let key = OrderKey::from_row(GameplayCompletionKind::Building, &next);
        // The building that just ended may have changed the energy.
        let planet = lock_site(transaction, key.user_id, site, None).await?;
        let Some(order) = lock_order(transaction, key).await? else {
            return Ok(());
        };
        if planet.on_vacation || order.status != "waiting" {
            return Ok(());
        }
        // A waiting shipyard does not own the facility. Under the same site
        // lock used by unit admission, defer payment and activation until
        // every accepted batch has drained, including after a cancellation.
        if order.item == "shipyard"
            && has_open_order(transaction, GameplayCompletionKind::Shipyard, site, None).await?
        {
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
            add_resources(transaction, site, order.cost.map(|cost| -cost)).await?;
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

/// What a site lacks for a price.
type Missing = Vec<(i64, &'static str)>;

fn missing_for(planet: &LockedPlanet, cost: [i64; 3], energy: i64) -> Option<Missing> {
    let missing = [
        (cost[0] - planet.metal, "metal"),
        (cost[1] - planet.crystal, "crystal"),
        (cost[2] - planet.deuterium, "deuterium"),
        (energy - planet.energy, "energy"),
    ]
    .into_iter()
    .filter(|(amount, _)| *amount > 0)
    .collect::<Missing>();
    (!missing.is_empty()).then_some(missing)
}

/// Remove a building that could not be paid, and the higher levels that wait
/// for it, and tell the player.
async fn drop_unpaid_building(
    transaction: &Transaction<'_>,
    order: &Order,
    missing: &Missing,
) -> Result<(), GameplayWriteError> {
    let lacks = missing
        .iter()
        .map(|(amount, name)| (name.to_string(), (*amount).into()))
        .collect::<serde_json::Map<_, _>>();
    let missing = missing
        .iter()
        .map(|(amount, name)| format!("{amount} {name}"))
        .collect::<Vec<_>>()
        .join(", ");
    close_order(
        transaction,
        order,
        "cancelled",
        Some(&format!("missing at the start: {missing}")),
        order.refund_state(true),
    )
    .await?;
    drop_later_levels(transaction, order, true).await?;
    store_notice(
        transaction,
        order,
        "order_failed",
        serde_json::json!({ "event": "order_not_started", "missing": lacks }),
    )
    .await
}

async fn start_next_units(
    transaction: &Transaction<'_>,
    site: Site,
    completed: Option<i32>,
) -> Result<(), GameplayWriteError> {
    // When the yard drains, wake a deferred upgrade in this transaction.
    // This also covers cancellation and failure without waiting for a poll.
    let wake = transaction
        .query_one(
            &format!(
                "WITH promoted AS (
                 UPDATE shipyard_queue q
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
                         WHERE {here} AND status = 'waiting'
                         ORDER BY ordered_at NULLS FIRST, id LIMIT 1
                       )
                   AND NOT EXISTS (
                         SELECT 1 FROM shipyard_queue
                         WHERE {here} AND status IN ('queued', 'processing')
                       )
                 RETURNING id)
                 SELECT NOT EXISTS (SELECT FROM promoted)
                    AND NOT EXISTS (SELECT FROM shipyard_queue
                        WHERE {here} AND status IN ('queued', 'processing', 'waiting'))
                    AND EXISTS (SELECT FROM construction_queue
                        WHERE {here} AND status = 'waiting' AND building_type = 'shipyard')",
                here = site.orders()
            ),
            &[&site.id(), &completed],
        )
        .await
        .map_err(map_write_db_error)?
        .get::<_, bool>(0);
    if wake {
        start_next_building(transaction, site, None).await?;
    }
    Ok(())
}

/// Waiting orders whose active order ended outside this module. Planets and moons
/// are asked for apart, because each has an index of its active orders. One
/// question for both compared every order with every other.
async fn start_stranded_orders(client: &mut Client, limit: usize) -> DbResult<()> {
    let stranded = |kind: GameplayCompletionKind| {
        format!(
            "SELECT DISTINCT p.id AS planet_id, m.id AS moon_id,
                    COALESCE(m.user_id, p.user_id) AS user_id
             FROM {source}
             WHERE q.status = 'waiting' AND q.paused_at IS NULL
               AND (q.next_attempt_at IS NULL OR q.next_attempt_at <= now())
               AND NOT universe_is_held(p.universe_id)
               AND NOT EXISTS (
                     SELECT 1 FROM {table} active
                     WHERE active.location_type = 'planet' AND q.location_type = 'planet'
                       AND active.planet_id = q.planet_id
                       AND active.status IN ('queued', 'processing')
                   )
               AND NOT EXISTS (
                     SELECT 1 FROM {table} active
                     WHERE active.location_type = 'moon' AND q.location_type = 'moon'
                       AND active.moon_id = q.moon_id
                       AND active.status IN ('queued', 'processing')
                   )",
            source = kind.source(),
            table = kind.table()
        )
    };
    let sites = client
        .query(
            &format!(
                "{} UNION {} LIMIT $1",
                stranded(GameplayCompletionKind::Shipyard),
                stranded(GameplayCompletionKind::Building)
            ),
            &[&(limit as i64)],
        )
        .await
        .map_err(|error| describe_db_error(&error))?;
    for row in sites {
        let site = Site::from_row(&row);
        let started = async {
            let transaction = begin(client).await?;
            lock_site_row(&transaction, site).await?;
            if owner_is_on_vacation(&transaction, row.get("user_id")).await? {
                return Ok(());
            }
            for kind in GameplayCompletionKind::ALL {
                start_next_order(&transaction, kind, site, None).await?;
            }
            transaction.commit().await.map_err(map_write_db_error)
        }
        .await;
        if let Err(error) = started {
            if client.is_closed() {
                return Err("the database connection was lost".to_string());
            }
            tracing::error!(?site, error = %describe(error), "a waiting order did not start");
        }
    }
    Ok(())
}

/// The caller holds a site of the player, so a vacation cannot start or end
/// meanwhile.
async fn owner_is_on_vacation(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<bool, GameplayWriteError> {
    transaction
        .query_one("SELECT vacation_mode FROM users WHERE id = $1", &[&user_id])
        .await
        .map(|row| row.get("vacation_mode"))
        .map_err(map_write_db_error)
}

/// Return resources to a site that was just brought up to date. The refund
/// may exceed the storage capacity.
pub(crate) async fn add_resources(
    transaction: &Transaction<'_>,
    site: Site,
    [metal, crystal, deuterium]: [i64; 3],
) -> Result<(), GameplayWriteError> {
    let updated = transaction
        .execute(
            &format!(
                "UPDATE {site_table}
                 SET metal = COALESCE(metal, 0) + $2,
                     crystal = COALESCE(crystal, 0) + $3,
                     deuterium = COALESCE(deuterium, 0) + $4
                 WHERE id = $1",
                site_table = site.table()
            ),
            &[&site.id(), &metal, &crystal, &deuterium],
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
    let notice_type = match (completed, order.kind) {
        (false, _) => "order_failed",
        (true, GameplayCompletionKind::Building) => "building_complete",
        (true, GameplayCompletionKind::Research) => "research_complete",
        (true, GameplayCompletionKind::Shipyard) => "shipyard_complete",
    };
    let facts = serde_json::json!({ "event": notice_type });
    store_notice(transaction, order, notice_type, facts).await
}

/// What the order was and where, for a text in the player's language.
async fn notice_facts(
    transaction: &Transaction<'_>,
    order: &Order,
    mut facts: serde_json::Value,
) -> Result<serde_json::Value, tokio_postgres::Error> {
    let place = transaction
        .query_opt(
            "SELECT galaxy, system, position FROM planets WHERE id = $1",
            &[&order.planet_id],
        )
        .await?;
    facts["item"] = order.item.as_str().into();
    if order.is_demolition {
        facts["isDemolition"] = true.into();
    }
    facts["planetId"] = order.planet_id.into();
    match order.level {
        Some(level) => facts["level"] = level.into(),
        None => facts["quantity"] = order.quantity.into(),
    }
    if let Some(moon_id) = order.site.moon_id() {
        facts["moonId"] = moon_id.into();
    }
    if let Some(place) = place {
        facts["target"] = serde_json::json!({
            "kind": order.site.noun(),
            "galaxy": place.get::<_, i32>("galaxy"),
            "system": place.get::<_, i32>("system"),
            "position": place.get::<_, i32>("position"),
        });
    }
    Ok(facts)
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
    facts: serde_json::Value,
) -> Result<(), GameplayWriteError> {
    let savepoint = |command: &'static str| async move {
        transaction
            .batch_execute(command)
            .await
            .map_err(map_write_db_error)
    };
    savepoint("SAVEPOINT order_notice").await?;
    let stored = async {
        let facts = notice_facts(transaction, order, facts).await?;
        notify(
            transaction,
            &NotificationInput {
                reference: Some((order.kind.table(), order.id)),
                metadata: Some(facts),
                ..NotificationInput::of(order.user_id, notice_type)
            },
        )
        .await
    }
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

const PLANET_RESEARCH: &str = "planet_id = $1";

/// Whether a site has an open order in `kind`'s queue, optionally only for
/// one item. The caller holds the site, so the answer stays true.
pub(crate) async fn has_open_order(
    transaction: &Transaction<'_>,
    kind: GameplayCompletionKind,
    site: Site,
    item: Option<&str>,
) -> Result<bool, GameplayWriteError> {
    let [item_column, ..] = kind.columns();
    // Unit orders may use a yard until its upgrade actually starts.
    // Other facility checks and every demolition keep their existing locks.
    let active = if kind == GameplayCompletionKind::Building && item == Some("shipyard") {
        " AND (q.status <> 'waiting' OR q.is_demolition)"
    } else {
        ""
    };
    // A demolition occupies the site, even when it removes a different
    // building than the laboratory or shipyard the caller wants to use.
    let demolition = if kind == GameplayCompletionKind::Building {
        " OR q.is_demolition"
    } else {
        ""
    };
    let here = match (kind, site) {
        (GameplayCompletionKind::Research, Site::Planet(_)) => PLANET_RESEARCH,
        (GameplayCompletionKind::Research, Site::Moon(_)) => return Ok(false),
        _ => site.orders(),
    };
    transaction
        .query_one(
            &format!(
                "SELECT EXISTS (
                     SELECT 1 FROM {table} q
                     WHERE {here}
                       AND q.status IN ('queued', 'processing', 'waiting')
                       AND ($2::TEXT IS NULL OR {item_column} = $2{demolition}){active}
                 ) AS open",
                table = kind.table()
            ),
            &[&site.id(), &item],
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
    site: Site,
    input: &GameplayQueueInput,
) -> Result<(), GameplayWriteError> {
    let updated = transaction
        .execute(
            &format!(
                "UPDATE {site_table}
                 SET metal = COALESCE(metal, 0) - $2,
                     crystal = COALESCE(crystal, 0) - $3,
                     deuterium = COALESCE(deuterium, 0) - $4
                 WHERE id = $1",
                site_table = site.table()
            ),
            &[
                &site.id(),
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
        is_demolition: row.get("is_demolition"),
        quantity: row.get("quantity"),
        delivered: row.get("delivered"),
        next_unit_in_seconds: row.try_get("next_unit_in_seconds").unwrap_or(None),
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
