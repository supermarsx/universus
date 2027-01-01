//! Mission claims, leases and arrival resolution.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use game_economy::Unit;
use game_fleet::{Coordinates, FleetMissionType, FleetTargetKind};
use platform_observability::is_stopping;
use tokio::task::JoinSet;
use tokio_postgres::types::{Json, ToSql};
use tracing::Instrument;

use super::acs::{
    cancel_empty_groups, complete_group, find_party, holding_fleets, lock_missions,
    restricted_players,
};
use super::attempts::GaveUp;
use super::colonize::resolve_colonization;
use super::combat::resolve_combat_arrival;
use super::espionage::resolve_espionage;
use super::expedition::resolve_expedition;
use super::harvest::resolve_harvest;
use super::launch::{is_hostile_mission, lock_players, lock_target_moon, lock_target_planet};
use super::notices::{
    append_fleet_event, notify_fleet_owner, notify_player, tell_attack_is_over, try_notify_player,
    Notice, NoticeSubject,
};
use super::returns::restore_returning_fleet;
use super::trade::{lock_delivery, resolve_delivery};
use super::types::{
    db_error_text, is_transient, location_table_and_id, mission_origin_json, mission_target_json,
    ArrivalDisposition, ClaimedMission, FleetMissionClaim, FleetProcessResult, FleetWriteError,
    LocationState, SHIP_TYPES,
};
use crate::cached::{Cached, Transaction};
use crate::{
    alliance_attack_rule, alliance_may_fight_together, lower_score_for_units, AttackRule, Database,
    DbResult,
};

const MAX_FLEET_PROCESS_BATCH: usize = 1_000;
const MAX_FLEET_LEASE_SECONDS: i64 = 15 * 60;
/// Tries to lock everyone in a battle while more fleets come to it.
const MAX_PARTY_LOOKS: usize = 5;
/// Pauses after attempts that only bad timing spoiled.
const RETRY_WAITS: [Duration; 4] = [
    Duration::from_millis(5),
    Duration::from_millis(50),
    Duration::from_millis(200),
    Duration::ZERO,
];
const LONGEST_WAIT_FOR_DUE: Duration = Duration::from_secs(1);
const WAITS_TO_RECORD: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_secs(1),
];
/// Unless the caller says otherwise. Half of the connections of a service.
const FLEETS_AT_ONCE: usize = 8;
const LOOK_AGAIN: Duration = Duration::from_millis(250);

fn checked_worker(worker_id: &str, limit: usize, lease_seconds: i64) -> DbResult<&str> {
    let worker_id = worker_id.trim();
    if worker_id.is_empty() || worker_id.len() > 160 {
        return Err("fleet worker id is outside supported bounds".to_string());
    }
    if limit == 0 || limit > MAX_FLEET_PROCESS_BATCH {
        return Err("fleet process limit is outside supported bounds".to_string());
    }
    if !(1..=MAX_FLEET_LEASE_SECONDS).contains(&lease_seconds) {
        return Err("fleet lease duration is outside supported bounds".to_string());
    }
    Ok(worker_id)
}

impl Database {
    /// Delay to the first possible flight action on this shard. Each branch
    /// reads in partial-index order. A leased phase cannot be claimed until
    /// expiry, so it must not hide a different flight due before that lease.
    /// Started attempts need lost-worker recovery even during maintenance.
    ///
    /// Deliberately leave same-place ordering and row locks to the claimers.
    /// A blocked flight may wake the worker early, but never delays its peers.
    pub async fn flight_deadline(&self) -> DbResult<Option<Duration>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT (EXTRACT(EPOCH FROM (LEAST(
                    (SELECT COALESCE(retry_at, phase_due_at) FROM fleets
                     WHERE status IN ('outbound', 'holding', 'returning')
                       AND resolution_expires_at IS NULL
                       AND NOT universe_is_held(universe_id)
                     ORDER BY COALESCE(retry_at, phase_due_at), id LIMIT 1),
                    (SELECT resolution_expires_at FROM fleets
                     WHERE status IN ('outbound', 'holding', 'returning')
                       AND resolution_expires_at IS NOT NULL
                       AND (resolution_started_at IS NOT NULL OR NOT universe_is_held(universe_id))
                     ORDER BY resolution_expires_at, phase_due_at, id LIMIT 1),
                    (SELECT COALESCE(retry_at, arrives_at) FROM missile_attacks
                     WHERE status = 'in_flight' AND NOT universe_is_held(universe_id)
                     ORDER BY COALESCE(retry_at, arrives_at), id LIMIT 1)
                 ) - clock_timestamp())) * 1000000)::BIGINT",
                &[],
            )
            .await
            .map_err(db_error_text)?;
        Ok(row
            .get::<_, Option<i64>>(0)
            .map(|micros| Duration::from_micros(micros.max(0) as u64)))
    }

    pub async fn claim_due_fleet_missions(
        &self,
        worker_id: &str,
        limit: usize,
        lease_seconds: i64,
    ) -> DbResult<Vec<FleetMissionClaim>> {
        let worker_id = checked_worker(worker_id, limit, lease_seconds)?;
        self.claim_fleets(worker_id, limit, lease_seconds, &[])
            .await
    }

    /// The earliest due phase of each place, the longest overdue first (FLT-027).
    /// `put_aside` are fleets that could not be resolved a moment ago.
    async fn claim_fleets(
        &self,
        worker_id: &str,
        limit: usize,
        lease_seconds: i64,
        put_aside: &[i32],
    ) -> DbResult<Vec<FleetMissionClaim>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "WITH due AS (SELECT next_due_fleets($1, $4) AS id)
                 UPDATE fleets AS fleet
                 SET resolution_owner = $2,
                     resolution_expires_at = clock_timestamp() +
                                             ($3::BIGINT * INTERVAL '1 second'),
                     claim_attempt = fleet.claim_attempt + 1,
                     resolution_started_at = NULL
                 FROM due
                 WHERE fleet.id = due.id
                 RETURNING fleet.id, fleet.universe_id, fleet.user_id,
                           fleet.status, fleet.phase_generation, fleet.claim_attempt,
                           fleet.target_kind,
                           fleet.target_planet_id",
                &[&(limit as i64), &worker_id, &lease_seconds, &put_aside],
            )
            .await
            .map_err(db_error_text)?;
        Ok(rows
            .iter()
            .map(|row| FleetMissionClaim {
                fleet_id: row.get("id"),
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                phase: row.get("status"),
                generation: row.get("phase_generation"),
                claim_attempt: row.get("claim_attempt"),
                target_kind: row.get("target_kind"),
                target_planet_id: row.get("target_planet_id"),
            })
            .collect())
    }

    pub async fn process_due_fleet_missions(
        &self,
        worker_id: &str,
        limit: usize,
        lease_seconds: i64,
    ) -> DbResult<FleetProcessResult> {
        self.process_due_fleets_together(worker_id, limit, lease_seconds, FLEETS_AT_ONCE)
            .await
    }

    /// Resolve at most `limit` due phases, `at_once` of them side by side. Only
    /// what happens at different places runs together. The database keeps the
    /// order of each place, so any number of workers gives the same result.
    ///
    /// Only a few are claimed before there is room for them, so that no claim
    /// runs out while it waits for others.
    pub async fn process_due_fleets_together(
        &self,
        worker_id: &str,
        limit: usize,
        lease_seconds: i64,
        at_once: usize,
    ) -> DbResult<FleetProcessResult> {
        let worker_id = checked_worker(worker_id, limit, lease_seconds)?;
        let mut result = FleetProcessResult::default();
        // They have their next attempt in the next run.
        let mut put_aside = self.count_lost_fleet_attempts(limit, &mut result).await?;
        self.close_empty_groups().await?;
        // Each fleet needs one connection at a time, and others need some, too.
        let connections = self.pool.status().max_size;
        let at_once = at_once.clamp(1, (connections * 3 / 4).max(1));
        let mut left = limit;
        let mut broken = None;
        let mut ready = VecDeque::new();
        // One look at a time, while the others work. A look for each fleet would
        // be slower than the fleets.
        let mut claiming = None;
        let mut look = true;
        // Dropped with this future, which ends what still runs.
        let mut running = JoinSet::new();
        loop {
            // What runs is finished. The others go back at once, so that the next
            // worker need not wait for the end of their lease (WRK-005).
            let stopping = is_stopping();
            if stopping {
                for claim in ready.drain(..) {
                    if let Err(error) = self.give_back_fleet(worker_id, &claim).await {
                        tracing::warn!(fleet_id = claim.fleet_id, error, "left to its lease");
                    }
                }
            }
            while running.len() < at_once {
                let Some(claim) = ready.pop_front() else {
                    break;
                };
                let (database, worker) = (self.clone(), worker_id.to_string());
                let work = async move {
                    let end = database
                        .attempt_claimed_fleet(&worker, &claim, lease_seconds)
                        .await;
                    let end = match end {
                        Ok(phase) => Ok(phase),
                        // If the failure cannot be recorded either, the lease runs
                        // out and the next tick counts the attempt as lost.
                        Err(error) => {
                            let mut gave_up =
                                database.fail_fleet_attempt(&worker, &claim, &error).await;
                            // The server may have no connection left for a moment.
                            for wait in WAITS_TO_RECORD {
                                if gave_up.is_ok() {
                                    break;
                                }
                                tokio::time::sleep(wait).await;
                                gave_up =
                                    database.fail_fleet_attempt(&worker, &claim, &error).await;
                            }
                            Err((error, matches!(gave_up, Ok(GaveUp(true)))))
                        }
                    };
                    (claim.fleet_id, end)
                };
                running.spawn(work.in_current_span());
            }
            let can_claim = left > 0 && broken.is_none() && !stopping && ready.len() <= at_once / 2;
            if look && can_claim && claiming.is_none() {
                look = false;
                let wanted = left.min(2 * at_once - running.len() - ready.len());
                let (database, worker) = (self.clone(), worker_id.to_string());
                let put_aside = put_aside.clone();
                claiming = Some(Box::pin(async move {
                    let found = database
                        .claim_fleets(&worker, wanted, lease_seconds, &put_aside)
                        .await;
                    (wanted, found)
                }));
            }
            if running.is_empty() && ready.is_empty() && claiming.is_none() {
                break;
            }
            let ended = tokio::select! {
                (wanted, found) = async {
                    match claiming.as_mut() {
                        Some(claiming) => claiming.await,
                        None => std::future::pending().await,
                    }
                } => {
                    claiming = None;
                    match found {
                        Ok(found) => {
                            left -= found.len();
                            look |= found.len() == wanted;
                            ready.extend(found);
                        }
                        // What runs is finished first.
                        Err(error) => broken = Some(error),
                    }
                    continue;
                }
                ended = running.join_next(), if !running.is_empty() => ended,
                // One that takes long does not keep others waiting that are due by now.
                () = tokio::time::sleep(LOOK_AGAIN) => None,
            };
            look = true;
            match ended {
                None => {}
                Some(Ok((fleet_id, Ok(Some(phase))))) => {
                    if phase == "arrival" {
                        result.arrivals += 1;
                    } else {
                        result.returns += 1;
                    }
                    result.fleet_ids.push(fleet_id.to_string());
                }
                Some(Ok((fleet_id, Ok(None)))) => {
                    result.skipped += 1;
                    put_aside.push(fleet_id);
                }
                Some(Ok((fleet_id, Err((error, gave_up))))) => {
                    result.failed += 1;
                    result.errors.push(format!("fleet {fleet_id}: {error}"));
                    result.gave_up += usize::from(gave_up);
                }
                // The next tick counts its attempt as lost.
                Some(Err(error)) => {
                    result.failed += 1;
                    result.errors.push(format!("a fleet broke off: {error}"));
                }
            }
        }
        match broken {
            Some(error) => Err(error),
            None => Ok(result),
        }
    }

    async fn close_empty_groups(&self) -> DbResult<()> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client.transaction().await.map_err(db_error_text)?;
        cancel_empty_groups(&transaction).await?;
        transaction.commit().await.map_err(db_error_text)
    }

    /// An attempt that is made again at once if the database only asks for that,
    /// as after a deadlock, or if the phase is due in a moment. A fleet that
    /// cannot be resolved now for such a reason is given back for the next
    /// tick; nothing about it has failed.
    async fn attempt_claimed_fleet(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
        lease_seconds: i64,
    ) -> DbResult<Option<&'static str>> {
        for wait in RETRY_WAITS {
            let reason = match self
                .attempt_claimed_fleet_once(worker_id, claim, lease_seconds)
                .await
            {
                Ok(None) => "it is not due yet, or its claim is over".to_string(),
                Err(error) if is_transient(&error) => error,
                done => return done,
            };
            tracing::warn!(
                fleet_id = claim.fleet_id,
                phase = claim.phase,
                reason,
                "a due fleet could not be resolved at once"
            );
            // Another worker has it, or it is another phase by now.
            let Some(due_in) = self.claimed_fleet_due_in(worker_id, claim).await? else {
                return Ok(None);
            };
            if due_in > LONGEST_WAIT_FOR_DUE {
                break;
            }
            tokio::time::sleep(wait.max(due_in)).await;
        }
        self.give_back_fleet(worker_id, claim).await?;
        Ok(None)
    }

    /// One full attempt at a claimed phase. The start is committed first, so an
    /// attempt that dies with its worker still counts.
    async fn attempt_claimed_fleet_once(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
        lease_seconds: i64,
    ) -> DbResult<Option<&'static str>> {
        if !self
            .begin_fleet_attempt(worker_id, claim, lease_seconds)
            .await?
        {
            return Ok(None);
        }
        match claim.phase.as_str() {
            "outbound" => self.accrue_fleet_target(claim).await?,
            "returning" => self.accrue_fleet_origin(claim).await?,
            _ => {}
        }
        self.process_claimed_fleet_mission(worker_id, claim).await
    }

    /// Bring the resource balance of a target planet up to date before the
    /// resolving transaction locks it. A fleet to a destroyed moon will land on
    /// the planet, so that one counts as well.
    async fn accrue_fleet_target(&self, claim: &FleetMissionClaim) -> DbResult<()> {
        let Some(planet_id) = claim.target_planet_id else {
            return Ok(());
        };
        let owner = {
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            client
                .query_opt(
                    "SELECT planet.user_id
                     FROM fleets AS fleet
                     JOIN planets AS planet ON planet.id = fleet.target_planet_id
                     LEFT JOIN moons AS moon ON moon.id = fleet.target_moon_id
                     WHERE fleet.id = $1
                       AND (fleet.target_kind = 'planet' OR moon.destroyed_at IS NOT NULL)",
                    &[&claim.fleet_id],
                )
                .await
                .map_err(db_error_text)?
                .map(|row| row.get::<_, i32>("user_id"))
        };
        // Without a planet the resolver sends the fleet home.
        let Some(owner) = owner else {
            return Ok(());
        };
        self.settle_planet(owner, planet_id)
            .await
            .map_err(|error| format!("target resource accrual failed: {error}"))
    }

    /// The same for the planet a fleet lands on, so that its cargo does not
    /// change what was produced before it came.
    async fn accrue_fleet_origin(&self, claim: &FleetMissionClaim) -> DbResult<()> {
        let planet_id = {
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            client
                .query_opt(
                    "SELECT origin_planet_id FROM fleets WHERE id = $1",
                    &[&claim.fleet_id],
                )
                .await
                .map_err(db_error_text)?
                .and_then(|row| row.get::<_, Option<i32>>("origin_planet_id"))
        };
        let Some(planet_id) = planet_id else {
            return Ok(());
        };
        self.settle_planet(claim.user_id, planet_id)
            .await
            .map_err(|error| format!("origin resource accrual failed: {error}"))
    }

    /// Resolve one previously leased mission phase. A stale, expired, or
    /// reclaimed lease is a harmless no-op, which lets workers restart safely.
    pub async fn process_claimed_fleet_mission(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
    ) -> DbResult<Option<&'static str>> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        for _ in 0..MAX_PARTY_LOOKS {
            let transaction = client.transaction().await.map_err(db_error_text)?;
            if let Some(phase) = process_phase(&transaction, worker_id, claim).await? {
                transaction.commit().await.map_err(db_error_text)?;
                return Ok(phase);
            }
            transaction.rollback().await.map_err(db_error_text)?;
        }
        Err("the fleets of this battle kept changing".to_string())
    }
}

/// The owner of the target planet now, if there is one, or `None` if the claim is
/// not the current one any more. The caller holds the fleet but nothing else yet;
/// [`locate_target`] checks the owner again once the planet is locked.
async fn target_owner_of_claim(
    transaction: &Transaction<'_>,
    worker_id: &str,
    claim: &FleetMissionClaim,
) -> DbResult<Option<Option<i32>>> {
    transaction
        .query_opt(
            "SELECT (SELECT planet.user_id FROM planets AS planet
                     WHERE planet.id = fleets.target_planet_id
                       AND planet.universe_id = fleets.universe_id) AS target_owner
             FROM fleets
             WHERE id = $1 AND universe_id = $2 AND user_id = $3
               AND status = $4 AND phase_generation = $5
               AND claim_attempt = $6 AND resolution_owner = $7
               AND resolution_expires_at > clock_timestamp()
               AND phase_due_at <= clock_timestamp()
               AND NOT universe_is_held(universe_id)",
            &[
                &claim.fleet_id,
                &claim.universe_id,
                &claim.user_id,
                &claim.phase,
                &claim.generation,
                &claim.claim_attempt,
                &worker_id,
            ],
        )
        .await
        .map(|row| row.map(|row| row.get("target_owner")))
        .map_err(db_error_text)
}

/// Resolve a claimed phase, for a battle together with all that take part. The
/// outer `None` means that another fleet has come into it meanwhile: roll back
/// and look again. The inner one means that the claim is no longer good.
async fn process_phase(
    transaction: &Transaction<'_>,
    worker_id: &str,
    claim: &FleetMissionClaim,
) -> DbResult<Option<Option<&'static str>>> {
    let party = find_party(transaction, claim).await?;
    let mut missions = lock_missions(transaction, &party.fleet_ids).await?;
    let Some(target_owner) = target_owner_of_claim(transaction, worker_id, claim).await? else {
        return Ok(Some(None));
    };
    let Some(at) = missions
        .iter()
        .position(|mission| mission.id == claim.fleet_id)
    else {
        return Ok(Some(None));
    };
    if claim.phase == "outbound" && missions[at].acs_group_id != party.group_id {
        // Its owner has just opened a joint attack with it.
        return Ok(None);
    }

    let mut players = missions
        .iter()
        .map(|mission| mission.user_id)
        .collect::<Vec<_>>();
    players.extend(target_owner);
    lock_delivery(transaction, &missions[at], &mut players).await?;
    lock_players(transaction, &players)
        .await
        .map_err(|error| error.to_string())?;

    if claim.phase == "outbound" && is_battle(missions[at].mission_type) {
        // Whoever was recalled before its row was locked is not there any more.
        let (attackers, others) = missions
            .into_iter()
            .partition::<Vec<_>, _>(|mission| mission.status == "outbound");
        let holders = others
            .into_iter()
            .filter(|mission| mission.status == "holding")
            .collect();
        let Some(ends) = resolve_attack(
            transaction,
            attackers,
            holders,
            party.group_id,
            target_owner,
        )
        .await?
        else {
            return Ok(None);
        };
        for (mission, disposition) in ends {
            let lease = (mission.id == claim.fleet_id).then_some(worker_id);
            persist_disposition(transaction, &mission, lease, disposition).await?;
        }
        return Ok(Some(Some("arrival")));
    }

    let mut mission = missions.swap_remove(at);
    let processed_phase = match mission.status.as_str() {
        "outbound" => {
            let disposition =
                resolve_fleet_arrival(transaction, &mut mission, target_owner).await?;
            persist_disposition(transaction, &mission, Some(worker_id), disposition).await?;
            "arrival"
        }
        "holding" => {
            let disposition = if mission.mission_type == FleetMissionType::Expedition {
                resolve_expedition(transaction, &mission).await?
            } else {
                ArrivalDisposition::Returning(serde_json::json!({
                    "mission": mission.mission_type.as_str(),
                    "holdSeconds": mission.hold_seconds
                }))
            };
            persist_disposition(transaction, &mission, Some(worker_id), disposition).await?;
            "arrival"
        }
        "returning" => {
            restore_returning_fleet(transaction, &mission, worker_id).await?;
            "return"
        }
        _ => return Err("claimed fleet has a terminal or unknown phase".to_string()),
    };
    Ok(Some(Some(processed_phase)))
}

const fn is_battle(mission_type: FleetMissionType) -> bool {
    matches!(
        mission_type,
        FleetMissionType::Attack
            | FleetMissionType::AcsAttack
            | FleetMissionType::AcsJoin
            | FleetMissionType::Destroy
    )
}

/// The arrival of an attack: one fleet, or all fleets of a joint attack that are
/// still on their way, the leader first. Every fleet whose phase ends comes back
/// with its end. `None` if ships came to hold at the target meanwhile.
async fn resolve_attack(
    transaction: &Transaction<'_>,
    mut attackers: Vec<ClaimedMission>,
    holders: Vec<ClaimedMission>,
    group_id: Option<i32>,
    target_owner: Option<i32>,
) -> DbResult<Option<Vec<(ClaimedMission, ArrivalDisposition)>>> {
    if let Some(group_id) = group_id {
        complete_group(transaction, group_id).await?;
    }
    let mut ends = Vec::with_capacity(attackers.len() + holders.len());
    let mut moon_gone = false;
    for mission in &mut attackers {
        moon_gone = redirect_from_destroyed_moon(transaction, mission).await?;
    }
    let Some(lead) = attackers.first() else {
        return Err("an attack without a fleet".to_string());
    };
    let destroys = lead.mission_type == FleetMissionType::Destroy;
    let lead_id = lead.id;
    if destroys && moon_gone {
        let end = report_missing_moon(transaction, lead).await?;
        tell_attack_is_over(transaction, lead_id).await?;
        return Ok(Some(vec![(attackers.swap_remove(0), end)]));
    }
    let target = match locate_target(transaction, lead, target_owner).await? {
        Ok(target) => target,
        Err(reason) => {
            tell_attack_is_over(transaction, lead_id).await?;
            for mission in attackers {
                let end = turn_back(transaction, &mission, reason).await?;
                ends.push((mission, end));
            }
            return Ok(Some(ends));
        }
    };
    // The target and its owner are locked, so nobody else can begin to hold now.
    let locked = holders.iter().map(|holder| holder.id).collect();
    if !holding_fleets(transaction, lead_id)
        .await?
        .is_subset(&locked)
    {
        return Ok(None);
    }

    let players = attackers
        .iter()
        .chain(&holders)
        .map(|mission| mission.user_id)
        .collect::<Vec<_>>();
    let restricted = restricted_players(transaction, &players).await?;
    // ACS-009: whoever may not fight flies home, and the others go on. A fleet
    // that attacks alone is not asked again on arrival.
    let mut fighting = Vec::with_capacity(attackers.len());
    for mission in attackers {
        let refusal = if group_id.is_none() {
            None
        } else if restricted.contains(&mission.user_id) {
            Some(TurnBack::Restricted)
        } else if alliance_attack_rule(&**transaction, mission.user_id, target.owner_id)
            .await
            .map_err(|error| error.to_string())?
            != AttackRule::Allowed
        {
            Some(TurnBack::Allied)
        } else {
            None
        };
        match refusal {
            Some(reason) => {
                let end = turn_back(transaction, &mission, reason).await?;
                ends.push((mission, end));
            }
            None => fighting.push(mission),
        }
    }
    if fighting.is_empty() {
        tell_attack_is_over(transaction, lead_id).await?;
        return Ok(Some(ends));
    }
    let mut defending = Vec::with_capacity(holders.len());
    for mission in holders {
        if restricted.contains(&mission.user_id) {
            let end = turn_back(transaction, &mission, TurnBack::Restricted).await?;
            ends.push((mission, end));
        } else if fighting
            .iter()
            .all(|attacker| attacker.user_id != mission.user_id)
        {
            defending.push(mission);
        }
        // Ships do not fight those of their own owner, who left the alliance
        // since they came. They stay out of it.
    }
    ends.extend(resolve_combat_arrival(transaction, fighting, defending, &target, destroys).await?);
    Ok(Some(ends))
}

/// Why a fleet cannot do anything at its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnBack {
    /// The planet is no longer there.
    Gone,
    /// It has another owner than at launch, or one this mission is not for.
    ChangedHands,
    /// Its owner is in vacation (VAC-004).
    Protected,
    TransferLimit,
    /// The owner of the fleet may not take part (ACS-009).
    Restricted,
    /// The owner of the fleet is now allied with the target (ACS-009).
    Allied,
}

impl TurnBack {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Gone => "target_gone",
            Self::ChangedHands => "target_changed_hands",
            Self::Protected => "target_protected",
            Self::TransferLimit => "transfer_limit",
            Self::Restricted => "account_restricted",
            Self::Allied => "target_allied",
        }
    }
}

/// Lock the target planet or moon and decide whether the mission can go on.
async fn locate_target(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    expected_owner: Option<i32>,
) -> DbResult<Result<LocationState, TurnBack>> {
    let coordinates = Coordinates::new(
        mission.target_galaxy,
        mission.target_system,
        mission.target_position,
    );
    let found = match mission.target_kind {
        FleetTargetKind::Planet => {
            lock_target_planet(transaction, mission.universe_id, &coordinates).await
        }
        FleetTargetKind::Moon => {
            lock_target_moon(transaction, mission.universe_id, &coordinates).await
        }
        _ => return Err("mission target is not a planet or moon".to_string()),
    };
    let target = match found {
        // Another planet settled at the same place is not the target.
        Ok(target)
            if Some(target.planet_id) == mission.target_planet_id
                && target.moon_id == mission.target_moon_id =>
        {
            target
        }
        Ok(_) | Err(FleetWriteError::NotFound) => return Ok(Err(TurnBack::Gone)),
        Err(error) => return Err(error.to_string()),
    };
    if Some(target.owner_id) != expected_owner {
        return Err("target owner changed during resolution".to_string());
    }
    let own = target.owner_id == mission.user_id;
    let changed = mission
        .target_owner_id
        .is_some_and(|owner| owner != target.owner_id);
    if changed
        || (own && is_hostile_mission(mission.mission_type))
        || (!own && mission.mission_type == FleetMissionType::Deploy)
    {
        return Ok(Err(TurnBack::ChangedHands));
    }
    if closed_by_vacation(mission, &target) {
        return Ok(Err(TurnBack::Protected));
    }
    Ok(Ok(target))
}

/// VAC-004: a fleet that was already on its way finds the planet protected.
/// The caller holds the locks on the target and on its owner's row, so a
/// vacation cannot start or end between this check and the battle. Friendly
/// deliveries still arrive.
fn closed_by_vacation(mission: &ClaimedMission, target: &LocationState) -> bool {
    target.owner_vacation && is_hostile_mission(mission.mission_type)
}

/// Send a fleet home with everything it carries.
async fn turn_back(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    reason: TurnBack,
) -> DbResult<ArrivalDisposition> {
    notify_fleet_owner(
        transaction,
        mission,
        "mission_turned_back",
        serde_json::json!({"reason": reason.as_str()}),
    )
    .await?;
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": mission.mission_type.as_str(),
        "outcome": "turned_back",
        "reason": reason.as_str()
    })))
}

/// A fleet whose target moon was destroyed on the way goes on to the planet
/// below (MOO-047). Returns whether the moon is gone.
async fn redirect_from_destroyed_moon(
    transaction: &Transaction<'_>,
    mission: &mut ClaimedMission,
) -> DbResult<bool> {
    let Some(moon_id) = mission.target_moon_id else {
        return Ok(false);
    };
    let standing = transaction
        .query_opt(
            "SELECT id FROM moons WHERE id = $1 AND destroyed_at IS NULL FOR NO KEY UPDATE",
            &[&moon_id],
        )
        .await
        .map_err(db_error_text)?;
    if standing.is_some() {
        return Ok(false);
    }
    if mission.mission_type != FleetMissionType::Destroy {
        mission.target_kind = FleetTargetKind::Planet;
        mission.target_moon_id = None;
    }
    Ok(true)
}

async fn report_missing_moon(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    notify_fleet_owner(
        transaction,
        mission,
        "target_moon_gone",
        serde_json::json!({}),
    )
    .await?;
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "destroy", "outcome": "moon_already_gone"
    })))
}

async fn resolve_fleet_arrival(
    transaction: &Transaction<'_>,
    mission: &mut ClaimedMission,
    target_owner: Option<i32>,
) -> DbResult<ArrivalDisposition> {
    match mission.mission_type {
        FleetMissionType::Colonize => return resolve_colonization(transaction, mission).await,
        FleetMissionType::Harvest => return resolve_harvest(transaction, mission).await,
        FleetMissionType::Expedition if mission.hold_seconds > 0 => {
            return Ok(ArrivalDisposition::Holding(serde_json::json!({
                "mission": "expedition",
                "holdSeconds": mission.hold_seconds
            })));
        }
        FleetMissionType::Expedition => return resolve_expedition(transaction, mission).await,
        FleetMissionType::Trade | FleetMissionType::Treasury => {
            return resolve_delivery(transaction, mission).await;
        }
        _ => {}
    }

    redirect_from_destroyed_moon(transaction, mission).await?;
    let target = match locate_target(transaction, mission, target_owner).await? {
        Ok(target) => target,
        Err(reason) => return turn_back(transaction, mission, reason).await,
    };
    match mission.mission_type {
        FleetMissionType::Transport => {
            if super::transfer::check(
                transaction,
                mission.universe_id,
                mission.user_id,
                target.owner_id,
                [
                    mission.cargo_metal,
                    mission.cargo_crystal,
                    mission.cargo_deuterium,
                ],
                Some(mission.id),
            )
            .await
            .map_err(|error| error.to_string())?
            .is_some()
            {
                return turn_back(transaction, mission, TurnBack::TransferLimit).await;
            }
            transfer_cargo_to_target(transaction, mission, &target).await?;
            let delivered = cargo_json(mission);
            notify_fleet_owner(
                transaction,
                mission,
                "transport_arrived",
                serde_json::json!({"cargo": delivered}),
            )
            .await?;
            if target.owner_id != mission.user_id {
                notify_player(
                    transaction,
                    Notice {
                        user_id: target.owner_id,
                        kind: "fleet_arrived",
                        priority: 2,
                        subject: NoticeSubject::Fleet(mission.id),
                        metadata: serde_json::json!({
                            "event": "delivery_received",
                            "origin": mission_origin_json(mission),
                            "target": mission_target_json(mission),
                            "cargo": delivered
                        }),
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
            }
            Ok(ArrivalDisposition::Returning(serde_json::json!({
                "mission": "transport",
                "delivered": delivered
            })))
        }
        FleetMissionType::Deploy => {
            transfer_cargo_to_target(transaction, mission, &target).await?;
            let (table, location_id) =
                location_table_and_id(&target).map_err(|error| error.to_string())?;
            add_ships(transaction, table, location_id, &mission.ships).await?;
            transaction
                .execute(
                    "UPDATE fleet_mission_ships SET current_count = 0 WHERE fleet_id = $1",
                    &[&mission.id],
                )
                .await
                .map_err(db_error_text)?;
            notify_fleet_owner(
                transaction,
                mission,
                "fleet_deployed",
                serde_json::json!({"cargo": cargo_json(mission)}),
            )
            .await?;
            Ok(ArrivalDisposition::Completed(serde_json::json!({
                "mission": "deploy",
                "deployed": true
            })))
        }
        FleetMissionType::Espionage => resolve_espionage(transaction, mission, &target).await,
        FleetMissionType::AcsDefend => {
            // Only current allies may start holding and see the host's
            // approaching attacks. Settings changes don't cancel paid flights.
            if restricted_players(transaction, &[mission.user_id])
                .await?
                .contains(&mission.user_id)
                || (target.owner_id != mission.user_id
                    && !alliance_may_fight_together(
                        &**transaction,
                        mission.user_id,
                        target.owner_id,
                    )
                    .await
                    .map_err(|error| error.to_string())?)
            {
                return turn_back(transaction, mission, TurnBack::Restricted).await;
            }
            let orbit_ends_at = mission.holds_until_unix;
            if target.owner_id != mission.user_id {
                // The host can supply the guests from an alliance depot.
                try_notify_player(
                    transaction,
                    Notice {
                        user_id: target.owner_id,
                        kind: "fleet_arrived",
                        priority: 2,
                        subject: NoticeSubject::Fleet(mission.id),
                        metadata: serde_json::json!({
                            "event": "ally_holding",
                            "target": mission_target_json(mission),
                            "planetId": mission.target_planet_id,
                            "holdsUntil": orbit_ends_at
                        }),
                    },
                )
                .await?;
            }
            Ok(ArrivalDisposition::Holding(serde_json::json!({
                "mission": "acs_defend",
                "holdSeconds": mission.hold_seconds,
                "orbitEndsAt": orbit_ends_at
            })))
        }
        FleetMissionType::Attack
        | FleetMissionType::AcsAttack
        | FleetMissionType::AcsJoin
        | FleetMissionType::Destroy => {
            Err("attacks are resolved with all who take part".to_string())
        }
        FleetMissionType::Colonize | FleetMissionType::Harvest | FleetMissionType::Expedition => {
            Err("mission has no planet or moon as its target".to_string())
        }
        FleetMissionType::Trade | FleetMissionType::Treasury => {
            Err("deliveries are resolved by their agreement".to_string())
        }
    }
}

/// End an arrival or a stay: the one transition of the phase, which fails if
/// the lease or the generation is no longer ours. A stay that is cut short
/// ends now, and the flight home begins. A fleet that is only drawn into
/// the battle of another has no lease; its row has been locked since it was read.
///
/// Whether the lease is over by now does not matter: this transaction has held
/// the fleet since that was looked at, so nobody else has it. As a failure it
/// would give the fleet a pause, and others would land before it (FLT-027).
async fn persist_disposition(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    lease: Option<&str>,
    disposition: ArrivalDisposition,
) -> DbResult<()> {
    let held = mission.status == "holding";
    let (status, event_type, result) = match disposition {
        ArrivalDisposition::Returning(result) if held => ("returning", "hold_completed", result),
        ArrivalDisposition::Returning(result) => ("returning", "arrival_resolved", result),
        ArrivalDisposition::Holding(result) => ("holding", "hold_started", result),
        ArrivalDisposition::Completed(result) => ("completed", "mission_completed", result),
        ArrivalDisposition::Destroyed(result) => ("destroyed", "fleet_destroyed", result),
    };
    let cargo = mission.new_cargo.get();
    let changed = transaction
        .execute(
            "UPDATE fleets AS fleet
             SET status = $6::TEXT,
                 arrival_resolved_at = COALESCE(fleet.arrival_resolved_at, moment.now),
                 hold_resolved_at = CASE WHEN fleet.status = 'holding' THEN moment.now
                                         ELSE fleet.hold_resolved_at END,
                 return_resolved_at = CASE WHEN $6::TEXT = 'completed' THEN moment.now END,
                 terminal_at = CASE WHEN $6::TEXT IN ('completed', 'destroyed')
                                    THEN moment.now END,
                 returns_at = CASE WHEN $6::TEXT = 'returning' THEN moment.home_at
                                   ELSE fleet.returns_at END,
                 return_time = CASE WHEN $6::TEXT = 'returning'
                                    THEN moment.home_at AT TIME ZONE 'UTC'
                                    ELSE fleet.return_time END,
                 phase_due_at = CASE $6::TEXT
                     WHEN 'returning' THEN moment.home_at
                     WHEN 'holding' THEN fleet.returns_at
                         - make_interval(secs => fleet.duration_seconds::DOUBLE PRECISION)
                     ELSE fleet.phase_due_at END,
                 cargo_metal = CASE WHEN $6::TEXT = 'destroyed' THEN 0
                                    ELSE COALESCE($9, fleet.cargo_metal) END,
                 cargo_crystal = CASE WHEN $6::TEXT = 'destroyed' THEN 0
                                      ELSE COALESCE($10, fleet.cargo_crystal) END,
                 cargo_deuterium = CASE WHEN $6::TEXT = 'destroyed' THEN 0
                                        ELSE COALESCE($11, fleet.cargo_deuterium) END,
                 result = $7,
                 phase_generation = fleet.phase_generation + 1,
                 resolution_owner = NULL, resolution_expires_at = NULL
             FROM (SELECT id, clock_timestamp() AS now,
                          CASE WHEN status = 'holding' AND phase_due_at > clock_timestamp()
                               THEN clock_timestamp()
                                    + make_interval(secs => duration_seconds::DOUBLE PRECISION)
                               WHEN returns_at > arrives_at THEN returns_at
                               ELSE clock_timestamp()
                                    + make_interval(secs => duration_seconds::DOUBLE PRECISION)
                          END AS home_at
                   FROM fleets WHERE id = $1) AS moment
             WHERE fleet.id = moment.id AND fleet.universe_id = $2
               AND fleet.status = $8
               AND fleet.phase_generation = $3 AND fleet.claim_attempt = $4
               AND ($5::TEXT IS NULL OR fleet.resolution_owner = $5)",
            &[
                &mission.id,
                &mission.universe_id,
                &mission.generation,
                &mission.claim_attempt,
                &lease,
                &status,
                &Json(&result),
                &mission.status,
                &cargo.map(|cargo| cargo[0]),
                &cargo.map(|cargo| cargo[1]),
                &cargo.map(|cargo| cargo[2]),
            ],
        )
        .await
        .map_err(db_error_text)?;
    if changed != 1 {
        return Err("fleet arrival exact-once transition was lost".to_string());
    }
    append_fleet_event(
        transaction,
        mission.universe_id,
        mission.id,
        &format!(
            "{}:{}",
            if held { "hold" } else { "arrival" },
            mission.generation
        ),
        event_type,
        mission.generation,
        None,
        result,
    )
    .await
    .map_err(|error| error.to_string())
}

fn cargo_json(mission: &ClaimedMission) -> serde_json::Value {
    serde_json::json!({
        "metal": mission.cargo_metal,
        "crystal": mission.cargo_crystal,
        "deuterium": mission.cargo_deuterium
    })
}

pub(crate) async fn add_resources(
    transaction: &Transaction<'_>,
    table: &str,
    location_id: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
) -> DbResult<()> {
    let updated = transaction
        .execute(
            &format!(
                "UPDATE {table} SET metal = metal + $2, crystal = crystal + $3,
                                    deuterium = deuterium + $4 WHERE id = $1"
            ),
            &[&location_id, &metal, &crystal, &deuterium],
        )
        .await
        .map_err(db_error_text)?;
    if updated == 1 {
        Ok(())
    } else {
        Err("fleet location disappeared during resolution".to_string())
    }
}

pub(crate) async fn add_ships(
    transaction: &Transaction<'_>,
    table: &str,
    location_id: i32,
    ships: &BTreeMap<String, i64>,
) -> DbResult<()> {
    if ships
        .iter()
        .any(|(ship_type, count)| !SHIP_TYPES.contains(&ship_type.as_str()) || *count < 0)
    {
        return Err("fleet contains an unsupported persisted ship".to_string());
    }
    let changed = change_ships(transaction, table, location_id, |ship_type| {
        ships.get(ship_type).copied().unwrap_or(0)
    })
    .await
    .map_err(db_error_text)?;
    if changed {
        Ok(())
    } else {
        Err("fleet destination disappeared during ship transfer".to_string())
    }
}

// Only SQL text is shared; stock deltas and the nonnegative check are
// evaluated on every call in the same transaction as the fleet transfer.
fn ship_update_sql(table: &str) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;
    use std::sync::LazyLock;
    static PLANETS: LazyLock<String> = LazyLock::new(|| build_ship_update("planets"));
    static MOONS: LazyLock<String> = LazyLock::new(|| build_ship_update("moons"));
    match table {
        "planets" => Cow::Borrowed(PLANETS.as_str()),
        "moons" => Cow::Borrowed(MOONS.as_str()),
        _ => Cow::Owned(build_ship_update(table)),
    }
}

fn build_ship_update(table: &str) -> String {
    let new = |(index, ship_type): (usize, &&str)| format!("{ship_type} + ${}", index + 2);
    let values = SHIP_TYPES.iter().enumerate().map(new).collect::<Vec<_>>();
    let settings = SHIP_TYPES
        .iter()
        .zip(&values)
        .map(|(ship_type, value)| format!("{ship_type} = {value}"))
        .collect::<Vec<_>>();
    format!(
        "UPDATE {table} SET {settings} WHERE id = $1 AND LEAST({values}) >= 0",
        settings = settings.join(", "),
        values = values.join(", ")
    )
}

/// Changes all kinds of ships at a place with one statement, which is the same
/// text for every fleet. False if there is no such place or too few ships.
pub(crate) async fn change_ships(
    transaction: &Transaction<'_>,
    table: &str,
    location_id: i32,
    change: impl Fn(&str) -> i64,
) -> Result<bool, tokio_postgres::Error> {
    let changes = SHIP_TYPES.map(change);
    let mut params: [&(dyn ToSql + Sync); SHIP_TYPES.len() + 1] =
        [&location_id; SHIP_TYPES.len() + 1];
    for (param, change) in params[1..].iter_mut().zip(&changes) {
        *param = change;
    }
    transaction
        .execute(&ship_update_sql(table), &params)
        .await
        .map(|updated| updated == 1)
}

async fn transfer_cargo_to_target(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    target: &LocationState,
) -> DbResult<()> {
    let (table, location_id) = location_table_and_id(target).map_err(|error| error.to_string())?;
    add_resources(
        transaction,
        table,
        location_id,
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    )
    .await?;
    mission.leaves_with([0, 0, 0])
}

/// For a fleet whose phase goes on. For all others see
/// [`ClaimedMission::leaves_with`].
pub(crate) async fn set_fleet_cargo(
    transaction: &Transaction<'_>,
    fleet_id: i32,
    [metal, crystal, deuterium]: [i64; 3],
) -> DbResult<()> {
    transaction
        .execute(
            "UPDATE fleets SET cargo_metal = $2, cargo_crystal = $3, cargo_deuterium = $4
             WHERE id = $1",
            &[&fleet_id, &metal, &crystal, &deuterium],
        )
        .await
        .map(|_| ())
        .map_err(db_error_text)
}

/// Lower a player's score for destroyed units. Several players of one battle
/// must be handled in the order of their ids.
pub(crate) async fn take_points(
    transaction: &Transaction<'_>,
    user_id: i32,
    lost: &[(Unit, i64)],
) -> DbResult<()> {
    lower_score_for_units(transaction, user_id, lost)
        .await
        .map(|_| ())
        .map_err(|error| format!("score could not be lowered: {error:?}"))
}

/// Take destroyed ships from a fleet and their points from its owner.
pub(crate) async fn destroy_fleet_ships(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    ship_type: &str,
    lost: i64,
) -> DbResult<()> {
    let changed = transaction
        .execute(
            "UPDATE fleet_mission_ships SET current_count = current_count - $3
             WHERE fleet_id = $1 AND ship_type = $2 AND current_count >= $3",
            &[&mission.id, &ship_type, &lost],
        )
        .await
        .map_err(db_error_text)?;
    if changed != 1 {
        return Err(format!("fleet does not have {lost} {ship_type} to lose"));
    }
    let unit = Unit::parse(ship_type).map_err(|error| error.to_string())?;
    take_points(transaction, mission.user_id, &[(unit, lost)]).await
}

#[cfg(test)]
mod tests {
    use platform_testkit::TestDatabase;

    use crate::{AccountCreateInput, Database, FleetLaunchInput, FleetSourceKind};

    #[test]
    fn fleet_inventory_statements_reuse_the_right_table_and_every_stock_guard() {
        for table in ["planets", "moons"] {
            let sql = super::ship_update_sql(table);
            assert!(std::ptr::eq(
                sql.as_ref(),
                super::ship_update_sql(table).as_ref()
            ));
            assert!(sql.starts_with(&format!("UPDATE {table} SET ")));
            let (updates, guard) = sql.split_once(" WHERE id = $1 AND LEAST(").unwrap();
            assert!(guard.ends_with(") >= 0"));
            for (index, ship) in super::SHIP_TYPES.iter().enumerate() {
                let value = format!("{ship} + ${}", index + 2);
                assert!(updates.contains(&format!("{ship} = {value}")));
                assert!(guard
                    .split(", ")
                    .any(|part| part.trim_end_matches(") >= 0") == value));
            }
        }
    }

    /// A worker that was too slow holds a claim on a fleet that another one has
    /// brought home, to a colony that is given up since.
    #[tokio::test]
    async fn a_stale_claim_on_a_fleet_from_an_abandoned_colony_does_no_harm() {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = Database::from_database_url(&db.connection_url()).unwrap();
        let account = database
            .register_account_with_starting_state(AccountCreateInput {
                username: "Raider".to_string(),
                email: "raider@example.test".to_string(),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        let universe_id = account.universe_id.unwrap();
        let user_id = account.id.parse::<i32>().unwrap();
        let colony = client
            .query_one(
                "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position,
                                      deuterium, small_cargo)
                 SELECT user_id, universe_id, 'Colony', galaxy, system, position % 15 + 1,
                        1000000, 5
                 FROM planets WHERE user_id = $1 RETURNING id",
                &[&user_id],
            )
            .await
            .unwrap()
            .get::<_, i32>("id");
        let home = client
            .query_one(
                "SELECT galaxy, system, position FROM planets WHERE user_id = $1 AND id <> $2",
                &[&user_id, &colony],
            )
            .await
            .unwrap();
        client
            .execute(
                "INSERT INTO research (user_id, combustion_drive) VALUES ($1, 2)
                 ON CONFLICT (user_id) DO UPDATE SET combustion_drive = 2",
                &[&user_id],
            )
            .await
            .unwrap();
        database
            .launch_fleet(FleetLaunchInput {
                user_id: account.id.clone(),
                universe_id,
                command_id: "home".to_string(),
                mission_type: "transport".to_string(),
                source_kind: FleetSourceKind::Planet,
                origin_planet_id: colony.to_string(),
                origin_moon_id: None,
                target_kind: "planet".to_string(),
                target_galaxy: home.get("galaxy"),
                target_system: home.get("system"),
                target_position: home.get("position"),
                acs_group_id: None,
                ships: [("small_cargo".to_string(), 1)].into(),
                cargo_metal: 0,
                cargo_crystal: 0,
                cargo_deuterium: 0,
                speed_percent: 100,
                hold_seconds: 0,
            })
            .await
            .unwrap();
        let due = || async {
            client
                .batch_execute(
                    "UPDATE fleets SET phase_due_at = departed_at,
                            resolution_expires_at = resolution_expires_at - INTERVAL '1 hour'",
                )
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        };
        due().await;
        let result = database
            .process_due_fleet_missions("quick", 10, 30)
            .await
            .unwrap();
        assert_eq!((result.arrivals, result.failed), (1, 0), "{result:?}");
        due().await;
        let claims = database
            .claim_due_fleet_missions("slow", 10, 30)
            .await
            .unwrap();
        assert_eq!(claims[0].phase, "returning");
        database.accrue_fleet_origin(&claims[0]).await.unwrap();
        due().await;
        let result = database
            .process_due_fleet_missions("quick", 10, 30)
            .await
            .unwrap();
        assert_eq!((result.returns, result.failed), (1, 0), "{result:?}");
        database
            .abandon_colony(&account.id, &colony.to_string())
            .await
            .unwrap();

        // The slow worker goes on where it was.
        database.accrue_fleet_origin(&claims[0]).await.unwrap();
        assert_eq!(
            database
                .process_claimed_fleet_mission("slow", &claims[0])
                .await,
            Ok(None)
        );
    }
}
