//! Registration privacy and where new players start (PLN-001).

use std::collections::BTreeSet;

use platform_db::{AccountCreateError, AccountCreateInput, Database};
use platform_testkit::TestDatabase;

type Place = (i32, i32, i32);

async fn register(database: &Database, name: String) -> Result<i32, AccountCreateError> {
    database
        .register_account_with_starting_state(AccountCreateInput {
            email: format!("{name}@example.test"),
            username: name,
            password_hash: "!test!".to_string(),
        })
        .await
        .map(|account| account.id.parse().unwrap())
}

async fn homes(client: &tokio_postgres::Client) -> Vec<Place> {
    client
        .query(
            "SELECT galaxy, system, position FROM planets
             JOIN users ON users.id = user_id AND username LIKE 'New%'
             ORDER BY planets.id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn duplicate_registration_keeps_names_and_addresses_out_of_postgres_logs() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let nonce = rand::random::<u32>();
    let name = format!("New{nonce}");
    let email = format!("private{nonce}@example.test");
    let signup = |username: String, email: String| {
        database.register_account_with_starting_state(AccountCreateInput {
            username,
            email,
            password_hash: "!test!".to_string(),
        })
    };
    signup(name.clone(), email.clone()).await.unwrap();
    for duplicate in [
        signup(name.to_lowercase(), format!("other{nonce}@example.test")),
        signup(format!("Other{nonce}"), email.clone()),
    ] {
        assert!(matches!(
            duplicate.await,
            Err(AccountCreateError::Duplicate)
        ));
    }
    let client = db.client().await;
    assert_eq!(homes(&client).await.len(), 1);

    // A unique marker confirms we actually read this run's server log and
    // that Docker has received both earlier registration attempts.
    let marker = format!("registration-check-{nonce}");
    client
        .batch_execute(&format!("DO $$ BEGIN RAISE LOG '{marker}'; END $$"))
        .await
        .unwrap();
    for _ in 0..10 {
        let output = std::process::Command::new("docker")
            .args(["logs", "--tail", "2000", db.server().container_name()])
            .output()
            .unwrap();
        assert!(output.status.success());
        let logs = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        if logs.contains(&marker) {
            assert!(
                !logs.contains(&name.to_lowercase()),
                "duplicate username in server log"
            );
            assert!(!logs.contains(&email), "duplicate email in server log");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("PostgreSQL log marker missing");
}

#[tokio::test(flavor = "multi_thread")]
async fn pln_001_homes_are_on_positions_4_to_12_and_spread_even_when_many_register_at_once() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let players: Vec<_> = (0..40)
        .map(|number| {
            let database = database.clone();
            tokio::spawn(async move { register(&database, format!("New{number}")).await })
        })
        .collect();
    for player in players {
        player.await.unwrap().expect("registration");
    }
    let homes = homes(&db.client().await).await;
    assert!(
        homes.iter().all(|home| (4..=12).contains(&home.2)),
        "{homes:?}"
    );
    assert_eq!(homes.iter().collect::<BTreeSet<_>>().len(), 40);
    let systems: BTreeSet<_> = homes.iter().map(|home| (home.0, home.1)).collect();
    assert_eq!(
        systems.len(),
        40,
        "one player per system while there are free ones"
    );
    let positions: BTreeSet<_> = homes.iter().map(|home| home.2).collect();
    assert!(positions.len() >= 6, "{positions:?}");
    // Near enough to each other to play.
    assert!(homes.iter().all(|home| home.0 == 1), "{homes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn pln_001_the_last_free_place_is_found_and_then_registration_is_refused() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    // Everything is taken except one place, and places no player starts on.
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('Owner', 'owner@example.test', '!test!');
             INSERT INTO planets (user_id, name, galaxy, system, position)
             SELECT (SELECT id FROM users WHERE username = 'Owner'), 'Taken',
                    galaxy, system, position
             FROM generate_series(1, 9) AS galaxy, generate_series(1, 499) AS system,
                  generate_series(4, 12) AS position
             WHERE (galaxy, system, position) <> (7, 311, 9);
             ANALYZE planets;",
        )
        .await
        .unwrap();
    let database = db.database();
    let started = std::time::Instant::now();
    let (left, right) = tokio::join!(
        register(&database, "NewLeft".to_string()),
        register(&database, "NewRight".to_string()),
    );
    println!(
        "two registrations in a full universe: {:?}",
        started.elapsed()
    );
    let refused = [&left, &right]
        .into_iter()
        .filter(|result| matches!(result, Err(AccountCreateError::UniverseFull)))
        .count();
    assert_eq!(refused, 1, "{left:?} {right:?}");
    assert_eq!(homes(&client).await, [(7, 311, 9)]);
    // Nothing of the refused account stays.
    let players: i64 = client
        .query_one("SELECT COUNT(*) FROM users WHERE username LIKE 'New%'", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(players, 1);
}

/// A settler who takes the place at the same moment does not take the lock.
#[tokio::test(flavor = "multi_thread")]
async fn pln_001_a_place_taken_meanwhile_is_replaced_by_another() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let mut client = db.client().await;
    // Learn which place is next, without using it.
    let probe = register(&database, "NewProbe".to_string()).await.unwrap();
    let next = homes(&client).await[0];
    client
        .execute("DELETE FROM planets WHERE user_id = $1", &[&probe])
        .await
        .unwrap();
    let settling = client.transaction().await.unwrap();
    settling
        .execute(
            "INSERT INTO planets (user_id, name, galaxy, system, position)
             VALUES ($1, 'Colony', $2, $3, $4)",
            &[&probe, &next.0, &next.1, &next.2],
        )
        .await
        .unwrap();
    let registering = tokio::spawn({
        let database = database.clone();
        async move { register(&database, "NewComer".to_string()).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert!(!registering.is_finished(), "it must wait for the settler");
    settling.commit().await.unwrap();
    registering.await.unwrap().expect("another place");
    let homes = homes(&client).await;
    assert_eq!(homes.iter().collect::<BTreeSet<_>>().len(), 2, "{homes:?}");
}
