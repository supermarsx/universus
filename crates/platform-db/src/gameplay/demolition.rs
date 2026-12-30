//! One irreversible level, settled and checked under the same locks as construction.

use game_economy::{storage_capacity, Building, Requirement, Unit};
use game_moon::mechanics::moon_fields;

use crate::cached::{Cached, Transaction};
use crate::config::load_balance_for_user;
use crate::{Database, DbResult};

use super::commands::{keep_answer, take_key, OrderCommand};
use super::defenses::check_unit_capacity;
use super::queue::{map_queue_insert_error, Hopeless, Order};
use super::score::change_score;
use super::settings::GameplayOrderContext;
use super::settle::materialize_planet;
use super::site::{lock_site, Site};
use super::types::{
    map_write_db_error, parse_id, GameplayCompletionKind as Kind, GameplayWriteError as Error,
};
use super::types::{GameplayPlanetRow, GameplayQueueRow};

fn refusal(key: &str) -> Error {
    Error::Conflict(key.to_owned())
}

/// A live order blocks demolition everywhere on this site, but only the
/// facility it uses is blocked for construction (BLD-010).
struct Work {
    construction: bool,
    shipyard: bool,
    laboratory: bool,
}

impl Work {
    fn any(&self) -> bool {
        self.construction || self.shipyard || self.laboratory
    }
}

pub struct GameplayBuildingControls {
    pub demolition_enabled: bool,
    pub queue_limit: i32,
    pub queue_bonus: i32,
    work: Work,
}

impl GameplayBuildingControls {
    pub fn demolition_busy(&self) -> bool {
        self.work.any()
    }

    pub fn upgrade_busy(&self, building: Building) -> bool {
        match building {
            Building::ResearchLab => self.work.laboratory,
            Building::Shipyard => self.work.shipyard,
            _ => false,
        }
    }
}

/// One statement for the catalogue and for the authoritative check under lock.
async fn activity(
    client: &(impl tokio_postgres::GenericClient + Sync),
    site: Site,
    user_id: i32,
    except: Option<i32>,
) -> Result<Work, Error> {
    let research = match site {
        Site::Planet(_) => {
            "EXISTS (SELECT 1 FROM research_queue WHERE user_id = $2
            AND ((planet_id = $1 AND status IN ('queued', 'processing', 'waiting'))
              OR ($1 = ANY(linked_planet_ids) AND status IN ('queued', 'processing'))))"
        }
        Site::Moon(_) => "FALSE",
    };
    let alive = if site.moon_id().is_some() {
        "AND destroyed_at IS NULL"
    } else {
        ""
    };
    client
        .query_opt(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM construction_queue WHERE {here} AND id IS DISTINCT FROM $3
                           AND status IN ('queued', 'processing', 'waiting'))
                 AS construction,
                 EXISTS (SELECT 1 FROM shipyard_queue WHERE {here}
                           AND status IN ('queued', 'processing', 'waiting'))
                 AS shipyard, {research} AS laboratory
         FROM {table} WHERE id = $1 AND user_id = $2 {alive}",
                here = site.orders(),
                table = site.table()
            ),
            &[&site.id(), &user_id, &except],
        )
        .await
        .map_err(map_write_db_error)?
        .map(|row| Work {
            construction: row.get("construction"),
            shipyard: row.get("shipyard"),
            laboratory: row.get("laboratory"),
        })
        .ok_or(Error::NotFound)
}

impl Database {
    /// Catalogue hints (enabled, busy). The command checks both again after
    /// locking the site, even when a client declares that it is available.
    pub async fn gameplay_demolition_state(
        &self,
        user_id: &str,
        planet_id: &str,
        moon_id: Option<&str>,
    ) -> DbResult<(bool, bool)> {
        let controls = self
            .gameplay_building_controls(user_id, planet_id, moon_id)
            .await?;
        Ok((controls.demolition_enabled, controls.demolition_busy()))
    }

    /// Demolition policy, activity, total construction capacity and included bonus.
    pub async fn gameplay_building_controls(
        &self,
        user_id: &str,
        planet_id: &str,
        moon_id: Option<&str>,
    ) -> DbResult<GameplayBuildingControls> {
        let id = |s: &str| s.parse::<i32>().map_err(|e| e.to_string());
        let user_id = id(user_id)?;
        let site = match moon_id {
            Some(moon) => Site::Moon(id(moon)?),
            None => Site::Planet(id(planet_id)?),
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rules = load_balance_for_user(&**client, user_id)
            .await
            .map_err(|error| error.to_string())?;
        let work = activity(&**client, site, user_id, None)
            .await
            .map_err(|error| format!("{error:?}"))?;
        let bonus = crate::premium_bonuses(&**client, user_id)
            .await
            .map_err(|error| error.to_string())?
            .building_queue;
        Ok(GameplayBuildingControls {
            demolition_enabled: rules.building_demolition_enabled,
            work,
            queue_limit: rules.economy.max_building_queue + bonus,
            queue_bonus: bonus,
        })
    }

    /// Reserve the building slot without changing the level or charging stock.
    /// A moon route may omit the parent planet (empty
    /// string). A supplied parent must match. A command id is mandatory.
    pub async fn gameplay_demolish_building(
        &self,
        user_id: &str,
        planet_id: &str,
        moon_id: Option<&str>,
        building: &str,
        expected_level: i32,
        command_id: &str,
    ) -> Result<GameplayQueueRow, Error> {
        let site = match moon_id {
            Some(moon) => Site::Moon(parse_id(moon)?),
            None => Site::Planet(parse_id(planet_id)?),
        };
        let column = site
            .building_column(building)
            .ok_or_else(|| Error::Invalid("Invalid building for demolition".into()))?;
        if expected_level < 1 {
            return Err(Error::Invalid("Expected level must be positive".into()));
        }
        let command = OrderCommand::new(
            user_id,
            Some(command_id),
            &[
                "demolish",
                site.noun(),
                planet_id,
                moon_id.unwrap_or_default(),
                building,
                &expected_level.to_string(),
            ],
        )?
        .ok_or_else(|| Error::Invalid("commandId is required".into()))?;
        let user_id = parse_id(user_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| Error::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        if let Err(error) = take_key(&transaction, Some(&command)).await {
            if error != Error::StaleState {
                return Err(error);
            }
            // Drop this connection before reading the committed winner, even
            // when the pool has a single slot.
            transaction.rollback().await.map_err(map_write_db_error)?;
            drop(client);
            let answer = self.order_answer(Some(&command)).await?.ok_or(error)?;
            // Instant demolitions predating the queue stored just the resulting
            // level. Never schedule another removal when such a request retries.
            if let Some(level) = answer.as_i64().and_then(|n| i32::try_from(n).ok()) {
                return Ok(GameplayQueueRow {
                    id: String::new(),
                    planet_id: planet_id.into(),
                    item_type: building.into(),
                    is_demolition: true,
                    target_level: Some(level),
                    quantity: None,
                    delivered: None,
                    next_unit_in_seconds: None,
                    finishes_in_seconds: 0,
                    status: "completed".into(),
                });
            }
            return serde_json::from_value(answer)
                .map_err(|error| Error::Database(error.to_string()));
        }
        // Keep account restrictions and vacation changes serialized with
        // this irreversible operation, before taking the site lock.
        transaction
            .query_opt(
                "SELECT id FROM users WHERE id = $1 AND NOT is_banned
             AND NOT privacy_restriction_active AND NOT privacy_erasure_pending
             AND privacy_erased_at IS NULL AND NOT COALESCE(is_locked, FALSE)
             AND COALESCE(account_status, 'active') = 'active' FOR SHARE",
                &[&user_id],
            )
            .await
            .map_err(map_write_db_error)?
            .ok_or(Error::NotFound)?;
        let stock = lock_site(&transaction, user_id, site, Some(column)).await?;
        stock.refuse_vacation()?;
        if let Site::Moon(id) = site {
            if !planet_id.is_empty() {
                transaction
                    .query_opt(
                        "SELECT id FROM moons WHERE id = $1 AND planet_id = $2",
                        &[&id, &parse_id(planet_id)?],
                    )
                    .await
                    .map_err(map_write_db_error)?
                    .ok_or(Error::NotFound)?;
            }
        }
        if stock.current_level != Some(expected_level) {
            return Err(Error::StaleState);
        }
        if matches!(site, Site::Planet(_)) {
            // Research started elsewhere may link this laboratory.
            transaction
                .query_opt(
                    "SELECT user_id FROM research WHERE user_id = $1 FOR UPDATE",
                    &[&user_id],
                )
                .await
                .map_err(map_write_db_error)?;
        }
        let context = check(&transaction, user_id, site, building, expected_level, None).await?;
        let item = Building::parse(building).map_err(|e| Error::Invalid(e.to_string()))?;
        let seconds = super::quotes::demolition_seconds(&context, item)
            .map_err(|e| Error::Invalid(e.to_string()))?;
        let (planet, moon, location) = site.order_location();
        let remaining = expected_level - 1;
        let row = transaction.query_one(
            "INSERT INTO construction_queue (planet_id, moon_id, location_type, building_type,
                    level, is_demolition, start_time, end_time, metal_cost, crystal_cost,
                    deuterium_cost, energy_required, status, paid)
             VALUES ($1, $2, $3, $4, $5, TRUE, now(), now() + $6::DOUBLE PRECISION * INTERVAL '1 second',
                     0, 0, 0, 0, 'queued', FALSE)
             RETURNING id::TEXT AS id",
            &[&planet, &moon, &location, &building, &remaining, &(seconds as f64)]
        ).await.map_err(map_queue_insert_error)?;
        let queued = GameplayQueueRow {
            id: row.get("id"),
            planet_id: context.planet.id,
            item_type: building.into(),
            target_level: Some(remaining),
            is_demolition: true,
            quantity: None,
            delivered: None,
            next_unit_in_seconds: None,
            finishes_in_seconds: seconds,
            status: "queued".into(),
        };
        let answer =
            serde_json::to_value(&queued).map_err(|error| Error::Database(error.to_string()))?;
        keep_answer(&transaction, &command, answer).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(queued)
    }
}

/// A demolition cannot rely on its initial snapshot. Stock can arrive, staff
/// can change levels, and a battle can leave new wrecks before the timer ends.
async fn check(
    transaction: &Transaction<'_>,
    user_id: i32,
    site: Site,
    building: &str,
    expected: i32,
    except: Option<i32>,
) -> Result<GameplayOrderContext, Error> {
    let rules = load_balance_for_user(&**transaction, user_id)
        .await
        .map_err(|error| Error::Retryable(error.to_string()))?;
    if !rules.building_demolition_enabled {
        return Err(refusal("demolition_disabled"));
    }
    if activity(&**transaction, site, user_id, except).await?.any() {
        return Err(refusal("demolition_busy"));
    }
    let context = match site {
        Site::Planet(id) => super::settings::read_order_context(transaction, user_id, id).await?,
        Site::Moon(id) => {
            super::moon::read_context(transaction, user_id, id)
                .await?
                .ok_or(Error::NotFound)?
                .orders
        }
    };
    let planet = &context.planet;
    if planet.buildings.get(building).copied() != Some(expected) {
        return Err(Error::StaleState);
    }
    let remaining = expected - 1;
    match site {
        Site::Moon(_) if building == "lunar_base" => {
            let used = planet.used_fields() - 1;
            if remaining == 0 && used > 0 {
                return Err(refusal("demolition_dependency"));
            }
            if used > moon_fields(remaining, used, &rules.moon).total {
                return Err(refusal("demolition_fields"));
            }
        }
        Site::Moon(_) => {}
        Site::Planet(id) => check_planet(transaction, planet, id, building, remaining).await?,
    }
    for other in Building::ALL {
        if context.building_level(*other) > 0
            && other.requirements().iter().any(|need| {
                matches!(need, Requirement::Building(required, level)
                if required.key() == building && *level > remaining)
            })
        {
            return Err(refusal("demolition_dependency"));
        }
    }
    Ok(context)
}

/// Only a successful completion changes a level or its score. A safety refusal
/// closes the order normally as failed, without retrying an unsafe operation.
pub(super) async fn complete_demolition(
    transaction: &Transaction<'_>,
    order: &Order,
) -> Result<Result<i64, Hopeless>, Error> {
    let (site, user_id, building) = (order.site, order.user_id, order.item.as_str());
    let Some(column) = site.building_column(building) else {
        return Ok(Err("unknown building".into()));
    };
    let Some(expected_level) = order
        .level
        .filter(|n| *n >= 0)
        .and_then(|n| n.checked_add(1))
    else {
        return Ok(Err("invalid demolition level".into()));
    };
    match check(
        transaction,
        user_id,
        site,
        building,
        expected_level,
        Some(order.id),
    )
    .await
    {
        Ok(_) => {}
        Err(Error::Conflict(reason)) => return Ok(Err(reason)),
        Err(Error::StaleState | Error::NotFound) => {
            return Ok(Err("building level changed".into()))
        }
        Err(error) => return Err(error),
    }
    transaction
        .execute(
            &format!("UPDATE {} SET {column} = $2 WHERE id = $1", site.table()),
            &[&site.id(), &(expected_level - 1)],
        )
        .await
        .map_err(map_write_db_error)?;
    if let Site::Planet(id) = site {
        materialize_planet(transaction, user_id, id, None).await?;
    }
    // As with staff reductions, retire the upgrade from the set of standing
    // levels used by score recounts. Keep the original costs and timestamp.
    // The demolition itself completes as a separate, zero-cost order.
    let removed = transaction
        .query_opt(
            &format!(
                "UPDATE construction_queue SET status = 'cancelled'
                 WHERE id = (
                     SELECT id FROM construction_queue
                     WHERE {} AND status = 'completed' AND NOT is_demolition
                       AND building_type = $2 AND level = $3
                     ORDER BY id DESC LIMIT 1
                 )
                 RETURNING metal_cost, crystal_cost, deuterium_cost",
                site.orders()
            ),
            &[&site.id(), &building, &expected_level],
        )
        .await
        .map_err(map_write_db_error)?;
    let Some(row) = removed else {
        // A level seeded outside the queue never earned points.
        return Ok(Ok(0));
    };
    let spent = (0..3)
        .map(|i| i128::from(row.get::<_, i64>(i)))
        .sum::<i128>();
    change_score(transaction, user_id, Kind::Building, -spent)
        .await
        .map(Ok)
}

async fn check_planet(
    transaction: &Transaction<'_>,
    planet: &GameplayPlanetRow,
    id: i32,
    building: &str,
    remaining: i32,
) -> Result<(), Error> {
    match building {
        "terraformer"
            if planet.used_fields() - 1
                > super::types::total_fields(planet.fields_base, remaining) =>
        {
            return Err(refusal("demolition_fields"))
        }
        "missile_silo" => {
            check_unit_capacity(Unit::AntiBallisticMissile, 0, remaining, |unit| {
                planet.missiles.get(unit.key()).copied().unwrap_or_default()
            })
            .map_err(|_| refusal("demolition_silo"))?;
        }
        "space_dock"
            if transaction
                .query_opt(
                    "SELECT id FROM space_dock_wrecks WHERE planet_id = $1 AND claimed_at IS NULL
                 AND expires_at > clock_timestamp() LIMIT 1",
                    &[&id],
                )
                .await
                .map_err(map_write_db_error)?
                .is_some() =>
        {
            return Err(refusal("demolition_wrecks"));
        }
        "metal_storage" | "crystal_storage" | "deuterium_tank" => {
            let (amount, fraction) = match building {
                "metal_storage" => (planet.metal, "metal_production_remainder"),
                "crystal_storage" => (planet.crystal, "crystal_production_remainder"),
                _ => (planet.deuterium, "deuterium_production_remainder"),
            };
            let capacity = storage_capacity(remaining);
            if amount > capacity
                || (amount == capacity
                    && transaction
                        .query_one(
                            &format!("SELECT {fraction} > 0 FROM planets WHERE id = $1"),
                            &[&id],
                        )
                        .await
                        .map_err(map_write_db_error)?
                        .get::<_, bool>(0))
            {
                return Err(refusal("demolition_storage"));
            }
        }
        _ => {}
    }
    Ok(())
}
