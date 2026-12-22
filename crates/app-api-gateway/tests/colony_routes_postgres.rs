//! Giving up a colony over HTTP (PLN-009), and the pause between two missions
//! to destroy the same moon (MOO-038).

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use hyper::body::to_bytes;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, sign_in_with_hash, Actor};
use tokio_postgres::Client;
use tower::ServiceExt;

const PASSWORD: &str = "a long enough passphrase 42";

struct Scene {
    db: TestDatabase,
    client: Client,
    app: axum::Router,
    owner: Actor,
    home: i32,
    colony: i32,
}

impl Scene {
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let app = router(&db);
        let hash = platform_auth::hash_password(PASSWORD).unwrap();
        let owner = sign_in_with_hash(&db, "owner", "player", &hash).await;
        let home = client
            .query_one(
                "UPDATE planets SET galaxy = 3, system = 77, position = 5, deuterium = 1000000,
                        small_cargo = 5, metal_mine = 0, crystal_mine = 0,
                        deuterium_synthesizer = 0
                 WHERE user_id = $1 RETURNING id",
                &[&owner.id],
            )
            .await
            .unwrap()
            .get("id");
        let colony = client
            .query_one(
                "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position,
                                      metal, light_fighter, metal_storage)
                 SELECT id, universe_id, 'Outpost', 3, 77, 9, 5000, 7, 2 FROM users WHERE id = $1
                 RETURNING id",
                &[&owner.id],
            )
            .await
            .unwrap()
            .get("id");
        Self {
            db,
            client,
            app,
            owner,
            home,
            colony,
        }
    }

    async fn get(&self, actor: &Actor, planet: i32) -> (StatusCode, Value) {
        call(&self.app, "GET", &path(planet), actor, None).await
    }

    async fn post(&self, actor: &Actor, planet: i32, password: &str) -> (StatusCode, Value) {
        let body = json!({ "password": password });
        call(&self.app, "POST", &path(planet), actor, Some(body)).await
    }

    async fn planets(&self) -> i64 {
        self.client
            .query_one(
                "SELECT COUNT(*) FROM planets WHERE user_id = $1",
                &[&self.owner.id],
            )
            .await
            .unwrap()
            .get(0)
    }
}

fn path(planet: i32) -> String {
    format!("/api/planets/{planet}/abandon")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_colony_is_given_up_after_the_password() {
    let scene = Scene::create().await;
    let (status, shown) = scene.get(&scene.owner, scene.colony).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let shown = &shown["data"];
    assert_eq!(shown["name"], "Outpost");
    assert_eq!(
        (&shown["galaxy"], &shown["system"], &shown["position"]),
        (&json!(3), &json!(77), &json!(9))
    );
    assert_eq!(shown["canAbandon"], true);
    assert_eq!(shown["blockers"], json!([]));
    assert_eq!(shown["moonName"], Value::Null);
    assert_eq!(shown["losses"]["ships"], json!({ "lightFighter": 7 }));
    assert_eq!(shown["losses"]["buildings"], json!({ "metalStorage": 2 }));
    assert_eq!(shown["losses"]["metal"], 5_000);

    let (status, refused) = scene.post(&scene.owner, scene.colony, "not it").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(refused["code"], "password_incorrect");
    for body in [json!({}), json!({ "password": "" })] {
        let (status, _) = call(
            &scene.app,
            "POST",
            &path(scene.colony),
            &scene.owner,
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(scene.planets().await, 2);

    let (status, gone) = scene.post(&scene.owner, scene.colony, PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{gone}");
    assert_eq!(gone["data"]["planetId"], scene.colony);
    assert_eq!(scene.planets().await, 1);
    let (status, _) = scene.post(&scene.owner, scene.colony, PASSWORD).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = scene.get(&scene.owner, scene.colony).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refusals_name_what_stands_against_it() {
    let scene = Scene::create().await;
    let (status, refused) = scene.post(&scene.owner, scene.home, PASSWORD).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["success"], false);
    assert_eq!(refused["blockers"][0]["kind"], "home_planet");

    let stranger = sign_in(&scene.db, "stranger", "player").await;
    let (status, _) = scene.get(&stranger, scene.colony).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, sent) = call(
        &scene.app,
        "POST",
        "/api/fleet/send",
        &scene.owner,
        Some(json!({
            "commandId": "supply",
            "originPlanetId": scene.home.to_string(),
            "mission": "transport",
            "targetKind": "planet",
            "targetGalaxy": 3, "targetSystem": 77, "targetPosition": 9,
            "ships": [{ "shipType": "smallCargo", "count": 1 }]
        })),
    )
    .await;
    assert!(status.is_success(), "{status} {sent}");
    let (status, refused) = scene.post(&scene.owner, scene.colony, PASSWORD).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let blocker = &refused["blockers"][0];
    assert_eq!(blocker["kind"], "fleets_in_flight");
    assert_eq!(blocker["fleets"][0]["mission"], "transport");
    assert_eq!(blocker["fleets"][0]["status"], "outbound");
    assert_eq!(blocker["fleets"][0]["position"], 9);
    let (_, shown) = scene.get(&scene.owner, scene.colony).await;
    assert_eq!(shown["data"]["canAbandon"], false);
    assert_eq!(shown["data"]["blockers"], refused["blockers"]);
    assert_eq!(scene.planets().await, 2);

    // A broken database is not "no blockers".
    scene
        .client
        .batch_execute("ALTER TABLE market_listings RENAME TO market_listings_away")
        .await
        .unwrap();
    let (status, _) = scene.get(&scene.owner, scene.colony).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, _) = scene.post(&scene.owner, scene.colony, PASSWORD).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(scene.planets().await, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_destroy_mission_is_told_how_long_to_wait() {
    let scene = Scene::create().await;
    let victim = sign_in(&scene.db, "victim", "player").await;
    scene
        .client
        .batch_execute(&format!(
            "UPDATE planets SET deathstar = 5 WHERE id = {};
             UPDATE planets SET galaxy = 3, system = 77, position = 6 WHERE user_id = {victim};
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, 'Luna', 5000, 1 FROM planets
             WHERE user_id = {victim};
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 20;
             UPDATE config_parameters SET current_value = 'false'
             WHERE parameter_key = 'combat.noob_protection_enabled';",
            scene.home,
            victim = victim.id
        ))
        .await
        .unwrap();
    let send = |command: &str| {
        let body = json!({
            "commandId": command,
            "originPlanetId": scene.home.to_string(),
            "mission": "destroy",
            "targetKind": "moon",
            "targetGalaxy": 3, "targetSystem": 77, "targetPosition": 6,
            "ships": [{ "shipType": "deathstar", "count": 1 }]
        });
        let request = Request::builder()
            .method("POST")
            .uri("/api/fleet/send")
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", scene.owner.token),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        scene.app.clone().oneshot(request)
    };
    let first = send("one").await.unwrap();
    assert!(first.status().is_success(), "{first:?}");
    let refused = send("two").await.unwrap();
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    let header = refused.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .to_string();
    let body: Value =
        serde_json::from_slice(&to_bytes(refused.into_body()).await.unwrap()).unwrap();
    let seconds = body["retryAfterSeconds"].as_i64().unwrap();
    assert!((3_500..=3_600).contains(&seconds), "{body}");
    assert_eq!(header, seconds.to_string());
    let message = body["error"].as_str().unwrap();
    assert!(!message.contains("espionage"), "{message}");
}
