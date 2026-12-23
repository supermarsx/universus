//! Bounded attempts at a mission phase (FLT-018).
//!
//! A phase that keeps failing waits longer after each failure and stays out of
//! the due list meanwhile. When its attempts are used up, a fleet on its way
//! out turns round with the ships and cargo it has: the failed attempts were
//! rolled back, so nothing was spent or handed over. A fleet on its way home
//! has nowhere else to go; it is never dropped and is tried again every hour.

use std::time::Duration;

use game_fleet::FleetMissionType;
use tokio_postgres::types::Json;

use super::acs::in_group;
use super::notices::{
    append_fleet_event, notify_player, tell_attack_is_over, Notice, NoticeSubject,
};
use super::types::{db_error_text, FleetMissionClaim, FleetProcessResult};
use crate::cached::{Cached, Transaction};
use crate::{Database, DbResult};

/// Attempts at one phase before the fleet is sent home.
pub(crate) const MAX_FLEET_ATTEMPTS: i32 = 5;
const FIRST_PAUSE_SECONDS: i64 = 30;
const LONGEST_PAUSE_SECONDS: i64 = 3_600;
const LOST_ATTEMPT: &str = "lease ran out before the attempt ended";
const MAX_STAFF_DETAIL_CHARS: usize = 500;

/// Whether a recorded failure was the last one allowed.
pub(crate) struct GaveUp(pub(crate) bool);

/// 30 s, 1, 2, 4 minutes and so on, up to an hour.
fn pause_seconds(failed_attempts: i32) -> i64 {
    let doublings = u32::try_from(failed_attempts.saturating_sub(1).clamp(0, 16)).unwrap_or(0);
    (FIRST_PAUSE_SECONDS << doublings).min(LONGEST_PAUSE_SECONDS)
}

impl Database {
    /// Commit that work on a claimed phase starts now, with a full lease. A
    /// claim deep in a batch may have waited past its lease; it is still good
    /// unless another worker took the fleet. Returns false in that case, and if
    /// something else has to happen at this place first (FLT-027).
    pub async fn begin_fleet_attempt(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
        lease_seconds: i64,
    ) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "UPDATE fleets
                 SET resolution_started_at = clock_timestamp(),
                     resolution_expires_at = clock_timestamp() +
                                             ($7::BIGINT * INTERVAL '1 second')
                 WHERE id = $1 AND universe_id = $2 AND status = $3
                   AND phase_generation = $4 AND claim_attempt = $5
                   AND resolution_owner = $6
                   AND NOT fleet_has_to_wait(fleets)",
                &[
                    &claim.fleet_id,
                    &claim.universe_id,
                    &claim.phase,
                    &claim.generation,
                    &claim.claim_attempt,
                    &worker_id,
                    &lease_seconds,
                ],
            )
            .await
            .map(|updated| updated == 1)
            .map_err(db_error_text)
    }

    /// How long until the phase of a claimed fleet is due. `None` if the claim is
    /// no longer the current one.
    pub(crate) async fn claimed_fleet_due_in(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
    ) -> DbResult<Option<Duration>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                "SELECT GREATEST(0, EXTRACT(EPOCH FROM phase_due_at - clock_timestamp()))::FLOAT8
                        AS seconds
                 FROM fleets
                 WHERE id = $1 AND status = $2 AND phase_generation = $3
                   AND claim_attempt = $4 AND resolution_owner = $5",
                &[
                    &claim.fleet_id,
                    &claim.phase,
                    &claim.generation,
                    &claim.claim_attempt,
                    &worker_id,
                ],
            )
            .await
            .map(|row| row.map(|row| Duration::from_secs_f64(row.get("seconds"))))
            .map_err(db_error_text)
    }

    /// End a claim without a failure: whoever comes next may take the fleet as
    /// soon as it is due.
    pub(crate) async fn give_back_fleet(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
    ) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "UPDATE fleets
                 SET resolution_owner = NULL, resolution_expires_at = NULL,
                     resolution_started_at = NULL
                 WHERE id = $1 AND status = $2 AND phase_generation = $3
                   AND claim_attempt = $4 AND resolution_owner = $5",
                &[
                    &claim.fleet_id,
                    &claim.phase,
                    &claim.generation,
                    &claim.claim_attempt,
                    &worker_id,
                ],
            )
            .await
            .map(|_| ())
            .map_err(db_error_text)
    }

    /// Record a failed attempt, if the claim is still the current one.
    pub(crate) async fn fail_fleet_attempt(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
        error: &str,
    ) -> DbResult<GaveUp> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client.transaction().await.map_err(db_error_text)?;
        let current = transaction
            .query_opt(
                "SELECT id FROM fleets
                 WHERE id = $1 AND universe_id = $2 AND status = $3
                   AND phase_generation = $4 AND claim_attempt = $5
                   AND resolution_owner = $6
                 FOR UPDATE",
                &[
                    &claim.fleet_id,
                    &claim.universe_id,
                    &claim.phase,
                    &claim.generation,
                    &claim.claim_attempt,
                    &worker_id,
                ],
            )
            .await
            .map_err(db_error_text)?;
        let gave_up = match current {
            Some(_) => record_failure(&transaction, claim.fleet_id, error).await?,
            None => GaveUp(false),
        };
        transaction.commit().await.map_err(db_error_text)?;
        Ok(gave_up)
    }

    /// Count attempts whose worker vanished: begun, lease over, never ended.
    /// Without this a battle that kills its worker would be retried for ever.
    /// Returns the fleets that lost one.
    pub(crate) async fn count_lost_fleet_attempts(
        &self,
        limit: usize,
        result: &mut FleetProcessResult,
    ) -> DbResult<Vec<i32>> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let mut last_id = 0_i32;
        let mut counted = Vec::new();
        for _ in 0..limit {
            let transaction = client.transaction().await.map_err(db_error_text)?;
            // A row still locked by a live worker is skipped.
            let lost = transaction
                .query_opt(
                    "SELECT id FROM fleets
                     WHERE id > $1 AND resolution_started_at IS NOT NULL
                       AND resolution_expires_at <= clock_timestamp()
                       AND status IN ('outbound', 'holding', 'returning')
                     ORDER BY id LIMIT 1
                     FOR UPDATE SKIP LOCKED",
                    &[&last_id],
                )
                .await
                .map_err(db_error_text)?;
            let Some(lost) = lost else {
                break;
            };
            last_id = lost.get("id");
            counted.push(last_id);
            result.failed += 1;
            result
                .errors
                .push(format!("fleet {last_id}: {LOST_ATTEMPT}"));
            // One fleet whose failure cannot be recorded must not stop the
            // others. Its transaction rolls back and it stays claimable.
            if let Ok(GaveUp(gave_up)) = record_failure(&transaction, last_id, LOST_ATTEMPT).await {
                transaction.commit().await.map_err(db_error_text)?;
                result.gave_up += usize::from(gave_up);
            }
        }
        Ok(counted)
    }
}

/// The caller holds the row lock on the fleet.
async fn record_failure(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    error: &str,
) -> DbResult<GaveUp> {
    let row = transaction
        .query_one(
            "UPDATE fleets
             SET failed_attempts = failed_attempts + 1,
                 resolution_owner = NULL, resolution_expires_at = NULL,
                 resolution_started_at = NULL
             WHERE id = $1
             RETURNING universe_id, user_id, mission_type, status, phase_generation,
                       claim_attempt, failed_attempts",
            &[&fleet_id],
        )
        .await
        .map_err(db_error_text)?;
    let universe_id = row.get::<_, i64>("universe_id");
    let user_id = row.get::<_, i32>("user_id");
    let mission_type = row.get::<_, String>("mission_type");
    let phase = row.get::<_, String>("status");
    let generation = row.get::<_, i32>("phase_generation");
    let attempts = row.get::<_, i32>("failed_attempts");
    let reason_code = failure_reason_code(error);
    append_fleet_event(
        transaction,
        universe_id,
        fleet_id,
        &format!(
            "resolution_failed:{generation}:{}",
            row.get::<_, i64>("claim_attempt")
        ),
        "resolution_failed",
        generation,
        None,
        serde_json::json!({"reasonCode": reason_code, "attempt": attempts}),
    )
    .await
    .map_err(|error| error.to_string())?;

    let returning = phase == "returning";
    // Half of a trade must not come back while the other half is delivered. Such
    // a fleet keeps its cargo and tries again every hour.
    let agreed = mission_type
        .parse::<FleetMissionType>()
        .is_ok_and(|mission| !mission.is_player_order());
    let last = attempts >= MAX_FLEET_ATTEMPTS;
    if last && !returning && !agreed {
        turn_back(
            transaction,
            fleet_id,
            universe_id,
            user_id,
            &mission_type,
            generation,
            reason_code,
        )
        .await?;
    } else if attempts > 1 || error != LOST_ATTEMPT {
        // Whoever stops a worker takes up to a dozen fleets from it. They are not
        // to blame, and a pause would let others land before them (FLT-027).
        transaction
            .execute(
                "UPDATE fleets
                 SET retry_at = clock_timestamp() + ($2::BIGINT * INTERVAL '1 second')
                 WHERE id = $1",
                &[&fleet_id, &pause_seconds(attempts)],
            )
            .await
            .map_err(db_error_text)?;
    }
    // Staff hear once per phase, not on every later try.
    let gave_up = attempts == MAX_FLEET_ATTEMPTS;
    if gave_up {
        let detail = error
            .chars()
            .take(MAX_STAFF_DETAIL_CHARS)
            .collect::<String>();
        transaction
            .execute(
                "INSERT INTO admin_notifications
                    (notification_type, priority, title, message, data)
                 VALUES ('fleet_resolution_failed', 'high', $1, $2, $3)",
                &[
                    &format!("Fleet {fleet_id} could not be resolved"),
                    &if returning {
                        "The fleet cannot land. It is kept and tried again every hour."
                    } else if agreed {
                        "The delivery cannot be completed. The fleet keeps its cargo and tries again every hour."
                    } else {
                        "The fleet was sent home with its ships and cargo."
                    },
                    &Json(serde_json::json!({
                        "fleetId": fleet_id,
                        "universeId": universe_id,
                        "userId": user_id,
                        "mission": mission_type,
                        "phase": phase,
                        "attempts": attempts,
                        "reasonCode": reason_code,
                        "detail": detail
                    })),
                ],
            )
            .await
            .map_err(db_error_text)?;
    }
    Ok(GaveUp(gave_up))
}

/// Send an unresolved fleet home. It keeps the planned return time; a one-way
/// mission has none and flies the same distance back from now.
pub(crate) async fn turn_back(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    universe_id: i64,
    user_id: i32,
    mission_type: &str,
    generation: i32,
    reason_code: &str,
) -> DbResult<()> {
    let result = serde_json::json!({
        "mission": mission_type,
        "outcome": "returned_unresolved",
        "reasonCode": reason_code
    });
    transaction
        .execute(
            "UPDATE fleets AS fleet
             SET status = 'returning',
                 arrival_resolved_at = COALESCE(fleet.arrival_resolved_at, clock_timestamp()),
                 hold_resolved_at = CASE WHEN fleet.status = 'holding' THEN clock_timestamp()
                                         ELSE fleet.hold_resolved_at END,
                 returns_at = home.lands_at, phase_due_at = home.lands_at,
                 return_time = home.lands_at AT TIME ZONE 'UTC',
                 phase_generation = fleet.phase_generation + 1,
                 result = $2
             FROM (SELECT id, CASE
                       WHEN returns_at > arrives_at THEN GREATEST(returns_at, clock_timestamp())
                       ELSE clock_timestamp()
                            + make_interval(secs => duration_seconds::DOUBLE PRECISION)
                   END AS lands_at
                   FROM fleets WHERE id = $1) AS home
             WHERE fleet.id = home.id",
            &[&fleet_id, &Json(&result)],
        )
        .await
        .map_err(db_error_text)?;
    append_fleet_event(
        transaction,
        universe_id,
        fleet_id,
        &format!("returned_unresolved:{generation}"),
        "returned_unresolved",
        generation,
        None,
        result,
    )
    .await
    .map_err(|error| error.to_string())?;
    if !in_group(transaction, fleet_id).await? {
        tell_attack_is_over(transaction, fleet_id).await?;
    }
    notify_player(
        transaction,
        Notice {
            user_id,
            kind: "fleet_arrived",
            title: "Mission not completed",
            message: "Your fleet could not complete its mission and is returning with its cargo.",
            priority: 3,
            subject: NoticeSubject::Fleet(fleet_id),
            metadata: serde_json::json!({
                "event": "mission_not_completed",
                "mission": mission_type
            }),
        },
    )
    .await
    .map_err(|error| error.to_string())
}

/// Coarse reason for the player's timeline. Staff get the real error.
fn failure_reason_code(error: &str) -> &'static str {
    if error.contains("resource accrual") {
        "target_accrual_failed"
    } else if error.contains("lease") || error.contains("exact-once") {
        "lease_lost"
    } else if error.contains("database error") {
        "resolution_failed"
    } else if error.contains("target") || error.contains("location") {
        "target_unavailable"
    } else if error.contains("seed") || error.contains("persisted") {
        "persisted_contract_invalid"
    } else {
        "resolution_failed"
    }
}

#[cfg(test)]
mod tests {
    use super::pause_seconds;

    #[test]
    fn pauses_double_up_to_an_hour() {
        let pauses = (1..=9).map(pause_seconds).collect::<Vec<_>>();
        assert_eq!(pauses, [30, 60, 120, 240, 480, 960, 1_920, 3_600, 3_600]);
        assert_eq!(pause_seconds(i32::MAX), 3_600);
    }
}
