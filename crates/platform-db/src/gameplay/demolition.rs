//! One irreversible level, settled and checked under the same locks as construction.

use game_economy::{storage_capacity, Building, Requirement, Unit};
use game_moon::mechanics::moon_fields;

use crate::cached::{Cached, Transaction};
use crate::config::load_balance_for_user;
use crate::{Database, DbResult};

use super::commands::{keep_answer, take_key, OrderCommand};
use super::defenses::check_unit_capacity;
use super::moon::moon_building_levels;
use super::score::change_score;
use super::settle::{map_planet_row, materialize_planet, planet_select_sql};
use super::site::{lock_site, Site};
use super::types::{
    map_write_db_error, parse_id, GameplayCompletionKind as Kind, GameplayWriteError as Error,
};

fn refusal(key: &str) -> Error {
    Error::Conflict(key.to_owned())
}

/// One statement for the catalogue and for the authoritative check under lock.
async fn busy(
    client: &(impl tokio_postgres::GenericClient + Sync),
    site: Site,
    user_id: i32,
) -> Result<bool, Error> {
    let research = match site {
        Site::Planet(_) => {
            "EXISTS (SELECT 1 FROM research_queue WHERE user_id = $2
            AND (planet_id = $1 OR $1 = ANY(linked_planet_ids))
            AND status IN ('queued', 'processing', 'waiting'))"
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
                "SELECT EXISTS (SELECT 1 FROM construction_queue WHERE {here}
                           AND status IN ('queued', 'processing', 'waiting'))
             OR EXISTS (SELECT 1 FROM shipyard_queue WHERE {here}
                           AND status IN ('queued', 'processing', 'waiting'))
             OR {research}
         FROM {table} WHERE id = $1 AND user_id = $2 {alive}",
                here = site.orders(),
                table = site.table()
            ),
            &[&site.id(), &user_id],
        )
        .await
        .map_err(map_write_db_error)?
        .map(|row| row.get(0))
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
        let working = busy(&**client, site, user_id)
            .await
            .map_err(|error| format!("{error:?}"))?;
        Ok((rules.building_demolition_enabled, working))
    }

    /// The remaining level. A moon route may omit the parent planet (empty
    /// string). A supplied parent must match. A command id is mandatory.
    pub async fn gameplay_demolish_building(
        &self,
        user_id: &str,
        planet_id: &str,
        moon_id: Option<&str>,
        building: &str,
        expected_level: i32,
        command_id: &str,
    ) -> Result<i32, Error> {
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
            return self
                .order_answer(Some(&command))
                .await?
                .and_then(|v| i32::try_from(v.as_i64()?).ok())
                .ok_or(error);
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
        let rules = load_balance_for_user(&*transaction, user_id)
            .await
            .map_err(|error| Error::Retryable(error.to_string()))?;
        if !rules.building_demolition_enabled {
            return Err(refusal("demolition_disabled"));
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
        if busy(&*transaction, site, user_id).await? {
            return Err(refusal("demolition_busy"));
        }
        let remaining = expected_level - 1;
        // Check the tentative state inside this transaction. A refusal rolls
        // back the level, the settlement and the command id together.
        transaction
            .execute(
                &format!("UPDATE {} SET {column} = $2 WHERE id = $1", site.table()),
                &[&site.id(), &remaining],
            )
            .await
            .map_err(map_write_db_error)?;
        let levels = match site {
            Site::Moon(id) => {
                let (_, levels) = moon_building_levels(&transaction, id).await?;
                if building == "lunar_base" {
                    let used = levels.values().copied().sum::<i32>();
                    if remaining == 0 && used > 0 {
                        return Err(refusal("demolition_dependency"));
                    }
                    if used > moon_fields(remaining, used, &rules.moon).total {
                        return Err(refusal("demolition_fields"));
                    }
                }
                levels
            }
            Site::Planet(id) => {
                check_planet(&transaction, user_id, id, building, remaining).await?
            }
        };
        for other in Building::ALL {
            if levels.get(other.key()).copied().unwrap_or_default() == 0 {
                continue;
            }
            if other.requirements().iter().any(|need| {
                matches!(need, Requirement::Building(required, level)
                    if required.key() == building && *level > remaining)
            }) {
                return Err(refusal("demolition_dependency"));
            }
        }
        // A level seeded outside the queue never earned points. A rebuilt
        // level earned its latest paid price, even if rules changed since.
        if let Some(row) = transaction
            .query_opt(
                &format!(
                    "SELECT metal_cost, crystal_cost, deuterium_cost FROM construction_queue
             WHERE {} AND status = 'completed' AND building_type = $2 AND level = $3
             ORDER BY id DESC LIMIT 1",
                    site.orders()
                ),
                &[&site.id(), &building, &expected_level],
            )
            .await
            .map_err(map_write_db_error)?
        {
            let spent = (0..3)
                .map(|i| i128::from(row.get::<_, i64>(i)))
                .sum::<i128>();
            change_score(&transaction, user_id, Kind::Building, -spent).await?;
        }
        keep_answer(&transaction, &command, remaining.into()).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(remaining)
    }
}

async fn check_planet(
    transaction: &Transaction<'_>,
    user_id: i32,
    id: i32,
    building: &str,
    remaining: i32,
) -> Result<std::collections::BTreeMap<String, i32>, Error> {
    let row = transaction
        .query_one(&format!("{} WHERE id = $1", planet_select_sql()), &[&id])
        .await
        .map_err(map_write_db_error)?;
    let planet = map_planet_row(&row);
    match building {
        "terraformer" if planet.used_fields() > planet.total_fields() => {
            return Err(refusal("demolition_fields"))
        }
        "missile_silo" => {
            check_unit_capacity(Unit::AntiBallisticMissile, 0, remaining, |unit| {
                planet.missiles.get(unit.key()).copied().unwrap_or_default()
            })
            .map_err(|_| refusal("demolition_silo"))?;
        }
        "space_dock" => {
            if transaction
                .query_opt(
                    "SELECT id FROM space_dock_wrecks WHERE planet_id = $1 AND claimed_at IS NULL
                 AND expires_at > clock_timestamp() LIMIT 1",
                    &[&id],
                )
                .await
                .map_err(map_write_db_error)?
                .is_some()
            {
                return Err(refusal("demolition_wrecks"));
            }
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
        "metal_mine"
        | "crystal_mine"
        | "deuterium_synthesizer"
        | "solar_plant"
        | "fusion_reactor" => {
            // Recompute current energy after settling previous production at the old rates.
            materialize_planet(transaction, user_id, id, None).await?;
        }
        _ => {}
    }
    Ok(planet.buildings)
}
