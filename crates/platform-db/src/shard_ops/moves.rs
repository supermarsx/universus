//! Moving a universe to another shard while the others play (SHD-016, SHD-017).
//!
//! The rows leave the source in one transaction and appear on the target in one
//! transaction, so on neither side is there ever half a universe:
//!
//! 1. A copy grows on the target, out of sight, while players go on.
//! 2. The universe goes into maintenance, and the directory closes it: no
//!    service uses its place any more.
//! 3. One transaction locks all rows on the source, and the copy catches up.
//!    Another one makes the copy a universe of the target, but does not commit
//!    yet: everything that could go wrong there has gone right by now.
//! 4. The source deletes the rows and commits. Then the target commits, and the
//!    directory says where the universe is.
//!
//! Whatever still writes for the universe during 3 waits for the locks and then
//! finds nothing. Between the two commits the only copy is the one on the
//! target, complete and checked, and this module goes on with it after a crash.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use deadpool_postgres::{ClientWrapper, Object};
use serde_json::{json, Value};
use tokio_postgres::{GenericClient, IsolationLevel, Row, Transaction};

use super::copy::{moved_tables, MovedTable, Sum, SAME_TEXT};
use super::migrations::client_environment;
use super::obstacles::obstacles;
use super::MoveError;
use crate::directory::{CLOSED_NOTICE, MOVE_NOTICE};
use crate::{
    named_databases, process_instance, require_lease, Database, DbResult, Lease, ShardConnection,
    ShardRouter,
};

const LEASE_NAME: &str = "universe-move";
const LEASE_TIME: Duration = Duration::from_secs(20);
const RENEWAL: Duration = Duration::from_secs(5);
/// Failures in a row after which a universe that is still on its shard stays there.
const ATTEMPTS: i32 = 6;
/// The copy follows the game until one round is this quick, but not for ever.
const QUICK_ROUND: Duration = Duration::from_secs(3);
const ROUNDS: usize = 5;

const MOVE_COLUMNS: &str = "id, universe_id, source_shard_id, target_shard_id, phase, state_before,
    rows_total, rows_copied, tables, last_error, failures, cancel_requested,
    EXTRACT(EPOCH FROM COALESCE(maintenance_until, now()) - maintenance_from)::DOUBLE PRECISION
        AS maintenance_seconds,
    EXTRACT(EPOCH FROM now() - phase_since)::DOUBLE PRECISION AS phase_seconds,
    EXTRACT(EPOCH FROM requested_at)::BIGINT AS requested_at,
    EXTRACT(EPOCH FROM updated_at)::BIGINT AS updated_at,
    EXTRACT(EPOCH FROM finished_at)::BIGINT AS finished_at";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardMovePhase {
    Copying,
    Freezing,
    Verifying,
    HandingOver,
    Activating,
    Done,
    Cancelled,
}

impl ShardMovePhase {
    const ALL: [Self; 7] = [
        Self::Copying,
        Self::Freezing,
        Self::Verifying,
        Self::HandingOver,
        Self::Activating,
        Self::Done,
        Self::Cancelled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Copying => "copying",
            Self::Freezing => "freezing",
            Self::Verifying => "verifying",
            Self::HandingOver => "handing_over",
            Self::Activating => "activating",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }

    /// Whether the universe is certainly still whole on its old shard.
    pub fn can_return(self) -> bool {
        matches!(self, Self::Copying | Self::Freezing | Self::Verifying)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShardMove {
    pub id: i64,
    pub universe_id: i64,
    pub source_shard_id: String,
    pub target_shard_id: String,
    pub phase: ShardMovePhase,
    pub rows_total: i64,
    pub rows_copied: i64,
    pub maintenance_seconds: Option<f64>,
    /// `[{"table", "rows", "checksum"}]`, the same on both sides.
    pub tables: Value,
    pub last_error: Option<String>,
    pub failures: i32,
    pub cancel_requested: bool,
    pub requested_at_unix: i64,
    pub updated_at_unix: i64,
    pub finished_at_unix: Option<i64>,
    /// Since the phase began.
    pub phase_seconds: f64,
    state_before: Option<String>,
}

fn read_move(row: &Row) -> Result<ShardMove, MoveError> {
    let phase: String = row.get("phase");
    Ok(ShardMove {
        id: row.get("id"),
        universe_id: row.get("universe_id"),
        source_shard_id: row.get("source_shard_id"),
        target_shard_id: row.get("target_shard_id"),
        phase: ShardMovePhase::ALL
            .into_iter()
            .find(|known| known.as_str() == phase)
            .ok_or_else(|| MoveError::Database(format!("unknown phase {phase}")))?,
        rows_total: row.get("rows_total"),
        rows_copied: row.get("rows_copied"),
        maintenance_seconds: row.get("maintenance_seconds"),
        tables: row.get("tables"),
        last_error: row.get("last_error"),
        failures: row.get("failures"),
        cancel_requested: row.get("cancel_requested"),
        requested_at_unix: row.get("requested_at"),
        updated_at_unix: row.get("updated_at"),
        finished_at_unix: row.get("finished_at"),
        state_before: row.get("state_before"),
        phase_seconds: row.get("phase_seconds"),
    })
}

/// A reason why a universe cannot move now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardMoveBlocker {
    pub code: &'static str,
    pub message: String,
    pub count: i64,
    /// Where the rows are, if that helps to find them.
    pub tables: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardMovePlan {
    pub universe_id: i64,
    pub source_shard_id: String,
    pub target_shard_id: String,
    pub players: i64,
    pub rows: i64,
    pub blockers: Vec<ShardMoveBlocker>,
}

impl ShardRouter {
    /// What a move would take along, and what is in its way.
    pub async fn plan_universe_move(
        &self,
        universe_id: i64,
        target_shard_id: &str,
    ) -> Result<ShardMovePlan, MoveError> {
        let directory = self.directory().pool.get().await?;
        let place = directory
            .query_opt(
                "SELECT shard_id FROM directory_universes WHERE universe_id = $1",
                &[&universe_id],
            )
            .await?
            .ok_or_else(|| MoveError::Refused("universe_unknown".to_string()))?;
        let source_shard_id: String = place.get("shard_id");
        let known = |shard_id: &str| {
            self.shard(shard_id)
                .cloned()
                .ok_or_else(|| MoveError::Refused("shard_unknown".to_string()))
        };
        let (source, target) = (known(&source_shard_id)?, known(target_shard_id)?);
        let mut blockers = Vec::new();
        let mut block = |code, message: &str, count: i64| {
            if count > 0 {
                blockers.push(ShardMoveBlocker {
                    code,
                    message: message.to_string(),
                    count,
                    tables: Vec::new(),
                });
            }
        };
        let mut plan = ShardMovePlan {
            universe_id,
            source_shard_id: source_shard_id.clone(),
            target_shard_id: target_shard_id.to_string(),
            players: 0,
            rows: 0,
            blockers: Vec::new(),
        };
        if source_shard_id == target_shard_id {
            block("same_shard", "The universe is on this shard already", 1);
            plan.blockers = blockers;
            return Ok(plan);
        }
        let draining = directory
            .query_one(
                "SELECT COUNT(*) FROM directory_shards WHERE shard_id = $1 AND state = 'draining'",
                &[&target_shard_id],
            )
            .await?
            .get(0);
        block("target_draining", "The shard takes no universes", draining);
        self.usable(&source).await?;
        self.usable(&target).await?;
        let (mut here, mut there) = (
            source.database().pool.get().await?,
            target.database().pool.get().await?,
        );
        const STEPS: &str = "SELECT COALESCE(array_agg(filename ORDER BY filename), '{}')
                             FROM universus_schema_migrations";
        let steps: Vec<String> = here.query_one(STEPS, &[]).await?.get(0);
        let their_steps: Vec<String> = there.query_one(STEPS, &[]).await?.get(0);
        let differences = steps
            .iter()
            .filter(|step| !their_steps.contains(step))
            .count()
            + their_steps
                .iter()
                .filter(|step| !steps.contains(step))
                .count();
        block(
            "schema_differs",
            "The shards do not have the same migrations",
            differences as i64,
        );
        let family = family(&**here, universe_id).await?;
        if family.is_empty() {
            return Err(MoveError::Refused("universe_unknown".to_string()));
        }
        block(
            "merge_open",
            "A merge of the universe has not ended",
            here.query_one(
                "SELECT COUNT(*) FROM universe_merges
                 WHERE completed_at IS NULL AND cancelled_at IS NULL
                   AND (source_id = ANY ($1) OR target_id = ANY ($1))",
                &[&family],
            )
            .await?
            .get(0),
        );
        let names: Vec<String> = here
            .query("SELECT name FROM universes WHERE id = ANY ($1)", &[&family])
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect();
        block(
            "name_taken",
            "The shard has a universe with this name",
            there
                .query_one(
                    "SELECT COUNT(*) FROM universes WHERE name = ANY ($1)",
                    &[&names],
                )
                .await?
                .get(0),
        );
        let accounts: Vec<String> = here
            .query(
                "SELECT lower(btrim(username)) FROM users WHERE universe_id = ANY ($1)
                 UNION ALL
                 SELECT lower(btrim(email)) FROM users WHERE universe_id = ANY ($1)",
                &[&family],
            )
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect();
        block(
            "accounts_taken",
            "Accounts of the shard have the same names or addresses",
            there
                .query_one(
                    "SELECT COUNT(*) FROM users
                     WHERE universe_id <> 0 AND (lower(btrim(username)) = ANY ($1)
                                                 OR lower(btrim(email)) = ANY ($1))",
                    &[&accounts],
                )
                .await?
                .get(0),
        );
        plan.players = here
            .query_one(
                "SELECT COUNT(*) FROM users WHERE universe_id = ANY ($1)",
                &[&family],
            )
            .await?
            .get(0);
        plan.blockers = blockers;
        // Tables that are not the same cannot be compared.
        if differences > 0 {
            return Ok(plan);
        }
        let (here, there) = (
            here.build_transaction()
                .isolation_level(IsolationLevel::RepeatableRead)
                .read_only(true)
                .start()
                .await?,
            there
                .build_transaction()
                .isolation_level(IsolationLevel::RepeatableRead)
                .read_only(true)
                .start()
                .await?,
        );
        let same_text = SAME_TEXT.replace("SET ", "SET LOCAL ");
        here.batch_execute(&same_text).await?;
        there.batch_execute(&same_text).await?;
        let tables = moved_tables(&*here, &family).await?;
        for table in tables.iter().filter(|table| !table.shared) {
            plan.rows += here
                .query_one(&format!("SELECT COUNT(*) FROM {}", table.here()), &[])
                .await?
                .get::<_, i64>(0);
        }
        let links = references(&*here).await?;
        plan.blockers
            .extend(obstacles(&*here, &*there, &family, &tables, &links).await?);
        Ok(plan)
    }

    /// The open move and the latest ones that have ended.
    pub async fn universe_moves(&self) -> Result<Vec<ShardMove>, MoveError> {
        self.directory()
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT {MOVE_COLUMNS} FROM shard_moves
                     ORDER BY finished_at IS NOT NULL, id DESC LIMIT 21"
                ),
                &[],
            )
            .await?
            .iter()
            .map(read_move)
            .collect()
    }

    /// The shards that universes of this one may have moved to.
    pub async fn shards_reached_from(
        &self,
        shard_id: &str,
    ) -> Result<Vec<Arc<crate::Shard>>, MoveError> {
        let reached: Vec<String> = self
            .directory()
            .pool
            .get()
            .await?
            .query(
                "WITH RECURSIVE reached (shard_id) AS (
                    SELECT target_shard_id FROM shard_moves
                    WHERE source_shard_id = $1 AND phase = 'done'
                    UNION
                    SELECT moves.target_shard_id FROM shard_moves AS moves
                    JOIN reached ON moves.source_shard_id = reached.shard_id
                    WHERE moves.phase = 'done'
                 )
                 SELECT shard_id FROM reached WHERE shard_id <> $1 ORDER BY shard_id",
                &[&shard_id],
            )
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect();
        Ok(self
            .shards()
            .iter()
            .filter(|shard| reached.iter().any(|one| one == shard.shard_id()))
            .cloned()
            .collect())
    }

    pub async fn universe_move(&self, move_id: i64) -> Result<Option<ShardMove>, MoveError> {
        self.directory()
            .pool
            .get()
            .await?
            .query_opt(
                &format!("SELECT {MOVE_COLUMNS} FROM shard_moves WHERE id = $1"),
                &[&move_id],
            )
            .await?
            .as_ref()
            .map(read_move)
            .transpose()
    }
}

async fn family(client: &impl GenericClient, universe_id: i64) -> Result<Vec<i64>, MoveError> {
    Ok(client
        .query_one("SELECT universe_with_merged($1)", &[&universe_id])
        .await?
        .get(0))
}

/// Carries out moves. Any number of processes may have one; a lease in the
/// directory decides which is at work, and its number is checked by every
/// transaction on every shard.
#[derive(Clone)]
pub struct UniverseMover {
    router: ShardRouter,
    /// By shard; signed in as the owner.
    owners: Arc<HashMap<String, Database>>,
    environments: Arc<HashMap<String, Vec<(&'static str, String)>>>,
    holder: String,
    /// How long every service gets to hear that a place may change, and that it
    /// is closed.
    notices: (Duration, Duration),
}

/// Where a test may end the process, or pretend that it did.
pub type MoveStop = Arc<dyn Fn(&'static str) -> bool + Send + Sync>;

struct Work<'a> {
    mover: &'a UniverseMover,
    lease: &'a Lease,
    job: &'a ShardMove,
    stop: Option<&'a MoveStop>,
}

impl UniverseMover {
    /// `owners` has a connection for each shard as the owner of its tables, who
    /// may also set `session_replication_role`.
    pub fn new(router: ShardRouter, owners: &[ShardConnection]) -> DbResult<Self> {
        let environments = owners
            .iter()
            .map(|owner| {
                client_environment(&owner.database_url)
                    .map(|variables| (owner.shard_id.clone(), variables))
                    .map_err(|error| format!("shard {}: {error}", owner.shard_id))
            })
            .collect::<DbResult<HashMap<_, _>>>()?;
        let owners = owners
            .iter()
            .map(|owner| {
                Database::from_database_url(&owner.database_url)
                    .map(|database| (owner.shard_id.clone(), database))
                    .map_err(|error| format!("shard {}: {error}", owner.shard_id))
            })
            .collect::<DbResult<HashMap<_, _>>>()?;
        Ok(Self {
            router,
            owners: Arc::new(owners),
            environments: Arc::new(environments),
            holder: process_instance("universe-move"),
            notices: (MOVE_NOTICE, CLOSED_NOTICE),
        })
    }

    /// For tests that have no other services to wait for.
    #[doc(hidden)]
    pub fn alone(mut self, holder: &str) -> Self {
        self.holder = holder.to_string();
        self.notices = (Duration::ZERO, Duration::ZERO);
        self
    }

    /// `SHARD_OWNER_DATABASES`: `shard-1=postgres://...;shard-2=postgres://...`.
    /// `None` without it.
    pub fn from_environment(router: ShardRouter) -> DbResult<Option<Self>> {
        const VARIABLE: &str = "SHARD_OWNER_DATABASES";
        let Some(list) = std::env::var(VARIABLE)
            .ok()
            .filter(|list| !list.trim().is_empty())
        else {
            return Ok(None);
        };
        let owners = named_databases(VARIABLE, &list)?;
        for shard in router.shards() {
            if !owners
                .iter()
                .any(|owner| owner.shard_id == shard.shard_id())
            {
                return Err(format!("{VARIABLE} has no entry for {}", shard.shard_id()));
            }
        }
        Self::new(router, &owners).map(Some)
    }

    pub fn router(&self) -> &ShardRouter {
        &self.router
    }

    pub fn owner(&self, shard_id: &str) -> Result<&Database, MoveError> {
        self.owners
            .get(shard_id)
            .ok_or_else(|| MoveError::Refused(format!("no owner is configured for {shard_id}")))
    }

    /// The variables with which the migration script connects as the owner.
    pub fn owner_environment(
        &self,
        shard_id: &str,
    ) -> Result<&[(&'static str, String)], MoveError> {
        self.environments
            .get(shard_id)
            .map(Vec::as_slice)
            .ok_or_else(|| MoveError::Refused(format!("no owner is configured for {shard_id}")))
    }

    /// A connection for the rows of one move. It never goes back to the pool,
    /// because its settings are not those of others.
    async fn session(&self, shard_id: &str) -> Result<ClientWrapper, MoveError> {
        let client = Object::take(self.owner(shard_id)?.pool.get().await?);
        client
            .batch_execute(&format!(
                "{SAME_TEXT} SET session_replication_role = replica; SET lock_timeout = '5s'"
            ))
            .await
            .map_err(|error| match MoveError::from(error) {
                MoveError::Refused(cause) => MoveError::Refused(format!(
                    "the owner of {shard_id} may not move rows without their triggers: {cause}"
                )),
                other => other,
            })?;
        Ok(client)
    }

    /// Goes on with the open move until it ends, fails or changes hands. `None`
    /// if there is none, or another process does it.
    pub async fn work(&self) -> Result<Option<ShardMove>, MoveError> {
        self.work_until(None).await
    }

    /// The same, but stops for good where `stop` says so. For tests.
    pub async fn work_until(&self, stop: Option<MoveStop>) -> Result<Option<ShardMove>, MoveError> {
        if self.open_move().await?.is_none() {
            return Ok(None);
        }
        let directory = self.router.directory();
        let Some(lease) = directory
            .acquire_lease(LEASE_NAME, &self.holder, LEASE_TIME)
            .await
            .map_err(MoveError::Database)?
        else {
            return Ok(None);
        };
        let renewal = async {
            loop {
                tokio::time::sleep(RENEWAL).await;
                // If the directory does not answer, the next write tells.
                if let Ok(false) = directory.renew_lease(&lease, LEASE_TIME).await {
                    return;
                }
            }
        };
        let work = async {
            while let Some(job) = self.open_move().await? {
                let work = Work {
                    mover: self,
                    lease: &lease,
                    job: &job,
                    stop: stop.as_ref(),
                };
                if let Err(error) = work.step().await {
                    if error == MoveError::LeaseLost {
                        return Err(error);
                    }
                    tracing::warn!(move_id = job.id, phase = job.phase.as_str(), %error,
                        "a step of a move failed");
                    work.failed(&error).await?;
                    return Err(error);
                }
                if job.phase == ShardMovePhase::Activating || job.cancel_requested {
                    let ended = self.router.universe_move(job.id).await?;
                    if ended
                        .as_ref()
                        .is_some_and(|ended| ended.finished_at_unix.is_some())
                    {
                        return Ok(ended);
                    }
                }
            }
            Ok(None)
        };
        let result = tokio::select! {
            result = work => result,
            () = renewal => Err(MoveError::LeaseLost),
        };
        if result != Err(MoveError::LeaseLost) {
            directory
                .release_lease(&lease)
                .await
                .map_err(MoveError::Database)?;
        }
        result
    }

    async fn open_move(&self) -> Result<Option<ShardMove>, MoveError> {
        self.router
            .directory()
            .pool
            .get()
            .await?
            .query_opt(
                &format!("SELECT {MOVE_COLUMNS} FROM shard_moves WHERE finished_at IS NULL"),
                &[],
            )
            .await?
            .as_ref()
            .map(read_move)
            .transpose()
    }
}

/// Nothing after this belongs to a process that was replaced.
async fn fence_rows(
    transaction: &Transaction<'_>,
    lease: &Lease,
    holder: &str,
) -> Result<(), MoveError> {
    let current = transaction
        .execute(
            "INSERT INTO service_leases AS lease (name, holder, fence, expires_at)
             VALUES ('universe-move-rows', $1, $2, now())
             ON CONFLICT (name) DO UPDATE
             SET holder = EXCLUDED.holder, fence = EXCLUDED.fence, acquired_at = now()
             WHERE lease.fence <= EXCLUDED.fence",
            &[&holder, &lease.fence],
        )
        .await?;
    if current == 0 {
        return Err(MoveError::LeaseLost);
    }
    Ok(())
}

async fn has_universe(client: &impl GenericClient, universe_id: i64) -> Result<bool, MoveError> {
    Ok(client
        .query_opt("SELECT 1 FROM universes WHERE id = $1", &[&universe_id])
        .await?
        .is_some())
}

/// A foreign key between tables, for checks that the database does not make for
/// rows that are moved.
pub(super) struct Reference {
    pub child: String,
    pub parent: String,
    /// The column of the child, if it is only one.
    pub field: Option<String>,
    /// `child.a = parent.x AND ...`
    pub joined: String,
    pub present: String,
    /// The columns of the child.
    pub columns: String,
    /// Those of the parent, in the same order.
    pub targets: String,
}

impl Reference {
    /// A person who is not there gets an entry that says so.
    pub(super) fn names_a_person(&self) -> bool {
        self.parent == "users" && self.field.is_some()
    }

    /// Whether rows of the child move because, and only if, the row that they
    /// refer to does.
    pub(super) fn is_the_rule_of(&self, child: &MovedTable, parent: &MovedTable) -> bool {
        let follows = format!(
            "{} IN (SELECT {} FROM public.{} WHERE {})",
            self.columns.trim_start_matches("child."),
            self.targets.trim_start_matches("parent."),
            self.parent,
            parent.condition
        );
        let same_universe = child.condition == parent.condition
            && child.condition.starts_with("universe_id = ANY (")
            && !child.condition.contains(" OR ")
            && self
                .joined
                .split(" AND ")
                .any(|pair| pair == "child.universe_id = parent.universe_id");
        child.condition == follows || same_universe
    }
}

pub(super) async fn references(client: &impl GenericClient) -> Result<Vec<Reference>, MoveError> {
    Ok(client
        .query(
            "SELECT child.relname::TEXT AS child, parent.relname::TEXT AS parent,
                    CASE WHEN COUNT(*) = 1 THEN MIN(field.attname::TEXT) END AS field,
                    string_agg(format('child.%I = parent.%I', field.attname, target.attname),
                               ' AND ' ORDER BY place) AS joined,
                    string_agg(format('child.%I IS NOT NULL', field.attname),
                               ' AND ' ORDER BY place) AS present,
                    string_agg(format('child.%I', field.attname), ', ' ORDER BY place) AS columns,
                    string_agg(format('parent.%I', target.attname), ', ' ORDER BY place) AS targets
             FROM pg_constraint AS key
             CROSS JOIN LATERAL unnest(key.conkey, key.confkey) WITH ORDINALITY
                  AS pair (field, target, place)
             JOIN pg_class AS child ON child.oid = key.conrelid
             JOIN pg_class AS parent ON parent.oid = key.confrelid
             JOIN pg_attribute AS field
               ON field.attrelid = key.conrelid AND field.attnum = pair.field
             JOIN pg_attribute AS target
               ON target.attrelid = key.confrelid AND target.attnum = pair.target
             WHERE key.contype = 'f' AND key.conparentid = 0
               AND key.connamespace = 'public'::REGNAMESPACE
             GROUP BY key.oid, child.relname, parent.relname
             ORDER BY 1, 2",
            &[],
        )
        .await?
        .iter()
        .map(|row| Reference {
            child: row.get("child"),
            parent: row.get("parent"),
            field: row.get("field"),
            joined: row.get("joined"),
            present: row.get("present"),
            columns: row.get("columns"),
            targets: row.get("targets"),
        })
        .collect())
}

impl Work<'_> {
    fn stops(&self, place: &'static str) -> Result<(), MoveError> {
        if self.stop.is_some_and(|stop| stop(place)) {
            return Err(MoveError::LeaseLost);
        }
        Ok(())
    }

    fn schema(&self) -> String {
        format!("arriving_{}", self.job.id)
    }

    async fn step(&self) -> Result<(), MoveError> {
        if self.job.cancel_requested && self.job.phase.can_return() {
            return self.go_back("cancelled by staff").await;
        }
        match self.job.phase {
            ShardMovePhase::Copying => self.copy().await,
            ShardMovePhase::Freezing => self.freeze().await,
            ShardMovePhase::Verifying => self.hand_over().await,
            ShardMovePhase::HandingOver => self.look_again().await,
            ShardMovePhase::Activating => self.activate().await,
            ShardMovePhase::Done | ShardMovePhase::Cancelled => Ok(()),
        }
    }

    /// Changes the move and the place of its universes, unless somebody else
    /// does this by now. `$1` is the move. Returns how many rows the last
    /// statement changed.
    async fn note(
        &self,
        statements: &[(&str, &[&(dyn tokio_postgres::types::ToSql + Sync)])],
    ) -> Result<u64, MoveError> {
        let mut client = self.mover.router.directory().pool.get().await?;
        let transaction = client.transaction().await?;
        require_lease(&*transaction, self.lease).await?;
        let mut changed = 0;
        for (sql, parameters) in statements {
            changed = transaction.execute(*sql, parameters).await?;
        }
        transaction.commit().await?;
        Ok(changed)
    }

    async fn enter(&self, phase: ShardMovePhase) -> Result<(), MoveError> {
        self.note(&[(
            "UPDATE shard_moves SET phase = $2, phase_since = now(), updated_at = now(),
                    failures = 0, last_error = NULL WHERE id = $1",
            &[&self.job.id, &phase.as_str()],
        )])
        .await
        .map(|_| ())
    }

    /// Waits until the directory has shown the current phase for this long.
    async fn wait_since_phase(&self, notice: Duration) {
        let shown = Duration::from_secs_f64(self.job.phase_seconds.max(0.0));
        tokio::time::sleep(notice.saturating_sub(shown)).await;
    }

    async fn failed(&self, error: &MoveError) -> Result<(), MoveError> {
        if self.job.phase.can_return()
            && (matches!(error, MoveError::Refused(_)) || self.job.failures + 1 >= ATTEMPTS)
        {
            return self.go_back(&error.to_string()).await;
        }
        self.note(&[(
            "UPDATE shard_moves SET last_error = $2, failures = failures + 1, updated_at = now()
             WHERE id = $1",
            &[&self.job.id, &error.to_string()],
        )])
        .await
        .map(|_| ())
    }

    /// Refuses the move while something is in its way.
    async fn unobstructed(&self) -> Result<ShardMovePlan, MoveError> {
        let plan = self
            .mover
            .router
            .plan_universe_move(self.job.universe_id, &self.job.target_shard_id)
            .await?;
        match plan.blockers.first() {
            Some(blocker) if blocker.tables.is_empty() => Err(MoveError::Refused(format!(
                "{}: {}",
                blocker.code, blocker.message
            ))),
            Some(blocker) => Err(MoveError::Refused(format!(
                "{}: {} ({})",
                blocker.code,
                blocker.message,
                blocker.tables.join(", ")
            ))),
            None => Ok(plan),
        }
    }

    /// The first copy, and rounds that catch up while the game goes on.
    async fn copy(&self) -> Result<(), MoveError> {
        let job = self.job;
        let plan = self.unobstructed().await?;
        let source = self.mover.session(&job.source_shard_id).await?;
        let mut target = self.mover.session(&job.target_shard_id).await?;
        let family = family(&*source, job.universe_id).await?;
        self.note(&[
            (
                "UPDATE shard_moves SET rows_total = $2, updated_at = now() WHERE id = $1",
                &[&job.id, &plan.rows],
            ),
            (
                "UPDATE directory_universes SET move_id = $1 WHERE universe_id = ANY ($2)",
                &[&job.id, &family],
            ),
        ])
        .await?;
        let shown = tokio::time::Instant::now();
        let schema = self.schema();
        target
            .execute("SELECT shard_copy_open($1)", &[&schema])
            .await?;
        let tables = moved_tables(&*source, &family).await?;
        for table in &tables {
            table.create_copy(&*target, &schema).await?;
        }
        self.stops("copy begun")?;
        for round in 0..ROUNDS {
            let start = tokio::time::Instant::now();
            let mut present = 0;
            for table in &tables {
                let (copied, sum) = table.follow(&*source, &mut target, &schema).await?;
                present += sum.rows;
                if copied > 0 {
                    self.note(&[(
                        "UPDATE shard_moves
                         SET rows_copied = GREATEST(rows_copied, $2), updated_at = now()
                         WHERE id = $1",
                        &[&job.id, &present],
                    )])
                    .await?;
                }
                self.stops("copying")?;
                if self
                    .mover
                    .router
                    .universe_move(job.id)
                    .await?
                    .is_some_and(|now| now.cancel_requested)
                {
                    return Ok(());
                }
            }
            if round > 0 && start.elapsed() < QUICK_ROUND {
                break;
            }
        }
        // Every service has to know that the place may change.
        tokio::time::sleep_until(shown + self.mover.notices.0).await;
        for table in &tables {
            table.follow(&*source, &mut target, &schema).await?;
        }
        // The copy may have taken hours, and both shards were in use.
        self.unobstructed().await?;
        self.enter(ShardMovePhase::Freezing).await
    }

    /// The universe goes into maintenance, and no service uses its place.
    async fn freeze(&self) -> Result<(), MoveError> {
        let job = self.job;
        let mut source = self.mover.owner(&job.source_shard_id)?.pool.get().await?;
        let family = family(&**source, job.universe_id).await?;
        let state: Option<String> = source
            .query_opt(
                "SELECT state FROM universes WHERE id = $1",
                &[&job.universe_id],
            )
            .await?
            .map(|row| row.get(0));
        // Before the change, so that the state can always be given back.
        self.note(&[(
            "UPDATE shard_moves SET state_before = COALESCE(state_before, $2),
                    maintenance_from = COALESCE(maintenance_from, now()), updated_at = now()
             WHERE id = $1",
            &[&job.id, &state],
        )])
        .await?;
        self.stops("freezing")?;
        let transaction = source.transaction().await?;
        fence_rows(&transaction, self.lease, &self.mover.holder).await?;
        transaction
            .execute(
                "UPDATE universes SET state = 'maintenance', maintenance_started_at = now(),
                        updated_at = now()
                 WHERE id = $1 AND state = 'online'",
                &[&job.universe_id],
            )
            .await?;
        transaction
            .execute("SELECT live_universe_changed($1)", &[&job.universe_id])
            .await?;
        transaction.commit().await?;
        self.stops("maintenance")?;
        self.note(&[
            (
                "UPDATE directory_universes SET closed_for_move = TRUE
                 WHERE move_id = $1 AND universe_id = ANY ($2)",
                &[&job.id, &family],
            ),
            (
                "UPDATE shard_moves SET phase = 'verifying', phase_since = now(),
                        updated_at = now(), failures = 0, last_error = NULL WHERE id = $1",
                &[&job.id],
            ),
        ])
        .await?;
        self.stops("closed")
    }

    /// The rows leave the source, once the target has them all.
    async fn hand_over(&self) -> Result<(), MoveError> {
        self.wait_since_phase(self.mover.notices.1).await;
        let job = self.job;
        let schema = self.schema();
        let mut source = self.mover.session(&job.source_shard_id).await?;
        let mut copier = self.mover.session(&job.target_shard_id).await?;
        let mut target = self.mover.session(&job.target_shard_id).await?;
        if !has_universe(&*source, job.universe_id).await? {
            return self.enter(ShardMovePhase::HandingOver).await;
        }
        let family = family(&*source, job.universe_id).await?;
        let tables = moved_tables(&*source, &family).await?;
        let links = references(&*source).await?;
        // As much as possible before anything is locked.
        for table in &tables {
            table.follow(&*source, &mut copier, &schema).await?;
        }
        self.stops("before the locks")?;

        let leaving = source.transaction().await?;
        fence_rows(&leaving, self.lease, &self.mover.holder).await?;
        for table in tables.iter().filter(|table| !table.shared) {
            table.lock(&leaving).await?;
        }
        if !has_universe(&*leaving, job.universe_id).await? {
            // Another process, whose place this one took, had just finished.
            leaving.rollback().await?;
            return self.enter(ShardMovePhase::HandingOver).await;
        }
        let mut sums = Vec::new();
        for table in &tables {
            let (_, sum) = table.follow(&*leaving, &mut copier, &schema).await?;
            let copy = table.sum(&*copier, &table.copied(&schema)).await?;
            if copy != sum {
                return Err(MoveError::Database(format!(
                    "the copy of {} has {} rows with checksum {}, the original {} with {}",
                    table.name, copy.rows, copy.checksum, sum.rows, sum.checksum
                )));
            }
            sums.push(sum);
        }
        self.stops("compared")?;

        let arriving = target.transaction().await?;
        self.arrive(&arriving, &*leaving, &tables, &links, &sums)
            .await?;
        let recorded: Vec<Value> = tables
            .iter()
            .zip(&sums)
            .filter(|(_, sum)| sum.rows > 0)
            .map(|(table, sum)| {
                json!({"table": table.name, "rows": sum.rows, "checksum": sum.checksum})
            })
            .collect();
        let rows: i64 = tables
            .iter()
            .zip(&sums)
            .filter(|(table, _)| !table.shared)
            .map(|(_, sum)| sum.rows)
            .sum();
        // Here the move and a wish to cancel it meet, on the row of the move:
        // staff who were first get the universe back, and from now on they are
        // told that it is too late.
        let decided = self
            .note(&[(
                "UPDATE shard_moves SET phase = 'handing_over', phase_since = now(),
                        updated_at = now(), tables = $2, rows_copied = $3, rows_total = $3
                 WHERE id = $1 AND NOT cancel_requested",
                &[&job.id, &Value::Array(recorded), &rows],
            )])
            .await?;
        if decided == 0 {
            return Ok(());
        }
        self.stops("arrived but not committed")?;
        self.leave(&leaving, &tables, &links, &sums).await?;
        self.stops("left but not committed")?;
        leaving.commit().await?;
        self.stops("only on the target")?;
        arriving.commit().await?;
        self.stops("committed")?;
        self.enter(ShardMovePhase::Activating).await
    }

    /// Makes the copy a universe of the target, with everything checked.
    async fn arrive<S: GenericClient>(
        &self,
        target: &Transaction<'_>,
        source: &S,
        tables: &[MovedTable],
        links: &[Reference],
        sums: &[Sum],
    ) -> Result<(), MoveError> {
        let schema = self.schema();
        fence_rows(target, self.lease, &self.mover.holder).await?;
        // Entries that stood for these people while they were elsewhere.
        target
            .execute(
                &format!(
                    "DELETE FROM public.users WHERE universe_id = 0
                       AND id IN (SELECT id FROM {schema}.users)"
                ),
                &[],
            )
            .await?;
        // And those for others, if one of these people has the name.
        target
            .execute(
                &format!(
                    "UPDATE public.users AS entry
                     SET username = 'account ' || entry.id, is_bot = FALSE
                     FROM {schema}.users AS arriving
                     WHERE entry.universe_id = 0
                       AND lower(btrim(entry.username)) = lower(btrim(arriving.username))"
                ),
                &[],
            )
            .await?;
        for (table, sum) in tables.iter().zip(sums) {
            let inserted = table.insert_from_copy(target, &schema).await?;
            if !table.shared && inserted as i64 != sum.rows {
                return Err(MoveError::Database(format!(
                    "{inserted} of {} rows of {} arrived",
                    sum.rows, table.name
                )));
            }
        }
        for table in tables.iter().filter(|table| !table.shared) {
            let position = tables.iter().position(|other| other.name == table.name);
            let expected = position.map(|at| &sums[at]);
            let arrived = table.sum(target, &table.arrived(&schema)).await?;
            if expected != Some(&arrived) {
                return Err(MoveError::Database(format!(
                    "{} is not the same on the target",
                    table.name
                )));
            }
        }
        // Rows here that need somebody or something which is not here.
        for link in links
            .iter()
            .filter(|link| tables.iter().any(|table| table.name == link.child))
        {
            let missing = format!(
                "FROM {schema}.{} AS child WHERE {}
                   AND NOT EXISTS (SELECT 1 FROM public.{} AS parent WHERE {})",
                link.child, link.present, link.parent, link.joined
            );
            self.settle(target, source, link, &missing).await?;
        }
        let state = self.job.state_before.as_deref().unwrap_or("maintenance");
        target
            .execute(
                "UPDATE universes
                 SET state = $2,
                     maintenance_started_at =
                        CASE WHEN $2 = 'maintenance' THEN maintenance_started_at END,
                     updated_at = now()
                 WHERE id = $1 AND state = 'maintenance'",
                &[&self.job.universe_id, &state],
            )
            .await?;
        target
            .execute(
                "DELETE FROM universe_departures WHERE universe_id = $1",
                &[&self.job.universe_id],
            )
            .await?;
        Ok(())
    }

    /// People who are not here get an entry that says so. Anything else that is
    /// missing ends the attempt.
    async fn settle<S: GenericClient>(
        &self,
        client: &Transaction<'_>,
        names: &S,
        link: &Reference,
        missing: &str,
    ) -> Result<(), MoveError> {
        if link.names_a_person() {
            let people: Vec<i32> = client
                .query(&format!("SELECT DISTINCT {} {missing}", link.columns), &[])
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            if people.is_empty() {
                return Ok(());
            }
            let known = names
                .query(
                    "SELECT id, username::TEXT AS username FROM users WHERE id = ANY ($1)",
                    &[&people],
                )
                .await?;
            for id in people {
                let username = known
                    .iter()
                    .find(|row| row.get::<_, i32>("id") == id)
                    .map_or_else(|| format!("account {id}"), |row| row.get("username"));
                client
                    .execute("SELECT person_elsewhere($1, $2)", &[&id, &username])
                    .await?;
            }
            return Ok(());
        }
        let count: i64 = client
            .query_one(&format!("SELECT COUNT(*) {missing}"), &[])
            .await?
            .get(0);
        if count > 0 {
            return Err(MoveError::Refused(format!(
                "{count} rows of {} need rows of {} that are not on the same shard",
                link.child, link.parent
            )));
        }
        Ok(())
    }

    async fn leave(
        &self,
        source: &Transaction<'_>,
        tables: &[MovedTable],
        links: &[Reference],
        sums: &[Sum],
    ) -> Result<(), MoveError> {
        let names: HashMap<i32, String> = source
            .query(
                "SELECT id, username::TEXT AS username FROM users
                 WHERE universe_id = ANY (universe_with_merged($1))",
                &[&self.job.universe_id],
            )
            .await?
            .iter()
            .map(|row| (row.get("id"), row.get("username")))
            .collect();
        let mut rows = 0;
        for (table, sum) in tables.iter().zip(sums).rev() {
            if table.shared {
                continue;
            }
            let deleted = table.delete(source).await? as i64;
            if deleted != sum.rows {
                // Written meanwhile by something that refers to no locked row.
                return Err(MoveError::Database(format!(
                    "{} changed while the universe was leaving",
                    table.name
                )));
            }
            rows += deleted;
        }
        for link in links.iter().filter(|link| {
            tables
                .iter()
                .any(|table| table.name == link.parent && !table.shared)
        }) {
            let missing = format!(
                "FROM public.{} AS child WHERE {}
                   AND NOT EXISTS (SELECT 1 FROM public.{} AS parent WHERE {})",
                link.child, link.present, link.parent, link.joined
            );
            if link.names_a_person() {
                for row in source
                    .query(&format!("SELECT DISTINCT {} {missing}", link.columns), &[])
                    .await?
                {
                    let id: i32 = row.get(0);
                    if let Some(username) = names.get(&id) {
                        source
                            .execute("SELECT person_elsewhere($1, $2)", &[&id, username])
                            .await?;
                    }
                }
            } else {
                self.settle(source, source, link, &missing).await?;
            }
        }
        source
            .execute(
                "INSERT INTO universe_departures (universe_id, move_id, target_shard_id, row_count)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (universe_id) DO UPDATE
                 SET move_id = EXCLUDED.move_id, target_shard_id = EXCLUDED.target_shard_id,
                     row_count = EXCLUDED.row_count, departed_at = now()",
                &[
                    &self.job.universe_id,
                    &self.job.id,
                    &self.job.target_shard_id,
                    &rows,
                ],
            )
            .await?;
        Ok(())
    }

    /// After a crash between the two commits, or before the first one.
    async fn look_again(&self) -> Result<(), MoveError> {
        let source = self
            .mover
            .owner(&self.job.source_shard_id)?
            .pool
            .get()
            .await?;
        let left = source
            .query_opt(
                "SELECT 1 FROM universe_departures WHERE universe_id = $1 AND move_id = $2",
                &[&self.job.universe_id, &self.job.id],
            )
            .await?
            .is_some();
        self.enter(if left {
            ShardMovePhase::Activating
        } else {
            ShardMovePhase::Verifying
        })
        .await
    }

    /// The universe is where the directory says from now on.
    async fn activate(&self) -> Result<(), MoveError> {
        let job = self.job;
        let schema = self.schema();
        let mut target = self.mover.session(&job.target_shard_id).await?;
        if !has_universe(&*target, job.universe_id).await? {
            let source = self.mover.session(&job.source_shard_id).await;
            let transaction = target.transaction().await?;
            let copied_family: Vec<i64> = transaction
                .query(
                    &format!("SELECT id FROM {schema}.universes ORDER BY id"),
                    &[],
                )
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            let tables = moved_tables(&*transaction, &copied_family).await?;
            let links = references(&*transaction).await?;
            let mut sums = Vec::new();
            for table in &tables {
                let sum = table.sum(&*transaction, &table.copied(&schema)).await?;
                let recorded = job
                    .tables
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|entry| entry["table"] == table.name.as_str());
                let same = match recorded {
                    Some(entry) => {
                        entry["rows"] == sum.rows && entry["checksum"] == sum.checksum.as_str()
                    }
                    None => sum.rows == 0,
                };
                if !same {
                    return Err(MoveError::Database(format!(
                        "the copy of {} is not the one that was compared",
                        table.name
                    )));
                }
                sums.push(sum);
            }
            // The names of people elsewhere are nice to have; the source may be gone.
            match &source {
                Ok(source) => {
                    self.arrive(&transaction, &**source, &tables, &links, &sums)
                        .await?;
                }
                Err(_) => {
                    self.arrive(&transaction, &*transaction, &tables, &links, &sums)
                        .await?;
                }
            }
            transaction.commit().await?;
        }
        self.stops("not in the directory yet")?;
        self.note(&[
            (
                "UPDATE directory_universes
                 SET shard_id = $2, placed_at = now(), move_id = NULL, closed_for_move = FALSE
                 WHERE move_id = $1",
                &[&job.id, &job.target_shard_id],
            ),
            (
                "UPDATE shard_moves SET phase = 'done', phase_since = now(), updated_at = now(),
                        finished_at = now(), maintenance_until = now(), last_error = NULL
                 WHERE id = $1",
                &[&job.id],
            ),
        ])
        .await?;
        tracing::info!(
            move_id = job.id,
            universe_id = job.universe_id,
            target = %job.target_shard_id,
            "the universe has moved"
        );
        // The universe is there; a copy that is left over is only untidy.
        if let Err(error) = target
            .execute("SELECT shard_copy_remove($1)", &[&schema])
            .await
        {
            tracing::warn!(move_id = job.id, %error, "the copy could not be removed");
        }
        Ok(())
    }

    /// Everything as before. Only while the universe has not left.
    async fn go_back(&self, reason: &str) -> Result<(), MoveError> {
        let job = self.job;
        let mut source = self.mover.owner(&job.source_shard_id)?.pool.get().await?;
        let transaction = source.transaction().await?;
        fence_rows(&transaction, self.lease, &self.mover.holder).await?;
        if !has_universe(&*transaction, job.universe_id).await? {
            return self.enter(ShardMovePhase::HandingOver).await;
        }
        if let Some(state) = &job.state_before {
            transaction
                .execute(
                    "UPDATE universes
                     SET state = $2,
                         maintenance_started_at =
                            CASE WHEN $2 = 'maintenance' THEN maintenance_started_at END,
                         updated_at = now()
                     WHERE id = $1 AND state = 'maintenance'",
                    &[&job.universe_id, &state],
                )
                .await?;
            transaction
                .execute("SELECT live_universe_changed($1)", &[&job.universe_id])
                .await?;
        }
        transaction.commit().await?;
        self.note(&[
            (
                "UPDATE directory_universes SET move_id = NULL, closed_for_move = FALSE
                 WHERE move_id = $1",
                &[&job.id],
            ),
            (
                "UPDATE shard_moves
                 SET phase = 'cancelled', phase_since = now(), updated_at = now(),
                     finished_at = now(), last_error = $2,
                     maintenance_until =
                        CASE WHEN maintenance_from IS NOT NULL THEN now() END
                 WHERE id = $1",
                &[&job.id, &reason],
            ),
        ])
        .await?;
        let cleaned = async {
            self.mover
                .owner(&job.target_shard_id)?
                .pool
                .get()
                .await?
                .execute("SELECT shard_copy_remove($1)", &[&self.schema()])
                .await?;
            Ok::<_, MoveError>(())
        };
        if let Err(error) = cleaned.await {
            tracing::warn!(move_id = job.id, %error, "the copy could not be removed");
        }
        Ok(())
    }
}
