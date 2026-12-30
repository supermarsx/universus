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
    pub enabled: bool,
    pub active: bool,
    /// Unix time.
    pub started_at: Option<i64>,
    /// Unix time from which the player can end it.
    pub earliest_end_at: Option<i64>,
    /// Future start, or the original start while waiting for a fleet.
    pub scheduled_start_at: Option<i64>,
    pub scheduled_end_at: Option<i64>,
    /// A blocked start without a remaining date means the window was missed.
    pub schedule_blocked: bool,
    pub attack_window_minutes: i32,
    pub max_pending_minutes: i32,
    /// Unresolved attack within this universe's warning window.
    pub incoming_attack: bool,
    pub pending_reason: Option<&'static str>,
    /// Unix time at which incoming attacks stop delaying this request.
    pub pending_until: Option<i64>,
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
    Disabled,
    AlreadyActive,
    NotActive,
    InvalidSchedule,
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
        self.gameplay_start_vacation_until(user_id, None).await
    }

    pub async fn gameplay_start_vacation_until(
        &self,
        user_id: &str,
        end_at: Option<i64>,
    ) -> Result<GameplayVacationRow, GameplayVacationError> {
        self.vacation_with_sitter(user_id, end_at, None).await
    }

    pub(crate) async fn vacation_with_sitter(
        &self,
        user_id: &str,
        end_at: Option<i64>,
        sitter: Option<(i64, i32)>,
    ) -> Result<GameplayVacationRow, GameplayVacationError> {
        let user_id = parse_id(user_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayVacationError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        lock_policy(&transaction, user_id).await?;
        let state = read_state(&transaction, user_id, true).await?;
        if let Some((grant, actor)) = sitter {
            if !crate::sitting::authorize(&transaction, grant, actor, user_id, false)
                .await
                .map_err(map_write_db_error)?
            {
                return Err(GameplayVacationError::NotFound);
            }
        }
        if state.row.active {
            return Err(GameplayVacationError::AlreadyActive);
        }
        if !state.row.enabled {
            return Err(GameplayVacationError::Disabled);
        }
        state.check_schedule(None, end_at, true)?;
        let fleets = fleets_in_flight(&transaction, user_id).await?;
        if !fleets.is_empty() {
            return Err(GameplayVacationError::FleetsInFlight(fleets));
        }
        if let Some(until) = state.attack_delay() {
            if state.deadline.is_some() {
                // A repeated immediate request cannot restart the wait or
                // discard an existing automatic return.
                return Ok(state.row);
            }
            set_schedule(
                &transaction,
                user_id,
                Some(state.now),
                end_at,
                true,
                Some(until),
            )
            .await?;
        } else {
            pause_play(&transaction, user_id).await?;
            if let Some(end) = end_at {
                let state = read_state(&transaction, user_id, false).await?;
                state.check_schedule(None, Some(end), false)?;
                set_schedule(&transaction, user_id, None, Some(end), false, None).await?;
            }
        }
        let state = read_state(&transaction, user_id, false).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(state.row)
    }

    /// Replace the plan without changing current protection. Both dates absent
    /// cancels a pending start or removes the automatic end of an active stay.
    pub async fn gameplay_schedule_vacation(
        &self,
        user_id: &str,
        start_at: Option<i64>,
        end_at: Option<i64>,
    ) -> Result<GameplayVacationRow, GameplayVacationError> {
        let user_id = parse_id(user_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayVacationError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        if start_at.is_some() {
            lock_policy(&transaction, user_id).await?;
        }
        let state = read_state(&transaction, user_id, true).await?;
        if !state.row.enabled && start_at.is_some() {
            return Err(GameplayVacationError::Disabled);
        }
        state.check_schedule(start_at, end_at, false)?;
        set_schedule(&transaction, user_id, start_at, end_at, false, None).await?;
        let state = read_state(&transaction, user_id, false).await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(state.row)
    }

    /// Claim one due plan at a time. Other workers can take the next player
    /// while this one settles planets. Deferred starts do not count as changes.
    pub async fn process_due_vacations(&self, limit: i64) -> Result<u64, GameplayVacationError> {
        if limit <= 0 {
            return Ok(0);
        }
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayVacationError::Database(error.to_string()))?;
        let mut changed = 0;
        for _ in 0..limit {
            let mut transaction = client.transaction().await.map_err(map_write_db_error)?;
            let Some(due) = transaction.query_opt(
                "SELECT id FROM users
                 WHERE (vacation_scheduled_start_at IS NOT NULL OR vacation_scheduled_end_at IS NOT NULL)
                   AND COALESCE(vacation_schedule_retry_at, vacation_scheduled_start_at,
                                vacation_scheduled_end_at) <= now()
                   AND NOT is_banned AND NOT privacy_restriction_active AND NOT privacy_erasure_pending
                   AND privacy_erased_at IS NULL AND NOT COALESCE(is_locked, FALSE)
                   AND COALESCE(account_status, 'active') = 'active'
                 ORDER BY COALESCE(vacation_schedule_retry_at, vacation_scheduled_start_at,
                                   vacation_scheduled_end_at), id
                 LIMIT 1 FOR NO KEY UPDATE SKIP LOCKED", &[]
            ).await.map_err(map_write_db_error)? else { break };
            let user_id = due.get("id");
            let state = read_state(&transaction, user_id, false).await?;
            if apply_due(&mut transaction, user_id, state).await? {
                changed += 1;
            }
            transaction.commit().await.map_err(map_write_db_error)?;
        }
        Ok(changed)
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
        if state.restricted {
            return Err(GameplayVacationError::InvalidSchedule);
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
            "UPDATE users SET vacation_mode = TRUE, vacation_started_at = clock_timestamp(),
                    vacation_scheduled_start_at = NULL, vacation_scheduled_end_at = NULL,
                    vacation_schedule_blocked = FALSE, vacation_schedule_retry_at = NULL,
                    vacation_pending_until = NULL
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
            "UPDATE users SET vacation_mode = FALSE, vacation_started_at = NULL,
                    vacation_scheduled_start_at = NULL, vacation_scheduled_end_at = NULL,
                    vacation_schedule_blocked = FALSE, vacation_schedule_retry_at = NULL,
                    vacation_pending_until = NULL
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
    now: i64,
    restricted: bool,
    deadline: Option<i64>,
}

impl VacationState {
    fn attack_delay(&self) -> Option<i64> {
        let until = self
            .deadline
            .unwrap_or_else(|| self.now + i64::from(self.row.max_pending_minutes) * 60);
        (self.row.incoming_attack && until > self.now).then_some(until)
    }

    fn check_schedule(
        &self,
        start: Option<i64>,
        end: Option<i64>,
        immediate: bool,
    ) -> Result<(), GameplayVacationError> {
        // The last Unix second with a four-digit year, also safely within
        // PostgreSQL's timestamp range. Check it before doing any arithmetic.
        const LAST: i64 = 253_402_300_799;
        let invalid = GameplayVacationError::InvalidSchedule;
        if self.restricted
            || [start, end]
                .into_iter()
                .flatten()
                .any(|at| at <= self.now || at > LAST)
        {
            return Err(invalid);
        }
        if start.is_none() && end.is_none() {
            return Ok(());
        }
        let earliest = match (self.row.active, start, immediate) {
            (false, Some(at), false) => at + MIN_VACATION_SECONDS,
            (false, None, true) => self.now + MIN_VACATION_SECONDS,
            (true, None, false) => self.row.earliest_end_at.ok_or(invalid.clone())?,
            _ => return Err(invalid),
        };
        if end.is_some_and(|at| at < earliest) {
            return Err(invalid);
        }
        Ok(())
    }
}

async fn set_schedule(
    transaction: &Transaction<'_>,
    user_id: i32,
    start: Option<i64>,
    end: Option<i64>,
    blocked: bool,
    deadline: Option<i64>,
) -> Result<(), GameplayWriteError> {
    transaction
        .execute(
            "UPDATE users SET vacation_scheduled_start_at = to_timestamp($2::BIGINT),
                vacation_scheduled_end_at = to_timestamp($3::BIGINT),
                vacation_schedule_blocked = $4,
                vacation_pending_until = to_timestamp($5::BIGINT),
                vacation_schedule_retry_at = CASE WHEN $4 AND $2::BIGINT IS NOT NULL
                    THEN LEAST(clock_timestamp() + INTERVAL '15 seconds',
                        CASE WHEN to_timestamp($5::BIGINT) > clock_timestamp()
                             THEN to_timestamp($5::BIGINT) END) END
         WHERE id = $1",
            &[&user_id, &start, &end, &blocked, &deadline],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(())
}

async fn apply_due(
    transaction: &mut Transaction<'_>,
    user_id: i32,
    state: VacationState,
) -> Result<bool, GameplayVacationError> {
    let plan = state.row;
    if plan.active {
        if state.may_end && plan.scheduled_end_at.is_some_and(|end| end <= state.now) {
            // Use the effective end of protection. A suspended account may
            // have remained frozen longer than the planned return.
            resume_play(transaction, user_id, None).await?;
            return Ok(true);
        }
        return Ok(false);
    }
    let Some(start) = plan.scheduled_start_at else {
        return Ok(false);
    };
    if !plan.enabled {
        set_schedule(transaction, user_id, None, None, false, None).await?;
        return Ok(true);
    }
    let fleets = fleets_in_flight(transaction, user_id).await?;
    // Allow normal scheduler jitter for a first, unobstructed start. A fleet
    // delay or an outage must never commit a player to a later return.
    let delay = state.attack_delay();
    let grace =
        !plan.schedule_blocked && fleets.is_empty() && delay.is_none() && state.now - start <= 60;
    if !grace
        && plan
            .scheduled_end_at
            .is_some_and(|end| end <= state.now + MIN_VACATION_SECONDS)
    {
        set_schedule(transaction, user_id, None, None, true, None).await?;
        return Ok(true);
    }
    if !fleets.is_empty() || delay.is_some() {
        set_schedule(
            transaction,
            user_id,
            Some(start),
            plan.scheduled_end_at,
            true,
            // Own fleets may still be out at the deadline. Keep the cap
            // until the request is cancelled, missed or actually starts.
            state.deadline.or(delay),
        )
        .await?;
        return Ok(false);
    }
    if let Some(end) = plan.scheduled_end_at {
        // Settling a planet may wait on another transaction. Keep the player
        // lock but undo all pauses if that wait consumes the last available time.
        let attempt = transaction
            .transaction()
            .await
            .map_err(map_write_db_error)?;
        pause_play(&attempt, user_id).await?;
        let paused = read_state(&attempt, user_id, false).await?;
        let earliest = paused
            .row
            .earliest_end_at
            .ok_or(GameplayVacationError::InvalidSchedule)?;
        if end < earliest && (!grace || paused.now - start > 60) {
            attempt.rollback().await.map_err(map_write_db_error)?;
            set_schedule(transaction, user_id, None, None, true, None).await?;
        } else {
            set_schedule(
                &attempt,
                user_id,
                None,
                Some(end.max(earliest)),
                false,
                None,
            )
            .await?;
            attempt.commit().await.map_err(map_write_db_error)?;
        }
    } else {
        pause_play(transaction, user_id).await?;
    }
    Ok(true)
}

// Policy updates cancel queued starts, so take the policy locks before the
// player lock. A concurrent disable either sees this new plan or prevents it.
async fn lock_policy(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), GameplayWriteError> {
    transaction
        .query_opt(
            "SELECT u.id FROM universes u CROSS JOIN config_parameters c
         WHERE u.id=(SELECT universe_id FROM users WHERE id=$1)
           AND c.parameter_key='vacation.enabled' FOR SHARE OF c,u",
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?
        .ok_or(GameplayWriteError::NotFound)?;
    Ok(())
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
    let rules = crate::config::load_balance_for_user(&**transaction, user_id)
        .await
        .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
    // Fleet launches and resolutions lock the player too. Check status, not
    // just the clock: an overdue attack still has to resolve before protection.
    let row = transaction
        .query_opt(
            "SELECT vacation_mode,
                    (SELECT COALESCE(u.game_settings->>c.parameter_key,c.current_value)='true'
                     FROM universes u CROSS JOIN config_parameters c
                     WHERE u.id=users.universe_id AND c.parameter_key='vacation.enabled') IS TRUE AS enabled,
                    EXTRACT(EPOCH FROM vacation_pending_until)::BIGINT AS deadline,
                    $3::INTEGER > 0 AND (EXISTS (
                        SELECT 1 FROM fleets f JOIN planets p ON p.id = f.target_planet_id
                        WHERE p.user_id = $1 AND f.user_id <> $1 AND f.status = 'outbound'
                          AND (f.target_owner_id IS NULL OR f.target_owner_id = $1)
                          AND f.mission_type IN ('attack', 'acs_attack', 'acs_join', 'destroy')
                          AND f.arrives_at <= statement_timestamp() + make_interval(mins => $3)
                    ) OR EXISTS (
                        SELECT 1 FROM missile_attacks m JOIN planets p ON p.id = m.target_planet_id
                        WHERE m.defender_id = $1 AND p.user_id = $1 AND m.status = 'in_flight'
                          AND m.arrives_at <= statement_timestamp() + make_interval(mins => $3)
                    )) AS incoming_attack,
                    FLOOR(EXTRACT(EPOCH FROM clock_timestamp()))::BIGINT AS now_sec,
                    EXTRACT(EPOCH FROM vacation_scheduled_start_at)::BIGINT AS scheduled_start,
                    EXTRACT(EPOCH FROM vacation_scheduled_end_at)::BIGINT AS scheduled_end,
                    vacation_schedule_blocked,
                    (is_banned OR privacy_restriction_active OR privacy_erasure_pending
                     OR privacy_erased_at IS NOT NULL OR COALESCE(is_locked, FALSE)
                     OR COALESCE(account_status, 'active') <> 'active') AS restricted,
                    FLOOR(EXTRACT(EPOCH FROM vacation_started_at))::BIGINT AS started_at,
                    CEIL(EXTRACT(EPOCH FROM vacation_started_at) + $2::DOUBLE PRECISION)::BIGINT
                      AS earliest_end_at,
                    COALESCE(vacation_started_at + $2 * INTERVAL '1 second' <= clock_timestamp(),
                             TRUE) AS may_end
             FROM users WHERE id = $1",
            &[
                &user_id,
                &(MIN_VACATION_SECONDS as f64),
                &rules.attack_window_minutes,
            ],
        )
        .await
        .map_err(map_write_db_error)?
        .ok_or(GameplayWriteError::NotFound)?;
    let now = row.get("now_sec");
    let deadline = row.get::<_, Option<i64>>("deadline");
    let incoming_attack = row.get("incoming_attack");
    let pending_until = deadline.filter(|until| *until > now && incoming_attack);
    Ok(VacationState {
        deadline,
        row: GameplayVacationRow {
            enabled: row.get("enabled"),
            active: row.get("vacation_mode"),
            started_at: row.get("started_at"),
            earliest_end_at: row.get("earliest_end_at"),
            scheduled_start_at: row.get("scheduled_start"),
            scheduled_end_at: row.get("scheduled_end"),
            schedule_blocked: row.get("vacation_schedule_blocked"),
            attack_window_minutes: rules.attack_window_minutes,
            max_pending_minutes: rules.max_pending_minutes,
            incoming_attack,
            pending_until,
            pending_reason: pending_until.map(|_| "incoming_attack"),
        },
        may_end: row.get("may_end"),
        now,
        restricted: row.get("restricted"),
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
