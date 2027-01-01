//! Building queue.
//!
//! One building is under construction on a planet or moon; further orders wait and
//! start when the one before them ends. The price is taken when construction
//! starts (BLD-005); a waiting order that cannot be paid then is dropped.

use std::collections::BTreeMap;

use game_economy::{Building, Location};

use crate::cached::{Cached, Transaction};
use crate::config::load_balance_for;

use super::commands::{keep_answer, take_key, Remember};
use super::defenses::rules_display_name;
use super::moon::{moon_building_levels, moon_building_refusal};
use super::queue::{
    deduct_resources, ensure_affordable, has_open_order, map_queue_insert_error, map_queue_row,
    start_next_order, validate_queue_input, Hopeless, Order,
};
use super::settings::no_free_field;
use super::settle::{map_planet_row, planet_select_sql};
use super::site::{lock_site, Site};
use super::types::{
    building_fits, map_write_db_error, parse_id, parse_optional_id, GameplayCompletionKind,
    GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
};
use crate::{premium_bonuses, Database, DbResult};

/// Open orders of one player on planets, and on one moon. The time of a waiting
/// order includes everything before it.
pub(super) const OPEN_ORDERS: &str = "
    SELECT q.id::TEXT AS id, q.planet_id::TEXT AS planet_id,
           q.building_type AS item_type, q.level AS target_level, q.is_demolition,
           q.paid, q.metal_cost, q.crystal_cost, q.deuterium_cost,
           COALESCE(q.energy_required, 0)::BIGINT AS energy_required,
           NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
           CEIL(SUM(CASE WHEN q.status = 'waiting'
                         THEN EXTRACT(EPOCH FROM q.end_time - q.start_time)
                         ELSE GREATEST(0, EXTRACT(EPOCH FROM
                                  q.end_time - COALESCE(q.paused_at, now()::TIMESTAMP)))
                    END) OVER (PARTITION BY q.planet_id
                               ORDER BY q.status = 'waiting', q.ordered_at NULLS FIRST, q.id))::BIGINT
             AS finishes_in_seconds,
           CASE WHEN q.status = 'waiting' AND q.building_type = 'shipyard' THEN (
               SELECT CEIL(SUM(CASE WHEN u.status = 'waiting'
                    THEN EXTRACT(EPOCH FROM u.end_time - u.start_time)
                    ELSE GREATEST(0, EXTRACT(EPOCH FROM
                         u.end_time - COALESCE(u.paused_at, now()::TIMESTAMP))) END))::BIGINT
               FROM shipyard_queue u WHERE u.location_type = 'planet' AND u.planet_id = q.planet_id
                 AND u.status IN ('queued', 'processing', 'waiting')
           ) END AS yard_seconds,
           CASE WHEN q.paused_at IS NULL THEN q.status ELSE 'paused' END AS status
    FROM construction_queue q
    JOIN planets p ON p.id = q.planet_id
    WHERE p.user_id = $1 AND q.location_type = 'planet'
      AND ($2::INTEGER IS NULL OR q.planet_id = $2)
      AND q.status IN ('queued', 'processing', 'waiting')
    ORDER BY q.planet_id, q.status = 'waiting', q.ordered_at NULLS FIRST, q.id";
pub(super) const OPEN_MOON_ORDERS: &str = "
    SELECT q.id::TEXT AS id, m.planet_id::TEXT AS planet_id,
           q.building_type AS item_type, q.level AS target_level, q.is_demolition,
           q.paid, q.metal_cost, q.crystal_cost, q.deuterium_cost,
           COALESCE(q.energy_required, 0)::BIGINT AS energy_required,
           NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
           CEIL(SUM(CASE WHEN q.status = 'waiting'
                         THEN EXTRACT(EPOCH FROM q.end_time - q.start_time)
                         ELSE GREATEST(0, EXTRACT(EPOCH FROM
                                  q.end_time - COALESCE(q.paused_at, now()::TIMESTAMP)))
                    END) OVER (ORDER BY q.status = 'waiting', q.ordered_at NULLS FIRST, q.id))::BIGINT
             AS finishes_in_seconds,
           CASE WHEN q.status = 'waiting' AND q.building_type = 'shipyard' THEN (
               SELECT CEIL(SUM(CASE WHEN u.status = 'waiting'
                    THEN EXTRACT(EPOCH FROM u.end_time - u.start_time)
                    ELSE GREATEST(0, EXTRACT(EPOCH FROM
                         u.end_time - COALESCE(u.paused_at, now()::TIMESTAMP))) END))::BIGINT
               FROM shipyard_queue u WHERE u.location_type = 'moon' AND u.moon_id = q.moon_id
                 AND u.status IN ('queued', 'processing', 'waiting')
           ) END AS yard_seconds,
           CASE WHEN q.paused_at IS NULL THEN q.status ELSE 'paused' END AS status
    FROM construction_queue q
    JOIN moons m ON m.id = q.moon_id AND m.destroyed_at IS NULL
    WHERE m.user_id = $1 AND m.id = $2 AND q.location_type = 'moon'
      AND q.status IN ('queued', 'processing', 'waiting')
    ORDER BY q.status = 'waiting', q.ordered_at NULLS FIRST, q.id";

/// Only the part of yard work that outlasts preceding construction delays
/// the upgrade. Carry that delay forward once, separately from build duration.
pub(super) fn building_times(
    rows: &[tokio_postgres::Row],
) -> impl Iterator<Item = (GameplayQueueRow, i64, i64)> + '_ {
    let mut previous = 0;
    let mut finish = 0i64;
    let mut site = None;
    rows.iter().map(move |row| {
        let mut order = map_queue_row(row);
        let id = row.get::<_, &str>("planet_id");
        if site != Some(id) {
            previous = 0;
            finish = 0;
            site = Some(id);
        }
        let duration = order.finishes_in_seconds.saturating_sub(previous).max(0);
        previous = order.finishes_in_seconds;
        let yard = row.get::<_, Option<i64>>("yard_seconds").unwrap_or(0);
        finish = finish.max(yard).saturating_add(duration);
        order.finishes_in_seconds = finish;
        (order, duration, yard)
    })
}

impl Database {
    pub async fn gameplay_construction_queue_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(OPEN_ORDERS, &[&user_id, &None::<i32>])
            .await
            .map_err(|error| error.to_string())?;
        Ok(building_times(&rows).map(|(order, _, _)| order).collect())
    }

    /// Open building orders of one moon of the player.
    pub async fn moon_construction_queue(
        &self,
        user_id: &str,
        moon_id: &str,
    ) -> DbResult<Vec<GameplayQueueRow>> {
        let (Some(user_id), Some(moon_id)) =
            (parse_optional_id(user_id), parse_optional_id(moon_id))
        else {
            return Ok(Vec::new());
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(OPEN_MOON_ORDERS, &[&user_id, &moon_id])
            .await
            .map_err(|e| e.to_string())?;
        Ok(building_times(&rows).map(|(order, _, _)| order).collect())
    }

    pub async fn gameplay_enqueue_building(
        &self,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        let site = Site::Planet(parse_id(&input.planet_id)?);
        self.enqueue_building(input, site, None).await
    }

    /// Order a building on a moon. The planet of `input` is not looked at.
    pub async fn moon_enqueue_building(
        &self,
        moon_id: &str,
        input: &GameplayQueueInput,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        let site = Site::Moon(parse_id(moon_id)?);
        self.enqueue_building(input, site, None).await
    }

    pub(super) async fn enqueue_building(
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
        let queued = Self::enqueue_building_in(&transaction, input, site, remember).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(queued)
    }

    pub(crate) async fn enqueue_building_in(
        transaction: &Transaction<'_>,
        input: &GameplayQueueInput,
        site: Site,
        remember: Remember<'_>,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        validate_queue_input(input)?;
        let user_id = parse_id(&input.user_id)?;
        let column = site.building_column(&input.item_type).ok_or_else(|| {
            GameplayWriteError::Invalid(format!(
                "unknown building type for a {}: {}",
                site.noun(),
                input.item_type
            ))
        })?;
        let target_level = input.target_level.ok_or_else(|| {
            GameplayWriteError::Invalid("building target level is required".to_string())
        })?;
        if input.quantity.is_some() {
            return Err(GameplayWriteError::Invalid(
                "building queue cannot include quantity".to_string(),
            ));
        }

        take_key(transaction, remember.map(|(command, _)| command)).await?;
        let stock = lock_site(transaction, user_id, site, Some(column)).await?;
        stock.refuse_vacation()?;
        let open = transaction
            .query(
                &format!(
                    "SELECT building_type, level, is_demolition FROM construction_queue
                     WHERE {here} AND status IN ('queued', 'processing', 'waiting')",
                    here = site.orders()
                ),
                &[&site.id()],
            )
            .await
            .map_err(map_write_db_error)?;
        if open
            .iter()
            .any(|order| order.get::<_, bool>("is_demolition"))
        {
            return Err(GameplayWriteError::Conflict("demolition_busy".into()));
        }
        // The same order sent twice, not a further level.
        if open.iter().any(|order| {
            order.get::<_, String>("building_type") == input.item_type
                && order.get::<_, i32>("level") >= target_level
        }) {
            return Err(GameplayWriteError::QueueBusy);
        }
        // The Commander of the premium shop (PRM-004).
        let more = premium_bonuses(&**transaction, user_id)
            .await
            .map_err(map_write_db_error)?
            .building_queue;
        let limit = stock.economy.max_building_queue + more;
        if open.len() as i64 >= i64::from(limit) {
            return Err(GameplayWriteError::Conflict(format!(
                "The building queue of a {} holds at most {limit} orders",
                site.noun()
            )));
        }
        // A facility in use cannot be rebuilt (BLD-010).
        let user = match input.item_type.as_str() {
            "shipyard" => Some((GameplayCompletionKind::Shipyard, "has unit orders")),
            "research_lab" => Some((GameplayCompletionKind::Research, "is in use")),
            _ => None,
        };
        if let Some((kind, reason)) = user {
            let in_use = has_open_order(transaction, kind, site, None).await?
                || match (kind, site) {
                    (GameplayCompletionKind::Research, Site::Planet(planet_id)) => {
                        laboratory_is_linked(transaction, user_id, planet_id).await?
                    }
                    _ => false,
                };
            if in_use {
                return Err(GameplayWriteError::Conflict(format!(
                    "The {} cannot be upgraded while it {reason}",
                    rules_display_name(&input.item_type).to_lowercase()
                )));
            }
        }
        let current_level = stock.current_level.ok_or_else(|| {
            GameplayWriteError::Database("building level was not selected".to_string())
        })?;
        let open_levels = open_building_levels(transaction, site).await?;
        let queued = open_levels.get(&input.item_type).copied().unwrap_or(0);
        if current_level.checked_add(queued + 1) != Some(target_level) {
            return Err(GameplayWriteError::StaleState);
        }
        if let Some(reason) = no_room_for(transaction, site, &open_levels, &input.item_type).await?
        {
            return Err(GameplayWriteError::Conflict(reason));
        }
        let starts_now = open.is_empty();
        if starts_now {
            ensure_affordable(&stock, input)?;
            deduct_resources(transaction, site, input).await?;
        }

        let duration = input.duration_seconds as f64;
        let status = if starts_now { "queued" } else { "waiting" };
        let (planet_id, moon_id, location) = site.order_location();
        let id = transaction
            .query_one(
                "INSERT INTO construction_queue
                    (planet_id, building_type, level, start_time, end_time, metal_cost,
                     crystal_cost, deuterium_cost, energy_required, status, paid,
                     moon_id, location_type)
                 VALUES ($1, $2, $3, now(),
                         now() + ($8::DOUBLE PRECISION * INTERVAL '1 second'),
                         $4, $5, $6, $7, $9, $10, $11, $12)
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
                    &moon_id,
                    &location,
                ],
            )
            .await
            .map_err(map_queue_insert_error)?
            .get::<_, String>("id");
        // Orders can wait behind one that ended outside this module.
        start_next_order(transaction, GameplayCompletionKind::Building, site, None).await?;
        let queued = match site {
            Site::Planet(id) => transaction.query(OPEN_ORDERS, &[&user_id, &id]).await,
            Site::Moon(moon_id) => {
                transaction
                    .query(OPEN_MOON_ORDERS, &[&user_id, &moon_id])
                    .await
            }
        };
        let rows = queued.map_err(map_write_db_error)?;
        let queued = building_times(&rows)
            .map(|(order, _, _)| order)
            .find(|order| order.id == id)
            // It was next in the queue and could not be paid.
            .ok_or(GameplayWriteError::InsufficientResources)?;
        if let Some((command, answer)) = remember {
            keep_answer(transaction, command, answer(queued.clone())).await?;
        }
        Ok(queued)
    }
}

/// Quote and enqueue under the caller's existing transaction and site lock.
/// The staff command supplies a requested level, never prices or durations.
pub(crate) async fn queue_next_level(
    transaction: &Transaction<'_>,
    user_id: i32,
    site: Site,
    building: Building,
    level: i32,
) -> Result<GameplayQueueRow, GameplayWriteError> {
    if site.building_column(building.key()).is_none() {
        return Err(GameplayWriteError::Invalid("building".into()));
    }
    let context = match site {
        Site::Planet(id) => super::settings::read_order_context(transaction, user_id, id).await?,
        Site::Moon(id) => {
            lock_site(transaction, user_id, site, None)
                .await?
                .refuse_vacation()?;
            let context = super::moon::read_context(transaction, user_id, id)
                .await?
                .ok_or(GameplayWriteError::NotFound)?;
            if let Some(reason) = context.building_refusal(building) {
                return Err(GameplayWriteError::Conflict(reason.to_string()));
            }
            context.orders
        }
    };
    let input = super::quotes::building_quote(&user_id.to_string(), &context, building)
        .map_err(|error| GameplayWriteError::Conflict(error.to_string()))?;
    if input.target_level != Some(level) {
        return Err(GameplayWriteError::StaleState);
    }
    Database::enqueue_building_in(transaction, &input, site, None).await
}

/// Why one more level of `building` does not fit on the locked site, if so.
pub(crate) async fn no_room_for(
    transaction: &Transaction<'_>,
    site: Site,
    open_levels: &BTreeMap<String, i32>,
    building: &str,
) -> Result<Option<String>, GameplayWriteError> {
    let planet_id = match site {
        Site::Planet(planet_id) => planet_id,
        Site::Moon(moon_id) => {
            let (universe_id, levels) = moon_building_levels(transaction, moon_id).await?;
            let rules = load_balance_for(&**transaction, Some(universe_id))
                .await
                .map_err(|error| GameplayWriteError::Database(error.to_string()))?
                .moon;
            return Ok(
                moon_building_refusal(building, &levels, open_levels, &rules)
                    .map(|refusal| refusal.to_string()),
            );
        }
    };
    let row = transaction
        .query_one(
            &format!("{} WHERE id = $1", planet_select_sql()),
            &[&planet_id],
        )
        .await
        .map_err(map_write_db_error)?;
    let state = map_planet_row(&row);
    let (used, total) = (state.used_fields(), state.total_fields());
    Ok((!building_fits(used, total, open_levels, building)).then(|| no_free_field(total)))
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

/// Number of open orders for each building of a site.
pub(crate) async fn open_building_levels(
    transaction: &Transaction<'_>,
    site: Site,
) -> Result<BTreeMap<String, i32>, GameplayWriteError> {
    let rows = transaction
        .query(
            &format!(
                "SELECT building_type, COUNT(*)::INTEGER AS levels FROM construction_queue
                 WHERE {here} AND NOT is_demolition AND status IN ('queued', 'processing', 'waiting')
                 GROUP BY building_type",
                here = site.orders()
            ),
            &[&site.id()],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(rows
        .iter()
        .map(|row| (row.get("building_type"), row.get("levels")))
        .collect())
}

/// Raise the building's level. The site is locked and up to date.
pub(crate) async fn complete_building(
    transaction: &Transaction<'_>,
    order: &Order,
) -> Result<Result<(), Hopeless>, GameplayWriteError> {
    let Some(level) = order.level.filter(|level| *level > 0) else {
        return Ok(Err("the level must be at least 1".to_string()));
    };
    let Some(column) = order.site.building_column(&order.item) else {
        return Ok(Err(format!("unknown building: {}", order.item)));
    };
    let table = order.site.table();
    transaction
        .execute(
            &format!(
                "UPDATE {table} SET {column} = GREATEST(COALESCE({column}, 0), $2)
                 WHERE id = $1"
            ),
            &[&order.site.id(), &level],
        )
        .await
        .map(|_| Ok(()))
        .map_err(map_write_db_error)
}

/// What the finished buildings of a site cost, which is what they gave to the
/// score. A level that was never ordered gave nothing. After demolition only
/// the latest completion of each level still standing counts towards a loss.
pub(crate) async fn spent_on_buildings(
    transaction: &Transaction<'_>,
    site: Site,
) -> Result<i128, GameplayWriteError> {
    let columns = Building::ALL
        .iter()
        .filter_map(|building| {
            let column = building.column(site.location())?;
            Some(format!("WHEN '{}' THEN s.{column}", building.key()))
        })
        .collect::<Vec<_>>()
        .join(" ");
    let row = transaction
        .query_one(
            &format!(
                "SELECT COALESCE(SUM(metal_cost), 0)::BIGINT AS metal,
                        COALESCE(SUM(crystal_cost), 0)::BIGINT AS crystal,
                        COALESCE(SUM(deuterium_cost), 0)::BIGINT AS deuterium
                 FROM (SELECT DISTINCT ON (building_type, level)
                              metal_cost, crystal_cost, deuterium_cost
                       FROM construction_queue
                       WHERE {here} AND status = 'completed' AND NOT is_demolition
                         AND level <= (SELECT CASE building_type {columns} END
                                       FROM {table} s WHERE s.id = $1)
                       ORDER BY building_type, level, id DESC) standing",
                table = site.table(),
                here = site.orders()
            ),
            &[&site.id()],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(["metal", "crystal", "deuterium"]
        .into_iter()
        .map(|resource| i128::from(row.get::<_, i64>(resource)))
        .sum())
}

/// Name and `planets` column of every building that can stand on a planet.
pub fn building_columns() -> Vec<(&'static str, &'static str)> {
    Building::ALL
        .iter()
        .filter_map(|building| Some((building.key(), building.column(Location::Planet)?)))
        .collect()
}
