//! What open windows are told about fleets: orders over HTTP, the real scheduler
//! program, and sockets of the realtime gateway. No hint is written by the test.

mod support;

use std::collections::BTreeSet;
use std::net::{SocketAddr, TcpListener};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use support::{finish_phase, serve_gateway, Player};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Stream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn serve_realtime(db: &TestDatabase) -> SocketAddr {
    let app = app_realtime_gateway::build_gateway(db.database(), None)
        .await
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(
        axum::Server::from_tcp(listener)
            .unwrap()
            .serve(app.into_make_service()),
    );
    address
}

struct Window(Stream);

impl Window {
    async fn open(address: SocketAddr, player: &Player) -> Self {
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
            request.headers_mut().insert(
                "authorization",
                format!("Bearer {}", player.token).parse().unwrap(),
            );
            match tokio_tungstenite::connect_async(request).await {
                Ok((stream, _)) => return Self(stream),
                // The gateway takes a moment to find its place in the journal.
                Err(error) if Instant::now() > limit => panic!("{error}"),
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }

    /// The kinds of events, with the state if they have one, until none has come
    /// for two seconds.
    async fn heard(&mut self) -> BTreeSet<String> {
        let mut heard = BTreeSet::new();
        while let Ok(Some(message)) =
            tokio::time::timeout(Duration::from_secs(2), self.0.next()).await
        {
            let Message::Text(text) = message.unwrap() else {
                continue;
            };
            let frame = serde_json::from_str::<Value>(&text).unwrap();
            let Some(event) = frame["event"].as_str() else {
                continue;
            };
            let event = serde_json::from_str::<Value>(event).unwrap();
            let kind = event["eventType"].as_str().unwrap();
            heard.insert(match event["payload"]["status"].as_str() {
                Some(status) => format!("{kind} {status}"),
                None => kind.to_string(),
            });
        }
        heard
    }
}

fn has(heard: &BTreeSet<String>, wanted: &str) {
    assert!(heard.contains(wanted), "{wanted} in {heard:?}");
}

fn no_fleet(heard: &BTreeSet<String>) {
    assert!(
        !heard.iter().any(|event| event.starts_with("fleet.")),
        "{heard:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn arrivals_returns_recalls_and_battles_reach_open_windows() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let raider = Player::register(&base, &client, "Raider").await;
    let settler = Player::register(&base, &client, "Settler").await;
    let bystander = Player::register(&base, &client, "Bystander").await;
    client
        .batch_execute(&format!(
            "UPDATE planets SET metal = 200000, crystal = 200000, deuterium = 10000000,
                    metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                    last_resource_update = clock_timestamp();
             UPDATE planets SET battleship = 200, small_cargo = 5 WHERE id = {};
             UPDATE planets SET rocket_launcher = 20 WHERE id = {};
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 1;",
            raider.planet_id, settler.planet_id
        ))
        .await
        .unwrap();
    let realtime = serve_realtime(&db).await;
    let mut own = Window::open(realtime, &raider).await;
    let mut target = Window::open(realtime, &settler).await;
    let mut other = Window::open(realtime, &bystander).await;

    // An attack that is called back. The target hears of the launch, as its inbox
    // does, and that the attack is over (FLT-021) and off the list again.
    let flight = raider.flight("one", "attack", settler.coordinates, "battleship", 200);
    let sent = raider.order("/api/fleet/send", &flight).await;
    let fleet = sent["fleet"]["fleetId"].as_str().unwrap().to_string();
    has(&own.heard().await, "fleet.changed outbound");
    let heard = target.heard().await;
    has(&heard, "notification.created");
    no_fleet(&heard);
    let recall = format!("/api/fleet/{fleet}/recall");
    raider.order(&recall, &json!({})).await;
    has(&own.heard().await, "fleet.changed returning");
    assert_eq!(
        target.heard().await,
        BTreeSet::from(["incoming.changed", "notification.created"].map(str::to_string))
    );
    finish_phase(&db, &client).await;
    has(&own.heard().await, "fleet.changed completed");
    assert_eq!(target.heard().await, BTreeSet::new());

    // An attack that arrives, fights and comes home.
    let flight = raider.flight("two", "attack", settler.coordinates, "battleship", 200);
    raider.order("/api/fleet/send", &flight).await;
    own.heard().await;
    target.heard().await;
    finish_phase(&db, &client).await;
    let heard = own.heard().await;
    has(&heard, "fleet.changed returning");
    has(&heard, "battle.fought");
    let heard = target.heard().await;
    has(&heard, "battle.fought");
    has(&heard, "notification.created");
    no_fleet(&heard);
    finish_phase(&db, &client).await;
    has(&own.heard().await, "fleet.changed completed");
    assert_eq!(target.heard().await, BTreeSet::new());

    assert_eq!(other.heard().await, BTreeSet::new());
}
