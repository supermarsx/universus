//! Moon routes over HTTP, against PostgreSQL.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;

struct World {
    _db: TestDatabase,
    client: Client,
    app: axum::Router,
    owner: Actor,
    stranger: Actor,
    moon: i32,
    planet: i32,
}

impl World {
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let owner = sign_in(&db, "Selene", "player").await;
        let stranger = sign_in(&db, "Stranger", "player").await;
        let client = db.client().await;
        let row = client
            .query_one(
                "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields,
                                    metal, crystal, deuterium)
                 SELECT id, user_id, universe_id, 'Luna', 6400, 1, 9000000, 9000000, 9000000
                 FROM planets WHERE user_id = $1 RETURNING id, planet_id",
                &[&owner.id],
            )
            .await
            .unwrap();
        Self {
            moon: row.get("id"),
            planet: row.get("planet_id"),
            app: router(&db),
            _db: db,
            client,
            owner,
            stranger,
        }
    }

    async fn get(&self, actor: &Actor, path: &str) -> (StatusCode, Value) {
        call(&self.app, "GET", path, actor, None).await
    }

    async fn post(&self, actor: &Actor, path: &str, body: Value) -> (StatusCode, Value) {
        call(&self.app, "POST", path, actor, Some(body)).await
    }

    async fn set_moon(&self, values: &str) {
        self.client
            .batch_execute(&format!(
                "UPDATE moons SET {values} WHERE id = {}",
                self.moon
            ))
            .await
            .unwrap();
    }

    fn path(&self, rest: &str) -> String {
        format!("/api/moons/{}/{rest}", self.moon)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moon_is_shown_to_its_owner_and_not_found_for_others() {
    let world = World::create().await;
    let (status, list) = world.get(&world.owner, "/api/moons").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"][0]["id"], world.moon);
    assert_eq!(list["data"][0]["fieldsMax"], 1);
    let (_, none) = world.get(&world.stranger, "/api/moons").await;
    assert_eq!(none["data"], json!([]), "no invented moon");

    let scan = json!({ "targetGalaxy": 1, "targetSystem": 1, "targetPosition": 1 });
    let own_only = [
        ("GET", format!("/api/moons/{}", world.planet), None),
        ("GET", format!("/api/moons/id/{}", world.moon), None),
        ("GET", world.path("buildings"), None),
        ("GET", world.path("build-queue"), None),
        ("GET", world.path("units"), None),
        ("GET", world.path("unit-queue"), None),
        ("GET", world.path("phalanx/scans"), None),
        (
            "POST",
            world.path("build"),
            Some(json!({ "buildingType": "lunarBase" })),
        ),
        (
            "POST",
            world.path("units"),
            Some(json!({ "shipType": "cruiser", "quantity": 1 })),
        ),
        ("POST", world.path("build-queue/1/cancel"), Some(json!({}))),
        ("POST", world.path("unit-queue/1/cancel"), Some(json!({}))),
        ("POST", world.path("phalanx"), Some(scan)),
        (
            "POST",
            world.path("jump-gate"),
            Some(json!({ "toMoonId": world.moon + 1, "ships": { "cruiser": 1 } })),
        ),
    ];
    for (method, path, body) in own_only {
        let (status, _) = call(&world.app, method, &path, &world.stranger, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
    }

    let public = format!("/api/moons/public/{}", world.moon);
    let (status, shown) = world.get(&world.stranger, &public).await;
    assert_eq!(status, StatusCode::OK);
    let mut keys = shown["data"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "day",
            "diameter",
            "galaxy",
            "globeUrl",
            "iconUrl",
            "id",
            "name",
            "owner",
            "picturesPending",
            "position",
            "system",
            "worldKind"
        ]
    );
    assert_eq!(shown["data"]["worldKind"], "moon");
    assert_eq!(shown["data"]["day"], list["data"][0]["day"]);
    assert_eq!(list["data"][0]["worldKind"], "moon");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn buildings_and_units_are_ordered_at_the_price_of_the_rules() {
    let world = World::create().await;
    let (_, catalogue) = world.get(&world.owner, &world.path("buildings")).await;
    let catalogue = catalogue["data"].as_array().unwrap();
    assert_eq!(catalogue.len(), 6);
    for building in catalogue {
        assert_eq!(
            building["available"],
            building["buildingType"] == "lunarBase",
            "{building}"
        );
    }
    let of = |catalogue: &Value, kind: &str| {
        let items = catalogue["data"].as_array().unwrap();
        items
            .iter()
            .find(|item| item["buildingType"] == kind)
            .unwrap()
            .clone()
    };
    let bare = world.get(&world.owner, &world.path("buildings")).await.1;
    let levels = &of(&bare, "lunarBase")["levels"];
    assert_eq!(levels.as_array().unwrap().len(), 6);
    assert_eq!(levels[0]["effects"]["fields"], 1.0);
    assert_eq!(levels[1]["effects"]["fields"], 4.0);
    assert_eq!(levels[1]["cost"]["metal"], 20_000);
    assert_eq!(levels[1]["cost"]["crystal"], 40_000);
    assert_eq!(
        of(&bare, "sensorPhalanx")["levels"][3]["effects"]["range"],
        8.0
    );
    assert_eq!(of(&bare, "shipyard")["refusalCode"], "needs_lunar_base");
    assert!(of(&bare, "lunarBase").get("refusalCode").is_none());
    let build = |building: &str| {
        let (path, body) = (world.path("build"), json!({ "buildingType": building }));
        let world = &world;
        async move { world.post(&world.owner, &path, body).await }
    };
    let (status, refused) = build("roboticsFactory").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "needs_lunar_base");
    assert_eq!(refused["error"], "This moon needs a lunar base first");
    let (status, order) = build("lunarBase").await;
    assert_eq!(status, StatusCode::OK, "{order}");
    assert_eq!(order["data"]["levelTarget"], 1);
    let id = format!("/api/moons/id/{}", world.moon);
    let (_, moon) = world.get(&world.owner, &id).await;
    assert_eq!(
        (&moon["data"]["metal"], &moon["data"]["crystal"]),
        (&json!(8_980_000), &json!(8_960_000))
    );
    let (_, queue) = world.get(&world.owner, &world.path("build-queue")).await;
    let estimate = &queue["data"][0]["resourceEstimate"];
    assert_eq!(estimate["status"], "active", "{queue}");
    assert_eq!(estimate["paid"], true);
    assert_eq!(estimate["cost"]["metal"], 20_000);
    assert_eq!(estimate["completion"]["metal"], 8_980_000);
    assert_eq!(estimate["completion"]["crystal"], 8_960_000);
    assert!(estimate["after"].is_null());
    let order_id = queue["data"][0]["orderId"].as_str().unwrap().to_string();
    let cancel = world.path(&format!("build-queue/{order_id}/cancel"));
    let (status, refund) = world.post(&world.owner, &cancel, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refund["data"]["refundedMetal"], 20_000);

    world
        .set_moon("lunar_base = 2, moon_robotics_factory = 1")
        .await;
    let (_, some) = world.get(&world.owner, &world.path("buildings")).await;
    let shipyard = of(&some, "shipyard");
    assert_eq!(shipyard["refusalCode"], "missing_requirements");
    assert_eq!(
        shipyard["missingRequirements"],
        json!([{ "id": "roboticsFactory", "level": 2, "currentLevel": 1 }])
    );
    let (status, refused) = build("shipyard").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["code"], "missing_requirements");
    assert_eq!(
        refused["missingRequirements"],
        shipyard["missingRequirements"]
    );
    world
        .set_moon("lunar_base = 1, moon_robotics_factory = 3")
        .await;
    let (status, refused) = build("lunarBase").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        (&refused["code"], &refused["limit"]),
        (&json!("no_free_field"), &json!(4))
    );
    world
        .set_moon("lunar_base = 10, moon_robotics_factory = 0")
        .await;
    let (_, refused) = build("lunarBase").await;
    assert_eq!(
        (&refused["code"], &refused["limit"]),
        (&json!("lunar_base_complete"), &json!(10))
    );

    // A moon's own factories count, not those of its planet.
    world.set_moon("lunar_base = 3, moon_shipyard = 1").await;
    let order = json!({ "shipType": "lightLaser", "quantity": 1 });
    let (status, missing) = world.post(&world.owner, &world.path("units"), order).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    let order = json!({ "shipType": "rocketLauncher", "quantity": 3 });
    let (status, queued) = world.post(&world.owner, &world.path("units"), order).await;
    assert_eq!(status, StatusCode::OK, "{queued}");
    assert_eq!(queued["data"]["quantity"], 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refusals_of_phalanx_and_gate_say_how_long_to_wait() {
    let world = World::create().await;
    world
        .set_moon("sensor_phalanx = 1, jump_gate = 1, cruiser = 3")
        .await;
    let (_, moon) = world
        .get(&world.owner, &format!("/api/moons/{}", world.planet))
        .await;
    let moon = &moon["data"];
    // MOO-031: said before the jump.
    assert!(moon["jumpGateNotice"].as_str().unwrap().contains("stay"));
    let place = json!({
        "targetGalaxy": moon["galaxy"],
        "targetSystem": moon["system"],
        "targetPosition": moon["position"]
    });
    let scan = world.path("phalanx");
    let (status, seen) = world.post(&world.owner, &scan, place.clone()).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(seen["data"]["timeErrorSeconds"], 1);
    assert_eq!(seen["data"]["deuteriumLeft"], 8_995_000);
    let (status, wait) = world.post(&world.owner, &scan, place).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!((1..=3).contains(&wait["retryAfterSeconds"].as_i64().unwrap()));
    let (_, log) = world.get(&world.owner, &world.path("phalanx/scans")).await;
    assert_eq!(log["data"].as_array().unwrap().len(), 1);

    let second = world
        .client
        .query_one(
            "WITH outpost AS (
                 INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
                 SELECT id, universe_id, 'Outpost', 9, 499, 15 FROM users WHERE id = $1
                 RETURNING id, user_id, universe_id
             )
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields,
                                jump_gate)
             SELECT id, user_id, universe_id, 'Second', 5000, 1, 1 FROM outpost RETURNING id",
            &[&world.owner.id],
        )
        .await
        .unwrap()
        .get::<_, i32>("id");
    let jump = json!({ "toMoonId": second, "ships": { "cruiser": 2 } });
    let gate = world.path("jump-gate");
    let (status, done) = world.post(&world.owner, &gate, jump.clone()).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["data"]["cooldownSeconds"], 3_600);
    let (status, wait) = world.post(&world.owner, &gate, jump).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(wait["retryAfterSeconds"].as_i64().unwrap() > 3_500);
}

/// MOO-045: the chance and the risk before the launch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chance_to_destroy_a_moon_is_shown_before_the_launch() {
    let world = World::create().await;
    let (_, moon) = world
        .get(&world.owner, &format!("/api/moons/{}", world.planet))
        .await;
    let place = format!(
        "galaxy={}&system={}&position={}",
        moon["data"]["galaxy"], moon["data"]["system"], moon["data"]["position"]
    );
    let chance = format!("/api/moons/destroy-chance?{place}&deathstars=4");
    let (status, odds) = world.get(&world.stranger, &chance).await;
    assert_eq!(status, StatusCode::OK, "{odds}");
    // 6,400 km: (100 - 80) * 2 and 80 / 2 percent.
    assert_eq!(odds["data"]["destroyChancePercent"], 40.0);
    assert_eq!(odds["data"]["deathstarLossPercent"], 40.0);
    world.set_moon("destroyed_at = now()").await;
    let (status, _) = world.get(&world.stranger, &chance).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Units are a secret: others learn of them by espionage only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn units_of_a_planet_and_its_moon_are_apart_and_shown_to_the_owner_only() {
    use game_economy::units::{Unit, UnitClass};

    let world = World::create().await;
    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET cruiser = 7311, rocket_launcher = 7312,
                    interplanetary_missile = 7313 WHERE id = {}",
            world.planet
        ))
        .await
        .unwrap();
    world
        .set_moon("cruiser = 7321, rocket_launcher = 7322")
        .await;

    let one = format!("/api/planets/{}", world.planet);
    let (_, list) = world.get(&world.owner, "/api/planets").await;
    let (_, single) = world.get(&world.owner, &one).await;
    for planet in [&list["data"][0], &single["data"]] {
        assert_eq!(planet["ships"]["cruiser"], 7311, "{planet}");
        assert_eq!(planet["defences"]["rocketLauncher"], 7312);
        assert_eq!(planet["missiles"]["interplanetaryMissile"], 7313);
        for (field, class) in [
            ("ships", UnitClass::Ship),
            ("defences", UnitClass::Defence),
            ("missiles", UnitClass::Missile),
        ] {
            let shown = planet[field].as_object().unwrap();
            assert_eq!(shown.len(), Unit::of_class(class).count(), "{field}");
            for key in shown.keys() {
                assert_eq!(Unit::parse(key).unwrap().class(), class, "{key}");
            }
        }
    }
    let (_, moon) = world
        .get(&world.owner, &format!("/api/moons/id/{}", world.moon))
        .await;
    assert_eq!(moon["data"]["ships"]["cruiser"], 7321, "{moon}");
    assert_eq!(moon["data"]["defences"]["rocketLauncher"], 7322);

    let (status, refused) = world.get(&world.stranger, &one).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    let (galaxy, system) = {
        let planet = &single["data"];
        (planet["galaxy"].clone(), planet["system"].clone())
    };
    let position = &single["data"]["position"];
    for path in [
        "/api/planets".to_string(),
        one,
        format!("/api/galaxy/{galaxy}/{system}"),
        format!("/api/galaxy/{galaxy}/{system}/{position}"),
        format!("/api/moons/public/{}", world.moon),
    ] {
        let (_, body) = world.get(&world.stranger, &path).await;
        let body = body.to_string();
        for count in ["7311", "7312", "7313", "7321", "7322"] {
            assert!(!body.contains(count), "{path} shows units: {body}");
        }
    }
}
