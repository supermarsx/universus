//! The daily deletion of old records (RET-001 to RET-009).
//!
//! What is old is in the inventory, how long each category lasts in the
//! settings. The work is cut into batches of some hundred rows, each in its own
//! short transaction together with its count, so a crash loses nothing and
//! counts nothing twice. A batch takes only rows that nobody else is working
//! with, never waits for a lock and pauses as long as it worked. One worker at a
//! time does the run of a day; another takes over when the first stops.

use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime};

use platform_auth::Permission;
use serde_json::{json, Value};
use tokio_postgres::error::SqlState;
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::inventory::{retention_rules, Category, DataTable, Keep, RetentionRule, DATA_INVENTORY};
use super::types::{database_error, PrivacyError};
use crate::{Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffTarget};

/// How long a category may last at most. More than six needs a longer reason.
pub const RETENTION_MAX_MONTHS: i32 = 24;
pub const RETENTION_DEFAULT_MONTHS: i32 = 6;

const FIRST_BATCH: i64 = 200;
const LARGEST_BATCH: i64 = 2_000;
const SMALLEST_BATCH: i64 = 10;
/// A batch that takes longer is undone and tried again with fewer rows.
const BATCH_LIMIT: Duration = Duration::from_millis(900);
/// Without a sign of life for this long, another worker continues.
const LEASE_SECONDS: i32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionProgress {
    /// Nobody has allowed the first deletion of this installation yet.
    WaitsForApproval,
    /// Another worker is busy with it.
    Elsewhere,
    /// The run of today is done.
    Done,
    /// Some rows went, and more is left for the next call.
    Working { removed: u64 },
}

/// What a dry run found for one table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionCount {
    pub table: &'static str,
    pub category: Category,
    pub due: i64,
    pub held: i64,
}

enum Batch {
    Removed(u64),
    /// Too slow, or someone holds a lock.
    TooMuch,
    /// The database refuses these rows.
    Refused,
}

impl Database {
    /// Works on the run of today for up to `budget`, and returns early when it
    /// is done. Call it again and again from a worker.
    pub async fn run_retention_slice(
        &self,
        worker: &str,
        budget: Duration,
    ) -> Result<RetentionProgress, PrivacyError> {
        let started = Instant::now();
        if !self.begin_retention_run(worker).await? {
            return self.retention_state().await;
        }
        let done = self.retention_rules_done().await?;
        let mut removed = 0;
        // At least one batch, so that even the shortest slice gets on.
        let mut worked = false;
        for rule in retention_rules() {
            if done.contains(rule.table) {
                continue;
            }
            let mut size = FIRST_BATCH;
            loop {
                if worked && started.elapsed() >= budget {
                    return Ok(RetentionProgress::Working { removed });
                }
                worked = true;
                let batch_started = Instant::now();
                match self.remove_batch(worker, &rule, size).await? {
                    None => return Ok(RetentionProgress::Elsewhere),
                    Some(Batch::Removed(rows)) => {
                        removed += rows;
                        if (rows as i64) < size {
                            break;
                        }
                        if batch_started.elapsed() < BATCH_LIMIT / 6 {
                            size = (size * 2).min(LARGEST_BATCH);
                        }
                    }
                    Some(Batch::Refused) => {
                        self.close_retention_rule(&rule, Some("refused")).await?;
                        break;
                    }
                    Some(Batch::TooMuch) if size > SMALLEST_BATCH => {
                        size = (size / 4).max(SMALLEST_BATCH);
                    }
                    Some(Batch::TooMuch) => {
                        // The other tables do not wait for this one. Tomorrow's
                        // run comes back to it.
                        tracing::error!(table = rule.table, "old records could not be deleted");
                        self.close_retention_rule(&rule, Some("too_slow")).await?;
                        break;
                    }
                }
                // Half of the time belongs to the game.
                tokio::time::sleep(batch_started.elapsed().max(Duration::from_millis(5))).await;
            }
        }
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .execute(
                "UPDATE retention_runs SET finished_at = now(), worker = NULL, worker_until = NULL
                 WHERE run_on = (now() AT TIME ZONE 'UTC')::DATE AND worker = $1",
                &[&worker],
            )
            .await
            .map_err(database_error)?;
        Ok(match removed {
            0 => RetentionProgress::Done,
            _ => RetentionProgress::Working { removed },
        })
    }

    /// True if this worker has the run of today.
    async fn begin_retention_run(&self, worker: &str) -> Result<bool, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .execute(
                "INSERT INTO retention_runs (run_on)
                 SELECT (now() AT TIME ZONE 'UTC')::DATE
                 WHERE EXISTS (SELECT 1 FROM retention_approvals)
                 ON CONFLICT (run_on) DO NOTHING",
                &[],
            )
            .await
            .map_err(database_error)?;
        Ok(client
            .execute(
                "UPDATE retention_runs
                 SET worker = $1, worker_until = now() + make_interval(secs => $2::INTEGER)
                 WHERE run_on = (now() AT TIME ZONE 'UTC')::DATE AND finished_at IS NULL
                   AND (worker IS NULL OR worker = $1 OR worker_until < now())",
                &[&worker, &LEASE_SECONDS],
            )
            .await
            .map_err(database_error)?
            == 1)
    }

    async fn retention_state(&self) -> Result<RetentionProgress, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM retention_approvals) AS approved,
                        EXISTS (SELECT 1 FROM retention_runs
                                WHERE run_on = (now() AT TIME ZONE 'UTC')::DATE
                                  AND finished_at IS NOT NULL) AS finished",
                &[],
            )
            .await
            .map_err(database_error)?;
        Ok(if !row.get::<_, bool>("approved") {
            RetentionProgress::WaitsForApproval
        } else if row.get("finished") {
            RetentionProgress::Done
        } else {
            RetentionProgress::Elsewhere
        })
    }

    async fn retention_rules_done(&self) -> Result<HashSet<String>, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        Ok(client
            .query(
                "SELECT rule FROM retention_run_counts
                 WHERE run_on = (now() AT TIME ZONE 'UTC')::DATE AND finished_at IS NOT NULL",
                &[],
            )
            .await
            .map_err(database_error)?
            .iter()
            .map(|row| row.get(0))
            .collect())
    }

    async fn close_retention_rule(
        &self,
        rule: &RetentionRule,
        error: Option<&str>,
    ) -> Result<(), PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .execute(
                "INSERT INTO retention_run_counts (run_on, rule, category, finished_at, last_error)
                 VALUES ((now() AT TIME ZONE 'UTC')::DATE, $1, $2, now(), $3)
                 ON CONFLICT (run_on, rule)
                 DO UPDATE SET finished_at = now(), last_error = $3",
                &[&rule.table, &rule.category.code(), &error],
            )
            .await
            .map_err(database_error)?;
        Ok(())
    }

    /// One batch with its count. `None` if another worker has taken over.
    async fn remove_batch(
        &self,
        worker: &str,
        rule: &RetentionRule,
        size: i64,
    ) -> Result<Option<Batch>, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        // Without a sort the oldest rows come from the time index. The planner
        // expects few old rows and would read and sort all of them each time.
        transaction
            .batch_execute(&format!(
                "SET LOCAL enable_sort = off; SET LOCAL lock_timeout = '100ms'; SET LOCAL statement_timeout = '{}ms';
                 SET LOCAL app.retention = 'on'",
                BATCH_LIMIT.as_millis()
            ))
            .await
            .map_err(database_error)?;
        // Keeps the run ours until the commit, so no batch counts for two.
        let ours = transaction
            .execute(
                "UPDATE retention_runs
                 SET worker_until = now() + make_interval(secs => $2::INTEGER)
                 WHERE run_on = (now() AT TIME ZONE 'UTC')::DATE AND worker = $1
                   AND finished_at IS NULL",
                &[&worker, &LEASE_SECONDS],
            )
            .await;
        match ours {
            Ok(1) => {}
            Ok(_) => return Ok(None),
            Err(error) if gives_way(&error) => return Ok(Some(Batch::TooMuch)),
            Err(error) => return Err(database_error(error)),
        }
        let removed = match remove_rows(&transaction, rule, size).await {
            Ok(removed) => removed,
            Err(error) if gives_way(&error) => return Ok(Some(Batch::TooMuch)),
            // One table with a fault does not keep the others.
            Err(error) if error.as_db_error().is_some() => {
                tracing::error!(
                    table = rule.table,
                    code = error.code().map(SqlState::code),
                    "old records could not be deleted"
                );
                return Ok(Some(Batch::Refused));
            }
            Err(error) => return Err(database_error(error)),
        };
        transaction
            .execute(
                "INSERT INTO retention_run_counts (run_on, rule, category, removed, finished_at)
                 VALUES ((now() AT TIME ZONE 'UTC')::DATE, $1, $2, $3,
                         CASE WHEN $4 THEN now() END)
                 ON CONFLICT (run_on, rule) DO UPDATE
                 SET removed = retention_run_counts.removed + EXCLUDED.removed,
                     finished_at = EXCLUDED.finished_at",
                &[
                    &rule.table,
                    &rule.category.code(),
                    &(removed as i64),
                    &((removed as i64) < size),
                ],
            )
            .await
            .map_err(database_error)?;
        match transaction.commit().await {
            Ok(()) => Ok(Some(Batch::Removed(removed))),
            Err(error) if gives_way(&error) => Ok(Some(Batch::TooMuch)),
            // Deferred keys are checked at the commit.
            Err(error) if error.as_db_error().is_some() => Ok(Some(Batch::Refused)),
            Err(error) => Err(database_error(error)),
        }
    }

    /// What the game keeps about people, for the privacy page (PRV-020).
    pub async fn data_use(&self) -> Result<Value, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let mut categories = Vec::new();
        for category in Category::ALL.iter().copied() {
            // No period is set: that is shown as "null", not as a number.
            let months: Option<i32> = client
                .query_one(
                    "SELECT CASE WHEN $1 = 'privacy_evidence'
                                 THEN (SELECT max(privacy_evidence_retention_months(id))
                                       FROM universes)
                                 ELSE retention_months($1) END",
                    &[&category.code()],
                )
                .await
                .map_err(database_error)?
                .get(0);
            let text = category.text();
            categories.push(json!({
                "category": category.code(),
                "title": text.title,
                "contains": text.what,
                "purpose": text.why,
                "countsFrom": text.counts_from,
                "months": months,
            }));
        }
        Ok(json!({
            "categories": categories,
            "account": {
                "contains": "Name, e-mail address, telephone number if given, settings, planets, \
                             fleets, research and everything else that the game needs to be played.",
                "keptUntil": "The account is erased.",
            },
        }))
    }

    /// Counts what the next run would delete, without deleting (RET-007).
    pub async fn retention_preview(&self) -> Result<Vec<RetentionCount>, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client
            .build_transaction()
            .read_only(true)
            .start()
            .await
            .map_err(database_error)?;
        let mut counts = Vec::new();
        for rule in retention_rules() {
            let row = transaction
                .query_one(&rule.count_sql(), &[])
                .await
                .map_err(database_error)?;
            counts.push(RetentionCount {
                table: rule.table,
                category: rule.category,
                due: row.get(0),
                held: row.get(1),
            });
        }
        Ok(counts)
    }

    /// The categories with their periods, the last runs, and whether deletion
    /// is allowed yet. With `count`, also the dry run.
    pub async fn retention_overview(&self, count: bool) -> Result<Value, PrivacyError> {
        let counts = if count {
            Some(self.retention_preview().await?)
        } else {
            None
        };
        let client = self.pool.get().await.map_err(database_error)?;
        let mut categories = Vec::new();
        for category in Category::ALL.iter().copied() {
            let row = client
                .query_one(
                    "SELECT CASE WHEN $1 = 'privacy_evidence' THEN NULL
                                 ELSE retention_months($1) END AS months,
                            latest.reason, latest.changed_by,
                            EXTRACT(EPOCH FROM latest.changed_at)::BIGINT AS changed_at
                     FROM (SELECT 1) AS always LEFT JOIN LATERAL (
                        SELECT reason, changed_by, changed_at FROM retention_settings
                        WHERE category = $1 ORDER BY id DESC LIMIT 1) AS latest ON TRUE",
                    &[&category.code()],
                )
                .await
                .map_err(database_error)?;
            let of = |pick: fn(&RetentionCount) -> i64| {
                counts.as_ref().map(|counts| {
                    counts
                        .iter()
                        .filter(|count| count.category == category)
                        .map(pick)
                        .sum::<i64>()
                })
            };
            let text = category.text();
            categories.push(json!({
                "category": category.code(),
                "title": text.title,
                "contains": text.what,
                "countsFrom": text.counts_from,
                "months": row.get::<_, Option<i32>>("months"),
                "changeable": category.has_own_setting(),
                "setting": setting_of(category),
                "reason": row.get::<_, Option<String>>("reason"),
                "changedBy": row.get::<_, Option<i32>>("changed_by"),
                "changedAtUnix": row.get::<_, Option<i64>>("changed_at"),
                "due": of(|count| count.due),
                "held": of(|count| count.held),
                "tables": tables_of(category).map(|table| table.name).collect::<Vec<_>>(),
            }));
        }
        let approval = client
            .query_opt(
                "SELECT approved_by, reason, counted,
                        EXTRACT(EPOCH FROM approved_at)::BIGINT AS approved_at
                 FROM retention_approvals ORDER BY id LIMIT 1",
                &[],
            )
            .await
            .map_err(database_error)?;
        let runs = client
            .query(
                "SELECT run_on::TEXT, EXTRACT(EPOCH FROM started_at)::BIGINT AS started_at,
                        EXTRACT(EPOCH FROM finished_at)::BIGINT AS finished_at,
                        (SELECT COALESCE(jsonb_object_agg(category, removed), '{}')
                         FROM (SELECT category, SUM(removed) AS removed FROM retention_run_counts
                               WHERE run_on = runs.run_on GROUP BY category) AS sums) AS removed,
                        (SELECT COALESCE(jsonb_agg(rule ORDER BY rule), '[]')
                         FROM retention_run_counts
                         WHERE run_on = runs.run_on AND last_error IS NOT NULL) AS failed
                 FROM retention_runs AS runs ORDER BY run_on DESC LIMIT 14",
                &[],
            )
            .await
            .map_err(database_error)?;
        Ok(json!({
            "minimumMonths": 1,
            "maximumMonths": RETENTION_MAX_MONTHS,
            "defaultMonths": RETENTION_DEFAULT_MONTHS,
            "categories": categories,
            "approval": approval.map(|row| json!({
                "approvedBy": row.get::<_, Option<i32>>("approved_by"),
                "approvedAtUnix": row.get::<_, i64>("approved_at"),
                "reason": row.get::<_, String>("reason"),
                "counted": row.get::<_, Json<Value>>("counted").0,
            })),
            "runs": runs.iter().map(|row| json!({
                "day": row.get::<_, String>("run_on"),
                "startedAtUnix": row.get::<_, i64>("started_at"),
                "finishedAtUnix": row.get::<_, Option<i64>>("finished_at"),
                "removed": row.get::<_, Json<Value>>("removed").0,
                "failedTables": row.get::<_, Json<Value>>("failed").0,
            })).collect::<Vec<_>>(),
        }))
    }

    /// Changes how long a category lasts. A longer period than six months needs
    /// a written reason, and the route asks for step-up (RET-009).
    pub async fn set_retention_months(
        &self,
        actor: &StaffActor,
        category: Category,
        months: i32,
        reason: &str,
    ) -> Result<(), StaffError> {
        let reason = reason.trim();
        if !category.has_own_setting() {
            return Err(StaffError::Invalid("category"));
        }
        if !(1..=RETENTION_MAX_MONTHS).contains(&months) {
            return Err(StaffError::Invalid("months"));
        }
        let least = if months > RETENTION_DEFAULT_MONTHS {
            20
        } else {
            3
        };
        if !(least..=500).contains(&reason.chars().count()) {
            return Err(StaffError::Invalid("reason"));
        }
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            retention_action("retention.change", category.code(), reason),
        )
        .await?;
        let transaction = action.transaction();
        // Two changes at once follow each other.
        transaction
            .query_one(
                "SELECT pg_advisory_xact_lock(hashtext('retention_settings'))",
                &[],
            )
            .await?;
        let before: Option<i32> = transaction
            .query_one("SELECT retention_months($1)", &[&category.code()])
            .await?
            .get(0);
        if before == Some(months) {
            return Err(action.refuse(StaffError::Conflict("unchanged")).await);
        }
        transaction
            .execute(
                "INSERT INTO retention_settings (category, months, reason, changed_by)
                 VALUES ($1, $2, $3, $4)",
                &[&category.code(), &months, &reason, &actor.user_id()],
            )
            .await?;
        action
            .finish(
                Some(json!({ "months": before })),
                Some(json!({ "months": months })),
            )
            .await?;
        Ok(())
    }

    /// Allows the daily deletion. The numbers of the dry run are kept with the
    /// approval.
    pub async fn approve_retention(
        &self,
        actor: &StaffActor,
        reason: &str,
    ) -> Result<Value, StaffError> {
        let reason = reason.trim();
        if !(3..=500).contains(&reason.chars().count()) {
            return Err(StaffError::Invalid("reason"));
        }
        let mut counted = serde_json::Map::new();
        for count in self
            .retention_preview()
            .await
            .map_err(|error| StaffError::Database(error.to_string()))?
        {
            let sum = counted
                .entry(count.category.code())
                .or_insert_with(|| json!(0));
            *sum = json!(sum.as_i64().unwrap_or(0) + count.due);
        }
        let counted = Value::Object(counted);
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            retention_action("retention.approve", "first_run", reason),
        )
        .await?;
        let transaction = action.transaction();
        transaction
            .query_one(
                "SELECT pg_advisory_xact_lock(hashtext('retention_approvals'))",
                &[],
            )
            .await?;
        let inserted = transaction
            .execute(
                "INSERT INTO retention_approvals (approved_by, reason, counted)
                 SELECT $1, $2, $3 WHERE NOT EXISTS (SELECT 1 FROM retention_approvals)",
                &[&actor.user_id(), &reason, &Json(&counted)],
            )
            .await?;
        if inserted == 0 {
            return Err(action
                .refuse(StaffError::Conflict("already_approved"))
                .await);
        }
        action.finish(None, Some(counted.clone())).await?;
        Ok(counted)
    }

    /// Takes the periods and the approval over from the first shard, where staff
    /// change them.
    pub async fn follow_retention_settings(&self, first: &Database) -> Result<(), PrivacyError> {
        let settings = first
            .pool
            .get()
            .await
            .map_err(database_error)?
            .query(
                "SELECT DISTINCT ON (category) category, months, reason FROM retention_settings
                 ORDER BY category, id DESC",
                &[],
            )
            .await
            .map_err(database_error)?;
        let approval = first
            .pool
            .get()
            .await
            .map_err(database_error)?
            .query_opt(
                "SELECT reason, approved_at FROM retention_approvals ORDER BY id LIMIT 1",
                &[],
            )
            .await
            .map_err(database_error)?;
        let client = self.pool.get().await.map_err(database_error)?;
        for setting in &settings {
            client
                .execute(
                    "INSERT INTO retention_settings (category, months, reason)
                     SELECT $1, $2, $3 WHERE retention_months($1) IS DISTINCT FROM $2",
                    &[
                        &setting.get::<_, String>("category"),
                        &setting.get::<_, i32>("months"),
                        &setting.get::<_, String>("reason"),
                    ],
                )
                .await
                .map_err(database_error)?;
        }
        if let Some(approval) = approval {
            client
                .execute(
                    "INSERT INTO retention_approvals (reason, approved_at, counted)
                     SELECT $1, $2, '{}' WHERE NOT EXISTS (SELECT 1 FROM retention_approvals)",
                    &[
                        &approval.get::<_, String>("reason"),
                        &approval.get::<_, SystemTime>("approved_at"),
                    ],
                )
                .await
                .map_err(database_error)?;
        }
        Ok(())
    }
}

fn retention_action(name: &'static str, target: &str, reason: &str) -> StaffActionSpec {
    StaffActionSpec {
        name,
        permission: Permission::PrivacyRetention,
        destructive: true,
        target: StaffTarget::platform("retention", target),
        reason: Some(reason.to_string()),
    }
}

/// Gave up because of someone else's lock or the time, not because of a fault.
fn gives_way(error: &tokio_postgres::Error) -> bool {
    error.code().is_some_and(|code| {
        *code == SqlState::LOCK_NOT_AVAILABLE
            || *code == SqlState::QUERY_CANCELED
            || *code == SqlState::T_R_DEADLOCK_DETECTED
    })
}

async fn remove_rows(
    transaction: &Transaction<'_>,
    rule: &RetentionRule,
    size: i64,
) -> Result<u64, tokio_postgres::Error> {
    match rule.table {
        "dark_matter_ledger" => Ok(transaction
            .query_one("SELECT retention_forget_ledger($1)", &[&(size as i32)])
            .await?
            .get::<_, i64>(0) as u64),
        // The services have no right to delete here. The step that adds the
        // function repeats the conditions of the inventory.
        "security_audit_logs"
        | "admin_audit_log"
        | "admin_audit_logs"
        | "config_change_history" => Ok(transaction
            .query_one(
                "SELECT retention_forget_records($1, $2)",
                &[&rule.table, &(size as i32)],
            )
            .await?
            .get::<_, i64>(0) as u64),
        "mcp_approvals" | "mcp_change_receipts" | "privacy_legal_holds" | "staff_grants" => {
            Ok(transaction
                .query_one(
                    "SELECT retention_forget_evidence($1, $2)",
                    &[&rule.table, &(size as i32)],
                )
                .await?
                .get::<_, i64>(0) as u64)
        }
        "gdpr_requests" => remove_requests(transaction, rule, size).await,
        _ => transaction.execute(&rule.remove_sql(), &[&size]).await,
    }
}

/// A request goes with all its evidence. An emptied account then forgets the
/// digest that could still prove whose it was.
async fn remove_requests(
    transaction: &Transaction<'_>,
    rule: &RetentionRule,
    size: i64,
) -> Result<u64, tokio_postgres::Error> {
    let ids: Vec<i32> = transaction
        .query(&rule.batch_sql("row_of.id"), &[&size])
        .await?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if ids.is_empty() {
        return Ok(0);
    }
    transaction
        .execute(
            "UPDATE users
             SET privacy_erasure_request_id = NULL, privacy_subject_hmac = NULL,
                 username = 'erased-account-' || id,
                 email = 'erased-account-' || id || '@privacy.invalid'
             WHERE privacy_erasure_request_id = ANY ($1)",
            &[&ids],
        )
        .await?;
    for part in DATA_INVENTORY
        .iter()
        .filter(|table| table.keep == Keep::With("gdpr_requests"))
    {
        transaction
            .execute(
                &format!("DELETE FROM {} WHERE request_id = ANY ($1)", part.name),
                &[&ids],
            )
            .await?;
    }
    let removed: i64 = transaction
        .query_one("SELECT retention_forget_requests($1)", &[&ids])
        .await?
        .get(0);
    Ok(removed as u64)
}

fn setting_of(category: Category) -> &'static str {
    match category {
        Category::StaffAudit => "staff_security",
        Category::PrivacyEvidence => "privacy_evidence",
        Category::Financial => "payments",
        _ => "retention",
    }
}

/// The tables of a category, with those that go along.
pub(super) fn tables_of(category: Category) -> impl Iterator<Item = &'static DataTable> {
    DATA_INVENTORY.iter().filter(move |table| {
        let mut table = *table;
        // One table goes with another, which can itself go with a third.
        for _ in 0..4 {
            match table.keep {
                Keep::Months { category: own, .. } | Keep::Clear { category: own, .. } => {
                    return own == category;
                }
                Keep::With(parent) => match super::inventory::data_table(parent) {
                    Some(parent) => table = parent,
                    None => return false,
                },
                _ => return false,
            }
        }
        false
    })
}
