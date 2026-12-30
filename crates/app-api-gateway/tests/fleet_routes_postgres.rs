//! A fleet over HTTP: preview, send, arrival, return, and the limit on
//! espionage. The scheduler's part is one call of the same repository method.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use hyper::body::to_bytes;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;
use tower::ServiceExt;

struct Scene {
    db: TestDatabase,
    client: Client,
    app: axum::Router,
    sender: Actor,
    sender_planet: i32,
    receiver: Actor,
    receiver_planet: i32,
}

impl Scene {
    /// Two players in neighbouring positions, without production.
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let app = router(&db);
        let sender = sign_in(&db, "sender", "player").await;
        let receiver = sign_in(&db, "receiver", "player").await;
        let mut planets = Vec::new();
        for (actor, position) in [(&sender, 5), (&receiver, 6)] {
            planets.push(
                client
                    .query_one(
                        "UPDATE planets SET galaxy = 3, system = 77, position = $2,
                             metal = 100000, crystal = 100000, deuterium = 100000,
                             metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                             small_cargo = 5, espionage_probe = 50,
                             last_resource_update = clock_timestamp()
                         WHERE user_id = $1 RETURNING id",
                        &[&actor.id, &position],
                    )
                    .await
                    .unwrap()
                    .get::<_, i32>("id"),
            );
        }
        client
            .batch_execute(
                "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
                 UPDATE research SET computer_technology = 20, combustion_drive = 0,
                                     impulse_drive = 0, hyperspace_drive = 0;",
            )
            .await
            .unwrap();
        Self {
            db,
            client,
            app,
            sender,
            sender_planet: planets[0],
            receiver,
            receiver_planet: planets[1],
        }
    }

    fn order(&self, command: &str, mission: &str, ship: &str, count: i64) -> Value {
        json!({
            "commandId": command,
            "mission": mission,
            "originPlanetId": self.sender_planet.to_string(),
            "targetKind": "planet",
            "targetGalaxy": 3,
            "targetSystem": 77,
            "targetPosition": 6,
            "ships": [{"shipType": ship, "count": count}]
        })
    }

    async fn post(&self, path: &str, body: &Value) -> (StatusCode, Value) {
        call(&self.app, "POST", path, &self.sender, Some(body.clone())).await
    }

    async fn planet(&self, id: i32) -> (i64, i64) {
        let row = self
            .client
            .query_one(
                "SELECT metal::BIGINT AS metal, small_cargo::BIGINT AS ships
                 FROM planets WHERE id = $1",
                &[&id],
            )
            .await
            .unwrap();
        (row.get("metal"), row.get("ships"))
    }

    /// The current phase of every fleet ends now, and the scheduler comes by.
    async fn finish_phase(&self) {
        self.client
            .batch_execute("UPDATE fleets SET phase_due_at = departed_at")
            .await
            .unwrap();
        // Launch times are whole seconds, rounded, so up to half a second ahead.
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let tick = self
            .db
            .database()
            .process_due_fleet_missions("route-test", 100, 30)
            .await
            .unwrap();
        assert_eq!(tick.failed, 0, "{:?}", tick.errors);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_transport_is_previewed_sent_delivered_and_comes_home() {
    let scene = Scene::create().await;
    let mut order = scene.order("transport-1", "transport", "smallCargo", 2);
    order["cargo"] = json!({"metal": 3_000, "crystal": 0, "deuterium": 0});

    let mut question = order.clone();
    question.as_object_mut().unwrap().remove("commandId");
    let (status, preview) = scene.post("/api/fleet/preview", &question).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let preview = &preview["data"];
    assert_eq!(preview["durationSeconds"], 4_972);
    assert_eq!(preview["cargoCapacity"], 10_000);
    assert_eq!(scene.planet(scene.sender_planet).await, (100_000, 5));

    let (status, refused) = scene.post("/api/fleet/send", &question).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, sent) = scene.post("/api/fleet/send", &order).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let fleet = &sent["data"]["fleet"];
    let seconds =
        |of: &Value, from: &str, to: &str| of[to].as_i64().unwrap() - of[from].as_i64().unwrap();
    assert_eq!(seconds(fleet, "departedAt", "arrivesAt"), 4_972);
    assert_eq!(
        seconds(fleet, "departedAt", "returnsAt"),
        seconds(preview, "now", "returnsAt")
    );
    assert_eq!(fleet["fuelConsumed"], preview["fuelRequired"]);
    assert_eq!(scene.planet(scene.sender_planet).await, (97_000, 3));

    // The same command again sends nothing more.
    let (status, again) = scene.post("/api/fleet/send", &order).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["data"]["idempotentReplay"], true);
    assert_eq!(scene.planet(scene.sender_planet).await, (97_000, 3));

    let path = format!("/api/fleet/{}", fleet["fleetId"].as_str().unwrap());
    let (status, _) = call(&scene.app, "GET", &path, &scene.receiver, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    scene.finish_phase().await;
    let (_, arrived) = call(&scene.app, "GET", &path, &scene.sender, None).await;
    assert_eq!(arrived["data"]["status"], "returning");
    assert_eq!(arrived["data"]["cargo"]["metal"], 0);
    assert_eq!(scene.planet(scene.receiver_planet).await, (103_000, 5));
    scene.finish_phase().await;
    let (_, landed) = call(&scene.app, "GET", &path, &scene.sender, None).await;
    assert_eq!(landed["data"]["status"], "completed");
    assert_eq!(scene.planet(scene.sender_planet).await, (97_000, 5));
}

/// The scheduler is late, so the fleet still looks as if it were on its way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recall_after_the_arrival_is_refused_with_a_code() {
    let scene = Scene::create().await;
    let order = scene.order("late", "transport", "smallCargo", 1);
    let (status, sent) = scene.post("/api/fleet/send", &order).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    scene
        .client
        .batch_execute(
            "SET session_replication_role = 'replica';
             UPDATE fleets SET departed_at = departed_at - INTERVAL '1 day',
                 arrives_at = departed_at, unadjusted_arrives_at = departed_at,
                 phase_due_at = departed_at;
             SET session_replication_role = 'origin'",
        )
        .await
        .unwrap();
    let fleet = sent["data"]["fleet"]["fleetId"].as_str().unwrap();
    let recall = format!("/api/fleet/{fleet}/recall");
    let (status, refused) = call(&scene.app, "POST", &recall, &scene.sender, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["code"], "already_arrived", "{refused}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_preview_refuses_what_a_launch_would_refuse() {
    let scene = Scene::create().await;
    let mut unknown_field = scene.order("x", "transport", "smallCargo", 1);
    unknown_field["fuelConsumed"] = json!(1);
    let mut own_planet = scene.order("x", "transport", "smallCargo", 1);
    own_planet["originPlanetId"] = json!(scene.receiver_planet.to_string());
    for (order, expected) in [
        (
            scene.order("x", "transport", "smallCargo", 6),
            StatusCode::BAD_REQUEST,
        ),
        (
            scene.order("x", "transport", "timeMachine", 1),
            StatusCode::BAD_REQUEST,
        ),
        (unknown_field, StatusCode::BAD_REQUEST),
        (own_planet, StatusCode::NOT_FOUND),
    ] {
        for path in ["/api/fleet/preview", "/api/fleet/send"] {
            let request = Request::builder()
                .method("POST")
                .uri(path)
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", scene.sender.token),
                )
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(order.to_string()))
                .unwrap();
            let response = scene.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected, "{path} {order}");
        }
    }
    assert_eq!(scene.planet(scene.sender_planet).await, (100_000, 5));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moon_spy_returns_the_same_probes_and_a_private_report_for_the_moon() {
    let scene = Scene::create().await;
    // Both players have zero espionage research. No random losses and only
    // resources revealed. The parent planet has a different metal balance.
    scene
        .client
        .batch_execute("UPDATE research SET espionage_technology = 0")
        .await
        .unwrap();
    scene.client.execute(
        "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields, metal)
         SELECT id, user_id, universe_id, 'Luna', 6400, 1, 1234 FROM planets WHERE id = $1",
        &[&scene.receiver_planet],
    ).await.unwrap();
    let probes = || async {
        scene
            .client
            .query_one(
                "SELECT espionage_probe::BIGINT FROM planets WHERE id = $1",
                &[&scene.sender_planet],
            )
            .await
            .unwrap()
            .get::<_, i64>(0)
    };
    let mut order = scene.order("moon-spy", "espionage", "espionageProbe", 5);
    order["targetKind"] = json!("moon");
    let mut preview = order.clone();
    preview.as_object_mut().unwrap().remove("commandId");
    let (status, plan) = scene.post("/api/fleet/preview", &preview).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(probes().await, 50);
    let (status, sent) = scene.post("/api/fleet/send", &order).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["data"]["fleet"]["targetKind"], "moon");
    assert_eq!(probes().await, 45);
    let path = format!(
        "/api/fleet/{}",
        sent["data"]["fleet"]["fleetId"].as_str().unwrap()
    );
    scene.finish_phase().await;
    let (_, arrived) = call(&scene.app, "GET", &path, &scene.sender, None).await;
    assert_eq!(arrived["data"]["status"], "returning");
    let id = arrived["data"]["result"]["espionageReportId"]
        .as_i64()
        .unwrap();
    let report_path = format!("/api/reports/espionage/{id}");
    let (status, response) = call(&scene.app, "GET", &report_path, &scene.sender, None).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let report = &response["data"];
    assert_eq!(report["target"]["kind"], "moon");
    assert_eq!(report["resources"]["metal"], 1234);
    assert_eq!(report["probesSent"], 5);
    assert_eq!(
        report["unknown"],
        json!(["ships", "defenses", "buildings", "research"])
    );
    let (status, _) = call(&scene.app, "GET", &report_path, &scene.receiver, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(probes().await, 45);
    scene.finish_phase().await;
    let (_, landed) = call(&scene.app, "GET", &path, &scene.sender, None).await;
    assert_eq!(landed["data"]["status"], "completed");
    assert_eq!(probes().await, 50);
}

/// SEC-009: the sixth launch within a minute is answered with 429.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn too_many_espionage_launches_are_told_when_to_come_back() {
    let scene = Scene::create().await;
    for number in 0..5 {
        let order = scene.order(&format!("spy-{number}"), "espionage", "espionageProbe", 1);
        let (status, body) = scene.post("/api/fleet/send", &order).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let order = scene.order("spy-5", "espionage", "espionageProbe", 1);
    let request = Request::builder()
        .method("POST")
        .uri("/api/fleet/send")
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", scene.sender.token),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(order.to_string()))
        .unwrap();
    let response = scene.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait = response.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert!((1..=61).contains(&wait), "{wait}");
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body()).await.unwrap()).unwrap();
    assert_eq!(body["success"], false);
    assert_eq!(body["retryAfterSeconds"], wait);
    let left: i64 = scene
        .client
        .query_one(
            "SELECT espionage_probe::BIGINT FROM planets WHERE id = $1",
            &[&scene.sender_planet],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 45);
}

#[tokio::test]
async fn expedition_calculator_uses_real_flight_rules_without_changing_the_planet() {
    let scene = Scene::create().await;
    let path = "/api/fleet/expedition-calculator";
    let mut question = json!({
        "originPlanetId":scene.sender_planet.to_string(),"targetGalaxy":3,"targetSystem":77,
        "ships":[{"shipType":"smallCargo","count":12},{"shipType":"surveyor","count":1}],"speedPercent":70
    });
    let (status, result) = scene.post(path, &question).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let outcome = &result["data"];
    assert_eq!(outcome["expeditionSlots"], 0);
    assert_eq!(outcome["surveyorBonus"], true);
    assert_eq!(outcome["maxMetal"], 66500);
    assert_eq!(
        outcome["losses"],
        json!([{"shipType":"small_cargo","lost":3},{"shipType":"surveyor","lost":1}])
    );
    assert_eq!(
        outcome["weights"],
        json!({"nothing":25,"metal":30,"crystal":15,"deuterium":10,"darkMatter":5,"shipLoss":5,"pirates":6,"aliens":4})
    );
    assert_eq!(outcome["expectedDarkMatter"], 6.4);
    assert_eq!(outcome["maxCrystal"], 66500);
    assert_eq!(outcome["maxDeuterium"], 66500);
    assert_eq!(scene.planet(scene.sender_planet).await, (100000, 5));
    let dispatched: i64 = scene
        .client
        .query_one("SELECT COUNT(*) FROM fleets", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(dispatched, 0);
    question["originPlanetId"] = json!(scene.receiver_planet.to_string());
    assert_eq!(scene.post(path, &question).await.0, StatusCode::NOT_FOUND);
    question["originPlanetId"] = json!(scene.sender_planet.to_string());
    question["ships"] = json!([{"shipType":"solarSatellite","count":1}]);
    assert_eq!(scene.post(path, &question).await.0, StatusCode::BAD_REQUEST);
    scene.client.batch_execute("UPDATE research SET astrophysics=4; UPDATE config_parameters SET current_value='10' WHERE parameter_key='fleet.expedition_max_metal'").await.unwrap();
    question["ships"] = json!([{"shipType":"small_cargo","count":2}]);
    let (status, estimate) = scene.post(path, &question).await;
    assert_eq!(status, StatusCode::OK, "{estimate}");
    let estimate = &estimate["data"];
    assert_eq!(estimate["expeditionSlots"], 2);
    assert_eq!(estimate["activeExpeditions"], 0);
    assert_eq!(estimate["maxMetal"], 10);
    assert_eq!(estimate["expectedMetal"], 1.65);
    question["mission"] = json!("expedition");
    question["targetPosition"] = estimate["targetPosition"].clone();
    question["targetKind"] = json!("expedition_slot");
    let (status, preview) = scene.post("/api/fleet/preview", &question).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    for key in [
        "fuelRequired",
        "durationSeconds",
        "fleetSpeed",
        "cargoCapacity",
        "freeCargo",
        "distance",
    ] {
        assert_eq!(estimate[key], preview["data"][key], "{key}");
    }
}
