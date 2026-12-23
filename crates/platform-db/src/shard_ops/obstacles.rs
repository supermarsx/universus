//! What would make a move fail. All of it is found by reading, while players go
//! on, so that no universe goes into maintenance for a move that cannot end.
//!
//! Nothing here knows a table by name: the unique keys, foreign keys and checks
//! come from the database, so those of a later step are looked at as well.

use std::collections::{BTreeMap, HashSet};

use futures_util::{pin_mut, TryStreamExt};
use tokio_postgres::GenericClient;

use super::copy::MovedTable;
use super::moves::{Reference, ShardMoveBlocker};
use super::MoveError;

/// Rows in the way, by the table they are in.
type Found = BTreeMap<String, i64>;

fn blocker(code: &'static str, message: &str, found: Found) -> Option<ShardMoveBlocker> {
    (!found.is_empty()).then(|| ShardMoveBlocker {
        code,
        message: message.to_string(),
        count: found.values().sum(),
        tables: found.into_keys().collect(),
    })
}

/// `here` and `there` must be read-only transactions that write values as
/// [`SAME_TEXT`](super::copy::SAME_TEXT) says.
pub(super) async fn obstacles(
    here: &impl GenericClient,
    there: &impl GenericClient,
    universes: &[i64],
    tables: &[MovedTable],
    links: &[Reference],
) -> Result<Vec<ShardMoveBlocker>, MoveError> {
    let leaving: Vec<&MovedTable> = tables.iter().filter(|table| !table.shared).collect();
    let (mut numbers, taken) = keys_taken(here, there, &leaving).await?;
    let people = people_mistaken(here, there, universes, &leaving, links).await?;
    if people > 0 {
        *numbers.entry("users".to_string()).or_default() += people;
    }
    let (apart, missing) = rows_apart(here, there, tables, links).await?;
    Ok([
        blocker(
            "numbers_taken",
            "Rows of the shard have the same numbers, from before it was part of this directory",
            numbers,
        ),
        blocker(
            "entries_taken",
            "The shard has entries that must be unique and that the universe has as well",
            taken,
        ),
        blocker(
            "rows_apart",
            "Rows of this universe and of others need each other",
            apart,
        ),
        blocker(
            "common_missing",
            "The shard does not have settings that the universe uses",
            missing,
        ),
        blocker(
            "rows_refused",
            "Old rows of the universe break a rule that the shard would apply to them",
            rows_refused(here, &leaving).await?,
        ),
    ]
    .into_iter()
    .flatten()
    .collect())
}

/// Rows on the shard with the number of a moving row, and with another unique
/// key of one.
async fn keys_taken(
    here: &impl GenericClient,
    there: &impl GenericClient,
    leaving: &[&MovedTable],
) -> Result<(Found, Found), MoveError> {
    let names: Vec<&str> = leaving.iter().map(|table| table.name.as_str()).collect();
    // A key with the universe is free where the universe is not.
    let keys = here
        .query(
            "SELECT class.relname::TEXT AS table_name, uniq.indisprimary AS is_number,
                    uniq.indnullsnotdistinct AS nulls_count,
                    (SELECT string_agg(pg_get_indexdef(uniq.indexrelid, place, TRUE), ', '
                                       ORDER BY place)
                     FROM generate_series(1, uniq.indnkeyatts) AS place) AS key,
                    COALESCE(pg_get_expr(uniq.indpred, uniq.indrelid), 'TRUE') AS predicate,
                    ARRAY(SELECT quote_ident(field.attname) FROM pg_attribute AS field
                          WHERE field.attrelid = class.oid
                            AND field.attnum = ANY (uniq.indkey::SMALLINT[])
                            AND field.atttypid IN ('INTEGER'::REGTYPE, 'BIGINT'::REGTYPE)
                            AND field.attnotnull
                          ORDER BY field.attnum) AS numbers
             FROM pg_index AS uniq
             JOIN pg_class AS class ON class.oid = uniq.indrelid
             WHERE uniq.indisunique AND class.relnamespace = 'public'::REGNAMESPACE
               AND class.relname = ANY ($1)
               AND NOT EXISTS (SELECT 1 FROM pg_attribute AS field
                               WHERE field.attrelid = class.oid AND field.attname = 'universe_id'
                                 AND field.attnotnull
                                 AND field.attnum = ANY (uniq.indkey::SMALLINT[]))
             ORDER BY class.relname, uniq.indexrelid",
            &[&names],
        )
        .await?;
    let (mut numbers, mut taken) = (Found::new(), Found::new());
    for key in &keys {
        let name: String = key.get("table_name");
        let Some(table) = leaving.iter().find(|table| table.name == name) else {
            continue;
        };
        // Names and addresses of accounts have a check of their own.
        if name == "users" && !key.get::<_, bool>("is_number") {
            continue;
        }
        let columns: String = key.get("key");
        let mut counted = format!("({})", key.get::<_, String>("predicate"));
        if !key.get::<_, bool>("nulls_count") {
            counted += &format!(" AND num_nulls({columns}) = 0");
        }
        // Each shard has its own numbers, so this mostly leaves nothing to compare.
        let numbered: Vec<String> = key.get("numbers");
        let mut near = String::new();
        if !numbered.is_empty() {
            let ends = numbered
                .iter()
                .map(|column| format!("MIN({column})::BIGINT, MAX({column})::BIGINT"))
                .collect::<Vec<_>>()
                .join(", ");
            let row = here
                .query_one(
                    &format!("SELECT {ends} FROM {} AND {counted}", table.here()),
                    &[],
                )
                .await?;
            if row.get::<_, Option<i64>>(0).is_none() {
                continue;
            }
            for (at, column) in numbered.iter().enumerate() {
                let (first, last): (i64, i64) = (row.get(at * 2), row.get(at * 2 + 1));
                near += &format!(" AND {column} BETWEEN {first} AND {last}");
            }
        }
        if name == "users" {
            // Entries that stand for somebody give way to the account itself.
            near += " AND universe_id <> 0";
        }
        let hash = format!("SELECT hashtextextended(ROW({columns})::TEXT, 0)");
        let present = hashes(
            there,
            &format!("{hash} FROM public.{name} WHERE {counted}{near}"),
        )
        .await?
        .try_collect::<HashSet<i64>>()
        .await?;
        if present.is_empty() {
            continue;
        }
        let wanted = hashes(here, &format!("{hash} FROM {} AND {counted}", table.here())).await?;
        pin_mut!(wanted);
        let mut same = 0;
        while let Some(hash) = wanted.try_next().await? {
            same += i64::from(present.contains(&hash));
        }
        if same > 0 {
            let found = if key.get("is_number") {
                &mut numbers
            } else {
                &mut taken
            };
            *found.entry(name).or_default() += same;
        }
    }
    Ok((numbers, taken))
}

async fn hashes(
    client: &impl GenericClient,
    sql: &str,
) -> Result<impl futures_util::Stream<Item = Result<i64, tokio_postgres::Error>>, MoveError> {
    let none: [&(dyn tokio_postgres::types::ToSql + Sync); 0] = [];
    let rows = client.query_raw(sql, none).await?;
    Ok(rows.map_ok(|row| row.get(0)))
}

/// Accounts that stay and that moving rows name, but whose number is that of
/// somebody else on the shard.
async fn people_mistaken(
    here: &impl GenericClient,
    there: &impl GenericClient,
    universes: &[i64],
    leaving: &[&MovedTable],
    links: &[Reference],
) -> Result<i64, MoveError> {
    let mut named: HashSet<i32> = HashSet::new();
    for link in links.iter().filter(|link| link.names_a_person()) {
        let Some(table) = leaving.iter().find(|table| table.name == link.child) else {
            continue;
        };
        named.extend(
            here.query(
                // An array is read once. Joined, the rule of the rows may be
                // applied again for every person, which took a minute for 10,000.
                &format!(
                    "SELECT person.id FROM public.users AS person
                     WHERE person.universe_id <> 0 AND NOT person.universe_id = ANY ($1)
                       AND person.id = ANY (ARRAY(SELECT DISTINCT {} FROM ({}) AS child))",
                    link.columns,
                    table.rows()
                ),
                &[&universes],
            )
            .await?
            .iter()
            .map(|row| row.get::<_, i32>(0)),
        );
    }
    if named.is_empty() {
        return Ok(0);
    }
    let named: Vec<i32> = named.into_iter().collect();
    Ok(there
        .query_one(
            "SELECT COUNT(*) FROM users WHERE id = ANY ($1) AND universe_id <> 0",
            &[&named],
        )
        .await?
        .get(0))
}

/// Rows that would lose the row they refer to, and what is common to all shards
/// but not there.
async fn rows_apart(
    here: &impl GenericClient,
    there: &impl GenericClient,
    tables: &[MovedTable],
    links: &[Reference],
) -> Result<(Found, Found), MoveError> {
    let moved = |name: &str| tables.iter().find(|table| table.name == name);
    let (mut apart, mut missing) = (Found::new(), Found::new());
    for link in links.iter().filter(|link| !link.names_a_person()) {
        let (child, parent) = (moved(&link.child), moved(&link.parent));
        // The rows of one follow those of the other by rule.
        if let (Some(child), Some(parent)) = (child, parent) {
            if link.is_the_rule_of(child, parent) {
                continue;
            }
        }
        let count = |found: &mut Found, count: i64| {
            if count > 0 {
                *found.entry(link.child.clone()).or_default() += count;
            }
        };
        match (child, parent) {
            (None, None) => {}
            (child, Some(parent)) if !parent.shared => {
                let goes = format!(
                    "EXISTS (SELECT 1 FROM ({}) AS parent WHERE {})",
                    parent.rows(),
                    link.joined
                );
                if let Some(child) = child.filter(|child| !child.shared) {
                    let sql = format!(
                        "SELECT COUNT(*) FROM ({}) AS child WHERE {} AND NOT {goes}",
                        child.rows(),
                        link.present
                    );
                    count(&mut apart, here.query_one(&sql, &[]).await?.get(0));
                }
                let staying = match child {
                    Some(child) if !child.shared => child.other_rows(),
                    _ => format!("SELECT * FROM public.{}", link.child),
                };
                let sql = format!(
                    "SELECT COUNT(*) FROM ({staying}) AS child WHERE {} AND {goes}",
                    link.present
                );
                count(&mut apart, here.query_one(&sql, &[]).await?.get(0));
            }
            // Either comes along, or is on every shard.
            (_, Some(_)) => {}
            (Some(child), None) => {
                let wanted: Vec<String> = here
                    .query(
                        &format!(
                            "SELECT DISTINCT ROW({})::TEXT FROM ({}) AS child WHERE {}",
                            link.columns,
                            child.rows(),
                            link.present
                        ),
                        &[],
                    )
                    .await?
                    .iter()
                    .map(|row| row.get(0))
                    .collect();
                if wanted.is_empty() {
                    continue;
                }
                let sql = format!(
                    "SELECT COUNT(*) FROM unnest($1::TEXT[]) AS wanted (key)
                     WHERE key NOT IN (SELECT ROW({})::TEXT FROM public.{} AS parent)",
                    link.targets, link.parent
                );
                let gone: i64 = there.query_one(&sql, &[&wanted]).await?.get(0);
                if gone > 0 {
                    *missing.entry(link.parent.clone()).or_default() += gone;
                }
            }
        }
    }
    Ok((apart, missing))
}

/// Rows from before a check that was only added for new ones.
async fn rows_refused(
    here: &impl GenericClient,
    leaving: &[&MovedTable],
) -> Result<Found, MoveError> {
    let checks = here
        .query(
            "SELECT class.relname::TEXT, pg_get_expr(rule.conbin, rule.conrelid)
             FROM pg_constraint AS rule JOIN pg_class AS class ON class.oid = rule.conrelid
             WHERE rule.contype = 'c' AND NOT rule.convalidated
               AND class.relnamespace = 'public'::REGNAMESPACE
             ORDER BY 1, 2",
            &[],
        )
        .await?;
    let mut found = Found::new();
    for check in &checks {
        let (name, rule): (String, String) = (check.get(0), check.get(1));
        let Some(table) = leaving.iter().find(|table| table.name == name) else {
            continue;
        };
        let broken: i64 = here
            .query_one(
                &format!("SELECT COUNT(*) FROM {} AND NOT ({rule})", table.here()),
                &[],
            )
            .await?
            .get(0);
        if broken > 0 {
            *found.entry(name).or_default() += broken;
        }
    }
    Ok(found)
}
