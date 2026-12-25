//! Research levels and queue.

use game_economy::Technology;

use crate::cached::{Cached, Transaction};

use super::commands::{keep_answer, take_key, Remember};
use super::queue::{
    deduct_resources, ensure_affordable, has_open_order, map_queue_insert_error, map_queue_row,
    validate_queue_input, Hopeless, Order,
};
use super::settings::required_laboratory;
use super::settle::lock_planet;
use super::site::Site;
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
                    q.research_type AS item_type, q.level AS target_level, FALSE AS is_demolition,
                    NULL::BIGINT AS quantity, NULL::BIGINT AS delivered,
                    GREATEST(0, CEIL(EXTRACT(EPOCH FROM
                        q.end_time - COALESCE(q.paused_at, now()::TIMESTAMP))))::BIGINT
                      AS finishes_in_seconds,
                    CASE WHEN q.paused_at IS NULL THEN q.status ELSE 'paused' END AS status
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
        self.enqueue_research(input, None).await
    }

    pub(super) async fn enqueue_research(
        &self,
        input: &GameplayQueueInput,
        remember: Remember<'_>,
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
        take_key(&transaction, remember.map(|(command, _)| command)).await?;
        let planet = lock_planet(&transaction, user_id, planet_id, None).await?;
        planet.refuse_vacation()?;
        let technology = Technology::parse(&input.item_type)
            .map_err(|error| GameplayWriteError::Invalid(error.to_string()))?;
        let research_row = transaction
            .query_opt(
                &format!(
                    "SELECT COALESCE(r.{column}, 0) AS current_level,
                            COALESCE(r.intergalactic_research_network, 0) AS network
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
            Site::Planet(planet_id),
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
        // The laboratories that take part cannot be upgraded meanwhile. The
        // locked research row keeps an upgrade from starting at this moment.
        let others = other_laboratories(&transaction, user_id, planet_id).await?;
        let linked = network_laboratories(technology, research_row.get("network"), &others)
            .map(|laboratory| laboratory.planet_id)
            .collect::<Vec<_>>();
        ensure_affordable(&planet, input)?;
        deduct_resources(&transaction, Site::Planet(planet_id), input).await?;

        let duration = input.duration_seconds as f64;
        let row = transaction
            .query_one(
                "INSERT INTO research_queue
                    (user_id, planet_id, research_type, level, end_time,
                     metal_cost, crystal_cost, deuterium_cost, energy_required, status,
                     linked_planet_ids)
                 VALUES ($1, $2, $3, $4,
                         now() + ($9::DOUBLE PRECISION * INTERVAL '1 second'),
                         $5, $6, $7, $8, 'queued', $10)
                 RETURNING id::TEXT AS id, planet_id::TEXT AS planet_id,
                           research_type AS item_type, level AS target_level, FALSE AS is_demolition,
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
                    &linked,
                ],
            )
            .await
            .map_err(map_queue_insert_error)?;
        let queued = map_queue_row(&row);
        if let Some((command, answer)) = remember {
            keep_answer(&transaction, command, answer(queued.clone())).await?;
        }
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(queued)
    }
}

/// Bring the player's other planets up to date. A planet that cannot be updated
/// must not hold up the research, so its fault is logged and undone.
async fn settle_other_planets(
    transaction: &Transaction<'_>,
    order: &Order,
) -> Result<(), GameplayWriteError> {
    let planets = transaction
        .query(
            "SELECT id FROM planets WHERE user_id = $1 AND id <> $2 ORDER BY id",
            &[&order.user_id, &order.planet_id],
        )
        .await
        .map_err(map_write_db_error)?;
    for row in planets {
        let planet_id = row.get::<_, i32>("id");
        transaction
            .batch_execute("SAVEPOINT other_planet")
            .await
            .map_err(map_write_db_error)?;
        let settled = lock_planet(transaction, order.user_id, planet_id, None).await;
        let end = match &settled {
            Ok(_) => "RELEASE SAVEPOINT other_planet",
            Err(GameplayWriteError::Database(error)) => {
                tracing::error!(planet_id, error, "a planet could not be brought up to date");
                "ROLLBACK TO SAVEPOINT other_planet"
            }
            // Someone else holds the planet: the next pass tries again.
            Err(error) => return Err(error.clone()),
        };
        transaction
            .batch_execute(end)
            .await
            .map_err(map_write_db_error)?;
    }
    Ok(())
}

/// A research laboratory on another planet of the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Laboratory {
    pub planet_id: i32,
    pub level: i32,
}

/// Laboratories on the player's other planets, highest first. One that is
/// being upgraded cannot take part in research.
pub(crate) async fn other_laboratories(
    transaction: &Transaction<'_>,
    user_id: i32,
    planet_id: i32,
) -> Result<Vec<Laboratory>, GameplayWriteError> {
    let rows = transaction
        .query(
            "SELECT p.id, p.research_lab FROM planets p
             WHERE p.user_id = $1 AND p.id <> $2 AND p.research_lab > 0
               AND NOT EXISTS (
                   SELECT 1 FROM construction_queue q
                   WHERE q.planet_id = p.id AND (q.building_type = 'research_lab' OR q.is_demolition)
                     AND q.status IN ('queued', 'processing', 'waiting')
               )
             ORDER BY p.research_lab DESC, p.id",
            &[&user_id, &planet_id],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(rows
        .iter()
        .map(|row| Laboratory {
            planet_id: row.get("id"),
            level: row.get("research_lab"),
        })
        .collect())
}

/// Those of `others` that a research network of this level adds (RES-005):
/// one for each level, if it could research the technology itself.
pub(crate) fn network_laboratories(
    technology: Technology,
    network_level: i32,
    others: &[Laboratory],
) -> impl Iterator<Item = Laboratory> + '_ {
    let required = required_laboratory(technology);
    others
        .iter()
        .copied()
        .filter(move |laboratory| laboratory.level >= required)
        .take(usize::try_from(network_level).unwrap_or(0))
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
    if column == Technology::EnergyTechnology.column() {
        // Fusion reactors everywhere used the old level until now.
        settle_other_planets(transaction, order).await?;
    }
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

pub(crate) fn research_select_sql() -> String {
    let levels = research_columns()
        .into_iter()
        .map(|(name, column)| format!("COALESCE({column}, 0) AS {name}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("SELECT user_id::TEXT AS user_id, {levels} FROM research WHERE user_id = $1")
}

pub(crate) fn map_research_row(row: &tokio_postgres::Row) -> GameplayResearchRow {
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
    fn the_network_adds_the_best_laboratories_that_qualify() {
        let others =
            [(4, 9), (2, 7), (3, 3)].map(|(planet_id, level)| Laboratory { planet_id, level });
        let levels = |technology, network| {
            network_laboratories(technology, network, &others)
                .map(|laboratory| laboratory.level)
                .collect::<Vec<_>>()
        };
        assert!(levels(Technology::EnergyTechnology, 0).is_empty());
        assert_eq!(levels(Technology::EnergyTechnology, 1), [9]);
        assert_eq!(levels(Technology::EnergyTechnology, 9), [9, 7, 3]);
        assert_eq!(levels(Technology::HyperspaceTechnology, 9), [9, 7]);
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
