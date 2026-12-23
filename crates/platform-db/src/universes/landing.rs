//! A merge that is announced first, so that universes in play can be joined.
//!
//! From the announcement nothing new starts in either universe: no fleet, trade
//! or missile. What is under way lands beside normal play, and open listings end.
//! At a time that staff choose, what still flies ends as well: deliveries and
//! missiles arrive, holding fleets leave, all others turn round, and whatever is
//! on its way home is there. When nothing is left, the universes go into
//! maintenance and the merge starts, by itself or when staff say so.
//!
//! A launch reads `universes.landing_until` from the row that it locks, so none
//! can slip past an announcement. Step 251 of the schema has the columns.

use game_universe::{validate_notice, LocalizedText, UniverseState};
use serde_json::{json, Value};
use tokio_postgres::{GenericClient, Transaction};

use super::merge::{begin_step, cancel, lock_universes, make_plan, open_merge, start_merge};
use super::{
    record_change, MergeBlocker, UniverseActor, UniverseMergeError, UniverseMergePhase,
    UniverseMergePlan, UniverseMergeProgress, UniverseRow,
};
use crate::fleet::returns::turn_fleet_round;
use crate::{notify, Database, FleetWriteError, NotificationInput};

/// Hours that fleets have to land by themselves.
pub const MIN_LANDING_HOURS: i64 = 1;
pub const MAX_LANDING_HOURS: i64 = 14 * 24;
pub const DEFAULT_LANDING_HOURS: i64 = 72;

const PLAYERS_PER_STEP: i64 = 100;
/// Players told before the look at the fleets, so that this never waits long.
const TELLING_STEPS: usize = 20;
const FLEETS_PER_STEP: i64 = 500;

/// Blockers that end while everything lands. All others need staff first.
const END_BY_THEMSELVES: &[&str] = &[
    "source_not_in_maintenance",
    "target_not_in_maintenance",
    "fleets_in_flight",
    "missiles_in_flight",
    "joint_attacks_open",
    "deliveries_running",
];

/// Why nothing can start, for the player who tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAnnouncement {
    /// What still flies then is brought home, and the merge starts.
    pub until_unix: i64,
    /// Text per language.
    pub notice: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniverseLandingInput {
    pub landing_hours: i64,
    /// Otherwise staff start the merge once nothing is under way.
    pub starts_automatically: bool,
    /// Shown to players instead of the standard text.
    pub text: LocalizedText,
}

/// What two universes still have under way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UniverseLanding {
    pub fleets: i64,
    /// Of these, the ones that failed as often as a fleet may, or that are overdue
    /// by more than a minute for whatever reason. See the list of stuck fleets.
    pub stuck_fleets: i64,
    pub missiles: i64,
    pub joint_attacks: i64,
    pub listings: i64,
    /// When the last of them would be home if nobody interfered.
    pub last_home_at_unix: Option<i64>,
}

impl UniverseLanding {
    pub fn is_over(&self) -> bool {
        self.fleets == 0 && self.missiles == 0 && self.joint_attacks == 0 && self.listings == 0
    }
}

impl Database {
    /// What an announcement would do, and what is under way. Changes nothing.
    /// The blockers of the plan are those that staff must remove first.
    pub async fn plan_universe_landing(
        &self,
        source_id: i64,
        target_id: i64,
    ) -> Result<(UniverseMergePlan, UniverseLanding), UniverseMergeError> {
        let mut plan = self.plan_universe_merge(source_id, target_id).await?;
        let landing = self.universe_landing(source_id, target_id).await?;
        keep_lasting_blockers(&mut plan, &landing);
        Ok((plan, landing))
    }

    pub async fn universe_landing(
        &self,
        source_id: i64,
        target_id: i64,
    ) -> Result<UniverseLanding, UniverseMergeError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        under_way(&**client, source_id, target_id).await
    }

    /// Announce that `source` will be merged into `target`. From the commit on
    /// nothing new starts in either.
    pub async fn announce_universe_merge(
        &self,
        source_id: i64,
        target_id: i64,
        input: &UniverseLandingInput,
        actor: UniverseActor,
    ) -> Result<UniverseMergeProgress, UniverseMergeError> {
        if !(MIN_LANDING_HOURS..=MAX_LANDING_HOURS).contains(&input.landing_hours) {
            return Err(UniverseMergeError::Invalid(format!(
                "landingHours must be between {MIN_LANDING_HOURS} and {MAX_LANDING_HOURS}"
            )));
        }
        let text = validate_notice(input.text.clone())
            .map_err(|error| UniverseMergeError::Invalid(error.0))?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        begin_step(&transaction).await?;
        // Launches under way finish first, and later ones see the announcement.
        lock_universes(&transaction, source_id, target_id).await?;
        if let Some(open) = open_merge(&*transaction).await? {
            return Err(UniverseMergeError::Running(Box::new(open)));
        }
        let mut plan = make_plan(&transaction, source_id, target_id).await?;
        let landing = under_way(&*transaction, source_id, target_id).await?;
        keep_lasting_blockers(&mut plan, &landing);
        if !plan.blockers.is_empty() {
            return Err(UniverseMergeError::Blocked(Box::new(plan)));
        }
        let moment = transaction
            .query_one(
                "SELECT until, EXTRACT(EPOCH FROM until)::BIGINT AS until_unix,
                        to_char(until AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI') AS until_text
                 FROM (SELECT date_trunc('second', clock_timestamp())
                              + $1::BIGINT * INTERVAL '1 hour' AS until) AS moment",
                &[&input.landing_hours],
            )
            .await?;
        let text = json!(text.unwrap_or_else(|| {
            game_universe::merge_notice(
                &plan.source.name,
                &plan.target.name,
                moment.get("until_text"),
            )
        }));
        let until = moment.get::<_, i64>("until_unix");
        transaction
            .execute(
                "UPDATE universes
                 SET landing_until = to_timestamp($3::BIGINT::DOUBLE PRECISION),
                     landing_notice = $4, updated_at = now()
                 WHERE id IN ($1, $2)",
                &[&source_id, &target_id, &until, &text],
            )
            .await?;
        let merge_id = transaction
            .query_one(
                "INSERT INTO universe_merges
                    (source_id, target_id, actor_user_id, actor_universe_id, plan, phase,
                     landing_until, starts_automatically)
                 VALUES ($1, $2, $3, $4, $5, 'announced',
                         to_timestamp($6::BIGINT::DOUBLE PRECISION), $7)
                 RETURNING id",
                &[
                    &source_id,
                    &target_id,
                    &actor.user_id,
                    &actor.universe_id,
                    &plan.record(),
                    &until,
                    &input.starts_automatically,
                ],
            )
            .await?
            .get::<_, i64>("id");
        let record = json!({
            "mergeId": merge_id, "source": source_id, "target": target_id, "landingUntil": until,
            "startsAutomatically": input.starts_automatically, "notice": text,
        });
        for universe_id in [source_id, target_id] {
            record_change(
                &transaction,
                universe_id,
                "merge_announced",
                actor,
                None,
                Some(record.clone()),
            )
            .await?;
        }
        let open = open_merge(&*transaction)
            .await?
            .ok_or(UniverseMergeError::NotFound)?;
        transaction.commit().await?;
        Ok(open)
    }

    /// One look at the announced merge: tell players, bring home what is late, and
    /// start the merge when nothing is left. `None` if no merge is announced.
    /// Any number of workers may do this at once.
    pub async fn advance_universe_landing(
        &self,
    ) -> Result<Option<UniverseMergeProgress>, UniverseMergeError> {
        let Some(open) = self.open_universe_merge().await? else {
            return Ok(None);
        };
        if open.phase != UniverseMergePhase::Announced {
            return Ok(None);
        }
        for _ in 0..TELLING_STEPS {
            if self.tell_players(&open).await? < PLAYERS_PER_STEP {
                break;
            }
        }
        let mut problem = self.bring_home(&open).await?;
        let landing = self
            .universe_landing(open.source_id, open.target_id)
            .await?;
        if landing.is_over() && open.starts_automatically {
            match self.start_announced_merge(&open).await {
                Ok(started) => return Ok(Some(started)),
                Err(UniverseMergeError::Busy) => {}
                // Staff see why, and the next look tries again.
                Err(error) => problem = Some(error.to_string()),
            }
        }
        self.record_landing_problem(open.merge_id, problem.as_deref())
            .await?;
        self.open_universe_merge().await
    }

    async fn record_landing_problem(
        &self,
        merge_id: i64,
        problem: Option<&str>,
    ) -> Result<(), UniverseMergeError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        client
            .execute(
                "UPDATE universe_merges SET last_error = $2, updated_at = clock_timestamp()
                 WHERE id = $1 AND phase = 'announced'",
                &[&merge_id, &problem],
            )
            .await?;
        Ok(())
    }

    async fn start_announced_merge(
        &self,
        open: &UniverseMergeProgress,
    ) -> Result<UniverseMergeProgress, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        begin_step(&transaction).await?;
        let started = start_merge(&transaction, open.source_id, open.target_id, None, None).await?;
        transaction.commit().await?;
        Ok(started)
    }

    /// A notice for some of the players of both universes. How many it were.
    async fn tell_players(&self, open: &UniverseMergeProgress) -> Result<i64, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute("SET LOCAL lock_timeout = '1s'")
            .await?;
        // Another worker, or somebody who cancels the merge, is at it.
        let Some(row) = transaction
            .query_opt(
                "SELECT merge.told_through, universe.landing_notice->>'en-US' AS text
                 FROM universe_merges AS merge
                 JOIN universes AS universe ON universe.id = merge.source_id
                 WHERE merge.id = $1 AND merge.phase = 'announced'
                 FOR UPDATE OF merge SKIP LOCKED",
                &[&open.merge_id],
            )
            .await?
        else {
            return Ok(0);
        };
        let players = transaction
            .query(
                "SELECT id FROM users
                 WHERE universe_id IN ($1, $2) AND id > $3 AND privacy_erased_at IS NULL
                 ORDER BY id LIMIT $4",
                &[
                    &open.source_id,
                    &open.target_id,
                    &row.get::<_, i32>("told_through"),
                    &PLAYERS_PER_STEP,
                ],
            )
            .await?;
        let Some(last) = players.last().map(|player| player.get::<_, i32>("id")) else {
            return Ok(0);
        };
        let metadata = json!({
            "event": "universe_merge_announced", "until": open.landing_until_unix,
            "sourceUniverseId": open.source_id, "targetUniverseId": open.target_id,
        });
        for player in &players {
            notify(
                &transaction,
                &NotificationInput {
                    metadata: Some(metadata.clone()),
                    ..NotificationInput::new(
                        player.get("id"),
                        "system_announcement",
                        "Two universes will be joined",
                        row.get("text"),
                    )
                },
            )
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        }
        transaction
            .execute(
                "UPDATE universe_merges SET told_through = $2 WHERE id = $1",
                &[&open.merge_id, &last],
            )
            .await?;
        transaction.commit().await?;
        Ok(players.len() as i64)
    }

    /// After the time for landing: end what is still under way. The schedulers
    /// then resolve it like everything that is due. Returns what went wrong with
    /// a fleet; the others are not held up by it.
    async fn bring_home(
        &self,
        open: &UniverseMergeProgress,
    ) -> Result<Option<String>, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let late = client
            .query_opt(
                "SELECT 1 FROM universe_merges
                 WHERE id = $1 AND phase = 'announced' AND landing_until <= clock_timestamp()",
                &[&open.merge_id],
            )
            .await?;
        if late.is_none() {
            return Ok(None);
        }
        let mut problem = None;
        let mut last_id = 0_i32;
        loop {
            // Both halves of a trade are agreed, and so is a transport for a
            // treasury. They arrive now. All other missions are given up.
            let outbound = client
                .query(
                    "SELECT id, universe_id, user_id FROM fleets
                     WHERE universe_id IN ($1, $2) AND id > $3 AND status = 'outbound'
                       AND mission_type NOT IN ('trade', 'treasury')
                       AND phase_due_at > clock_timestamp()
                       AND NOT universe_is_held(universe_id)
                     ORDER BY id LIMIT $4",
                    &[&open.source_id, &open.target_id, &last_id, &FLEETS_PER_STEP],
                )
                .await?;
            for fleet in &outbound {
                last_id = fleet.get("id");
                let transaction = client.transaction().await?;
                let turned = turn_fleet_round(
                    &transaction,
                    fleet.get("universe_id"),
                    fleet.get("user_id"),
                    last_id,
                    None,
                )
                .await;
                match turned {
                    Ok(()) if still_lands(&transaction, open).await? => {
                        transaction.commit().await?;
                    }
                    Ok(()) => return Ok(None),
                    // It was recalled or has arrived since the list was read.
                    Err(FleetWriteError::NotFound | FleetWriteError::Invalid(_)) => {}
                    Err(error) => problem = Some(format!("fleet {last_id}: {error}")),
                }
            }
            if outbound.len() < FLEETS_PER_STEP as usize {
                break;
            }
        }
        let transaction = client.transaction().await?;
        transaction
            .execute(
                "UPDATE fleets SET phase_due_at = clock_timestamp()
                 WHERE id IN (
                     SELECT id FROM fleets
                     WHERE universe_id IN ($1, $2)
                       AND (status IN ('holding', 'returning')
                            OR status = 'outbound' AND mission_type IN ('trade', 'treasury'))
                       AND phase_due_at > clock_timestamp()
                       AND NOT universe_is_held(universe_id)
                     ORDER BY id FOR UPDATE SKIP LOCKED)",
                &[&open.source_id, &open.target_id],
            )
            .await?;
        // Missiles cannot turn round.
        transaction
            .execute(
                "UPDATE missile_attacks SET retry_at = clock_timestamp()
                 WHERE id IN (
                     SELECT id FROM missile_attacks
                     WHERE universe_id IN ($1, $2) AND status = 'in_flight'
                       AND arrives_at > clock_timestamp()
                       AND (retry_at IS NULL OR retry_at > arrives_at)
                       AND NOT universe_is_held(universe_id)
                     ORDER BY id FOR UPDATE SKIP LOCKED)",
                &[&open.source_id, &open.target_id],
            )
            .await?;
        if still_lands(&transaction, open).await? {
            transaction.commit().await?;
        }
        Ok(problem)
    }
}

/// Whether the landing still runs. Asked after the rows of fleets are locked, as
/// a launch does, and it holds until the commit: a cancel waits for it. After a
/// cancel no fleet is turned round any more.
async fn still_lands(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<bool, UniverseMergeError> {
    let landing = transaction
        .query(
            "SELECT landing_until FROM universes WHERE id IN ($1, $2) ORDER BY id FOR SHARE",
            &[&merge.source_id, &merge.target_id],
        )
        .await?;
    Ok(landing.iter().all(|universe| {
        universe
            .get::<_, Option<std::time::SystemTime>>("landing_until")
            .is_some()
    }))
}

/// Leaves the blockers that do not end by themselves.
fn keep_lasting_blockers(plan: &mut UniverseMergePlan, landing: &UniverseLanding) {
    plan.blockers
        .retain(|blocker| !END_BY_THEMSELVES.contains(&blocker.code));
    let states = [plan.source.state, plan.target.state];
    if states.contains(&UniverseState::Creating)
        || plan.source.merged_into.is_some()
        || plan.target.merged_into.is_some()
    {
        plan.blockers.push(MergeBlocker {
            code: "universe_not_in_play",
            message: "A universe is not open yet, or was merged before",
            count: 1,
        });
    }
    if states.contains(&UniverseState::Maintenance) && !landing.is_over() {
        plan.blockers.push(MergeBlocker {
            code: "maintenance_holds_fleets",
            message: "Nothing lands during maintenance. End it first, then announce the merge",
            count: landing.fleets + landing.missiles + landing.listings + landing.joint_attacks,
        });
    }
}

pub(super) async fn under_way<C: GenericClient + Sync>(
    client: &C,
    source_id: i64,
    target_id: i64,
) -> Result<UniverseLanding, UniverseMergeError> {
    let row = client
        .query_one(
            "SELECT flying.fleets, flying.stuck, rockets.missiles,
                    (SELECT COUNT(*) FROM acs_groups
                     WHERE universe_id IN ($1, $2)
                       AND status IN ('forming', 'launched', 'arrived')) AS joint_attacks,
                    (SELECT COUNT(*) FROM market_listings
                     WHERE universe_id IN ($1, $2)
                       AND status IN ('open', 'under_way')) AS listings,
                    EXTRACT(EPOCH FROM GREATEST(flying.last_home, rockets.last_hit))::BIGINT
                        AS last_home
             FROM (SELECT COUNT(*) AS fleets,
                          COUNT(*) FILTER (WHERE failed_attempts >= 5
                              OR phase_due_at < clock_timestamp() - INTERVAL '1 minute') AS stuck,
                          MAX(GREATEST(phase_due_at,
                              CASE WHEN status = 'returning' THEN phase_due_at
                                   ELSE returns_at END)) AS last_home
                   FROM fleets WHERE universe_id IN ($1, $2)
                     AND status IN ('outbound', 'holding', 'returning')) AS flying,
                  (SELECT COUNT(*) AS missiles, MAX(arrives_at) AS last_hit
                   FROM missile_attacks
                   WHERE universe_id IN ($1, $2) AND status = 'in_flight') AS rockets",
            &[&source_id, &target_id],
        )
        .await?;
    Ok(UniverseLanding {
        fleets: row.get("fleets"),
        stuck_fleets: row.get("stuck"),
        missiles: row.get("missiles"),
        joint_attacks: row.get("joint_attacks"),
        listings: row.get("listings"),
        last_home_at_unix: row.get("last_home"),
    })
}

/// Close both universes for the start of an announced merge, and remember what
/// to go back to. The caller has locked them.
pub(super) async fn close_for_merge(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<(), UniverseMergeError> {
    transaction
        .execute(
            "UPDATE universe_merges
             SET resume_states = (SELECT jsonb_object_agg(id, state) FROM universes
                                  WHERE id IN (source_id, target_id))
             WHERE id = $1",
            &[&merge.merge_id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE universes
             SET state = 'maintenance',
                 maintenance_started_at = COALESCE(maintenance_started_at, now()),
                 maintenance_notice = COALESCE(maintenance_notice, landing_notice),
                 closed_at = NULL, landing_until = NULL, landing_notice = NULL,
                 updated_at = now()
             WHERE id IN ($1, $2)",
            &[&merge.source_id, &merge.target_id],
        )
        .await?;
    Ok(())
}

/// Give universes back to their players after an announced merge has ended or was
/// given up. The caller has locked them. Without an announcement they stay as
/// staff left them.
pub(super) async fn reopen(
    transaction: &Transaction<'_>,
    merge_id: i64,
    universes: &[i64],
) -> Result<(), UniverseMergeError> {
    transaction
        .execute(
            "UPDATE universes AS universe
             SET landing_until = NULL, landing_notice = NULL,
                 state = before.state,
                 maintenance_started_at = CASE WHEN before.state = 'maintenance'
                                               THEN universe.maintenance_started_at END,
                 maintenance_notice = CASE WHEN before.state = 'maintenance'
                                           THEN universe.maintenance_notice END,
                 closed_at = CASE WHEN before.state = 'closed'
                                  THEN COALESCE(universe.closed_at, now()) END,
                 updated_at = now()
             FROM (SELECT one.id,
                          COALESCE(merge.resume_states->>(one.id::TEXT), one.state) AS state
                   FROM universe_merges AS merge
                   JOIN universes AS one ON one.id = ANY($2)
                   WHERE merge.id = $1 AND merge.landing_until IS NOT NULL) AS before
             WHERE universe.id = before.id",
            &[&merge_id, &universes],
        )
        .await?;
    Ok(())
}

/// Give up a merge that has not switched yet, and let play go on.
pub(super) async fn give_up(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
    reason: &str,
) -> Result<UniverseMergeProgress, UniverseMergeError> {
    let cancelled = cancel(transaction, merge.merge_id, reason).await?;
    reopen(
        transaction,
        merge.merge_id,
        &[merge.source_id, merge.target_id],
    )
    .await?;
    Ok(cancelled)
}

/// What a launch, trade or missile is refused with, if a merge is announced.
pub(super) fn announcement(row: &UniverseRow) -> Option<MergeAnnouncement> {
    Some(MergeAnnouncement {
        until_unix: row.landing_until_unix?,
        notice: row.landing_notice.clone().unwrap_or_default(),
    })
}
