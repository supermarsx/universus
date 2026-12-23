//! What is common to all shards: settings, roles, campaigns, themes and so on.
//! Staff change them on the first shard, and the sharding service copies the
//! differences to the others (SHD-018).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;
use tokio_postgres::{GenericClient, Transaction};

use super::copy::SAME_TEXT;
use super::moves::{references, Reference};
use super::{MoveError, UniverseMover};

/// Staff can only add rows here, and a trigger sees to it. The copy, as the
/// owner, turns that off within its transaction.
const NEVER_CHANGED: &str = "mcp_policy_versions";
const GUARD: &str = "SELECT shard_policy_versions_guarded($1)";

struct CommonTable {
    name: String,
    /// Stored columns, quoted.
    columns: Vec<String>,
    key: Vec<String>,
    /// Whether the database numbers the rows.
    numbered: bool,
}

impl CommonTable {
    fn key(&self) -> String {
        self.key.join(", ")
    }

    /// The columns that make a row different. When it was written does not.
    fn compared(&self) -> String {
        self.columns
            .iter()
            .filter(|column| *column != "updated_at")
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    }

    async fn rows(&self, client: &impl GenericClient) -> Result<BTreeMap<String, i64>, MoveError> {
        Ok(client
            .query(
                &format!(
                    "SELECT ROW({})::TEXT AS key, hashtextextended(ROW({})::TEXT, 0) AS checksum
                     FROM public.{}",
                    self.key(),
                    self.compared(),
                    self.name
                ),
                &[],
            )
            .await?
            .iter()
            .map(|row| (row.get("key"), row.get("checksum")))
            .collect())
    }

    /// `row` is JSON. As text: numbers such as 5.00 must arrive as they are.
    async fn write(&self, target: &Transaction<'_>, row: &str) -> Result<(), MoveError> {
        let mut changing: Vec<&String> = self
            .columns
            .iter()
            .filter(|column| !self.key.contains(column))
            .collect();
        // A table that is all key: the row stays as it is.
        if changing.is_empty() {
            changing = self.key.iter().collect();
        }
        let changes = changing
            .iter()
            .map(|column| format!("{column} = EXCLUDED.{column}"))
            .collect::<Vec<_>>()
            .join(", ");
        let columns = self.columns.join(", ");
        target
            .execute(
                &format!(
                    "INSERT INTO public.{name} ({columns}) {}
                     SELECT {columns} FROM jsonb_populate_record(NULL::public.{name}, $1::TEXT::JSONB)
                     ON CONFLICT ({}) DO UPDATE SET {changes}",
                    if self.numbered {
                        "OVERRIDING SYSTEM VALUE"
                    } else {
                        ""
                    },
                    self.key(),
                    name = self.name,
                ),
                &[&row],
            )
            .await?;
        Ok(())
    }
}

/// The common tables; those that others refer to come first.
async fn common_tables(
    client: &impl GenericClient,
    links: &[Reference],
) -> Result<Vec<CommonTable>, MoveError> {
    let mut waiting: Vec<CommonTable> = client
        .query(
            "SELECT rule.table_name,
                    (SELECT array_agg(quote_ident(attname) ORDER BY attnum) FROM pg_attribute
                     WHERE attrelid = class.oid AND attnum > 0 AND NOT attisdropped
                       AND attgenerated = '') AS columns,
                    (SELECT array_agg(quote_ident(attname) ORDER BY attnum)
                     FROM pg_index JOIN pg_attribute
                       ON attrelid = indrelid AND attnum = ANY (indkey)
                     WHERE indrelid = class.oid AND indisprimary) AS key,
                    EXISTS (SELECT 1 FROM pg_attribute
                            WHERE attrelid = class.oid AND attidentity <> '') AS numbered
             FROM universe_move_rules() AS rule
             JOIN pg_class AS class ON class.relname = rule.table_name
                  AND class.relnamespace = 'public'::REGNAMESPACE
             WHERE rule.kind = 'platform' ORDER BY rule.table_name",
            &[],
        )
        .await?
        .iter()
        .map(|row| {
            let name: String = row.get("table_name");
            Ok(CommonTable {
                key: row.get::<_, Option<Vec<String>>>("key").ok_or_else(|| {
                    MoveError::Refused(format!("the table {name} has no primary key"))
                })?,
                columns: row.get("columns"),
                numbered: row.get("numbered"),
                name,
            })
        })
        .collect::<Result<_, MoveError>>()?;
    let mut ordered: Vec<CommonTable> = Vec::new();
    while !waiting.is_empty() {
        let names: BTreeSet<String> = waiting.iter().map(|table| table.name.clone()).collect();
        let (ready, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|table| {
            !links.iter().any(|link| {
                link.child == table.name
                    && link.parent != table.name
                    && names.contains(&link.parent)
            })
        });
        if ready.is_empty() {
            return Err(MoveError::Refused(
                "the common tables refer to each other in a circle".to_string(),
            ));
        }
        ordered.extend(ready);
        waiting = rest;
    }
    Ok(ordered)
}

impl UniverseMover {
    /// Makes the common tables of a shard equal to those of the first one, in one
    /// transaction. Returns how many rows changed.
    pub async fn copy_common_tables(&self, shard_id: &str) -> Result<u64, MoveError> {
        let first = self.router().first_shard().shard_id().to_string();
        if first == shard_id {
            return Ok(0);
        }
        let mut original = self.owner(&first)?.pool.get().await?;
        let mut client = self.owner(shard_id)?.pool.get().await?;
        let original = original
            .build_transaction()
            .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        let mut target = client.transaction().await?;
        let same_text = SAME_TEXT.replace("SET ", "SET LOCAL ");
        original.batch_execute(&same_text).await?;
        target.batch_execute(&same_text).await?;
        // One process at a time, and none of the triggers that want a staff action.
        target
            .execute(
                "SELECT pg_advisory_xact_lock(hashtext('universus-common-tables')),
                        set_config('app.staff_audited', 'yes', TRUE)",
                &[],
            )
            .await?;
        let links = references(&*original).await?;
        let tables = common_tables(&*original, &links).await?;
        let mut changed = 0;
        let mut unguarded = false;
        let mut surplus: Vec<(&CommonTable, Vec<String>)> = Vec::new();
        for table in &tables {
            let wanted = table.rows(&*original).await?;
            let present = table.rows(&*target).await?;
            let stale: Vec<&String> = wanted
                .iter()
                .filter(|(key, checksum)| present.get(*key) != Some(checksum))
                .map(|(key, _)| key)
                .collect();
            let gone: Vec<String> = present
                .keys()
                .filter(|key| !wanted.contains_key(*key))
                .cloned()
                .collect();
            if stale.is_empty() && gone.is_empty() {
                continue;
            }
            if table.name == NEVER_CHANGED {
                target.execute(GUARD, &[&false]).await?;
                unguarded = true;
            }
            // Before the new rows: they may take over a name that has to be unique.
            if !gone.is_empty() && !remove(&mut target, table, &gone, &mut changed).await? {
                surplus.push((table, gone));
            }
            if stale.is_empty() {
                continue;
            }
            let rows: Vec<String> = original
                .query(
                    &format!(
                        "SELECT to_jsonb(item)::TEXT FROM public.{} AS item
                         WHERE ROW({})::TEXT = ANY ($1) ORDER BY {}",
                        table.name,
                        table.key(),
                        table.key()
                    ),
                    &[&stale],
                )
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            people_of(&*original, &*target, table, &links, &rows).await?;
            tracing::debug!(shard_id, table = %table.name, keys = ?stale, "copying");
            for row in &rows {
                table.write(&target, row).await?;
                changed += 1;
            }
        }
        // What was still needed by rows of a table further down.
        for (table, keys) in surplus.iter().rev() {
            if !remove(&mut target, table, keys, &mut changed).await? {
                tracing::warn!(shard_id, table = %table.name, rows = keys.len(),
                    "rows that the first shard does not have are still in use");
            }
        }
        if unguarded {
            target.execute(GUARD, &[&true]).await?;
        }
        target.commit().await?;
        Ok(changed)
    }
}

/// `false` if other rows still need them.
async fn remove(
    target: &mut deadpool_postgres::Transaction<'_>,
    table: &CommonTable,
    keys: &[String],
    changed: &mut u64,
) -> Result<bool, MoveError> {
    let attempt = target.transaction().await?;
    let removed = attempt
        .execute(
            &format!(
                "DELETE FROM public.{} WHERE ROW({})::TEXT = ANY ($1)",
                table.name,
                table.key()
            ),
            &[&keys],
        )
        .await;
    match removed.map_err(MoveError::from) {
        Ok(rows) => {
            attempt.commit().await?;
            *changed += rows;
            Ok(true)
        }
        Err(MoveError::Refused(_)) => {
            attempt.rollback().await?;
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Staff whom rows name as their author. Their account may be on any shard, also
/// on the one that gets the rows: there is nothing to enter then.
async fn people_of(
    original: &impl GenericClient,
    target: &impl GenericClient,
    table: &CommonTable,
    links: &[Reference],
    rows: &[String],
) -> Result<(), MoveError> {
    let values: Vec<Value> = rows
        .iter()
        .filter_map(|row| serde_json::from_str(row).ok())
        .collect();
    let mut people: Vec<i32> = links
        .iter()
        .filter(|link| link.child == table.name && link.parent == "users")
        .filter_map(|link| link.field.as_deref())
        .flat_map(|field| values.iter().filter_map(move |row| row[field].as_i64()))
        .filter_map(|id| i32::try_from(id).ok())
        .collect();
    people.sort_unstable();
    people.dedup();
    if people.is_empty() {
        return Ok(());
    }
    let at_home: Vec<i32> = target
        .query(
            "SELECT id FROM users WHERE id = ANY ($1) AND universe_id <> 0",
            &[&people],
        )
        .await?
        .iter()
        .map(|row| row.get("id"))
        .collect();
    // Universe 0: the first shard, too, only has an entry for the person. An
    // account of both shards with one number is still refused.
    let names: HashMap<i32, String> = original
        .query(
            "SELECT id, username::TEXT AS username FROM users
             WHERE id = ANY ($1) AND NOT (universe_id = 0 AND id = ANY ($2))",
            &[&people, &at_home],
        )
        .await?
        .iter()
        .map(|row| (row.get("id"), row.get("username")))
        .collect();
    for (id, username) in names {
        target
            .execute("SELECT person_elsewhere($1, $2)", &[&id, &username])
            .await?;
    }
    Ok(())
}
