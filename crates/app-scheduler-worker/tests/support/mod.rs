//! Players who use the gateway over HTTP, and the real scheduler program.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener};
use std::time::{Duration, Instant};

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use platform_testkit::TestDatabase;
use reqwest::StatusCode;
use serde_json::{json, Value};
use tokio_postgres::Client;

pub struct Player {
    pub id: i32,
    pub http: reqwest::Client,
    pub base: String,
    pub token: String,
    pub planet_id: i32,
    pub coordinates: (i32, i32, i32),
}

impl Player {
    pub async fn register(base: &str, client: &Client, name: &str) -> Self {
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let limit = Instant::now() + Duration::from_secs(20);
        // Several tests share one process, which checks few passwords at once
        // and asks the others to come back.
        let ((status, token), body) = loop {
            let body = platform_testkit::sign_up_body(
                name,
                &format!("{}@example.test", name.to_ascii_lowercase()),
                "Str0ng-Commander-Password",
            );
            let answer = platform_testkit::solving_challenges(body, |body| {
                let request = http.post(format!("{base}/api/auth/register")).json(&body);
                async move {
                    let response = request.send().await.unwrap();
                    let token = response
                        .headers()
                        .get(platform_auth::ACCESS_TOKEN_HEADER)
                        .map(|value| value.to_str().unwrap().to_string());
                    let status = response.status();
                    ((status, token), response.json::<Value>().await.unwrap())
                }
            })
            .await;
            if answer.0 .0 != StatusCode::SERVICE_UNAVAILABLE || Instant::now() > limit {
                break answer;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        assert!(status.is_success(), "register {name}: {status} {body}");
        let token = token.unwrap_or_else(|| panic!("no token for {name}: {body}"));
        let planet = client
            .query_one(
                "SELECT planets.id, users.id AS user_id, galaxy, system, position
                 FROM planets JOIN users ON users.id = planets.user_id
                 WHERE users.username = $1",
                &[&name],
            )
            .await
            .unwrap();
        platform_testkit::verify_address(client, planet.get("user_id")).await;
        Self {
            id: planet.get("user_id"),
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

    pub async fn get(&self, path: &str) -> (StatusCode, Value) {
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

    pub async fn data(&self, path: &str) -> Value {
        let (status, body) = self.get(path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    pub async fn post(&self, path: &str, body: &Value) -> (StatusCode, Value) {
        self.send(reqwest::Method::POST, path, body).await
    }

    pub async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &Value,
    ) -> (StatusCode, Value) {
        let response = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap())
    }

    /// A POST that must succeed. Returns its data.
    pub async fn order(&self, path: &str, body: &Value) -> Value {
        let (status, answer) = self.post(path, body).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
        answer["data"].clone()
    }

    /// An order for a fleet to the planet at `target`.
    pub fn flight(
        &self,
        command: &str,
        mission: &str,
        target: (i32, i32, i32),
        ship: &str,
        count: i64,
    ) -> Value {
        json!({
            "commandId": command,
            "mission": mission,
            "originPlanetId": self.planet_id.to_string(),
            "targetKind": "planet",
            "targetGalaxy": target.0,
            "targetSystem": target.1,
            "targetPosition": target.2,
            "ships": [{"shipType": ship, "count": count}]
        })
    }

    pub async fn notice_types(&self) -> Vec<String> {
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

pub async fn serve_gateway(db: &TestDatabase) -> String {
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
pub async fn finish_phase(db: &TestDatabase, client: &Client) {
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
            .env("GAME_LOOP_INTERVAL_SECS", "1")
            .env("VACATIONS_INTERVAL_SECS", "1")
            .env("ALLIANCE_WARS_INTERVAL_SECS", "1")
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

pub async fn planet(client: &Client, id: i32) -> BTreeMap<String, i64> {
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
