//! Orders with a key are carried out once (ARC-009), and an amount that is no
//! whole number, or too large for one, is a 400 (GEN-012).

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in_with_hash, Actor};
use tokio_postgres::Client;

const PASSWORD: &str = "a long enough passphrase 42";

struct World {
    _db: TestDatabase,
    client: Client,
    app: axum::Router,
    owner: Actor,
    planet: i32,
    colony: i32,
    moon: i32,
}

impl World {
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let hash = platform_auth::hash_password(PASSWORD).unwrap();
        let owner = sign_in_with_hash(&db, "Foreman", "player", &hash).await;
        let client = db.client().await;
        let stock = "metal = 9000000, crystal = 9000000, deuterium = 9000000, metal_storage = 12,
                     crystal_storage = 12, deuterium_tank = 12, robotics_factory = 2,
                     shipyard = 4, research_lab = 3, solar_plant = 15,
                     last_resource_update = clock_timestamp()";
        let planet = client
            .query_one(
                &format!(
                    "UPDATE planets SET {stock}, galaxy = 3, system = 77, position = 5
                     WHERE user_id = $1 RETURNING id"
                ),
                &[&owner.id],
            )
            .await
            .unwrap()
            .get(0);
        let colony = client
            .query_one(
                "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
                 SELECT id, universe_id, 'Outpost', 3, 77, 9 FROM users WHERE id = $1
                 RETURNING id",
                &[&owner.id],
            )
            .await
            .unwrap()
            .get(0);
        let moon = client
            .query_one(
                "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields,
                                    metal, crystal, deuterium, lunar_base, moon_shipyard)
                 SELECT id, user_id, universe_id, 'Luna', 6400, 9, 9000000, 9000000, 9000000, 2, 1
                 FROM planets WHERE id = $1 RETURNING id",
                &[&planet],
            )
            .await
            .unwrap()
            .get(0);
        client
            .batch_execute(
                "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING",
            )
            .await
            .unwrap();
        Self {
            app: router(&db),
            _db: db,
            client,
            owner,
            planet,
            colony,
            moon,
        }
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        call(&self.app, "POST", path, &self.owner, Some(body)).await
    }

    async fn count(&self, sql: &str) -> i64 {
        self.client.query_one(sql, &[]).await.unwrap().get(0)
    }

    /// Every order, with another one for the same place.
    fn orders(&self) -> Vec<(String, Value, Value)> {
        let moon = |rest: &str| format!("/api/moons/{}/{rest}", self.moon);
        vec![
            (
                format!("/api/planets/{}/build", self.planet),
                json!({ "buildingType": "metalMine" }),
                json!({ "buildingType": "crystalMine" }),
            ),
            (
                "/api/research/start".to_string(),
                json!({ "technologyType": "energy_technology" }),
                json!({ "technologyType": "computer_technology" }),
            ),
            (
                "/api/shipyard/build".to_string(),
                json!({ "planetId": self.planet, "shipType": "rocketLauncher", "quantity": 2 }),
                json!({ "planetId": self.planet, "shipType": "rocketLauncher", "quantity": 3 }),
            ),
            (
                moon("build"),
                json!({ "buildingType": "robotics_factory" }),
                json!({ "buildingType": "lunar_base" }),
            ),
            (
                moon("units"),
                json!({ "shipType": "rocketLauncher", "quantity": 1 }),
                json!({ "shipType": "rocketLauncher", "quantity": 2 }),
            ),
        ]
    }
}

fn with_key(body: &Value, key: &str) -> Value {
    let mut body = body.clone();
    body["commandId"] = json!(key);
    body
}

const OPEN_ORDERS: &str = "SELECT (SELECT COUNT(*) FROM construction_queue)
    + (SELECT COUNT(*) FROM research_queue) + (SELECT COUNT(*) FROM shipyard_queue)";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_order_with_a_key_is_given_once_and_answered_twice() {
    let world = World::create().await;
    for (number, (path, order, other)) in world.orders().into_iter().enumerate() {
        let key = format!("order-{number}");
        let (status, first) = world.post(&path, with_key(&order, &key)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {first}");
        let open = world.count(OPEN_ORDERS).await;
        let (status, second) = world.post(&path, with_key(&order, &key)).await;
        assert_eq!((status, second), (StatusCode::OK, first), "{path}");
        assert_eq!(world.count(OPEN_ORDERS).await, open, "{path}");

        let (status, refused) = world.post(&path, with_key(&other, &key)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}: {refused}");
        assert_eq!(refused["code"], "command_reused", "{path}");
        assert_eq!(world.count(OPEN_ORDERS).await, open, "{path}");
        for wrong in ["", "with space", &"x".repeat(65)] {
            let (status, refused) = world.post(&path, with_key(&order, wrong)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {refused}");
            assert_eq!(refused["code"], "invalid_request", "{path}");
        }
    }
    // An order that was refused leaves its key free.
    let path = "/api/shipyard/build";
    let order = json!({ "planetId": world.planet, "shipType": "rocketLauncher", "quantity": 1 });
    world
        .client
        .batch_execute("UPDATE planets SET metal = 0")
        .await
        .unwrap();
    let (status, _) = world.post(path, with_key(&order, "later")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    world
        .client
        .batch_execute("UPDATE planets SET metal = 9000000")
        .await
        .unwrap();
    let (status, body) = world.post(path, with_key(&order, "later")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_order_sent_many_times_at_once_is_given_once() {
    let world = World::create().await;
    let order = json!({ "planetId": world.planet, "shipType": "rocketLauncher", "quantity": 1,
                        "commandId": "impatient" });
    let send = || world.post("/api/shipyard/build", order.clone());
    let answers = tokio::join!(send(), send(), send(), send(), send());
    for (status, answer) in [&answers.0, &answers.1, &answers.2, &answers.3, &answers.4] {
        assert_eq!(*status, StatusCode::OK, "{answer}");
        assert_eq!(answer, &answers.0 .1);
    }
    assert_eq!(world.count(OPEN_ORDERS).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shipyard_batch_reserves_the_whole_price_and_replays_once() {
    let world = World::create().await;
    let path = "/api/shipyard/build";
    let batch = json!({"planetId":world.planet,"commandId":"mix","items":[
        {"shipType":"rocketLauncher","quantity":2},{"shipType":"smallCargo","quantity":2}
    ]});
    let send = || world.post(path, batch.clone());
    // The second unit is locked. The first must not be queued or charged.
    assert_eq!(send().await.0, StatusCode::BAD_REQUEST);
    assert_eq!(world.count(OPEN_ORDERS).await, 0);
    world
        .client
        .batch_execute(
            "UPDATE research SET combustion_drive=2;
        UPDATE planets SET metal=5000, last_resource_update=clock_timestamp()",
        )
        .await
        .unwrap();
    // Enough to pay each individually but not both.
    assert_eq!(send().await.0, StatusCode::BAD_REQUEST);
    assert_eq!(world.count(OPEN_ORDERS).await, 0);
    assert_eq!(
        world
            .count("SELECT COUNT(*) FROM gameplay_commands WHERE command_id='mix'")
            .await,
        0
    );
    assert_eq!(
        world.count("SELECT MAX(metal)::bigint FROM planets").await,
        5000
    );
    world
        .client
        .batch_execute("UPDATE planets SET metal=10000, last_resource_update=clock_timestamp()")
        .await
        .unwrap();
    let (a, b, c) = tokio::join!(send(), send(), send());
    assert_eq!(a.0, StatusCode::OK, "{}", a.1);
    assert_eq!(a, b);
    assert_eq!(a, c);
    let orders = &a.1["data"]["orders"];
    assert_eq!(orders.as_array().unwrap().len(), 2);
    assert_eq!(orders[0]["shipType"], "rocketLauncher");
    assert_eq!(orders[1]["shipType"], "smallCargo");
    assert!(
        orders[1]["completesInSeconds"].as_i64().unwrap()
            > orders[0]["completesInSeconds"].as_i64().unwrap()
    );
    assert_eq!(world.count(OPEN_ORDERS).await, 2);
    assert_eq!(
        world
            .count("SELECT COUNT(*) FROM shipyard_queue WHERE status='waiting'")
            .await,
        1
    );
    assert_eq!(world.count("SELECT metal::bigint FROM planets WHERE id=(SELECT planet_id FROM shipyard_queue LIMIT 1)").await,2000);
    let mut reversed = batch.clone();
    reversed["items"].as_array_mut().unwrap().reverse();
    let (status, error) = world.post(path, reversed).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "command_reused");
    world
        .client
        .batch_execute("UPDATE research SET combustion_drive=0")
        .await
        .unwrap();
    assert_eq!(send().await, a);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shipyard_batch_uses_remaining_slots_and_rolls_back_a_failed_insert() {
    let world = World::create().await;
    let path = "/api/shipyard/build";
    let batch = json!({"planetId":world.planet,"commandId":"late","items":[
        {"shipType":"rocketLauncher","quantity":1},{"shipType":"solarSatellite","quantity":1}
    ]});
    let send = || world.post(path, batch.clone());
    world.client.batch_execute("UPDATE config_parameters SET current_value='1' WHERE parameter_key='ships.max_waiting_orders';
        ALTER TABLE shipyard_queue ADD CONSTRAINT test_second_insert CHECK (unit_type <> 'solar_satellite')").await.unwrap();
    // Reject the final row after payment and the first insert.
    assert_eq!(send().await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(world.count(OPEN_ORDERS).await, 0);
    assert_eq!(
        world
            .count("SELECT COUNT(*) FROM gameplay_commands WHERE command_id='late'")
            .await,
        0
    );
    assert_eq!(
        world.count("SELECT MAX(metal)::bigint FROM planets").await,
        9000000
    );
    world
        .client
        .batch_execute("ALTER TABLE shipyard_queue DROP CONSTRAINT test_second_insert")
        .await
        .unwrap();
    let (status, result) = world
        .post(
            path,
            json!({"planetId":world.planet,"shipType":"rocketLauncher","quantity":1}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    // Only one waiting slot remains and the next batch needs two.
    assert_eq!(send().await.0, StatusCode::CONFLICT);
    assert_eq!(world.count(OPEN_ORDERS).await, 1);
    world.client.batch_execute("UPDATE config_parameters SET current_value='2' WHERE parameter_key='ships.max_waiting_orders'").await.unwrap();
    let (status, result) = send().await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(world.count(OPEN_ORDERS).await, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shipyard_batch_rejects_malformed_or_ambiguous_orders() {
    let world = World::create().await;
    let line = json!({"shipType":"rocketLauncher","quantity":1});
    for items in [
        json!([]),
        json!([line,{"shipType":"rocket_launcher","quantity":2}]),
        json!([line,{"shipType":"solarSatellite","quantity":1.5}]),
        json!([{"shipType":"interplanetaryMissile","quantity":1}]),
        json!([line,{"shipType":"solarSatellite","quantity":0}]),
        json!([{"shipType":"rocketLauncher","quantity":1,"metalCost":0}]),
    ] {
        let (status, body) = world
            .post(
                "/api/shipyard/build",
                json!({"planetId":world.planet,"commandId":"bad","items":items}),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    for body in [
        json!({"planetId":world.planet,"items":[line]}),
        json!({"planetId":world.planet,"items":[line],"shipType":"rocketLauncher","quantity":2,"commandId":"bad"}),
    ] {
        assert_eq!(
            world.post("/api/shipyard/build", body).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(world.count(OPEN_ORDERS).await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_colony_is_given_up_once_and_the_answer_can_be_asked_for_again() {
    let world = World::create().await;
    let path = format!("/api/planets/{}/abandon", world.colony);
    let order = json!({ "password": PASSWORD, "commandId": "goodbye" });
    let (status, first) = world.post(&path, order.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(
        world.post(&path, order.clone()).await,
        (StatusCode::OK, first)
    );
    assert_eq!(world.count("SELECT COUNT(*) FROM planets").await, 1);
    // The answer is not for everybody who holds the key.
    let (status, _) = world
        .post(
            &path,
            json!({ "password": "not it at all", "commandId": "goodbye" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let other = format!("/api/planets/{}/abandon", world.planet);
    let (status, refused) = world.post(&other, order).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "command_reused");
}

/// GEN-012: nothing is rounded, and the answer is a 400 with a code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_amount_that_is_no_whole_number_is_a_bad_request() {
    let world = World::create().await;
    let planet = world.planet.to_string();
    let fleet = |amount: &Value| {
        json!({
            "commandId": "fractions", "mission": "transport", "originPlanetId": planet,
            "targetKind": "planet", "targetGalaxy": 3, "targetSystem": 77, "targetPosition": 9,
            "ships": [{ "shipType": "small_cargo", "count": amount }]
        })
    };
    let joining = |amount: &Value| {
        json!({
            "commandId": "fractions", "originPlanetId": planet,
            "ships": [{ "shipType": "small_cargo", "count": amount }]
        })
    };
    let missiles = |amount: &Value| {
        json!({
            "commandId": "fractions", "originPlanetId": planet, "targetGalaxy": 3,
            "targetSystem": 77, "targetPosition": 9, "missiles": amount
        })
    };
    // Right but for the amount: a whole one gets further than the form.
    let (_, answer) = world.post("/api/fleet/preview", fleet(&json!(1))).await;
    assert_ne!(answer["code"], "invalid_request", "{answer}");
    let supply = format!("/api/depot/{planet}/supply");
    for amount in [json!(1.5), json!(1e30), json!(true), Value::Null] {
        for (path, body) in [
            ("/api/fleet/send", fleet(&amount)),
            ("/api/fleet/preview", fleet(&amount)),
            ("/api/missiles/launch", missiles(&amount)),
            ("/api/missiles/preview", missiles(&amount)),
            ("/api/acs", json!({ "fleetId": amount })),
            ("/api/acs/1/invitations", json!({ "username": amount })),
            ("/api/acs/1/join", joining(&amount)),
            ("/api/acs/1/preview", joining(&amount)),
            (
                &supply,
                json!({ "commandId": "fractions", "fleetId": "1", "holdSeconds": amount }),
            ),
            (
                "/api/combat/simulate",
                json!({ "attackers": [{ "units": { "cruiser": amount } }],
                        "defenders": [{ "units": { "cruiser": 1 } }] }),
            ),
        ] {
            let (status, answer) = world.post(path, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {amount}: {answer}");
            assert_eq!(answer["success"], false, "{path} {amount}");
            assert_eq!(answer["code"], "invalid_request", "{path} {amount}");
        }
    }
}
