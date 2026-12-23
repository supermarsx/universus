//! Impact of missiles, resolved once by whichever scheduler comes first.
//!
//! The flight is locked, the effects are applied and the flight is closed in
//! one transaction. If a scheduler stops half way, all of it is undone and the
//! next tick starts again; a second scheduler skips the locked row.

use std::collections::BTreeMap;
use std::time::SystemTime;

use futures_util::StreamExt;
use game_combat::strength_multiplier_milli;
use game_economy::{Unit, UnitClass};
use game_fleet::Coordinates;
use tokio_postgres::types::Json;
use tokio_postgres::Row;

use crate::cached::{Cached, Transaction};

use super::rules::{destroyed_defences, Strike};
use super::{place, tell_player, MissileNotice};
use crate::fleet::{
    db_error_text, is_transient, lock_players, lock_target_planet, position_json, LocationState,
};
use crate::{
    load_balance_settings, lower_score_for_units, record_alliance_war_missiles, Database, DbResult,
    FleetWriteError,
};

const MAX_BATCH: usize = 1_000;
const IMPACTS_AT_ONCE: usize = 4;
/// Failed attempts after which staff are told. The missiles stay in flight and
/// are tried again every hour, because there is nowhere to send them back to.
const ATTEMPTS_BEFORE_STAFF: i32 = 5;
const MAX_STAFF_DETAIL_CHARS: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MissileProcessResult {
    pub resolved: usize,
    /// Taken by another scheduler in the meantime.
    pub skipped: usize,
    pub failed: usize,
    /// Attacks that staff were told about in this run.
    pub gave_up: usize,
    /// What went wrong, one line per failure, for the operator's log only.
    pub errors: Vec<String>,
    pub attack_ids: Vec<i32>,
}

struct Flight {
    id: i32,
    universe_id: i64,
    attacker_id: i32,
    defender_id: i32,
    origin: Coordinates,
    target: Coordinates,
    target_planet_id: Option<i32>,
    missiles: i64,
    primary_target: Option<Unit>,
}

/// What became of the missiles.
struct Impact {
    outcome: &'static str,
    intercepted: i64,
    destroyed: BTreeMap<Unit, i64>,
    input: Option<serde_json::Value>,
}

impl Impact {
    fn without_effect(outcome: &'static str) -> Self {
        Self {
            outcome,
            intercepted: 0,
            destroyed: BTreeMap::new(),
            input: None,
        }
    }
}

impl Database {
    /// Resolve impacts that are due, the earliest first. An attack that fails
    /// does not hold up the others. Impacts at different places run side by side;
    /// at one place they keep their order, among fleets as well (FLT-027).
    pub async fn process_due_missile_attacks(
        &self,
        limit: usize,
    ) -> DbResult<MissileProcessResult> {
        if limit == 0 || limit > MAX_BATCH {
            return Err("missile process limit is outside supported bounds".to_string());
        }
        let mut result = MissileProcessResult::default();
        let mut seen = Vec::<i32>::new();
        while seen.len() < limit {
            let due = {
                let client = self.pool.get().await.map_err(|error| error.to_string())?;
                client
                    .query(
                        "SELECT id, failed_attempts, clock_timestamp() AS found_at
                         FROM missile_attacks
                         WHERE status = 'in_flight'
                           AND COALESCE(retry_at, arrives_at) <= clock_timestamp()
                           AND NOT universe_is_held(universe_id)
                           AND id <> ALL($2)
                           AND NOT missiles_have_to_wait(missile_attacks)
                         ORDER BY COALESCE(retry_at, arrives_at), id
                         LIMIT $1",
                        &[&((limit - seen.len()) as i64), &seen],
                    )
                    .await
                    .map_err(db_error_text)?
            };
            if due.is_empty() {
                break;
            }
            seen.extend(due.iter().map(|row| row.get::<_, i32>("id")));
            let attacks = due
                .iter()
                .map(|row| {
                    (
                        row.get::<_, i32>("id"),
                        row.get::<_, i32>("failed_attempts"),
                        row.get::<_, SystemTime>("found_at"),
                    )
                })
                .collect::<Vec<_>>();
            let mut impacts = futures_util::stream::iter(attacks)
                .map(|(id, failures, found_at)| async move {
                    let end = self.resolve_missile_attack(id, found_at).await;
                    (id, failures, end)
                })
                .buffer_unordered(IMPACTS_AT_ONCE);
            while let Some((id, failures, end)) = impacts.next().await {
                match end {
                    Ok(true) => {
                        result.resolved += 1;
                        result.attack_ids.push(id);
                    }
                    Ok(false) => result.skipped += 1,
                    // As after a deadlock. It stays due.
                    Err(error) if is_transient(&error) => {
                        tracing::warn!(id, error, "missiles could not be resolved at once");
                        result.skipped += 1;
                    }
                    Err(error) => {
                        result.failed += 1;
                        match self.record_missile_failure(id, failures, &error).await {
                            Ok(gave_up) => result.gave_up += usize::from(gave_up),
                            // It stays due and is tried again at the next tick.
                            Err(unrecorded) => result.errors.push(format!(
                                "missile attack {id}: failure not recorded: {unrecorded}"
                            )),
                        }
                        result.errors.push(format!("missile attack {id}: {error}"));
                    }
                }
            }
        }
        Ok(result)
    }

    /// Returns false if the attack is resolved, or being resolved, elsewhere. It
    /// was due at `found_at`, also if the clock has stepped back since.
    async fn resolve_missile_attack(&self, id: i32, found_at: SystemTime) -> DbResult<bool> {
        self.settle_missile_target(id).await?;
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client.transaction().await.map_err(db_error_text)?;
        let Some(row) = transaction
            .query_opt(
                "SELECT * FROM missile_attacks
                 WHERE id = $1 AND status = 'in_flight'
                   AND COALESCE(retry_at, arrives_at)
                       <= GREATEST(clock_timestamp(), $2::TIMESTAMPTZ)
                   AND NOT universe_is_held(universe_id)
                   AND NOT missiles_have_to_wait(missile_attacks)
                 FOR UPDATE SKIP LOCKED",
                &[&id, &found_at],
            )
            .await
            .map_err(db_error_text)?
        else {
            return Ok(false);
        };
        let flight = read_flight(&row)?;
        let owner = transaction
            .query_opt(
                "SELECT user_id FROM planets WHERE id = $1 AND universe_id = $2",
                &[&flight.target_planet_id, &flight.universe_id],
            )
            .await
            .map_err(db_error_text)?
            .map(|row| row.get::<_, i32>("user_id"));
        let mut players = vec![flight.attacker_id, flight.defender_id];
        players.extend(owner);
        lock_players(&transaction, &players)
            .await
            .map_err(|error| error.to_string())?;

        let impact = strike_target(&transaction, &flight, owner).await?;
        close_flight(&transaction, &flight, &impact).await?;
        count_losses(&transaction, &flight, &impact).await?;
        tell_both(&transaction, &flight, &impact)
            .await
            .map_err(|error| error.to_string())?;
        transaction.commit().await.map_err(db_error_text)?;
        Ok(true)
    }

    /// Defences and missiles whose building time is over before the impact
    /// count, whether or not anyone looked at the planet (SHP-007).
    async fn settle_missile_target(&self, id: i32) -> DbResult<()> {
        let planet = {
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            client
                .query_opt(
                    "SELECT planet.id, planet.user_id
                     FROM missile_attacks AS attack
                     JOIN planets AS planet ON planet.id = attack.target_planet_id
                     WHERE attack.id = $1 AND attack.status = 'in_flight'",
                    &[&id],
                )
                .await
                .map_err(db_error_text)?
        };
        let Some(planet) = planet else {
            return Ok(());
        };
        self.gameplay_planet_for_user(
            &planet.get::<_, i32>("user_id").to_string(),
            &planet.get::<_, i32>("id").to_string(),
        )
        .await
        .map(|_| ())
        .map_err(|error| format!("target planet could not be settled: {error}"))
    }

    /// Wait before the next attempt: 30 s, 1, 2, 4, 8 minutes, up to an hour.
    /// Returns whether staff were told, which happens once.
    async fn record_missile_failure(
        &self,
        id: i32,
        attempts_before: i32,
        error: &str,
    ) -> DbResult<bool> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client.transaction().await.map_err(db_error_text)?;
        // Two schedulers that fail at the same attack count as one attempt.
        let row = transaction
            .query_opt(
                "UPDATE missile_attacks
                 SET failed_attempts = failed_attempts + 1,
                     retry_at = clock_timestamp()
                         + LEAST(30 * 2 ^ LEAST(failed_attempts, 16), 3600) * INTERVAL '1 second'
                 WHERE id = $1 AND status = 'in_flight' AND failed_attempts = $2
                 RETURNING universe_id, attacker_id, failed_attempts",
                &[&id, &attempts_before],
            )
            .await
            .map_err(db_error_text)?;
        let gave_up = row
            .as_ref()
            .is_some_and(|row| row.get::<_, i32>("failed_attempts") == ATTEMPTS_BEFORE_STAFF);
        if let (true, Some(row)) = (gave_up, &row) {
            let detail = error
                .chars()
                .take(MAX_STAFF_DETAIL_CHARS)
                .collect::<String>();
            transaction
                .execute(
                    "INSERT INTO admin_notifications
                        (notification_type, priority, title, message, data)
                     VALUES ('missile_resolution_failed', 'high', $1, $2, $3)",
                    &[
                        &format!("Missile attack {id} could not be resolved"),
                        &"It is kept and tried again every hour.",
                        &Json(serde_json::json!({
                            "missileAttackId": id,
                            "universeId": row.get::<_, i64>("universe_id"),
                            "userId": row.get::<_, i32>("attacker_id"),
                            "attempts": ATTEMPTS_BEFORE_STAFF,
                            "detail": detail
                        })),
                    ],
                )
                .await
                .map_err(db_error_text)?;
        }
        transaction.commit().await.map_err(db_error_text)?;
        Ok(gave_up)
    }
}

fn read_flight(row: &Row) -> DbResult<Flight> {
    let coordinates = |(galaxy, system, position)| Coordinates::new(galaxy, system, position);
    Ok(Flight {
        id: row.get("id"),
        universe_id: row.get("universe_id"),
        attacker_id: row.get("attacker_id"),
        defender_id: row.get("defender_id"),
        origin: coordinates(place(row, "origin")),
        target: coordinates(place(row, "target")),
        target_planet_id: row.get("target_planet_id"),
        missiles: row.get("missiles"),
        primary_target: row
            .get::<_, Option<&str>>("primary_target")
            .map(Unit::parse)
            .transpose()
            .map_err(|error| error.to_string())?,
    })
}

/// Missiles cannot turn round. Where a fleet would find no target, a new owner
/// or a player in vacation and fly home, they are lost without effect.
async fn strike_target(
    transaction: &Transaction<'_>,
    flight: &Flight,
    owner: Option<i32>,
) -> DbResult<Impact> {
    let target = match lock_target_planet(transaction, flight.universe_id, &flight.target).await {
        // Another planet settled at the same place is not the target.
        Ok(target) if Some(target.planet_id) == flight.target_planet_id => target,
        Ok(_) | Err(FleetWriteError::NotFound) => return Ok(Impact::without_effect("target_gone")),
        Err(error) => return Err(error.to_string()),
    };
    if Some(target.owner_id) != owner {
        return Err("target owner changed during resolution".to_string());
    }
    if target.owner_id != flight.defender_id {
        return Ok(Impact::without_effect("target_changed_hands"));
    }
    if target.owner_vacation {
        return Ok(Impact::without_effect("target_protected"));
    }
    hit_planet(transaction, flight, &target).await
}

async fn hit_planet(
    transaction: &Transaction<'_>,
    flight: &Flight,
    target: &LocationState,
) -> DbResult<Impact> {
    let interceptors = transaction
        .query_one(
            "SELECT anti_ballistic_missile FROM planets WHERE id = $1",
            &[&target.planet_id],
        )
        .await
        .map_err(db_error_text)?
        .get::<_, i64>("anti_ballistic_missile");
    let intercepted = interceptors.min(flight.missiles);
    let settings = load_balance_settings(&**transaction)
        .await
        .map_err(|error| error.to_string())?
        .combat;
    let multiplier =
        |factor: f64| strength_multiplier_milli(factor).map_err(|error| error.to_string());
    let strike = Strike {
        hits: flight.missiles - intercepted,
        weapons_technology: technology(transaction, flight.attacker_id, "weapons_technology")
            .await?,
        armour_technology: technology(transaction, target.owner_id, "armor_technology").await?,
        damage_multiplier_milli: multiplier(settings.damage_multiplier)?,
        hull_multiplier_milli: multiplier(settings.hull_multiplier)?,
    };
    let standing = target
        .defenses
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(name, count)| {
            Unit::parse(name)
                .map(|unit| (unit, *count))
                .map_err(|error| error.to_string())
        })
        .collect::<DbResult<BTreeMap<_, _>>>()?;
    let destroyed = destroyed_defences(&strike, &standing, flight.primary_target);

    let interceptor = Unit::AntiBallisticMissile.key();
    let mut changes = vec![format!("{interceptor} = {interceptor} - {intercepted}")];
    for (unit, count) in &destroyed {
        debug_assert_eq!(unit.class(), UnitClass::Defence);
        changes.push(format!("{0} = {0} - {count}", unit.key()));
    }
    // Every impact has a text of its own, which is not worth keeping.
    let update = format!("UPDATE planets SET {} WHERE id = $1", changes.join(", "));
    let updated = tokio_postgres::Transaction::execute(transaction, &update, &[&target.planet_id])
        .await
        .map_err(db_error_text)?;
    if updated != 1 {
        return Err("target planet disappeared during resolution".to_string());
    }
    Ok(Impact {
        outcome: if strike.hits > 0 {
            "hit"
        } else {
            "intercepted"
        },
        intercepted,
        destroyed,
        input: Some(serde_json::json!({
            "antiBallisticMissiles": interceptors,
            "defences": standing,
            "weaponsTechnology": strike.weapons_technology,
            "armourTechnology": strike.armour_technology,
            "damageMultiplierMilli": strike.damage_multiplier_milli,
            "hullMultiplierMilli": strike.hull_multiplier_milli
        })),
    })
}

/// A player without a research row has no research.
async fn technology(transaction: &Transaction<'_>, user_id: i32, column: &str) -> DbResult<i32> {
    transaction
        .query_opt(
            &format!("SELECT COALESCE({column}, 0) AS level FROM research WHERE user_id = $1"),
            &[&user_id],
        )
        .await
        .map(|row| row.map_or(0, |row| row.get("level")))
        .map_err(db_error_text)
}

async fn close_flight(
    transaction: &Transaction<'_>,
    flight: &Flight,
    impact: &Impact,
) -> DbResult<()> {
    let closed = transaction
        .execute(
            "UPDATE missile_attacks
             SET status = 'resolved', outcome = $2, intercepted = $3, destroyed = $4,
                 impact_input = $5, resolved_at = clock_timestamp(), retry_at = NULL
             WHERE id = $1 AND status = 'in_flight'",
            &[
                &flight.id,
                &impact.outcome,
                &impact.intercepted,
                &Json(&impact.destroyed),
                &impact.input,
            ],
        )
        .await
        .map_err(db_error_text)?;
    if closed == 1 {
        Ok(())
    } else {
        Err("missile attack was resolved twice".to_string())
    }
}

/// Spent and destroyed units take their points with them (RNK-002), and count
/// in a war (ALL-009) if the missiles met their target.
async fn count_losses(
    transaction: &Transaction<'_>,
    flight: &Flight,
    impact: &Impact,
) -> DbResult<()> {
    let spent = vec![(Unit::InterplanetaryMissile, flight.missiles)];
    let mut destroyed = impact
        .destroyed
        .iter()
        .map(|(unit, count)| (*unit, *count))
        .collect::<Vec<_>>();
    destroyed.push((Unit::AntiBallisticMissile, impact.intercepted));
    if matches!(impact.outcome, "hit" | "intercepted") {
        record_alliance_war_missiles(
            transaction,
            flight.id,
            flight.attacker_id,
            flight.defender_id,
            &spent,
            &destroyed,
        )
        .await
        .map_err(|error| error.to_string())?;
    }
    let mut scores = [(flight.attacker_id, spent), (flight.defender_id, destroyed)];
    // Several players: always in the order of their ids.
    scores.sort_by_key(|(user_id, _)| *user_id);
    for (user_id, lost) in &scores {
        lower_score_for_units(transaction, *user_id, lost)
            .await
            .map_err(|error| format!("score could not be lowered: {error:?}"))?;
    }
    Ok(())
}

async fn tell_both(
    transaction: &Transaction<'_>,
    flight: &Flight,
    impact: &Impact,
) -> Result<(), FleetWriteError> {
    let met = matches!(impact.outcome, "hit" | "intercepted");
    let metadata = |event: &str, role: &str| {
        serde_json::json!({
            "event": event,
            "missileReportId": flight.id,
            "role": role,
            "outcome": impact.outcome,
            "origin": position_json("planet", &flight.origin),
            "target": position_json("planet", &flight.target)
        })
    };
    let (title, message) = match impact.outcome {
        "target_gone" => (
            "Missiles lost",
            "The target no longer exists. Your missiles are lost.",
        ),
        "target_changed_hands" => (
            "Missiles lost",
            "The target has a new owner. Your missiles are lost.",
        ),
        "target_protected" => (
            "Missiles lost",
            "The target is protected. Your missiles are lost.",
        ),
        _ => (
            "Missile report",
            "Your missiles have reached their target. The report is ready.",
        ),
    };
    tell_player(
        transaction,
        MissileNotice {
            user_id: flight.attacker_id,
            attack_id: flight.id,
            kind: "combat_report",
            priority: 3,
            title,
            message,
            metadata: metadata("missile_report", "attacker"),
        },
    )
    .await?;
    let (kind, event, title, message) = if met {
        (
            "combat_report",
            "missile_report",
            "Missile report",
            "Your planet was attacked with missiles. The report is ready.",
        )
    } else if impact.outcome == "target_protected" {
        // Whoever was warned learns that it is over.
        (
            "fleet_arrived",
            "missiles_without_effect",
            "Missile attack ended",
            "Your planet was protected. The missiles had no effect.",
        )
    } else {
        return Ok(());
    };
    tell_player(
        transaction,
        MissileNotice {
            user_id: flight.defender_id,
            attack_id: flight.id,
            kind,
            priority: 3,
            title,
            message,
            metadata: metadata(event, "defender"),
        },
    )
    .await
}
