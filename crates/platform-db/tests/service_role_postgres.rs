//! What the role of the services may do with every table (ADM-016).
//!
//! `service_role_rights.txt` names them all. A new table, or another right on an
//! old one, fails here until somebody has decided about it and written it down.

use std::collections::{BTreeMap, BTreeSet};

use platform_testkit::TestDatabase;
use tokio_postgres::error::SqlState;
use tokio_postgres::Client;

const RIGHTS: &str = include_str!("service_role_rights.txt");
const MIGRATIONS: &str = "universus_schema_migrations";

/// Of each table: S(elect) I(nsert) U(pdate) D(elete), and in full what no
/// service ever needs.
async fn rights(client: &Client) -> BTreeMap<String, String> {
    client
        .query(
            "SELECT entry.relname::TEXT AS name, COALESCE((
                 SELECT string_agg(short, '' ORDER BY place) FROM (VALUES
                     (1, 'SELECT', 'S'), (2, 'INSERT', 'I'), (3, 'UPDATE', 'U'),
                     (4, 'DELETE', 'D'), (5, 'TRUNCATE', ' TRUNCATE'),
                     (6, 'REFERENCES', ' REFERENCES'), (7, 'TRIGGER', ' TRIGGER')
                 ) AS known (place, privilege, short)
                 WHERE has_table_privilege('universus_app', entry.oid, privilege)
             ), 'none') AS rights
             FROM pg_class AS entry
             WHERE entry.relnamespace = 'public'::REGNAMESPACE AND entry.relkind IN ('r', 'p')",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get("name"), row.get("rights")))
        .collect()
}

fn expected() -> BTreeMap<String, String> {
    let mut known = BTreeMap::new();
    let lines = RIGHTS.lines().map(str::trim);
    for line in lines.filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let (name, rights) = line.split_once(' ').expect("a table and its rights");
        let old = known.insert(name.to_string(), rights.to_string());
        assert!(old.is_none(), "{name} is listed twice");
    }
    known
}

fn differences(
    actual: &BTreeMap<String, String>,
    wanted: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut found = Vec::new();
    for (name, rights) in actual {
        match wanted.get(name) {
            Some(known) if known == rights => {}
            Some(known) => found.push(format!("{name}: has {rights}, listed with {known}")),
            None => found.push(format!("{name} {rights}: not listed")),
        }
    }
    let gone = wanted.keys().filter(|name| !actual.contains_key(*name));
    found.extend(gone.map(|name| format!("{name}: listed but not there")));
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn the_services_have_the_listed_rights_and_no_others() {
    let db = TestDatabase::create().await;
    let owner = db.client().await;
    let found = differences(&rights(&owner).await, &expected());
    assert!(found.is_empty(), "{}", found.join("\n"));

    let row = owner
        .query_one(
            "SELECT has_schema_privilege('universus_app', 'public', 'CREATE') AS creates,
                    rolsuper OR rolcreatedb OR rolcreaterole OR rolbypassrls AS is_strong,
                    (SELECT COUNT(*) FROM pg_class WHERE relowner = pg_roles.oid) AS owned
             FROM pg_roles WHERE rolname = 'universus_app'",
            &[],
        )
        .await
        .unwrap();
    assert!(!row.get::<_, bool>("creates") && !row.get::<_, bool>("is_strong"));
    assert_eq!(row.get::<_, i64>("owned"), 0);
}

/// The database itself says no, not only its catalogue.
#[tokio::test(flavor = "multi_thread")]
async fn records_cannot_be_rewritten_by_a_service() {
    let db = TestDatabase::create().await;
    let service = db.client().await;
    service
        .batch_execute("SET ROLE universus_app")
        .await
        .unwrap();
    for statement in [
        "DELETE FROM universus_schema_migrations",
        "UPDATE universus_schema_migrations SET checksum_sha256 = checksum_sha256",
        "INSERT INTO universus_schema_migrations SELECT * FROM universus_schema_migrations",
        "TRUNCATE universus_schema_migrations",
        "DELETE FROM universus_schema_migration_runs",
        "DELETE FROM admin_audit_logs",
        "DELETE FROM security_audit_logs",
        "UPDATE staff_audit_log SET action = action",
        "UPDATE support_cases SET details = 'rewritten'",
        "UPDATE support_cases SET submitted_at = now()",
        "TRUNCATE staff_audit_log",
        "UPDATE dark_matter_ledger SET amount = 1",
        "DELETE FROM dark_matter_ledger",
        // A move runs the conditions in here as the owner of the tables.
        "UPDATE universe_move_exceptions SET condition = 'TRUE'",
        "INSERT INTO universe_move_exceptions (table_name, kind) VALUES ('users', 'shard')",
        "DELETE FROM universe_departures",
        "UPDATE config_change_history SET change_id = change_id",
        "DELETE FROM config_change_history",
    ] {
        let error = service.batch_execute(statement).await.expect_err(statement);
        assert_eq!(
            error.code(),
            Some(&SqlState::INSUFFICIENT_PRIVILEGE),
            "{statement}: {error:?}"
        );
    }
    // Reading them is how a service knows whether the database fits.
    let steps: i64 = service
        .query_one(&format!("SELECT COUNT(*) FROM {MIGRATIONS}"), &[])
        .await
        .unwrap()
        .get(0);
    assert!(steps > 100);
}

/// A database that is in use already loses the right too, and the next step can
/// still be recorded by the owner.
#[tokio::test(flavor = "multi_thread")]
async fn an_existing_database_takes_the_right_away() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(254).await;
    let owner = db.client().await;
    assert_eq!(rights(&owner).await[MIGRATIONS], "SIUD");
    db.migrate().await;
    assert_eq!(rights(&owner).await[MIGRATIONS], "S");
    let found = differences(&rights(&owner).await, &expected());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Everybody's rights on everything, as the database has written them down.
async fn all_rights(client: &Client) -> BTreeSet<String> {
    client
        .query(
            "SELECT format('%s: %s may %s%s', thing.name,
                 CASE given.grantee WHEN 0 THEN 'everybody' ELSE given.grantee::REGROLE::TEXT END,
                 given.privilege_type, CASE WHEN given.is_grantable THEN ' and pass it on' END) AS line
             FROM (
                 SELECT 'function ' || oid::REGPROCEDURE::TEXT AS name,
                        COALESCE(proacl, acldefault('f', proowner)) AS acl
                 FROM pg_proc WHERE pronamespace = 'public'::REGNAMESPACE
                 UNION ALL
                 SELECT 'relation ' || relname, COALESCE(relacl,
                        acldefault(CASE relkind WHEN 'S' THEN 's' ELSE 'r' END::\"char\", relowner))
                 FROM pg_class WHERE relnamespace = 'public'::REGNAMESPACE
                   AND relkind IN ('r', 'p', 'v', 'm', 'f', 'S')
                 UNION ALL
                 SELECT 'column ' || pg_class.relname || '.' || attname, attacl
                 FROM pg_attribute JOIN pg_class ON pg_class.oid = attrelid
                 WHERE relnamespace = 'public'::REGNAMESPACE AND attacl IS NOT NULL
                 UNION ALL
                 SELECT 'schema public', nspacl FROM pg_namespace WHERE nspname = 'public'
                 UNION ALL
                 SELECT 'new ones of kind ' || defaclobjtype::TEXT, defaclacl FROM pg_default_acl
             ) AS thing, aclexplode(thing.acl) AS given",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("line"))
        .collect()
}

/// Databases of before the role had step 222 already, but none of 140 to 221, so
/// step 157 found functions there that it does not find in a new one.
#[tokio::test(flavor = "multi_thread")]
async fn the_rights_do_not_depend_on_the_history_of_a_database() {
    let fresh = TestDatabase::create().await;
    let old = TestDatabase::create_empty().await;
    old.migrate_through(139).await;
    let owner = old.client().await;
    owner
        .batch_execute(include_str!(
            "../../../database/sql/steps/222_production_history_and_payment_at_start.sql"
        ))
        .await
        .unwrap();
    let named = "SELECT COUNT(*) FROM pg_proc, aclexplode(proacl) AS given
                 WHERE proname = 'record_universe_speed'
                   AND given.grantee = 'universus_app'::REGROLE";
    old.migrate_through(287).await;
    let additional: i64 = owner.query_one(named, &[]).await.unwrap().get(0);
    assert_eq!(additional, 1, "the history that this is about");
    old.migrate().await;

    let (new, upgraded) = (
        all_rights(&fresh.client().await).await,
        all_rights(&owner).await,
    );
    let more: Vec<_> = upgraded.difference(&new).collect();
    let fewer: Vec<_> = new.difference(&upgraded).collect();
    assert!(more.is_empty() && fewer.is_empty(), "{more:#?}\n{fewer:#?}");
    assert!(new.len() > 5_000);
}

/// Steps 284 to 287 were written after 288. A database that had 288 before them is
/// not ready, gets them with the next run, and is then like any other.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_gets_the_steps_that_came_late() {
    let late: Vec<u32> = platform_testkit::migrations::steps_on_disk()
        .into_iter()
        .map(|(version, _)| version)
        .filter(|version| (284..288).contains(version))
        .collect();
    assert!(!late.is_empty());
    let old = TestDatabase::create_empty().await;
    old.migrate_without(&late).await;
    let error = old.database().schema_ready().await.unwrap_err();
    assert!(error.contains("run the migrations again"), "{error}");

    old.migrate().await;
    assert_eq!(old.database().schema_ready().await, Ok(()));
    let fresh = TestDatabase::create().await;
    let (new, upgraded) = (
        all_rights(&fresh.client().await).await,
        all_rights(&old.client().await).await,
    );
    let different: Vec<_> = upgraded.symmetric_difference(&new).collect();
    assert!(different.is_empty(), "{different:#?}");
}

/// The one way for old records, and it does not open the tables (RET-001).
#[tokio::test(flavor = "multi_thread")]
async fn a_service_can_only_have_old_records_deleted() {
    let db = TestDatabase::create().await;
    let service = db.client().await;
    service
        .batch_execute(
            "INSERT INTO security_audit_logs (event_type, event_description, created_at)
             VALUES ('login', 'old', now() - INTERVAL '7 months'), ('login', 'new', now());
             INSERT INTO admin_audit_logs (admin_username, action_type, action_category, timestamp)
             VALUES ('boss', 'old', 'security', now() - INTERVAL '7 months'),
                    ('boss', 'new', 'security', now());
             SET ROLE universus_app",
        )
        .await
        .unwrap();
    for (table, text) in [
        ("security_audit_logs", "event_description"),
        ("admin_audit_logs", "action_type"),
    ] {
        let removed: i64 = service
            .query_one("SELECT retention_forget_records($1, 100)", &[&table])
            .await
            .unwrap()
            .get(0);
        assert_eq!(removed, 1, "{table}");
        let left: String = service
            .query_one(
                // The steps wrote entries of their own.
                &format!(
                    "SELECT string_agg({text}, ',') FROM {table} WHERE {text} IN ('old', 'new')"
                ),
                &[],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(left, "new", "{table}");
    }
    for table in ["staff_audit_log", "dark_matter_ledger", "users", MIGRATIONS] {
        let error = service
            .query_one("SELECT retention_forget_records($1, 100)", &[&table])
            .await
            .expect_err(table);
        assert_eq!(
            error.code(),
            Some(&SqlState::INVALID_PARAMETER_VALUE),
            "{table}: {error:?}"
        );
    }
}

/// ADM-016: what staff saw is what they approve, and a decision or a release
/// is made once. The functions for old records do not reach new ones.
#[tokio::test(flavor = "multi_thread")]
async fn decisions_and_holds_only_go_one_step_forward() {
    let db = TestDatabase::create().await;
    let owner = db.client().await;
    owner
        .batch_execute(
            "INSERT INTO users (id, universe_id, username, email, password_hash)
             SELECT id, 1, 'Person' || id, id || '@example.test', '!test!'
             FROM generate_series(601, 604) AS id",
        )
        .await
        .unwrap();
    let service = db.client().await;
    service
        .batch_execute(
            "SET ROLE universus_app;
             INSERT INTO mcp_approvals (universe_id, user_id, tool, permission, command_id, arguments)
             VALUES (1, 601, 'ban_player', 'users:ban', 'command-1', '{\"id\": 604}');
             INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on, placed_by)
             VALUES (1, 604, 'A court asked for it', CURRENT_DATE + 30, 601)",
        )
        .await
        .unwrap();
    let refused = |statement: String| {
        let service = &service;
        async move {
            let error = service
                .batch_execute(&statement)
                .await
                .expect_err(&statement);
            assert_eq!(
                error.code(),
                Some(&SqlState::INSUFFICIENT_PRIVILEGE),
                "{statement}: {error:?}"
            );
        }
    };
    const ASKED: [&str; 8] = [
        "user_id = 603",
        "tool = 'pardon'",
        "arguments = '{}'",
        "permission = 'users:read'",
        "command_id = 'command-2'",
        "client = 'another'",
        "expires_at = created_at + INTERVAL '14 minutes'",
        "created_at = now() + INTERVAL '1 hour', expires_at = now() + INTERVAL '1 hour'",
    ];
    const HELD: [&str; 5] = [
        "user_id = 603",
        "reason = 'Nothing much at all'",
        "placed_by = 602",
        "placed_by = NULL",
        "placed_at = now() - INTERVAL '1 year'",
    ];
    const DECIDE: &str =
        "status = 'refused', decided_by = 602, decided_at = now(), decision_reason = 'No'";
    const RELEASE: &str =
        "released_at = now(), released_by = 602, release_reason = 'The case is closed'";

    // Neither before the step, nor together with it.
    for change in ASKED {
        refused(format!("UPDATE mcp_approvals SET {change}")).await;
        refused(format!("UPDATE mcp_approvals SET {DECIDE}, {change}")).await;
    }
    refused("UPDATE mcp_approvals SET decision_reason = 'Yes'".into()).await;
    for change in HELD {
        refused(format!("UPDATE privacy_legal_holds SET {change}")).await;
        refused(format!(
            "UPDATE privacy_legal_holds SET {RELEASE}, {change}"
        ))
        .await;
    }
    service
        .batch_execute(&format!(
            "UPDATE mcp_approvals SET {DECIDE};
             UPDATE privacy_legal_holds SET review_on = CURRENT_DATE + 60;
             UPDATE privacy_legal_holds SET {RELEASE}"
        ))
        .await
        .unwrap();
    // Nor after it, back or on to another end.
    for change in ASKED.iter().chain(&[
        "status = 'done'",
        "status = 'waiting', decided_at = NULL",
        "decided_by = 603",
        "decided_by = NULL",
        "decided_at = now() - INTERVAL '1 day'",
        "decision_reason = 'Yes'",
        "outcome = 'other'",
        "answer = '{}'",
    ]) {
        refused(format!("UPDATE mcp_approvals SET {change}")).await;
    }
    for change in HELD.iter().chain(&[
        "released_at = NULL, released_by = NULL, release_reason = NULL",
        "released_at = now() - INTERVAL '2 years'",
        "released_by = 603",
        "release_reason = 'Another reason'",
        "review_on = CURRENT_DATE + 90",
        "reason = '(erased account)', release_reason = '(erased account)'",
    ]) {
        refused(format!("UPDATE privacy_legal_holds SET {change}")).await;
    }
    for statement in [
        "DELETE FROM mcp_approvals",
        "DELETE FROM privacy_legal_holds",
        "DELETE FROM gdpr_requests",
        "UPDATE retention_approvals SET reason = 'other'",
        "DELETE FROM retention_approvals",
        "UPDATE retention_settings SET months = 1",
        "DELETE FROM retention_settings",
    ] {
        refused(statement.into()).await;
    }
    for table in ["mcp_approvals", "privacy_legal_holds"] {
        let removed: i64 = service
            .query_one("SELECT retention_forget_evidence($1, 100)", &[&table])
            .await
            .unwrap()
            .get(0);
        assert_eq!(removed, 0, "{table}");
    }
    // Staff whose account is deleted are let go of, by the key of the table.
    owner
        .batch_execute("DELETE FROM users WHERE id = 602")
        .await
        .unwrap();
    let row = owner
        .query_one(
            "SELECT (SELECT status = 'refused' AND decided_by IS NULL FROM mcp_approvals),
                    (SELECT released_at IS NOT NULL AND released_by IS NULL AND placed_by = 601
                     FROM privacy_legal_holds)",
            &[],
        )
        .await
        .unwrap();
    assert!(row.get::<_, bool>(0) && row.get::<_, bool>(1));
}

/// MCP-011: a request about another shard goes over "running" to one end, and
/// the receipt of its change is written once.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_change_and_its_receipt_only_go_forward() {
    let db = TestDatabase::create().await;
    let owner = db.client().await;
    owner
        .batch_execute(
            "INSERT INTO users (id, universe_id, username, email, password_hash)
             SELECT id, 1, 'Person' || id, id || '@example.test', '!test!'
             FROM generate_series(601, 602) AS id",
        )
        .await
        .unwrap();
    let service = db.client().await;
    service
        .batch_execute(
            "SET ROLE universus_app;
             INSERT INTO mcp_approvals (universe_id, user_id, tool, permission, command_id, arguments)
             VALUES (1, 601, 'ban_player', 'users:ban', 'command-1', '{\"id\": 604}')",
        )
        .await
        .unwrap();
    let refused = |statement: &'static str, code: SqlState| {
        let service = &service;
        async move {
            let error = service.batch_execute(statement).await.expect_err(statement);
            assert_eq!(error.code(), Some(&code), "{statement}: {error:?}");
        }
    };
    let never = SqlState::INSUFFICIENT_PRIVILEGE;
    refused(
        "UPDATE mcp_approvals SET status = 'running', decided_by = 602, decided_at = now()",
        SqlState::CHECK_VIOLATION,
    )
    .await;
    service
        .batch_execute(
            "UPDATE mcp_approvals SET status = 'running', decided_by = 602, decided_at = now(),
                 change_id = gen_random_uuid(), target_shard_id = 'shard-2',
                 approver_universe_id = 1, approver_proof_at = now()",
        )
        .await
        .unwrap();
    for statement in [
        "UPDATE mcp_approvals SET status = 'waiting'",
        "UPDATE mcp_approvals SET status = 'refused'",
        "UPDATE mcp_approvals SET decided_by = 601",
        "UPDATE mcp_approvals SET decided_at = now() + INTERVAL '1 hour'",
        "UPDATE mcp_approvals SET approver_proof_at = now() - INTERVAL '1 hour'",
        "UPDATE mcp_approvals SET approver_universe_id = 2",
        "UPDATE mcp_approvals SET answer = '{}'",
        "UPDATE mcp_approvals SET arguments = '{}', status = 'done'",
        // Another shard only with another number for the change.
        "UPDATE mcp_approvals SET target_shard_id = 'shard-3'",
    ] {
        refused(statement, never.clone()).await;
    }
    service
        .batch_execute(
            "UPDATE mcp_approvals SET target_shard_id = 'shard-3', change_id = gen_random_uuid();
             INSERT INTO mcp_change_receipts (change_id, home_shard_id, approval_id, requested_by,
                                              approved_by, tool, done)
             SELECT change_id, 'shard-1', id, user_id, decided_by, tool, TRUE FROM mcp_approvals",
        )
        .await
        .unwrap();
    refused(
        "INSERT INTO mcp_change_receipts (change_id, home_shard_id, approval_id, requested_by,
                                          approved_by, tool, done, outcome)
         SELECT change_id, 'shard-1', id, user_id, decided_by, tool, FALSE, 'x' FROM mcp_approvals",
        SqlState::UNIQUE_VIOLATION,
    )
    .await;
    for statement in [
        "UPDATE mcp_change_receipts SET done = FALSE, outcome = 'x'",
        "DELETE FROM mcp_change_receipts",
    ] {
        refused(statement, never.clone()).await;
    }
    // Old ones go after their period, but not a request that has no end yet.
    owner
        .batch_execute(
            "UPDATE mcp_approvals SET created_at = created_at - INTERVAL '30 years',
                                      expires_at = expires_at - INTERVAL '30 years';
             UPDATE mcp_change_receipts SET created_at = created_at - INTERVAL '30 years'",
        )
        .await
        .unwrap();
    let forget = |table: &'static str| {
        let service = &service;
        async move {
            let removed: i64 = service
                .query_one("SELECT retention_forget_evidence($1, 100)", &[&table])
                .await
                .unwrap()
                .get(0);
            removed
        }
    };
    assert_eq!(forget("mcp_approvals").await, 0);
    service
        .batch_execute("UPDATE mcp_approvals SET status = 'done', finished_at = now()")
        .await
        .unwrap();
    for statement in [
        "UPDATE mcp_approvals SET status = 'running'",
        "UPDATE mcp_approvals SET status = 'failed'",
        "UPDATE mcp_approvals SET finished_at = NULL",
        "UPDATE mcp_approvals SET change_id = gen_random_uuid()",
    ] {
        refused(statement, never.clone()).await;
    }
    assert_eq!(forget("mcp_approvals").await, 1);
    assert_eq!(forget("mcp_change_receipts").await, 1);
}
