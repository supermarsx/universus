//! Merging one universe into another (UNI-008 to UNI-010).
//!
//! `plan_universe_merge` lists every effect and changes nothing.
//! `start_universe_merge` makes the same plan again, refuses if it is not the
//! one that was reviewed, and records the merge. `advance_universe_merge` then
//! does one short step at a time; the scheduler calls it until all is done.
//!
//! No step locks a table or a row of another universe. Everything that players
//! see changes over in one of these steps, which commits only if nothing was
//! gained or lost. What a step did not commit, the next call does again, so a
//! crash needs no repair. Step 227 of the schema describes the phases.

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::task::Poll;
use std::time::{Duration, Instant};

use game_galaxy::{nearest_free_position, Coordinates, GalaxyConfig};
use game_universe::UniverseState;
use serde_json::{json, Value};
use tokio_postgres::{error::SqlState, GenericClient, IsolationLevel, Transaction};

use super::landing::{close_for_merge, give_up, reopen, under_way};
use super::{one_universe, record_change, UniverseActor, UniverseRow, UniverseWriteError};
use crate::gameplay::lock_planet;
use crate::{load_balance_settings, notify, Database, GameplayWriteError, NotificationInput};

/// Largest map the planets table accepts.
const TABLE_BOUNDS: GalaxyConfig = GalaxyConfig {
    max_galaxies: 9,
    max_systems: 499,
    max_positions: 15,
};
const MAX_ALLIANCE_TAG: usize = 10;
const MAX_ALLIANCE_NAME: usize = 100;
/// Planets named in the text of a notice. Its data has all of them.
const LISTED_PLANETS: usize = 10;

/// Bounds of one step. A step ends after the first of the two for planets.
const PLANETS_PER_STEP: i64 = 200;
const PLANETS_AT_ONCE: usize = 25;
const STEP_TIME: Duration = Duration::from_millis(250);
const ROWS_PER_STEP: i32 = 2_000;
const NOTICES_PER_STEP: i64 = 100;
/// Tries of a step before the switch that fails for another reason than locks.
const STEP_ATTEMPTS: i32 = 3;

/// Why a merge cannot start. `$1` is the source and `$2` the target.
const BLOCKERS: &[(&str, &str, &str)] = &[
    (
        "fleets_in_flight",
        "Fleets are in flight",
        "SELECT COUNT(*) FROM fleets
         WHERE universe_id IN ($1::BIGINT, $2::BIGINT)
           AND status IN ('outbound', 'holding', 'returning')",
    ),
    (
        "missiles_in_flight",
        "Missiles are in flight",
        "SELECT COUNT(*) FROM missile_attacks
         WHERE universe_id IN ($1::BIGINT, $2::BIGINT) AND status = 'in_flight'",
    ),
    (
        "joint_attacks_open",
        "Joint missions are being prepared or fought",
        "SELECT COUNT(*) FROM acs_groups
         WHERE universe_id IN ($1::BIGINT, $2::BIGINT)
           AND status IN ('forming', 'launched', 'arrived')",
    ),
    (
        "moon_attacks_open",
        "Attacks on moons are unresolved",
        "SELECT COUNT(*) FROM rip_attack AS attack
         JOIN users AS attacker ON attacker.id = attack.attacker_id
         WHERE attacker.universe_id IN ($1::BIGINT, $2::BIGINT)
           AND attack.status = 'scheduled'",
    ),
    (
        "trades_open",
        "Trades are open",
        "SELECT COUNT(*) FROM trade_offers AS offer
         JOIN users AS seller ON seller.id = offer.seller_id
         WHERE seller.universe_id IN ($1::BIGINT, $2::BIGINT)
           AND offer.status = 'active'",
    ),
    (
        // The stored correction is encrypted for its universe and could not be
        // read in another one.
        "privacy_requests_open",
        "Privacy requests are being carried out",
        "SELECT COUNT(*) FROM gdpr_requests
         WHERE universe_id = $1::BIGINT AND $2::BIGINT IS NOT NULL
           AND (status = 'processing' OR request_payload_ciphertext IS NOT NULL)",
    ),
    (
        "deliveries_running",
        "Messages are being delivered by a worker",
        "SELECT (SELECT COUNT(*) FROM communication_outbox
                 WHERE universe_id = $1::BIGINT AND state = 'leased')
              + (SELECT COUNT(*) FROM privacy_outbox
                 WHERE universe_id = $1 AND $2::BIGINT IS NOT NULL
                   AND status = 'processing')",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeBlocker {
    pub code: &'static str,
    pub message: &'static str,
    pub count: i64,
}

/// A planet whose position is taken in the target. Its moon moves with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRelocation {
    pub planet_id: i32,
    pub planet_name: String,
    pub owner_id: i32,
    pub owner_name: String,
    pub from: Coordinates,
    pub to: Coordinates,
}

/// An alliance whose name or tag differs only in case from one in the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAllianceChange {
    pub alliance_id: i32,
    pub founder_id: i32,
    pub old_name: String,
    pub new_name: String,
    pub old_tag: String,
    pub new_tag: String,
}

/// Debris at a position where the target has a field too. The sums are added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeDebris {
    pub at: Coordinates,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UniverseMergePlan {
    pub source: UniverseRow,
    pub target: UniverseRow,
    pub blockers: Vec<MergeBlocker>,
    pub relocations: Vec<MergeRelocation>,
    pub alliance_changes: Vec<MergeAllianceChange>,
    /// Player names in both universes. Always empty while names are unique on a
    /// shard; a merge never renames an account.
    pub player_name_collisions: Vec<String>,
    pub debris_merges: Vec<MergeDebris>,
    pub players_moving: i64,
    pub planets_moving: i64,
    pub moons_moving: i64,
    /// Players of the source who are signed in and have to sign in again.
    pub sessions_ending: i64,
    /// Rows of the source per table, all of which move.
    pub rows: Value,
    /// Names exactly these relocations, renames and numbers of objects.
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UniverseMergeResult {
    pub merge_id: i64,
    pub moved_rows: Value,
    /// Sum of every stock, unit and level in the joined universe.
    pub totals: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UniverseMergePhase {
    /// Nothing new starts, and everything under way lands. See `landing`.
    Announced,
    Settling,
    Switching,
    Moving,
    Telling,
    Done,
    Cancelled,
}

impl UniverseMergePhase {
    const ALL: [Self; 7] = [
        Self::Announced,
        Self::Settling,
        Self::Switching,
        Self::Moving,
        Self::Telling,
        Self::Done,
        Self::Cancelled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Announced => "announced",
            Self::Settling => "settling",
            Self::Switching => "switching",
            Self::Moving => "moving",
            Self::Telling => "telling",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }
}

/// How far a merge has come.
#[derive(Debug, Clone, PartialEq)]
pub struct UniverseMergeProgress {
    pub merge_id: i64,
    pub source_id: i64,
    pub target_id: i64,
    pub phase: UniverseMergePhase,
    /// Of the plan that was reviewed.
    pub digest: String,
    pub planets_total: i64,
    pub planets_settled: i64,
    /// Rows found at the start. New sessions, for example, can add a few.
    pub rows_total: i64,
    pub rows_moved: i64,
    pub notices_total: i32,
    pub notices_sent: i32,
    pub requested_at_unix: i64,
    /// Of an announced merge: what still flies then is brought home.
    pub landing_until_unix: Option<i64>,
    pub starts_automatically: bool,
    /// The last step. Long ago means that no scheduler is running.
    pub updated_at_unix: i64,
    /// From here on a merge cannot be cancelled.
    pub switched_at_unix: Option<i64>,
    pub completed_at_unix: Option<i64>,
    pub cancelled_at_unix: Option<i64>,
    pub cancel_reason: Option<String>,
    /// Why the last step failed. It is tried again.
    pub last_error: Option<String>,
    pub failures: i32,
    /// Rows per table.
    pub moved_rows: Value,
    /// Sum of every stock, unit and level in the joined universe, at the end.
    pub totals: BTreeMap<String, String>,
}

const PROGRESS_COLUMNS: &str = "id, source_id, target_id, phase, plan->>'digest' AS digest,
    planets_total, planets_settled, rows_total, rows_moved,
    jsonb_array_length(notices) AS notices_total, notices_sent,
    EXTRACT(EPOCH FROM requested_at)::BIGINT AS requested_at,
    EXTRACT(EPOCH FROM landing_until)::BIGINT AS landing_until, starts_automatically,
    EXTRACT(EPOCH FROM updated_at)::BIGINT AS updated_at,
    EXTRACT(EPOCH FROM switched_at)::BIGINT AS switched_at,
    EXTRACT(EPOCH FROM completed_at)::BIGINT AS completed_at,
    EXTRACT(EPOCH FROM cancelled_at)::BIGINT AS cancelled_at,
    cancel_reason, last_error, failures, COALESCE(moved_rows, jsonb_build_object()) AS moved_rows, totals";

fn progress(row: &tokio_postgres::Row) -> Result<UniverseMergeProgress, UniverseMergeError> {
    let phase = row.get::<_, &str>("phase");
    let phase = UniverseMergePhase::ALL
        .into_iter()
        .find(|known| known.as_str() == phase)
        .ok_or_else(|| UniverseMergeError::Database(format!("unknown merge phase {phase}")))?;
    let totals = row
        .get::<_, Option<Value>>("totals")
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| UniverseMergeError::Database(error.to_string()))?
        .unwrap_or_default();
    Ok(UniverseMergeProgress {
        merge_id: row.get("id"),
        source_id: row.get("source_id"),
        target_id: row.get("target_id"),
        phase,
        digest: row.get::<_, Option<String>>("digest").unwrap_or_default(),
        planets_total: row.get("planets_total"),
        planets_settled: row.get("planets_settled"),
        rows_total: row.get("rows_total"),
        rows_moved: row.get("rows_moved"),
        notices_total: row.get("notices_total"),
        notices_sent: row.get("notices_sent"),
        requested_at_unix: row.get("requested_at"),
        landing_until_unix: row.get("landing_until"),
        starts_automatically: row.get("starts_automatically"),
        updated_at_unix: row.get("updated_at"),
        switched_at_unix: row.get("switched_at"),
        completed_at_unix: row.get("completed_at"),
        cancelled_at_unix: row.get("cancelled_at"),
        cancel_reason: row.get("cancel_reason"),
        last_error: row.get("last_error"),
        failures: row.get("failures"),
        moved_rows: row.get("moved_rows"),
        totals,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum UniverseMergeError {
    SameUniverse,
    NotFound,
    Invalid(String),
    /// See `blockers` of the plan.
    Blocked(Box<UniverseMergePlan>),
    /// The universes changed since the plan was reviewed. The new plan.
    PlanChanged(Box<UniverseMergePlan>),
    /// Another merge on this shard is not finished, or this one has gone too
    /// far to be cancelled.
    Running(Box<UniverseMergeProgress>),
    /// A total or a planet would have changed. Nothing was merged.
    NotConserved(String),
    Busy,
    Database(String),
}

impl std::fmt::Display for UniverseMergeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SameUniverse => formatter.write_str("a universe cannot be merged into itself"),
            Self::NotFound => formatter.write_str("not found"),
            Self::Invalid(message) => formatter.write_str(message),
            Self::Blocked(plan) => {
                formatter.write_str("the merge cannot run now")?;
                for blocker in &plan.blockers {
                    write!(formatter, "; {} ({})", blocker.message, blocker.count)?;
                }
                Ok(())
            }
            Self::PlanChanged(_) => {
                formatter.write_str("the universes changed since the plan was reviewed")
            }
            Self::Running(merge) => write!(
                formatter,
                "merge {} is {}",
                merge.merge_id,
                merge.phase.as_str()
            ),
            Self::NotConserved(difference) => write!(formatter, "not conserved: {difference}"),
            Self::Busy => formatter.write_str("others are using these rows"),
            Self::Database(error) => formatter.write_str(error),
        }
    }
}

impl From<UniverseWriteError> for UniverseMergeError {
    fn from(error: UniverseWriteError) -> Self {
        match error {
            UniverseWriteError::NotFound => Self::NotFound,
            UniverseWriteError::Busy => Self::Busy,
            UniverseWriteError::Invalid(message)
            | UniverseWriteError::Conflict(message)
            | UniverseWriteError::Database(message) => Self::Database(message),
        }
    }
}

impl From<tokio_postgres::Error> for UniverseMergeError {
    fn from(error: tokio_postgres::Error) -> Self {
        UniverseWriteError::from(error).into()
    }
}

impl Database {
    /// What merging `source` into `target` would do. Read only.
    pub async fn plan_universe_merge(
        &self,
        source_id: i64,
        target_id: i64,
    ) -> Result<UniverseMergePlan, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        make_plan(&transaction, source_id, target_id).await
    }

    /// Begin to merge `source` into `target` as described by the plan with this
    /// digest. Nothing has moved when this returns. An announced merge of the same
    /// universes closes them first.
    pub async fn start_universe_merge(
        &self,
        source_id: i64,
        target_id: i64,
        digest: &str,
        actor: UniverseActor,
    ) -> Result<UniverseMergeProgress, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        begin_step(&transaction).await?;
        lock_universes(&transaction, source_id, target_id).await?;
        let started = start_merge(
            &transaction,
            source_id,
            target_id,
            Some(digest),
            Some(actor),
        )
        .await?;
        transaction.commit().await?;
        Ok(started)
    }

    /// The merge of this shard that is not finished.
    pub async fn open_universe_merge(
        &self,
    ) -> Result<Option<UniverseMergeProgress>, UniverseMergeError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        open_merge(&**client).await
    }

    /// The latest merge that this universe takes or took part in.
    pub async fn universe_merge_progress(
        &self,
        universe_id: i64,
    ) -> Result<Option<UniverseMergeProgress>, UniverseMergeError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        client
            .query_opt(
                &format!(
                    "SELECT {PROGRESS_COLUMNS} FROM universe_merges
                     WHERE source_id = $1 OR target_id = $1 ORDER BY id DESC LIMIT 1"
                ),
                &[&universe_id],
            )
            .await?
            .as_ref()
            .map(progress)
            .transpose()
    }

    /// Give up a merge that has not switched yet. Nothing has to be undone. The
    /// universes of an announced one are open again.
    pub async fn cancel_universe_merge(
        &self,
        universe_id: i64,
        reason: &str,
    ) -> Result<UniverseMergeProgress, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        begin_step(&transaction).await?;
        // Universes first, as at the start and at the switch.
        let known = open_merge(&*transaction)
            .await?
            .filter(|open| [open.source_id, open.target_id].contains(&universe_id))
            .ok_or(UniverseMergeError::NotFound)?;
        lock_universes(&transaction, known.source_id, known.target_id).await?;
        let row = transaction
            .query_opt(
                &format!(
                    "SELECT {PROGRESS_COLUMNS} FROM universe_merges
                     WHERE id = $1 AND completed_at IS NULL AND cancelled_at IS NULL
                     FOR UPDATE"
                ),
                &[&known.merge_id],
            )
            .await?
            .ok_or(UniverseMergeError::NotFound)?;
        let open = progress(&row)?;
        if open.switched_at_unix.is_some() {
            return Err(UniverseMergeError::Running(Box::new(open)));
        }
        let cancelled = give_up(&transaction, &open, reason).await?;
        transaction.commit().await?;
        Ok(cancelled)
    }

    /// Do the next step of the open merge, a fraction of a second of work in one
    /// transaction. `None` if no merge has started, or another worker is at it.
    ///
    /// A step that fails changes nothing and can be tried again. One that can
    /// never succeed before the switch cancels the merge.
    pub async fn advance_universe_merge(
        &self,
    ) -> Result<Option<UniverseMergeProgress>, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        begin_step(&transaction).await?;
        let free = transaction
            .query_one(
                "SELECT pg_try_advisory_xact_lock(hashtextextended('universus:universe-merge', 0))",
                &[],
            )
            .await?
            .get::<_, bool>(0);
        if !free {
            return Ok(None);
        }
        let Some(open) = open_merge(&*transaction).await? else {
            return Ok(None);
        };
        if open.phase == UniverseMergePhase::Announced {
            return Ok(None);
        }
        let step = match open.phase {
            UniverseMergePhase::Settling => settle_some(&transaction, &open).await,
            UniverseMergePhase::Switching => switch(&transaction, &open).await,
            UniverseMergePhase::Moving => move_history(&transaction, &open).await,
            UniverseMergePhase::Telling => tell_some(&transaction, &open).await,
            UniverseMergePhase::Announced
            | UniverseMergePhase::Done
            | UniverseMergePhase::Cancelled => Ok(()),
        };
        let error = match step {
            Ok(()) => {
                let row = transaction
                    .query_one(
                        &format!(
                            "UPDATE universe_merges
                             SET updated_at = clock_timestamp(), last_error = NULL, failures = 0
                             WHERE id = $1 RETURNING {PROGRESS_COLUMNS}"
                        ),
                        &[&open.merge_id],
                    )
                    .await?;
                transaction.commit().await?;
                return progress(&row).map(Some);
            }
            Err(error) => error,
        };
        transaction.rollback().await?;
        let hopeless = open.switched_at_unix.is_none()
            && match &error {
                UniverseMergeError::Busy => false,
                UniverseMergeError::Blocked(_) | UniverseMergeError::PlanChanged(_) => true,
                _ => open.failures + 1 >= STEP_ATTEMPTS,
            };
        let transaction = client.transaction().await?;
        begin_step(&transaction).await?;
        if hopeless {
            lock_universes(&transaction, open.source_id, open.target_id).await?;
            // Staff may have cancelled meanwhile, with a reason of their own.
            if is_still_at(&transaction, &open).await? {
                give_up(&transaction, &open, &error.to_string()).await?;
            }
        } else {
            transaction
                .execute(
                    "UPDATE universe_merges
                     SET last_error = $2, failures = failures + 1, updated_at = clock_timestamp()
                     WHERE id = $1 AND completed_at IS NULL AND cancelled_at IS NULL",
                    &[&open.merge_id, &error.to_string()],
                )
                .await?;
        }
        transaction.commit().await?;
        Err(error)
    }

    /// Start a merge and do all of its steps here, for tools and tests. The
    /// gateway only starts it.
    pub async fn merge_universes(
        &self,
        source_id: i64,
        target_id: i64,
        digest: &str,
        actor: UniverseActor,
    ) -> Result<UniverseMergeResult, UniverseMergeError> {
        let started = self
            .start_universe_merge(source_id, target_id, digest, actor)
            .await?;
        loop {
            let step = self.advance_universe_merge().await;
            let now = match step {
                Ok(Some(now)) => now,
                Ok(None) | Err(_) => {
                    let known = self
                        .universe_merge_progress(source_id)
                        .await?
                        .ok_or(UniverseMergeError::NotFound)?;
                    if known.phase == UniverseMergePhase::Cancelled {
                        return Err(match step {
                            Err(error) => error,
                            Ok(_) => UniverseMergeError::Database(
                                known.cancel_reason.unwrap_or_default(),
                            ),
                        });
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    known
                }
            };
            if now.phase == UniverseMergePhase::Done {
                return Ok(UniverseMergeResult {
                    merge_id: started.merge_id,
                    moved_rows: now.moved_rows,
                    totals: now.totals,
                });
            }
        }
    }
}

/// Record the merge, and for an announced one close its universes. Without a
/// digest the plan of this moment holds, without an actor the one who announced
/// it. If this fails, the caller rolls back.
pub(super) async fn start_merge(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
    digest: Option<&str>,
    actor: Option<UniverseActor>,
) -> Result<UniverseMergeProgress, UniverseMergeError> {
    lock_universes(transaction, source_id, target_id).await?;
    let announced = match open_merge(transaction).await? {
        Some(open)
            if open.phase == UniverseMergePhase::Announced
                && (open.source_id, open.target_id) == (source_id, target_id) =>
        {
            close_for_merge(transaction, &open).await?;
            Some(open.merge_id)
        }
        Some(open) => return Err(UniverseMergeError::Running(Box::new(open))),
        None => None,
    };
    let mut plan = make_plan(transaction, source_id, target_id).await?;
    if announced.is_some() {
        // Listings of other merges move along. These players were told that
        // theirs end.
        let landing = under_way(transaction, source_id, target_id).await?;
        if landing.listings > 0 {
            plan.blockers.push(MergeBlocker {
                code: "listings_open",
                message: "Trades are not finished",
                count: landing.listings,
            });
        }
    }
    if !plan.blockers.is_empty() {
        return Err(UniverseMergeError::Blocked(Box::new(plan)));
    }
    if digest.is_some_and(|digest| plan.digest != digest) {
        return Err(UniverseMergeError::PlanChanged(Box::new(plan)));
    }
    let rows_total = plan
        .rows
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(Value::as_i64)
        .sum::<i64>()
        // Combined with the field at the same place instead of moved.
        - i64::try_from(plan.debris_merges.len()).unwrap_or(0);
    let merge_id = match announced {
        Some(merge_id) => merge_id,
        None => {
            let actor = actor.ok_or_else(|| {
                UniverseMergeError::Database("a merge without an actor".to_string())
            })?;
            transaction
                .query_one(
                    "INSERT INTO universe_merges
                        (source_id, target_id, actor_user_id, actor_universe_id, plan)
                     VALUES ($1, $2, $3, $4, $5) RETURNING id",
                    &[
                        &source_id,
                        &target_id,
                        &actor.user_id,
                        &actor.universe_id,
                        &plan.record(),
                    ],
                )
                .await?
                .get("id")
        }
    };
    let row = transaction
        .query_one(
            &format!(
                "UPDATE universe_merges
                 SET phase = 'settling', plan = $2, source_speed = $3, target_speed = $4,
                     planets_total = $5, rows_total = $6, notices = $7,
                     actor_user_id = COALESCE($8, actor_user_id),
                     actor_universe_id = CASE WHEN $8::INTEGER IS NULL
                                              THEN actor_universe_id ELSE $9 END,
                     last_error = NULL, failures = 0, updated_at = clock_timestamp()
                 WHERE id = $1 RETURNING {PROGRESS_COLUMNS}, actor_user_id, actor_universe_id"
            ),
            &[
                &merge_id,
                &plan.record(),
                &plan.source.speed,
                &plan.target.speed,
                &plan.planets_moving,
                &rows_total,
                &json!(notices(&plan)),
                &actor.map(|actor| actor.user_id),
                &actor.and_then(|actor| actor.universe_id),
            ],
        )
        .await?;
    if announced.is_some() {
        let actor = UniverseActor {
            user_id: row.get("actor_user_id"),
            universe_id: row.get("actor_universe_id"),
        };
        let record = json!({"mergeId": merge_id, "source": source_id, "target": target_id,
                            "byItself": digest.is_none()});
        for universe_id in [source_id, target_id] {
            let record = Some(record.clone());
            record_change(
                transaction,
                universe_id,
                "merge_started",
                actor,
                None,
                record,
            )
            .await?;
        }
    }
    progress(&row)
}

/// Settings of every transaction of a merge. It gives up a lock soon, because
/// others queue behind it, and its rows are no events for the windows of players.
pub(super) async fn begin_step(transaction: &Transaction<'_>) -> Result<(), UniverseMergeError> {
    transaction
        .batch_execute(
            "SET LOCAL lock_timeout = '1s';
             SET LOCAL universus.live_events = 'off'",
        )
        .await?;
    Ok(())
}

/// No launch, registration or change of a setting can start meanwhile.
pub(super) async fn lock_universes(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<(), UniverseMergeError> {
    transaction
        .query(
            "SELECT id FROM universes WHERE id IN ($1, $2) ORDER BY id FOR UPDATE",
            &[&source_id, &target_id],
        )
        .await?;
    Ok(())
}

pub(super) async fn open_merge<C: GenericClient + Sync>(
    client: &C,
) -> Result<Option<UniverseMergeProgress>, UniverseMergeError> {
    client
        .query_opt(
            &format!(
                "SELECT {PROGRESS_COLUMNS} FROM universe_merges
                 WHERE completed_at IS NULL AND cancelled_at IS NULL"
            ),
            &[],
        )
        .await?
        .as_ref()
        .map(progress)
        .transpose()
}

/// Whether the merge is in the phase it was read in. The caller has locked the
/// universes, as a cancel does, so the answer holds until the commit.
async fn is_still_at(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<bool, UniverseMergeError> {
    Ok(transaction
        .query_opt(
            "SELECT 1 FROM universe_merges WHERE id = $1 AND phase = $2",
            &[&merge.merge_id, &merge.phase.as_str()],
        )
        .await?
        .is_some())
}

/// Whether this universe is part of a merge that has started and must stay as it
/// is. Until then staff may still change it.
pub(super) async fn is_merging(
    transaction: &Transaction<'_>,
    universe_id: i64,
) -> Result<bool, UniverseWriteError> {
    Ok(transaction
        .query_opt(
            "SELECT 1 FROM universe_merges
             WHERE completed_at IS NULL AND cancelled_at IS NULL
               AND phase <> 'announced' AND $1 IN (source_id, target_id)",
            &[&universe_id],
        )
        .await?
        .is_some())
}

pub(super) async fn cancel(
    transaction: &Transaction<'_>,
    merge_id: i64,
    reason: &str,
) -> Result<UniverseMergeProgress, UniverseMergeError> {
    let row = transaction
        .query_one(
            &format!(
                "UPDATE universe_merges
                 SET phase = 'cancelled', cancelled_at = clock_timestamp(), cancel_reason = $2,
                     updated_at = clock_timestamp()
                 WHERE id = $1 RETURNING {PROGRESS_COLUMNS}"
            ),
            &[&merge_id, &reason],
        )
        .await?;
    progress(&row)
}

async fn enter(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
    phase: UniverseMergePhase,
) -> Result<(), UniverseMergeError> {
    transaction
        .execute(
            "UPDATE universe_merges SET phase = $2 WHERE id = $1",
            &[&merge.merge_id, &phase.as_str()],
        )
        .await?;
    Ok(())
}

/// Production so far belongs to the speed of the old universe. What a planet
/// makes between this and the switch is credited when it is next read, at the
/// old speed as well (`planets.merge_id`).
async fn settle_some(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<(), UniverseMergeError> {
    let planets = transaction
        .query(
            "SELECT id, user_id FROM planets
             WHERE universe_id = $1
               AND id > (SELECT settled_through FROM universe_merges WHERE id = $2)
             ORDER BY id LIMIT $3",
            &[&merge.source_id, &merge.merge_id, &PLANETS_PER_STEP],
        )
        .await?;
    let start = Instant::now();
    let mut settled = 0_i64;
    let mut through = None;
    for some in planets.chunks(PLANETS_AT_ONCE) {
        settle_together(transaction, some).await?;
        settled += some.len() as i64;
        through = some.last().map(|planet| planet.get::<_, i32>("id"));
        if start.elapsed() >= STEP_TIME {
            break;
        }
    }
    if let Some(through) = through {
        transaction
            .execute(
                "UPDATE universe_merges
                 SET settled_through = $2, planets_settled = planets_settled + $3 WHERE id = $1",
                &[&merge.merge_id, &through, &settled],
            )
            .await?;
    } else {
        enter(transaction, merge, UniverseMergePhase::Switching).await?;
    }
    Ok(())
}

/// Settles planets on one connection without waiting for each answer before the
/// next question, which takes most of the time otherwise. They are locked in the
/// order of the list.
async fn settle_together(
    transaction: &Transaction<'_>,
    planets: &[tokio_postgres::Row],
) -> Result<(), UniverseMergeError> {
    let mut running = planets
        .iter()
        .map(|planet| {
            Some(Box::pin(lock_planet(
                transaction,
                planet.get("user_id"),
                planet.get("id"),
                None,
            )))
        })
        .collect::<Vec<_>>();
    let mut errors = Vec::new();
    std::future::poll_fn(|context| {
        for entry in &mut running {
            let Some(work) = entry else { continue };
            if let Poll::Ready(result) = work.as_mut().poll(context) {
                *entry = None;
                match result {
                    // Abandoned since the list was read.
                    Ok(_) | Err(GameplayWriteError::NotFound) => {}
                    Err(error) => errors.push(error),
                }
            }
        }
        if running.iter().all(Option::is_none) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    // After the first error the transaction refuses everything else.
    let aborted = SqlState::IN_FAILED_SQL_TRANSACTION.code();
    let cause = errors
        .iter()
        .position(
            |error| !matches!(error, GameplayWriteError::Database(text) if text.contains(aborted)),
        )
        .unwrap_or(0);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(UniverseWriteError::from(errors.swap_remove(cause)).into())
    }
}

/// Players and places get their new universe, all of them or none.
async fn switch(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<(), UniverseMergeError> {
    let (source_id, target_id) = (merge.source_id, merge.target_id);
    lock_universes(transaction, source_id, target_id).await?;
    // A cancel that had the universes first has won.
    if !is_still_at(transaction, merge).await? {
        return Err(UniverseMergeError::Busy);
    }
    let plan = make_plan(transaction, source_id, target_id).await?;
    if !plan.blockers.is_empty() {
        return Err(UniverseMergeError::Blocked(Box::new(plan)));
    }
    if plan.digest != merge.digest {
        return Err(UniverseMergeError::PlanChanged(Box::new(plan)));
    }
    let mut moving = Vec::new();
    for sql in [
        "SELECT id FROM users WHERE universe_id = $1 ORDER BY id FOR UPDATE",
        "SELECT id FROM planets WHERE universe_id = $1 ORDER BY id FOR UPDATE",
        "SELECT id FROM moons WHERE universe_id = $1 ORDER BY id FOR UPDATE",
    ] {
        moving.push(
            transaction
                .query(sql, &[&source_id])
                .await?
                .iter()
                .map(|row| row.get::<_, i32>("id"))
                .collect::<Vec<_>>(),
        );
    }
    let both = [source_id, target_id];
    let before = fingerprint(transaction, &moving, &both).await?;

    relocate_planets(transaction, &plan.relocations).await?;
    combine_debris(transaction, source_id, target_id).await?;
    rename_alliances(transaction, &plan.alliance_changes).await?;
    transaction
        .query_one("SELECT universe_merge_switch($1)", &[&merge.merge_id])
        .await?;

    let after = fingerprint(transaction, &moving, &both).await?;
    if let Some(((name, before), (_, after))) = before
        .iter()
        .zip(&after)
        .find(|(before, after)| before != after)
    {
        return Err(UniverseMergeError::NotConserved(format!(
            "{name} were {before} and would be {after}"
        )));
    }
    // The sessions of the source ended here.
    transaction
        .query_one("SELECT live_universe_changed($1)", &[&source_id])
        .await?;
    enter(transaction, merge, UniverseMergePhase::Moving).await
}

async fn move_history(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<(), UniverseMergeError> {
    let moved = transaction
        .query_one(
            "SELECT universe_merge_move_history($1, $2)",
            &[&merge.merge_id, &ROWS_PER_STEP],
        )
        .await?
        .get::<_, i64>(0);
    if moved == 0 {
        enter(transaction, merge, UniverseMergePhase::Telling).await?;
    }
    Ok(())
}

/// Some of the notices, and the end of the merge after the last one.
async fn tell_some(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<(), UniverseMergeError> {
    let notices = transaction
        .query(
            "SELECT (notice->>'userId')::INTEGER AS user_id, notice->>'title' AS title,
                    notice->>'message' AS message, notice->'metadata' AS metadata
             FROM universe_merges,
                    jsonb_array_elements(notices) WITH ORDINALITY AS entry (notice, place)
             WHERE id = $1 AND place > notices_sent ORDER BY place LIMIT $2",
            &[&merge.merge_id, &NOTICES_PER_STEP],
        )
        .await?;
    if notices.is_empty() {
        return finish(transaction, merge).await;
    }
    for row in &notices {
        notify(
            transaction,
            &NotificationInput {
                metadata: Some(row.get("metadata")),
                ..NotificationInput::new(
                    row.get("user_id"),
                    "universe_merged",
                    row.get("title"),
                    row.get("message"),
                )
            },
        )
        .await
        .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
    }
    transaction
        .execute(
            "UPDATE universe_merges SET notices_sent = notices_sent + $2 WHERE id = $1",
            &[&merge.merge_id, &(notices.len() as i32)],
        )
        .await?;
    Ok(())
}

async fn finish(
    transaction: &Transaction<'_>,
    merge: &UniverseMergeProgress,
) -> Result<(), UniverseMergeError> {
    let (source_id, target_id) = (merge.source_id, merge.target_id);
    let totals = holdings(transaction, target_id).await?;
    lock_universes(transaction, source_id, target_id).await?;
    let left = transaction
        .query_one("SELECT universe_row_counts($1) AS counts", &[&source_id])
        .await?
        .get::<_, Value>("counts");
    if left != json!({}) {
        // Written for the old universe while its history moved.
        return enter(transaction, merge, UniverseMergePhase::Moving).await;
    }
    transaction
        .execute(
            "UPDATE universes
             SET state = 'closed', registration_open = FALSE, merged_into = $2,
                 maintenance_started_at = NULL, maintenance_notice = NULL,
                 closed_at = now(), updated_at = now()
             WHERE id = $1",
            &[&source_id, &target_id],
        )
        .await?;
    // Players of an announced merge need not wait for staff.
    reopen(transaction, merge.merge_id, &[target_id]).await?;
    let actor = transaction
        .query_one(
            "UPDATE universe_merges
             SET phase = 'done', completed_at = clock_timestamp(), totals = $2 WHERE id = $1
             RETURNING actor_user_id, actor_universe_id",
            &[&merge.merge_id, &json!(totals)],
        )
        .await?;
    let actor = UniverseActor {
        user_id: actor.get("actor_user_id"),
        universe_id: actor.get("actor_universe_id"),
    };
    let record = json!({"mergeId": merge.merge_id, "source": source_id, "target": target_id});
    for universe_id in [source_id, target_id] {
        record_change(
            transaction,
            universe_id,
            "merged",
            actor,
            None,
            Some(record.clone()),
        )
        .await?;
    }
    transaction
        .query_one("SELECT live_universe_changed($1)", &[&target_id])
        .await?;
    Ok(())
}

impl UniverseMergePlan {
    /// The effects that a person reviews, for the digest and the history.
    fn effects(&self) -> Value {
        json!({
            "source": self.source.id,
            "target": self.target.id,
            "players": self.players_moving,
            "planets": self.planets_moving,
            "moons": self.moons_moving,
            "relocations": self.relocations.iter().map(|planet| json!({
                "planetId": planet.planet_id,
                "from": planet.from.to_string(),
                "to": planet.to.to_string(),
            })).collect::<Vec<_>>(),
            "alliances": self.alliance_changes.iter().map(|change| json!({
                "allianceId": change.alliance_id,
                "oldName": change.old_name, "newName": change.new_name,
                "oldTag": change.old_tag, "newTag": change.new_tag,
            })).collect::<Vec<_>>(),
            "debris": self.debris_merges.iter()
                .map(|field| field.at.to_string()).collect::<Vec<_>>(),
            "speed": [self.source.speed, self.target.speed],
            "fleetSpeed": [self.source.fleet_speed_multiplier_milli,
                           self.target.fleet_speed_multiplier_milli],
        })
    }

    pub(super) fn record(&self) -> Value {
        let mut record = self.effects();
        record["digest"] = json!(self.digest);
        record["rows"] = self.rows.clone();
        record
    }
}

pub(super) async fn make_plan(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<UniverseMergePlan, UniverseMergeError> {
    if source_id == target_id {
        return Err(UniverseMergeError::SameUniverse);
    }
    let source = one_universe(transaction, source_id).await?;
    let target = one_universe(transaction, target_id).await?;

    let mut blockers = Vec::new();
    // The start of an announced merge closes both itself.
    let announced = open_merge(transaction).await?.is_some_and(|open| {
        open.phase == UniverseMergePhase::Announced
            && (open.source_id, open.target_id) == (source_id, target_id)
    });
    for (universe, code, message) in [
        (
            &source,
            "source_not_in_maintenance",
            "The universe to dissolve is not in maintenance",
        ),
        (
            &target,
            "target_not_in_maintenance",
            "The receiving universe is not in maintenance",
        ),
    ] {
        if universe.state != UniverseState::Maintenance && !announced {
            blockers.push(MergeBlocker {
                code,
                message,
                count: 1,
            });
        }
    }
    for (code, message, sql) in BLOCKERS {
        let count = transaction
            .query_one(*sql, &[&source_id, &target_id])
            .await?
            .get::<_, i64>(0);
        if count > 0 {
            blockers.push(MergeBlocker {
                code,
                message,
                count,
            });
        }
    }

    let player_name_collisions = transaction
        .query(
            "SELECT mine.username FROM users AS mine
             JOIN users AS theirs
               ON lower(btrim(theirs.username)) = lower(btrim(mine.username))
              AND theirs.universe_id = $2
             WHERE mine.universe_id = $1 ORDER BY mine.username",
            &[&source_id, &target_id],
        )
        .await?
        .iter()
        .map(|row| row.get::<_, String>("username"))
        .collect::<Vec<_>>();
    if !player_name_collisions.is_empty() {
        blockers.push(MergeBlocker {
            code: "player_names_collide",
            message: "Players in both universes have the same name",
            count: player_name_collisions.len() as i64,
        });
    }

    let (relocations, without_place) = plan_relocations(transaction, source_id, target_id).await?;
    if without_place > 0 {
        blockers.push(MergeBlocker {
            code: "no_free_position",
            message: "The receiving universe has no room for all planets",
            count: without_place,
        });
    }
    let alliance_changes = plan_alliances(transaction, source_id, target_id).await?;
    let debris_merges = transaction
        .query(
            "SELECT mine.galaxy, mine.system, mine.position,
                    COALESCE(mine.metal, 0) AS metal, COALESCE(mine.crystal, 0) AS crystal,
                    mine.deuterium
             FROM debris_fields AS mine
             JOIN debris_fields AS theirs USING (galaxy, system, position)
             WHERE mine.universe_id = $1 AND theirs.universe_id = $2
             ORDER BY 1, 2, 3",
            &[&source_id, &target_id],
        )
        .await?
        .iter()
        .map(|row| MergeDebris {
            at: coordinates(row),
            metal: row.get("metal"),
            crystal: row.get("crystal"),
            deuterium: row.get("deuterium"),
        })
        .collect();
    let counts = transaction
        .query_one(
            "SELECT (SELECT COUNT(*) FROM users WHERE universe_id = $1) AS players,
                    (SELECT COUNT(*) FROM planets WHERE universe_id = $1) AS planets,
                    (SELECT COUNT(*) FROM moons WHERE universe_id = $1
                       AND destroyed_at IS NULL) AS moons,
                    (SELECT COUNT(*) FROM auth_sessions WHERE universe_id = $1
                       AND revoked_at IS NULL) AS sessions,
                    universe_row_counts($1) AS rows",
            &[&source_id],
        )
        .await?;

    let mut plan = UniverseMergePlan {
        source,
        target,
        blockers,
        relocations,
        alliance_changes,
        player_name_collisions,
        debris_merges,
        players_moving: counts.get("players"),
        planets_moving: counts.get("planets"),
        moons_moving: counts.get("moons"),
        sessions_ending: counts.get("sessions"),
        rows: counts.get("rows"),
        digest: String::new(),
    };
    plan.digest = transaction
        .query_one(
            "SELECT encode(sha256(convert_to($1::TEXT, 'UTF8')), 'hex') AS digest",
            &[&plan.effects().to_string()],
        )
        .await?
        .get("digest");
    Ok(plan)
}

fn coordinates(row: &tokio_postgres::Row) -> Coordinates {
    Coordinates::new(row.get("galaxy"), row.get("system"), row.get("position"))
}

/// Occupied positions of every system, one bit each. A dense universe is asked
/// about millions of them.
struct Places(Vec<u16>);

impl Default for Places {
    fn default() -> Self {
        let systems = TABLE_BOUNDS.max_galaxies * TABLE_BOUNDS.max_systems;
        Self(vec![0; systems as usize])
    }
}

impl Places {
    fn slot(at: Coordinates) -> usize {
        ((at.galaxy - 1) * TABLE_BOUNDS.max_systems + at.system - 1) as usize
    }

    fn has(&self, at: Coordinates) -> bool {
        self.0[Self::slot(at)] & (1 << at.position) != 0
    }

    fn take(&mut self, at: Coordinates) {
        self.0[Self::slot(at)] |= 1 << at.position;
    }
}

/// New places for the planets that collide, and how many found none. Every
/// planet that can stay where it is does.
async fn plan_relocations(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<(Vec<MergeRelocation>, i64), UniverseMergeError> {
    let mut occupied = transaction
        .query(
            "SELECT DISTINCT galaxy, system, position FROM planets
             WHERE universe_id IN ($1, $2)",
            &[&source_id, &target_id],
        )
        .await?
        .iter()
        .map(coordinates)
        .fold(Places::default(), |mut places, at| {
            places.take(at);
            places
        });
    let fleet = load_balance_settings(transaction)
        .await
        .map_err(|error| UniverseMergeError::Database(error.to_string()))?
        .fleet;
    let bounds = GalaxyConfig {
        max_galaxies: fleet.max_galaxies.min(TABLE_BOUNDS.max_galaxies),
        max_systems: fleet.max_systems.min(TABLE_BOUNDS.max_systems),
        max_positions: fleet.max_positions.min(TABLE_BOUNDS.max_positions),
    };
    let colliding = transaction
        .query(
            "SELECT mine.id, mine.name, mine.galaxy, mine.system, mine.position,
                    mine.user_id, owner.username
             FROM planets AS mine
             JOIN planets AS theirs USING (galaxy, system, position)
             JOIN users AS owner ON owner.id = mine.user_id
             WHERE mine.universe_id = $1 AND theirs.universe_id = $2
             ORDER BY mine.id",
            &[&source_id, &target_id],
        )
        .await?;
    let mut relocations = Vec::with_capacity(colliding.len());
    let mut without_place = 0;
    for row in &colliding {
        let from = coordinates(row);
        let Some(to) = nearest_free_position(from, &bounds, |at| !occupied.has(at)) else {
            without_place += 1;
            continue;
        };
        occupied.take(to);
        relocations.push(MergeRelocation {
            planet_id: row.get("id"),
            planet_name: row.get("name"),
            owner_id: row.get("user_id"),
            owner_name: row.get("username"),
            from,
            to,
        });
    }
    Ok((relocations, without_place))
}

/// An alliance belongs to the universe of its founder. The one that joins gets
/// a number behind its name or tag, whichever collides.
async fn plan_alliances(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<Vec<MergeAllianceChange>, UniverseMergeError> {
    // `disbanded_at` is read through JSON because it arrives with a later step.
    let rows = transaction
        .query(
            "SELECT alliance.id, alliance.name, alliance.tag, alliance.founder_id,
                    founder.universe_id
             FROM alliances AS alliance
             JOIN users AS founder ON founder.id = alliance.founder_id
             WHERE to_jsonb(alliance)->>'disbanded_at' IS NULL
               AND founder.universe_id IN ($1, $2)
             ORDER BY alliance.id",
            &[&source_id, &target_id],
        )
        .await?;
    // Names are unique in a universe. A new one must be free in both: it is
    // given before the alliance changes over.
    let mut names = HashSet::new();
    let mut tags = HashSet::new();
    let (mut target_names, mut target_tags) = (HashSet::new(), HashSet::new());
    for row in &rows {
        let name = row.get::<_, String>("name").to_lowercase();
        let tag = row.get::<_, String>("tag").to_lowercase();
        if row.get::<_, i64>("universe_id") == target_id {
            target_names.insert(name.clone());
            target_tags.insert(tag.clone());
        }
        names.insert(name);
        tags.insert(tag);
    }
    let mut changes = Vec::new();
    for row in &rows {
        if row.get::<_, i64>("universe_id") != source_id {
            continue;
        }
        let old_name = row.get::<_, String>("name");
        let old_tag = row.get::<_, String>("tag");
        let new_name = if target_names.contains(&old_name.to_lowercase()) {
            numbered(&old_name, " ", MAX_ALLIANCE_NAME, &mut names)
        } else {
            old_name.clone()
        };
        let new_tag = if target_tags.contains(&old_tag.to_lowercase()) {
            numbered(&old_tag, "", MAX_ALLIANCE_TAG, &mut tags)
        } else {
            old_tag.clone()
        };
        if new_name != old_name || new_tag != old_tag {
            changes.push(MergeAllianceChange {
                alliance_id: row.get("id"),
                founder_id: row.get("founder_id"),
                old_name,
                new_name,
                old_tag,
                new_tag,
            });
        }
    }
    Ok(changes)
}

/// `text` with the lowest number from 2 that is not taken, within `limit`
/// characters. The result is added to `taken`.
fn numbered(text: &str, separator: &str, limit: usize, taken: &mut HashSet<String>) -> String {
    let mut number = 2_u32;
    loop {
        let suffix = format!("{separator}{number}");
        let kept = text.chars().take(limit - suffix.len()).collect::<String>();
        let candidate = format!("{}{suffix}", kept.trim_end());
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        number += 1;
    }
}

async fn relocate_planets(
    transaction: &Transaction<'_>,
    relocations: &[MergeRelocation],
) -> Result<(), UniverseMergeError> {
    let column =
        |value: fn(&MergeRelocation) -> i32| relocations.iter().map(value).collect::<Vec<_>>();
    transaction
        .execute(
            "UPDATE planets SET galaxy = new.galaxy, system = new.system, position = new.position
             FROM unnest($1::INTEGER[], $2::INTEGER[], $3::INTEGER[], $4::INTEGER[])
                 AS new (id, galaxy, system, position)
             WHERE planets.id = new.id",
            &[
                &column(|planet| planet.planet_id),
                &column(|planet| planet.to.galaxy),
                &column(|planet| planet.to.system),
                &column(|planet| planet.to.position),
            ],
        )
        .await?;
    Ok(())
}

async fn combine_debris(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<(), UniverseMergeError> {
    transaction
        .execute(
            "WITH taken AS (
                 DELETE FROM debris_fields AS mine
                 USING debris_fields AS theirs
                 WHERE mine.universe_id = $1 AND theirs.universe_id = $2
                   AND (mine.galaxy, mine.system, mine.position)
                     = (theirs.galaxy, theirs.system, theirs.position)
                 RETURNING theirs.id, mine.metal, mine.crystal, mine.deuterium
             )
             UPDATE debris_fields AS field
             SET metal = COALESCE(field.metal, 0) + COALESCE(taken.metal, 0),
                 crystal = COALESCE(field.crystal, 0) + COALESCE(taken.crystal, 0),
                 deuterium = field.deuterium + taken.deuterium,
                 updated_at = now()
             FROM taken WHERE field.id = taken.id",
            &[&source_id, &target_id],
        )
        .await?;
    Ok(())
}

async fn rename_alliances(
    transaction: &Transaction<'_>,
    changes: &[MergeAllianceChange],
) -> Result<(), UniverseMergeError> {
    for change in changes {
        transaction
            .execute(
                "UPDATE alliances SET name = $2, tag = $3 WHERE id = $1",
                &[&change.alliance_id, &change.new_name, &change.new_tag],
            )
            .await?;
    }
    Ok(())
}

/// The rows that move, by their ids, without the universe and place, and the
/// debris of both universes. Equal before and after the switch.
async fn fingerprint(
    transaction: &Transaction<'_>,
    moving: &[Vec<i32>],
    universes: &[i64],
) -> Result<Vec<(&'static str, String)>, UniverseMergeError> {
    let mut parts = Vec::new();
    for (ids, (name, table, left_out)) in moving.iter().zip([
        ("players", "users", "universe_id,auth_epoch"),
        (
            "planets",
            "planets",
            "universe_id,merge_id,galaxy,system,position",
        ),
        ("moons", "moons", "universe_id"),
    ]) {
        let row = transaction
            .query_one(
                &format!(
                    "SELECT COUNT(*) || ' as ' || COALESCE(md5(string_agg(
                                md5((to_jsonb(entry) - string_to_array('{left_out}', ','))::TEXT),
                                '' ORDER BY id)), '')
                     FROM {table} AS entry WHERE id = ANY($1)"
                ),
                &[ids],
            )
            .await?;
        parts.push((name, row.get(0)));
    }
    let debris = transaction
        .query_one(
            "SELECT concat_ws(' ', COALESCE(SUM(metal), 0), COALESCE(SUM(crystal), 0),
                                   COALESCE(SUM(deuterium), 0))
             FROM debris_fields WHERE universe_id = ANY($1)",
            &[&universes],
        )
        .await?;
    parts.push(("debris", debris.get(0)));
    Ok(parts)
}

/// What a universe holds: the sum of each numeric column that is a stock, unit,
/// level or score.
/// Columns are found in the rows themselves, so units and buildings added later
/// are covered.
async fn holdings(
    transaction: &Transaction<'_>,
    universe_id: i64,
) -> Result<BTreeMap<String, String>, UniverseMergeError> {
    Ok(transaction
        .query(
            "WITH entry AS (
                 SELECT 'planets' AS kind,
                        to_jsonb(planet) - ARRAY['id', 'user_id', 'universe_id', 'merge_id',
                                                 'galaxy', 'system', 'position'] AS body
                 FROM planets AS planet WHERE universe_id = $1
                 UNION ALL
                 SELECT 'moons', to_jsonb(moon) - ARRAY['id', 'user_id', 'planet_id', 'universe_id']
                 FROM moons AS moon WHERE universe_id = $1
                 UNION ALL
                 SELECT 'debris', jsonb_build_object('metal', COALESCE(metal, 0),
                            'crystal', COALESCE(crystal, 0), 'deuterium', deuterium)
                 FROM debris_fields WHERE universe_id = $1
                 UNION ALL
                 SELECT 'players', jsonb_build_object('darkMatter', COALESCE(player.dark_matter, 0),
                            'score', COALESCE(score.total_score, 0))
                 FROM users AS player
                 LEFT JOIN player_scores AS score ON score.user_id = player.id
                 WHERE player.universe_id = $1
             )
             SELECT kind || '.' || field.key AS name, SUM((field.value #>> '{}')::NUMERIC)::TEXT AS total
             FROM entry, jsonb_each(entry.body) AS field
             WHERE jsonb_typeof(field.value) = 'number'
             GROUP BY 1
             UNION ALL
             SELECT kind || '.count', COUNT(*)::TEXT FROM entry WHERE kind <> 'debris' GROUP BY 1
             ORDER BY 1",
            &[&universe_id],
        )
        .await?
        .iter()
        .map(|row| (row.get("name"), row.get("total")))
        .collect())
}

/// Written when the merge starts and sent after the switch.
fn notice(user_id: i32, title: &str, message: String, metadata: Value) -> Value {
    json!({"userId": user_id, "title": title, "message": message, "metadata": metadata})
}

/// One notice per person who has a planet elsewhere or a renamed alliance.
fn notices(plan: &UniverseMergePlan) -> Vec<Value> {
    let mut moved = BTreeMap::<i32, Vec<&MergeRelocation>>::new();
    for planet in &plan.relocations {
        moved.entry(planet.owner_id).or_default().push(planet);
    }
    let universe = json!({"id": plan.target.id, "name": plan.target.name});
    let mut notices = Vec::new();
    for (owner_id, planets) in moved {
        let mut list = planets
            .iter()
            .take(LISTED_PLANETS)
            .map(|planet| {
                format!(
                    "{} moved from {} to {}",
                    planet.planet_name, planet.from, planet.to
                )
            })
            .collect::<Vec<_>>();
        if planets.len() > LISTED_PLANETS {
            list.push(format!("and {} more", planets.len() - LISTED_PLANETS));
        }
        notices.push(notice(
            owner_id,
            "Your planets moved",
            format!(
                "Your universe joined {}. Positions there were taken: {}.",
                plan.target.name,
                list.join("; ")
            ),
            json!({"event": "planets_relocated", "universe": universe,
                   "planets": planets.iter().map(|planet| json!({
                       "id": planet.planet_id, "name": planet.planet_name,
                       "from": planet.from, "to": planet.to,
                   })).collect::<Vec<_>>()}),
        ));
    }
    for change in &plan.alliance_changes {
        notices.push(notice(
            change.founder_id,
            "Your alliance was renamed",
            format!(
                "Your universe joined {}, where the name was taken. {} [{}] is now {} [{}].",
                plan.target.name, change.old_name, change.old_tag, change.new_name, change.new_tag
            ),
            json!({"event": "alliance_renamed", "universe": universe,
                   "allianceId": change.alliance_id,
                   "oldName": change.old_name, "newName": change.new_name,
                   "oldTag": change.old_tag, "newTag": change.new_tag}),
        ));
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_numbered_name_is_free_and_fits() {
        let mut taken = HashSet::from(["star".to_string(), "star2".to_string()]);
        assert_eq!(numbered("STAR", "", 10, &mut taken), "STAR3");
        assert_eq!(numbered("Star", "", 10, &mut taken), "Star4");
        assert_eq!(numbered("ABCDEFGHIJ", "", 10, &mut taken), "ABCDEFGHI2");
        assert_eq!(numbered("Dark Star", " ", 100, &mut taken), "Dark Star 2");
        assert_eq!(numbered("Örbit", "", 5, &mut taken), "Örbi2");
    }
}
