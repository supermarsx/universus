//! The guarantees tests rely on. See also the unit tests in `src/server.rs`.

use std::sync::Arc;

use platform_testkit::{migrations, TestDatabase, TestServer};
use tokio::sync::Barrier;

async fn exists(db: &TestDatabase, name: &str) -> bool {
    db.client()
        .await
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)",
            &[&name],
        )
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
async fn a_new_database_has_every_migration_on_disk() {
    let db = TestDatabase::create().await;
    let row = db
        .client()
        .await
        .query_one(
            "SELECT count(*), max(version) FROM universus_schema_migrations",
            &[],
        )
        .await
        .unwrap();
    let steps = migrations::steps_on_disk();
    assert_eq!(row.get::<_, i64>(0), steps.len() as i64);
    assert_eq!(row.get::<_, i64>(1), i64::from(steps.last().unwrap().0));
    db.database().ping().await.unwrap();
}

#[tokio::test]
async fn staged_migration_reaches_the_full_chain() {
    let db = TestDatabase::create_empty().await;
    let client = db.client().await;
    let version = "SELECT max(version) FROM universus_schema_migrations";
    db.migrate_through(51).await;
    assert_eq!(
        client
            .query_one(version, &[])
            .await
            .unwrap()
            .get::<_, i64>(0),
        51
    );
    db.migrate().await;
    assert_eq!(
        client
            .query_one(version, &[])
            .await
            .unwrap()
            .get::<_, i64>(0),
        i64::from(migrations::steps_on_disk().last().unwrap().0)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_tests_cannot_see_each_other() {
    let barrier = Arc::new(Barrier::new(2));
    let run = |value: i32| {
        let barrier = barrier.clone();
        tokio::spawn(async move {
            let db = TestDatabase::create().await;
            let client = db.client().await;
            client
                .batch_execute(&format!(
                    "CREATE TABLE isolation_probe (value INT);
                     INSERT INTO isolation_probe VALUES ({value});"
                ))
                .await
                .expect("the other test's table must not exist here");
            // Both databases hold their row at the same time.
            barrier.wait().await;
            let rows = client
                .query("SELECT value FROM isolation_probe", &[])
                .await
                .unwrap();
            barrier.wait().await;
            let seen = rows.iter().map(|row| row.get(0)).collect::<Vec<i32>>();
            (db.name().to_string(), seen)
        })
    };
    let (first, second) = tokio::join!(run(1), run(2));
    let (first, second) = (first.unwrap(), second.unwrap());
    assert_ne!(first.0, second.0);
    assert_eq!((first.1, second.1), (vec![1], vec![2]));
}

#[tokio::test]
async fn refuses_to_drop_a_database_it_did_not_create() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    // Looks exactly like one of ours, but was not made through the testkit.
    let foreign = format!("{}_foreign", db.name());
    client
        .batch_execute(&format!("CREATE DATABASE {foreign}"))
        .await
        .unwrap();
    for name in [foreign.as_str(), "postgres", "universus_template"] {
        let error = db.server().drop_database(name).await.unwrap_err();
        assert!(error.contains("did not create it"), "{error}");
        assert!(exists(&db, name).await);
    }
    client
        .batch_execute(&format!("DROP DATABASE {foreign}"))
        .await
        .unwrap();
}

#[tokio::test]
async fn refuses_to_drop_when_the_stored_token_changed() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let original: String = client
        .query_one(
            "SELECT shobj_description(oid, 'pg_database')
             FROM pg_database WHERE datname = current_database()",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let comment = |value: String| format!("COMMENT ON DATABASE {} IS '{value}'", db.name());
    client
        .batch_execute(&comment("someone else".into()))
        .await
        .unwrap();
    let error = db.server().drop_database(db.name()).await.unwrap_err();
    assert!(error.contains("token does not match"), "{error}");
    assert!(exists(&db, db.name()).await);
    client.batch_execute(&comment(original)).await.unwrap();
}

#[tokio::test]
async fn a_dropped_test_database_is_removed_even_with_open_connections() {
    let observer = TestDatabase::create().await;
    let db = TestDatabase::create().await;
    let name = db.name().to_string();
    let _still_open = db.client().await;
    assert!(exists(&observer, &name).await);
    drop(db);
    assert!(!exists(&observer, &name).await);
}

#[tokio::test]
async fn a_second_server_is_separate_and_ends_with_its_owner() {
    let first = TestDatabase::create().await;
    let server = TestServer::start().await;
    let second = server.create_database().await;
    assert_ne!(first.server().container_name(), server.container_name());
    assert!(!exists(&second, first.name()).await);
    second.database().ping().await.unwrap();

    let container = server.container_name().to_string();
    drop(second);
    drop(server);
    let listed = std::process::Command::new("docker")
        .args(["ps", "-aq", "--filter", &format!("name={container}")])
        .output()
        .unwrap();
    assert!(listed.status.success());
    assert!(listed.stdout.is_empty(), "container was left behind");
}

/// ADM-016: every test runs the services as production does, so that a service
/// that needs more than its rights fails here.
#[tokio::test]
async fn services_sign_in_without_owning_the_tables() {
    let db = TestDatabase::create().await;
    let (service, connection) =
        tokio_postgres::connect(&db.connection_url(), tokio_postgres::NoTls)
            .await
            .unwrap();
    tokio::spawn(connection);
    let row = service
        .query_one(
            "SELECT current_user::TEXT, pg_has_role('universus_app', 'MEMBER'),
                    (SELECT COUNT(*) FROM pg_tables
                     WHERE schemaname = 'public' AND tableowner = current_user)",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "universus_service");
    assert!(row.get::<_, bool>(1));
    assert_eq!(row.get::<_, i64>(2), 0);
    for refused in [
        "UPDATE staff_audit_log SET reason = 'nothing'",
        "ALTER TABLE staff_audit_log DISABLE TRIGGER ALL",
        "SET session_replication_role = replica",
    ] {
        assert!(service.batch_execute(refused).await.is_err(), "{refused}");
    }
}
