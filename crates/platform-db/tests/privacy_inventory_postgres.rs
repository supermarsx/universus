//! Every table and column of the real schema has an entry in the inventory.
//!
//! When this fails for a new table: decide what the export, an erasure and the
//! daily deletion do with it, and write that into
//! `src/privacy/inventory_tables.rs`. The comment at the top of
//! `src/privacy/inventory.rs` says how.

use std::collections::{BTreeMap, BTreeSet};

use platform_db::{Category, Erase, Export, Keep, DATA_INVENTORY};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

/// What the inventory misses, one line for each table or column.
async fn missing(client: &Client) -> Vec<String> {
    // Every column that can hold text or digests, that refers to an account, or
    // that has the name of a number of something without referring to a table.
    let rows = client
        .query(
            "SELECT field.table_name::TEXT, field.column_name::TEXT,
                    (field.data_type IN ('text', 'character varying', 'character', 'json', 'jsonb',
                                         'bytea', 'inet', 'cidr', 'uuid', 'ARRAY', 'xml')
                     OR (field.data_type IN ('integer', 'bigint')
                         AND field.column_name <> 'universe_id'
                         AND field.column_name ~ '(_id|_by|_ids)$|user|player|account|owner|sender|recipient|seller|buyer'
                         AND NOT EXISTS (
                            SELECT 1 FROM pg_constraint AS rule
                            JOIN pg_attribute AS own ON own.attrelid = rule.conrelid
                                                    AND own.attnum = ANY (rule.conkey)
                            WHERE rule.contype = 'f' AND own.attname = field.column_name
                              AND rule.conrelid = relation.oid))
                     OR field.data_type NOT IN (
                            'text', 'character varying', 'character', 'json', 'jsonb', 'bytea',
                            'inet', 'cidr', 'uuid', 'ARRAY', 'xml', 'integer', 'bigint', 'smallint',
                            'numeric', 'double precision', 'real', 'boolean', 'date',
                            'timestamp without time zone', 'timestamp with time zone',
                            'time without time zone', 'USER-DEFINED', 'xid8', 'pg_snapshot')
                     OR EXISTS (
                        SELECT 1 FROM pg_constraint AS rule
                        JOIN pg_attribute AS own ON own.attrelid = rule.conrelid
                                                AND own.attnum = ANY (rule.conkey)
                        WHERE rule.contype = 'f' AND rule.confrelid = 'users'::REGCLASS
                          AND rule.conrelid = relation.oid AND own.attname = field.column_name
                          AND own.attname <> 'universe_id')) AS must_be_listed
             FROM information_schema.columns AS field
             JOIN pg_class AS relation ON relation.relname = field.table_name
              AND relation.relnamespace = 'public'::REGNAMESPACE
              AND relation.relkind IN ('r', 'p', 'm') AND NOT relation.relispartition
             WHERE field.table_schema = 'public'
             ORDER BY 1, field.ordinal_position",
            &[],
        )
        .await
        .unwrap();
    let mut schema: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for row in &rows {
        schema
            .entry(row.get(0))
            .or_default()
            .push((row.get(1), row.get(2)));
    }
    let mut missing = Vec::new();
    for (table, columns) in &schema {
        let Some(entry) = DATA_INVENTORY.iter().find(|entry| entry.name == table) else {
            missing.push(format!("table {table} is not listed"));
            continue;
        };
        let listed: BTreeSet<&str> = [entry.people, entry.staff, entry.personal, entry.codes]
            .concat()
            .into_iter()
            .collect();
        for (column, must_be_listed) in columns {
            if *must_be_listed && !listed.contains(column.as_str()) {
                missing.push(format!("column {table}.{column} is not listed"));
            }
        }
        for column in listed {
            if !columns.iter().any(|(known, _)| known == column) {
                missing.push(format!(
                    "column {table}.{column} is listed but does not exist"
                ));
            }
        }
    }
    for entry in DATA_INVENTORY {
        if !schema.contains_key(entry.name) {
            missing.push(format!("table {} is listed but does not exist", entry.name));
        }
    }
    missing
}

#[tokio::test]
async fn every_table_and_column_is_listed() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    assert_eq!(missing(&client).await, Vec::<String>::new());

    // The trial: a table nobody thought of, a number without a reference, a new
    // column of a known table, and data that would be about a device.
    client
        .batch_execute(
            "CREATE TABLE trial_friends (user_id INTEGER REFERENCES users (id), nick TEXT);
             CREATE TABLE trial_settings (id BIGINT PRIMARY KEY, volume SMALLINT);
             ALTER TABLE planets ADD COLUMN visited_by INTEGER, ADD COLUMN motto VARCHAR(80);
             ALTER TABLE research ADD COLUMN browser JSONB;
             ALTER TABLE universes ADD COLUMN opened_for INTEGER REFERENCES users (id);",
        )
        .await
        .unwrap();
    assert_eq!(
        missing(&client).await,
        [
            "column planets.visited_by is not listed",
            "column planets.motto is not listed",
            "column research.browser is not listed",
            "table trial_friends is not listed",
            "table trial_settings is not listed",
            "column universes.opened_for is not listed",
        ]
    );
}

/// An entry says everything: a table about people has an export or the reason
/// against it, a step for an erasure, and a period.
#[test]
fn every_entry_is_complete() {
    let mut sections = BTreeSet::new();
    let mut names = BTreeSet::new();
    for entry in DATA_INVENTORY {
        let name = entry.name;
        assert!(names.insert(name), "{name} is listed twice");
        assert!(
            entry.why.ends_with('.') || entry.why.is_empty(),
            "{name}: {}",
            entry.why
        );
        let mut columns = BTreeSet::new();
        for column in [entry.people, entry.staff, entry.personal, entry.codes].concat() {
            assert!(columns.insert(column), "{name}.{column} is listed twice");
        }
        match entry.export {
            Export::Rows { section, .. } | Export::Query { section, .. } => {
                assert!(sections.insert(section), "section {section} is used twice");
                assert!(entry.is_personal(), "{name} is exported but names nobody");
            }
            Export::Nothing(reason) => assert!(!reason.is_empty(), "{name}"),
        }
        let refers_to = |other: &str| {
            assert!(
                DATA_INVENTORY.iter().any(|known| known.name == other),
                "{name} goes with {other}, which is not listed"
            );
        };
        if entry.is_personal() {
            assert!(!entry.erase.is_empty(), "{name} has no step for an erasure");
            assert_ne!(entry.keep, Keep::Always, "{name} has no period");
        }
        for step in entry.erase {
            if let Erase::With(other) = step {
                refers_to(other);
            }
        }
        if let Keep::With(other) = entry.keep {
            refers_to(other);
        }
    }
    for category in Category::ALL {
        assert_eq!(Category::from_code(category.code()), Some(*category));
    }
}

/// Steps 268 to 271 on a database with players, and a second time.
#[tokio::test(flavor = "multi_thread")]
async fn the_steps_work_on_a_database_with_players() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(267).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, universe_id, username, email, password_hash) VALUES
                (601, 1, 'Old', 'old@example.test', '!test!'),
                (602, 1, 'Older', 'older@example.test', '!test!');
             INSERT INTO analytics_events (event_id, user_id, event_type)
             SELECT gen_random_uuid(), account, 'page_view'
             FROM unnest(ARRAY[601, 601, 602]) AS account;",
        )
        .await
        .unwrap();
    db.migrate().await;
    for step in [
        include_str!("../../../database/sql/steps/268_retention_and_legal_holds.sql"),
        include_str!("../../../database/sql/steps/269_analytics_pseudonyms.sql"),
        include_str!("../../../database/sql/steps/270_privacy_evidence_six_months.sql"),
        include_str!("../../../database/sql/steps/271_retention_indexes.sql"),
    ] {
        client.batch_execute(step).await.unwrap();
    }
    let row = client
        .query_one(
            "SELECT count(user_id), count(pseudonym), count(DISTINCT pseudonym)
             FROM analytics_events",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        (row.get(0), row.get(1), row.get(2)),
        (0_i64, 3_i64, 2_i64),
        "no account number is left, and the events of a person stay together"
    );
    assert_eq!(missing(&client).await, Vec::<String>::new());
}
