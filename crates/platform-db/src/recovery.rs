//! What has to happen between restoring a backup and letting anybody in
//! (BKP-005, BKP-006, PRV-011).
//!
//! A restored database believes that it is still the chosen moment. Since then
//! people were paid, written to, signed out, dismissed and erased, and none of
//! that can be taken back. [`Database::settle_after_restore`] makes the restored
//! database agree with it. It is told what happened by the *lost* database: the
//! same database, restored a second time up to the last archived change. Without
//! one it takes the careful side everywhere.
//!
//! Only what reaches outside the game is carried over. The game itself goes on
//! from the chosen moment; that is what a restore is for.
//!
//! It runs as the owner of the tables while the services are locked out, and can
//! be repeated. The scripts in `scripts/backup` do all of this in order.

mod accounts;
mod directory;
mod marker;
mod messages;
mod payments;

pub use marker::WaitingRestore;

use std::time::SystemTime;

use adapter_provider_payments::Gateways;
use deadpool_postgres::{Client, Transaction};
use serde_json::{json, Value};

use crate::{CommunicationEvidenceKey, Database, DbResult, ErasedAccount, RepeatedErasure};

/// More numbers than anybody can have used between the last archived change and
/// the failure.
const SPARE_NUMBERS: i64 = 100_000;
const SPARE_UNIVERSES: i64 = 100;
const ROWS_AT_ONCE: usize = 1_000;

pub struct Restore<'a> {
    /// The moment that was chosen.
    pub restored_to: SystemTime,
    /// No service has worked with the old database since.
    pub lost_until: SystemTime,
    pub lost: Option<&'a Database>,
    /// From the list kept with the backups. Those of `lost` are added.
    pub erased: &'a [ErasedAccount],
    pub evidence_key: &'a CommunicationEvidenceKey,
    /// Payments are compared with these before anybody can ask for a refund.
    pub gateways: Option<&'a Gateways>,
}

impl Database {
    /// See the module. The answer is a report for the operator; `todo` in it
    /// lists what only a person can do.
    pub async fn settle_after_restore(&self, restore: &Restore<'_>) -> DbResult<Value> {
        let mut client = self.recovery_client().await?;
        let transaction = client.transaction().await.map_err(text)?;
        prepare(&transaction, restore).await?;

        let access = accounts::close_access(&transaction).await?;
        let (mut security, mut mail, mut money) = (Value::Null, Value::Null, Value::Null);
        let mut todo = Vec::new();
        if let Some(lost) = restore.lost {
            let source = lost.recovery_client().await?;
            same_database(&transaction, &source).await?;
            security = accounts::carry_over(&transaction, &source, restore, &mut todo).await?;
            messages::import(&transaction, &source, restore).await?;
            money = payments::import(&transaction, &source, restore, &mut todo).await?;
        } else {
            todo.push(json!({
                "what": "no_lost_database",
                "text": "Changes after the chosen moment are not known. Compare the payments and \
                         refunds of that time with the pages of the payment gateways, and take \
                         away again what was taken away from staff.",
            }));
        }
        mail["messages"] = messages::settle(&transaction, restore).await?;
        payments::ask_before_paying(&transaction).await?;
        let numbers = skip_numbers(&transaction, restore.lost).await?;
        transaction.commit().await.map_err(text)?;
        drop(client);

        let credited = self.settle_imported_orders(&money, &mut todo).await?;
        let erasures = self.repeat_erasures(restore, &mut todo).await?;
        let compared = match restore.gateways {
            Some(gateways) => self.compare_all_payments(gateways, &mut todo).await?,
            None => Value::Null,
        };
        Ok(json!({
            "accessClosed": access,
            "carriedOver": security,
            "mail": mail,
            "payments": { "imported": money, "credited": credited, "compared": compared },
            "erasures": erasures,
            "countersMoved": numbers,
            "todo": todo,
        }))
    }

    pub(crate) async fn recovery_client(&self) -> DbResult<Client> {
        self.pool.get().await.map_err(text)
    }

    async fn repeat_erasures(
        &self,
        restore: &Restore<'_>,
        todo: &mut Vec<Value>,
    ) -> DbResult<Value> {
        let mut erased = restore.erased.to_vec();
        if let Some(lost) = restore.lost {
            let all = lost.erased_accounts(SystemTime::UNIX_EPOCH).await;
            erased.extend(all.map_err(|error| error.to_string())?);
        }
        // The same erasure can be in both, once in whole seconds.
        erased.sort_by_key(|account| {
            (
                account.universe_id,
                account.user_id,
                std::cmp::Reverse(account.erased_at),
            )
        });
        erased.dedup_by_key(|account| (account.universe_id, account.user_id));
        let (mut repeated, mut present, mut unknown) = (0, 0, 0);
        for account in &erased {
            match self.repeat_erasure(account, restore.evidence_key).await {
                Ok(RepeatedErasure::Erased) => repeated += 1,
                Ok(RepeatedErasure::AlreadyErased) => present += 1,
                Ok(RepeatedErasure::UnknownAccount) => {
                    unknown += 1;
                    if let Some(entry) = self.later_account(account).await? {
                        todo.push(entry);
                    }
                }
                // The others must not wait for this one, but nobody gets in
                // before it is done.
                Err(error) => todo.push(json!({
                    "what": "erasure_failed",
                    "blocks": true,
                    "universeId": account.universe_id,
                    "userId": account.user_id,
                    "text": error.to_string(),
                })),
            }
        }
        Ok(json!({ "repeated": repeated, "alreadyErased": present, "neverRestored": unknown }))
    }

    /// An account that is not erased although its number is in the list, because
    /// it is younger than the erasure. That is another person, or a clock was
    /// wrong; only somebody who compares the two can tell.
    async fn later_account(&self, erased: &ErasedAccount) -> DbResult<Option<Value>> {
        let client = self.recovery_client().await?;
        let row = client
            .query_opt(
                "SELECT to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
                        to_char($2::TIMESTAMPTZ AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
                 FROM users WHERE id = $1 AND privacy_erased_at IS NULL",
                &[&erased.user_id, &erased.erased_at],
            )
            .await
            .map_err(text)?;
        Ok(row.map(|row| {
            json!({
                "what": "erasure_unclear",
                "userId": erased.user_id,
                "accountCreatedAt": row.get::<_, String>(0),
                "erasedAt": row.get::<_, String>(1),
                "text": "The list of erasures names this number, but the account was made after \
                         that. If it is the same person, erase the account on the admin site.",
            })
        }))
    }
}

fn text(error: impl std::error::Error) -> String {
    // tokio-postgres says only "db error" by itself.
    match error.source() {
        Some(source) => format!("{error}: {source}"),
        None => error.to_string(),
    }
}

async fn prepare(transaction: &Transaction<'_>, restore: &Restore<'_>) -> DbResult<()> {
    let actor = restore
        .evidence_key
        .evidence_hmac("communication-actor-v1", "service:recovery");
    let actor: String = actor.iter().map(|byte| format!("{byte:02x}")).collect();
    transaction
        .query(
            "SELECT set_config('app.communication_actor_subject_hmac', $1, TRUE),
                    set_config('app.communication_change_reason', 'restore', TRUE),
                    set_config('app.privacy_actor_type', 'system', TRUE),
                    set_config('app.privacy_reason_code', 'restore', TRUE),
                    set_config('timezone', 'UTC', TRUE)",
            &[&actor],
        )
        .await
        .map_err(text)?;
    transaction
        .batch_execute("CREATE TEMP TABLE restore_window (since TIMESTAMPTZ, until TIMESTAMPTZ) ON COMMIT DROP")
        .await
        .map_err(text)?;
    transaction
        .execute(
            "INSERT INTO restore_window VALUES ($1, $2)",
            &[&restore.restored_to, &restore.lost_until],
        )
        .await
        .map_err(text)?;
    Ok(())
}

/// A copy of another shard would hand accounts to strangers.
async fn same_database(restored: &Transaction<'_>, lost: &Client) -> DbResult<()> {
    const IDENTITY: &str = "SELECT system_identifier::TEXT || ' ' || current_database()
                            FROM pg_control_system()";
    let here: String = restored
        .query_one(IDENTITY, &[])
        .await
        .map_err(text)?
        .get(0);
    let there: String = lost.query_one(IDENTITY, &[]).await.map_err(text)?.get(0);
    // Test databases share one server, so there only the name differs.
    if here.split(' ').next() != there.split(' ').next() {
        return Err("the lost database is not a copy of this one".to_string());
    }
    Ok(())
}

/// Copies rows of the lost database into the temporary table `lost_<table>`.
/// By name of the column, so a step that was applied in between does not matter.
async fn import(
    transaction: &Transaction<'_>,
    lost: &Client,
    table: &str,
    columns: &[&str],
    condition: &str,
    since: SystemTime,
) -> DbResult<()> {
    let list = columns.join(", ");
    transaction
        .batch_execute(&format!(
            "CREATE TEMP TABLE lost_{table} ON COMMIT DROP AS SELECT {list} FROM {table} WITH NO DATA"
        ))
        .await
        .map_err(text)?;
    let rows = lost
        .query(
            &format!(
                "SELECT to_jsonb(kept)::TEXT
                 FROM (SELECT {list} FROM {table} WHERE {condition}
                         AND $1::TIMESTAMPTZ IS NOT NULL) AS kept"
            ),
            &[&since],
        )
        .await
        .map_err(|error| format!("reading {table}: {}", text(error)))?;
    let rows: Vec<String> = rows.iter().map(|row| row.get(0)).collect();
    for part in rows.chunks(ROWS_AT_ONCE) {
        transaction
            .execute(
                &format!(
                    "INSERT INTO lost_{table} ({list})
                     SELECT {} FROM unnest($1::TEXT[]) AS line,
                          jsonb_populate_record(NULL::public.{table}, line::JSONB) AS kept",
                    columns
                        .iter()
                        .map(|column| if *column == "*" {
                            "kept.*".to_string()
                        } else {
                            format!("kept.{column}")
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                )
                .replace("(*)", ""),
                &[&part],
            )
            .await
            .map_err(|error| format!("copying {table}: {}", text(error)))?;
    }
    Ok(())
}

async fn count(transaction: &Transaction<'_>, what: &str, sql: &str) -> DbResult<i64> {
    transaction
        .execute(sql, &[])
        .await
        .map(|rows| rows as i64)
        .map_err(|error| format!("{what}: {}", text(error)))
}

/// Numbers given out after the chosen moment are known outside: to payment
/// gateways as references, in links and in old tokens. None is given out again.
async fn skip_numbers(transaction: &Transaction<'_>, lost: Option<&Database>) -> DbResult<i64> {
    const COUNTERS: &str = "SELECT sequencename::TEXT AS name, COALESCE(last_value, 0) AS last
                            FROM pg_sequences WHERE schemaname = 'public'";
    let (mut names, mut reached) = (Vec::<String>::new(), Vec::<i64>::new());
    if let Some(lost) = lost {
        for row in lost
            .recovery_client()
            .await?
            .query(COUNTERS, &[])
            .await
            .map_err(text)?
        {
            names.push(row.get("name"));
            reached.push(row.get("last"));
        }
    }
    // A shard may have a block of numbers only; the gateway gives it the next
    // one when it sees the counter at its end.
    transaction
        .query(
            "SELECT setval(format('public.%I', counter.sequencename)::REGCLASS,
                           LEAST(counter.max_value,
                                 GREATEST(COALESCE(counter.last_value, 0), COALESCE(lost.last, 0))
                                 + CASE WHEN counter.sequencename LIKE 'universes%'
                                        THEN $3::BIGINT ELSE $4::BIGINT END))
             FROM pg_sequences AS counter
             LEFT JOIN unnest($1::TEXT[], $2::BIGINT[]) AS lost (name, last)
                    ON lost.name = counter.sequencename
             WHERE counter.schemaname = 'public' AND counter.increment_by > 0",
            &[&names, &reached, &SPARE_UNIVERSES, &SPARE_NUMBERS],
        )
        .await
        .map(|rows| rows.len() as i64)
        .map_err(text)
}
