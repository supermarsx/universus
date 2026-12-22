//! One battle from the order to the reports: the gateway over HTTP, the real
//! scheduler program, the combat engine and PostgreSQL. Rows are written
//! directly only to stock the planets and to let a flight end early.

use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use platform_testkit::TestDatabase;
use reqwest::StatusCode;
use serde_json::{json, Value};
use tokio_postgres::Client;

const BATTLESHIPS: i64 = 200;

struct Player {
    http: reqwest::Client,
    base: String,
    token: String,
    planet_id: i32,
    coordinates: (i32, i32, i32),
}

impl Player {
    async fn register(base: &str, client: &Client, name: &str) -> Self {
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = http
            .post(format!("{base}/api/auth/register"))
            .json(&json!({
                "username": name,
                "email": format!("{}@example.test", name.to_ascii_lowercase()),
                "password": "Str0ng-Commander-Password"
            }))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let token = response
            .headers()
            .get(platform_auth::ACCESS_TOKEN_HEADER)
            .map(|value| value.to_str().unwrap().to_string());
        let body = response.json::<Value>().await.unwrap();
        assert!(status.is_success(), "register {name}: {status} {body}");
        let token = token.unwrap_or_else(|| panic!("no token for {name}: {body}"));
        let planet = client
            .query_one(
                "SELECT planets.id, galaxy, system, position
                 FROM planets JOIN users ON users.id = planets.user_id
                 WHERE users.username = $1",
                &[&name],
            )
            .await
            .unwrap();
        Self {
            http,
            base: base.to_string(),
            token,
            planet_id: planet.get("id"),
            coordinates: (
                planet.get("galaxy"),
                planet.get("system"),
                planet.get("position"),
            ),
        }
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        let response = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap())
    }

    async fn data(&self, path: &str) -> Value {
        let (status, body) = self.get(path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    async fn post(&self, path: &str, body: &Value) -> (StatusCode, Value) {
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap())
    }

    async fn notice_types(&self) -> Vec<String> {
        let notices = self.data("/api/notifications").await;
        let mut types = notices
            .as_array()
            .unwrap_or_else(|| panic!("not a list: {notices}"))
            .iter()
            .map(|notice| notice["type"].as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        types.sort();
        types
    }
}

async fn serve_gateway(db: &TestDatabase) -> String {
    let database = db.database();
    let app = build_router_with_dependencies(
        "app-api-gateway",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database)),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = axum::Server::from_tcp(listener)
        .unwrap()
        .serve(app.into_make_service_with_connect_info::<SocketAddr>());
    tokio::spawn(server);
    format!("http://{address}")
}

/// Let the current phase of the fleet end, and run every scheduler job once in
/// the real program.
async fn finish_phase(db: &TestDatabase, client: &Client) {
    client
        .batch_execute("UPDATE fleets SET phase_due_at = departed_at")
        .await
        .unwrap();
    // Launch times are whole seconds, rounded, so up to half a second ahead.
    // The scheduler runs a job once in each interval, here one second, so the
    // next run must fall in another second.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let url = db.connection_url();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_app-scheduler-worker"))
            .env("DATABASE_URL", url)
            .env("SCHEDULER_RUN_ONCE", "true")
            .env("FLEET_SCHEDULER_INTERVAL_SECS", "1")
            .env("MOON_DESTROY_INTERVAL_SECS", "1")
            .env_remove("REALTIME_GATEWAY_URL")
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(
        output.status.success(),
        "scheduler: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn planet(client: &Client, id: i32) -> BTreeMap<String, i64> {
    let columns = ["metal", "crystal", "deuterium", "battleship"];
    let row = client
        .query_one(
            &format!(
                "SELECT {} FROM planets WHERE id = $1",
                columns.map(|name| format!("{name}::BIGINT")).join(", ")
            ),
            &[&id],
        )
        .await
        .unwrap();
    columns
        .iter()
        .map(|name| (name.to_string(), row.get(*name)))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_attack_ordered_over_http_ends_in_loot_and_reports_for_both_players() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let attacker = Player::register(&base, &client, "Raider").await;
    let defender = Player::register(&base, &client, "Settler").await;
    let outsider = Player::register(&base, &client, "Bystander").await;
    client
        .batch_execute(&format!(
            "UPDATE planets SET metal = 200000, crystal = 200000, deuterium = 10000000,
                    metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                    last_resource_update = clock_timestamp();
             UPDATE planets SET battleship = {BATTLESHIPS} WHERE id = {};
             UPDATE planets SET light_fighter = 50, rocket_launcher = 20 WHERE id = {};
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 1;",
            attacker.planet_id, defender.planet_id
        ))
        .await
        .unwrap();
    let raided = planet(&client, defender.planet_id).await;

    let (galaxy, system, position) = defender.coordinates;
    let (status, sent) = attacker
        .post(
            "/api/fleet/send",
            &json!({
                "commandId": "battle-1",
                "mission": "attack",
                "originPlanetId": attacker.planet_id.to_string(),
                "targetKind": "planet",
                "targetGalaxy": galaxy,
                "targetSystem": system,
                "targetPosition": position,
                "ships": [{"shipType": "battleship", "count": BATTLESHIPS}]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let fleet_id = sent["data"]["fleet"]["fleetId"].as_str().unwrap();
    let fleet_path = format!("/api/fleet/{fleet_id}");
    let launched = planet(&client, attacker.planet_id).await;
    assert_eq!(launched["battleship"], 0);
    assert_eq!(defender.notice_types().await, ["under_attack"]);
    assert_eq!(attacker.data("/api/reports/combat").await, json!([]));

    finish_phase(&db, &client).await;
    assert_eq!(attacker.data(&fleet_path).await["status"], "returning");

    // Both players read the same battle, each from their own side.
    let mut seen = Vec::new();
    for (player, role) in [(&attacker, "attacker"), (&defender, "defender")] {
        let list = player.data("/api/reports/combat").await;
        assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
        assert_eq!(list[0]["role"], role);
        let path = format!("/api/reports/combat/{}", list[0]["reportId"]);
        let mut report = player.data(&path).await;
        assert_eq!(report["role"], role);
        assert_eq!(report["winner"], "attacker", "{report}");
        assert!(!report["rounds"].as_array().unwrap().is_empty());
        assert!(!report.to_string().contains("eed\""), "the seed is secret");
        let own = report.as_object_mut().unwrap();
        own.remove("role");
        own.remove("opponent");
        seen.push((path, report));
    }
    assert_eq!(seen[0], seen[1]);
    let (path, report) = &seen[0];

    // Nobody else learns that it exists.
    let (status, body) = outsider.get(path).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(outsider.data("/api/reports/combat").await, json!([]));
    assert_eq!(outsider.notice_types().await, Vec::<String>::new());

    let lost = |side: &str, unit: &str| report[side]["losses"][unit].as_i64().unwrap_or(0);
    assert_eq!(lost("defender", "light_fighter"), 50);
    assert_eq!(lost("defender", "rocket_launcher"), 20);
    // Three tenths of the price of ships, and nothing for defences.
    let ships = lost("attacker", "battleship");
    assert_eq!(
        report["debris"],
        json!({
            "metal": (50 * 3_000 + ships * 45_000) * 3 / 10,
            "crystal": (50 * 1_000 + ships * 15_000) * 3 / 10
        })
    );

    finish_phase(&db, &client).await;
    assert_eq!(attacker.data(&fleet_path).await["status"], "completed");
    let home = planet(&client, attacker.planet_id).await;
    let left = planet(&client, defender.planet_id).await;
    assert_eq!(home["battleship"], BATTLESHIPS - ships);
    for resource in ["metal", "crystal", "deuterium"] {
        let loot = report["loot"][resource].as_i64().unwrap();
        assert!(loot > 0, "no {resource} was taken: {report}");
        assert_eq!(raided[resource] - left[resource], loot, "{resource} lost");
        assert_eq!(home[resource] - launched[resource], loot, "{resource} won");
    }

    let attacker_notices = attacker.notice_types().await;
    assert!(
        attacker_notices.contains(&"combat_report".to_string()),
        "{attacker_notices:?}"
    );
    assert_eq!(
        defender.notice_types().await,
        ["combat_report", "under_attack"]
    );
}
