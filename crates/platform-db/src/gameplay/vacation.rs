//! Vacation mode (section 10 of the game rules).
//!
//! While it lasts nothing is produced or used, open orders stand still, and no
//! orders are accepted. `users.vacation_mode` is what every other module asks.
//!
//! Starting and ending lock the player first, which excludes fleet launches,
//! then the planets, which excludes orders, completions and cancellations.

use super::settle::materialize_owned_planets;
use super::site::lock_owned_moons;
use super::types::{map_write_db_error, parse_id, GameplayWriteError};
use crate::cached::{Cached, Transaction};
use crate::Database;

/// Shortest vacation (VAC-001).
pub const MIN_VACATION_SECONDS: i64 = 48 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameplayVacationRow {
    pub active: bool,
    /// Unix time.
    pub started_at: Option<i64>,
    /// Unix time from which the player can end it.
    pub earliest_end_at: Option<i64>,
}

/// A fleet that keeps its owner from starting a vacation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayBlockingFleet {
    pub fleet_id: String,
    pub mission: String,
    pub status: String,
    pub target: (i32, i32, i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameplayVacationError {
    NotFound,
    AlreadyActive,
    NotActive,
    FleetsInFlight(Vec<GameplayBlockingFleet>),
    /// The vacation cannot end before this Unix time.
    TooEarly {
        earliest_end_at: i64,
    },
    /// Someone else changed the same planets; nothing was stored.
    Retryable(String),
    Database(String),
}

impl From<GameplayWriteError> for GameplayVacationError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::NotFound => Self::NotFound,
            GameplayWriteError::Retryable(message) => Self::Retryable(message),
            GameplayWriteError::Database(message) => Self::Database(message),
            other => Self::Database(format!("{other:?}")),
        }
    }
}

/// Orders on planets and moons, for each queue.
const PAUSE_ORDERS: [&str; 3] = [
    "UPDATE construction_queue SET paused_at = clock_timestamp()::TIMESTAMP
     WHERE status IN ('queued', 'waiting') AND paused_at IS NULL
       AND (planet_id IN (SELECT id FROM planets WHERE user_id = $1)
            OR moon_id IN (SELECT id FROM moons WHERE user_id = $1))",
    "UPDATE research_queue SET paused_at = clock_timestamp()::TIMESTAMP
     WHERE status IN ('queued', 'waiting') AND paused_at IS NULL
       AND user_id = $1",
    "UPDATE shipyard_queue SET paused_at = clock_timestamp()::TIMESTAMP
     WHERE status IN ('queued', 'waiting') AND paused_at IS NULL
       AND (planet_id IN (SELECT id FROM planets WHERE user_id = $1)
            OR moon_id IN (SELECT id FROM moons WHERE user_id = $1))",
];

/// Orders go on with the time they had left (VAC-005). `$2` is the end of the
/// pause, or NULL for now.
const RESUME_ORDERS: [&str; 3] = [
    "UPDATE construction_queue
     SET start_time = start_time + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())::TIMESTAMP - paused_at),
         end_time = end_time + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())::TIMESTAMP - paused_at),
         paused_at = NULL
     WHERE paused_at IS NOT NULL
       AND (planet_id IN (SELECT id FROM planets WHERE user_id = $1)
            OR moon_id IN (SELECT id FROM moons WHERE user_id = $1))",
    "UPDATE research_queue
     SET start_time = start_time + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())::TIMESTAMP - paused_at),
         end_time = end_time + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())::TIMESTAMP - paused_at),
         paused_at = NULL
     WHERE paused_at IS NOT NULL
       AND user_id = $1",
    "UPDATE shipyard_queue
     SET start_time = start_time + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())::TIMESTAMP - paused_at),
         end_time = end_time + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())::TIMESTAMP - paused_at),
         next_unit_at = next_unit_at + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())::TIMESTAMP - paused_at),
         paused_at = NULL
     WHERE paused_at IS NOT NULL
       AND (planet_id IN (SELECT id FROM planets WHERE user_id = $1)
            OR moon_id IN (SELECT id FROM moons WHERE user_id = $1))",
];

impl Database {
    pub async fn gameplay_vacation(
        &self,
        user_id: &str,
    ) -> Result<GameplayVacationRow, GameplayVacationError> {
        let user_id = parse_id(user_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayVacationError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let state = read_state(&transaction, user_id, false).await?;
        Ok(state.row)
    }

    /// Settle all planets, pause the open orders and stop production.
    pub async fn gameplay_start_vacation(
        &self,
        user_id: &str,
    ) -> Result<GameplayVacationRow, GameplayVacationError> {
        let user_id = parse_id(user_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayVacationError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        if read_state(&transaction, user_id, true).await?.row.active {
            return Err(GameplayVacationError::AlreadyActive);
        }
        let fleets = fleets_in_flight(&transaction, user_id).await?;
        if !fleets.is_empty() {
            return Err(GameplayVacationError::FleetsInFlight(fleets));
        }
        pause_play(&transaction, user_id).await?;
        let state = read_state(&transaction, user_id, false).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(state.row)
    }

    /// End a vacation that has lasted long enough. Orders go on with the time
    /// they had left.
    pub async fn gameplay_end_vacation(
        &self,
        user_id: &str,
    ) -> Result<GameplayVacationRow, GameplayVacationError> {
        let user_id = parse_id(user_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayVacationError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let state = read_state(&transaction, user_id, true).await?;
        if !state.row.active {
            return Err(GameplayVacationError::NotActive);
        }
        if let (false, Some(earliest_end_at)) = (state.may_end, state.row.earliest_end_at) {
            return Err(GameplayVacationError::TooEarly { earliest_end_at });
        }
        resume_play(&transaction, user_id, None).await?;
        let state = read_state(&transaction, user_id, false).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(state.row)
    }
}

/// Settle all planets, pause the open orders and stop production. The caller has
/// locked the player.
pub(crate) async fn pause_play(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), GameplayWriteError> {
    materialize_owned_planets(transaction, user_id).await?;
    lock_owned_moons(transaction, user_id).await?;
    for statement in PAUSE_ORDERS {
        transaction
            .execute(statement, &[&user_id])
            .await
            .map_err(map_write_db_error)?;
    }
    transaction
        .execute(
            "UPDATE users SET vacation_mode = TRUE, vacation_started_at = clock_timestamp()
             WHERE id = $1",
            &[&user_id],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}

/// The opposite of [`pause_play`]. A pause that was over earlier, at the Unix
/// time `ended_at`, ends as of then: what was produced since is credited, and
/// orders due since are completed by the next pass of the queues.
pub(crate) async fn resume_play(
    transaction: &Transaction<'_>,
    user_id: i32,
    ended_at: Option<i64>,
) -> Result<(), GameplayWriteError> {
    // Moves the clock of every planet to now without producing anything.
    materialize_owned_planets(transaction, user_id).await?;
    lock_owned_moons(transaction, user_id).await?;
    for statement in RESUME_ORDERS {
        transaction
            .execute(statement, &[&user_id, &ended_at])
            .await
            .map_err(map_write_db_error)?;
    }
    if ended_at.is_some() {
        transaction
            .execute(
                "UPDATE planets SET last_resource_update = to_timestamp($2::BIGINT)
                 WHERE user_id = $1 AND last_resource_update > to_timestamp($2::BIGINT)",
                &[&user_id, &ended_at],
            )
            .await
            .map_err(map_write_db_error)?;
    }
    transaction
        .execute(
            "UPDATE space_dock_wrecks AS wreck
             SET expires_at = wreck.expires_at
                 + (COALESCE(to_timestamp($2::BIGINT), clock_timestamp())
                    - player.vacation_started_at)
             FROM users AS player
             WHERE player.id = $1 AND wreck.user_id = player.id
               AND wreck.claimed_at IS NULL
               AND wreck.expires_at > player.vacation_started_at",
            &[&user_id, &ended_at],
        )
        .await
        .map_err(map_write_db_error)?;
    transaction
        .execute(
            "UPDATE users SET vacation_mode = FALSE, vacation_started_at = NULL
             WHERE id = $1",
            &[&user_id],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}

struct VacationState {
    row: GameplayVacationRow,
    may_end: bool,
}

/// `lock` keeps the state until the transaction ends. The weaker lock lets
/// others insert rows that refer to the player, as orders and notices do;
/// waiting for them while they wait for a planet would be a deadlock.
async fn read_state(
    transaction: &Transaction<'_>,
    user_id: i32,
    lock: bool,
) -> Result<VacationState, GameplayWriteError> {
    if lock {
        transaction
            .query_opt(
                "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
                &[&user_id],
            )
            .await
            .map_err(map_write_db_error)?;
    }
    let row = transaction
        .query_opt(
            "SELECT vacation_mode,
                    FLOOR(EXTRACT(EPOCH FROM vacation_started_at))::BIGINT AS started_at,
                    CEIL(EXTRACT(EPOCH FROM vacation_started_at) + $2::DOUBLE PRECISION)::BIGINT
                      AS earliest_end_at,
                    COALESCE(vacation_started_at + $2 * INTERVAL '1 second' <= clock_timestamp(),
                             TRUE) AS may_end
             FROM users WHERE id = $1",
            &[&user_id, &(MIN_VACATION_SECONDS as f64)],
        )
        .await
        .map_err(map_write_db_error)?
        .ok_or(GameplayWriteError::NotFound)?;
    Ok(VacationState {
        row: GameplayVacationRow {
            active: row.get("vacation_mode"),
            started_at: row.get("started_at"),
            earliest_end_at: row.get("earliest_end_at"),
        },
        may_end: row.get("may_end"),
    })
}

/// Own fleets, whatever their mission, and own missiles. Trade deliveries are
/// fleets too.
async fn fleets_in_flight(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<Vec<GameplayBlockingFleet>, GameplayWriteError> {
    let rows = transaction
        .query(
            "SELECT id::TEXT AS id, mission_type, status,
                    target_galaxy, target_system, target_position
             FROM (SELECT id, mission_type, status, FALSE AS is_missile,
                          target_galaxy, target_system, target_position
                   FROM fleets
                   WHERE user_id = $1 AND status IN ('outbound', 'holding', 'returning')
                   UNION ALL
                   SELECT id, 'missile_attack', 'outbound', TRUE,
                          target_galaxy, target_system, target_position
                   FROM missile_attacks
                   WHERE attacker_id = $1 AND status = 'in_flight') AS moving
             ORDER BY is_missile, moving.id",
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(rows
        .iter()
        .map(|row| GameplayBlockingFleet {
            fleet_id: row.get("id"),
            mission: row.get("mission_type"),
            status: row.get("status"),
            target: (
                row.get("target_galaxy"),
                row.get("target_system"),
                row.get("target_position"),
            ),
        })
        .collect())
}
