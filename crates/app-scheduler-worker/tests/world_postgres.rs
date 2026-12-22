//! Rules that need several parts at once: alliances, vacation, universes and
//! fleets, over HTTP with the real scheduler program and PostgreSQL. Rows are
//! written directly only to stock planets and to move clocks.

mod support;

use platform_testkit::TestDatabase;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use support::{finish_phase, planet, serve_gateway, Player};
use tokio_postgres::Client;

const FLIGHTS: &str = "SELECT COUNT(*) FROM fleets";
const REPORTS: &str = "SELECT COUNT(*) FROM combat_reports";

async fn count(client: &Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).await.unwrap().get(0)
}

/// Full stores, nothing produced by mines, and research for a few flights.
async fn stock(client: &Client) {
    client
        .batch_execute(
            "UPDATE planets SET metal = 200000, crystal = 200000, deuterium = 10000000,
                    battleship = 200, espionage_probe = 5,
                    metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                    last_resource_update = clock_timestamp();
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 5, espionage_technology = 5;",
        )
        .await
        .unwrap();
}

/// A superadmin whose session has passed the second factor.
async fn administrator(base: &str, db: &TestDatabase, client: &Client) -> Player {
    let mut admin = Player::register(base, client, "Warden").await;
    db.grant_staff_role(admin.id, "superadmin").await;
    let response = admin
        .http
        .post(format!("{base}/api/auth/login"))
        .json(&json!({
            "email": "warden@example.test",
            "password": "Str0ng-Commander-Password"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    admin.token = response.headers()[platform_auth::ACCESS_TOKEN_HEADER]
        .to_str()
        .unwrap()
        .to_string();
    // The role alone gives no rights.
    let (status, answer) = admin
        .post("/api/universe/1/maintenance/start", &json!({}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let session: String = client
        .query_one(
            "SELECT session_id FROM auth_sessions WHERE user_id = $1
             ORDER BY created_at DESC LIMIT 1",
            &[&admin.id],
        )
        .await
        .unwrap()
        .get(0);
    db.open_staff_session(&session).await;
    admin
}

async fn sign_up(base: &str, name: &str) -> (StatusCode, Value) {
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let body = platform_testkit::sign_up_body(
        name,
        &format!("{name}@example.test"),
        "Str0ng-Commander-Password",
    );
    platform_testkit::solving_challenges(body, |body| {
        let request = http.post(format!("{base}/api/auth/register")).json(&body);
        async move {
            let response = request.send().await.unwrap();
            (response.status(), response.json().await.unwrap())
        }
    })
    .await
}

async fn patch(admin: &Player, path: &str, body: Value) {
    let (status, answer) = admin.send(Method::PATCH, path, &body).await;
    assert_eq!(status, StatusCode::OK, "{path}: {answer}");
}

async fn found(player: &Player, tag: &str) -> i64 {
    let input = json!({
        "name": format!("Alliance {tag}"), "tag": tag, "planetId": player.planet_id
    });
    player.order("/api/alliances", &input).await["id"]
        .as_i64()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pact_refuses_attacks_and_a_war_is_scored_and_ends() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let ours = Player::register(&base, &client, "Raider").await;
    let theirs = Player::register(&base, &client, "Settler").await;
    stock(&client).await;
    client
        .execute(
            "UPDATE planets SET battleship = 0, espionage_probe = 0, light_fighter = 50
             WHERE id = $1",
            &[&theirs.planet_id],
        )
        .await
        .unwrap();
    let our_alliance = found(&ours, "AAA").await;
    let their_alliance = found(&theirs, "BBB").await;
    let target = theirs.coordinates;
    let attack = |command: &str| ours.flight(command, "attack", target, "battleship", 100);
    let spy = ours.flight("spy", "espionage", target, "espionage_probe", 1);

    let pact = json!({ "allianceId": their_alliance });
    let proposal = ours.order("/api/alliance/diplomacy/pacts", &pact).await["id"].clone();
    // A proposal alone forbids nothing.
    ours.order("/api/fleet/preview", &attack("early")).await;
    let accept = format!("/api/alliance/diplomacy/proposals/{proposal}/accept");
    theirs.order(&accept, &json!({})).await;
    for order in [&attack("refused"), &spy] {
        for path in ["/api/fleet/preview", "/api/fleet/send"] {
            let (status, answer) = ours.post(path, order).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {answer}");
            assert!(
                answer["error"].as_str().unwrap().contains("ally"),
                "{answer}"
            );
        }
    }
    assert_eq!(count(&client, FLIGHTS).await, 0, "nothing was launched");

    // Without the pact, and at war, the same attack is flown and counted.
    let end = format!("/api/alliance/diplomacy/pacts/{their_alliance}");
    let (status, answer) = ours.send(Method::DELETE, &end, &json!({})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    ours.order("/api/alliance/diplomacy/wars", &pact).await;
    ours.order("/api/fleet/send", &attack("war")).await;
    finish_phase(&db, &client).await;
    let report = &ours.data("/api/reports/combat").await[0]["reportId"];
    let report = ours.data(&format!("/api/reports/combat/{report}")).await;
    assert_eq!(report["defender"]["losses"], json!({ "light_fighter": 50 }));
    let fighters = 50 * 4_000;
    let lost = report["attacker"]["losses"]["battleship"]
        .as_i64()
        .unwrap_or(0)
        * 60_000;
    for (side, destroyed, suffered) in [(&ours, fighters, lost), (&theirs, lost, fighters)] {
        let war = side.data("/api/alliance/diplomacy").await["wars"][0].clone();
        assert_eq!((&war["active"], &war["battles"]), (&json!(true), &json!(1)));
        assert_eq!(war["destroyedByUs"], destroyed, "{war}");
        assert_eq!(war["destroyedByThem"], suffered, "{war}");
    }

    // The scheduler ends a war that is due, before anyone looks at it.
    client
        .batch_execute("UPDATE alliance_wars SET ends_at = now()")
        .await
        .unwrap();
    finish_phase(&db, &client).await;
    let open = "SELECT COUNT(*) FROM alliance_wars WHERE status <> 'ended'";
    assert_eq!(count(&client, open).await, 0);
    for (side, result) in [(&ours, "won"), (&theirs, "lost")] {
        let war = side.data("/api/alliance/diplomacy").await["wars"][0].clone();
        assert_eq!(war["result"], result, "{war}");
    }
    assert!(our_alliance != their_alliance);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_attack_on_a_player_who_went_on_vacation_returns_whole() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let attacker = Player::register(&base, &client, "Raider").await;
    let defender = Player::register(&base, &client, "Settler").await;
    stock(&client).await;
    let order = attacker.flight("late", "attack", defender.coordinates, "battleship", 200);
    let sent = attacker.order("/api/fleet/send", &order).await;
    let fleet = format!("/api/fleet/{}", sent["fleet"]["fleetId"].as_str().unwrap());

    let vacation = defender
        .order("/api/account/vacation/start", &json!({}))
        .await;
    assert_eq!(vacation["active"], true);
    let before = planet(&client, defender.planet_id).await;
    finish_phase(&db, &client).await;
    let turned = attacker.data(&fleet).await;
    assert_eq!(turned["status"], "returning");
    assert_eq!(turned["totalShips"], 200);
    assert_eq!(count(&client, REPORTS).await, 0);
    assert_eq!(planet(&client, defender.planet_id).await, before);

    finish_phase(&db, &client).await;
    assert_eq!(attacker.data(&fleet).await["status"], "completed");
    let home = planet(&client, attacker.planet_id).await;
    assert_eq!(home["battleship"], 200);
    // A new one is refused at once.
    let again = attacker.flight("new", "attack", defender.coordinates, "battleship", 200);
    let (status, answer) = attacker.post("/api/fleet/send", &again).await;
    assert_ne!(status, StatusCode::OK, "{answer}");
    assert_eq!(count(&client, FLIGHTS).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn doubling_the_speed_changes_flights_and_production_from_then_on() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let player = Player::register(&base, &client, "Raider").await;
    let other = Player::register(&base, &client, "Settler").await;
    let admin = administrator(&base, &db, &client).await;
    stock(&client).await;
    client
        .batch_execute("UPDATE universes SET speed = 1")
        .await
        .unwrap();
    let flight =
        |command: &str| player.flight(command, "transport", other.coordinates, "battleship", 1);
    let seconds = |answer: &Value| {
        let fleet = &answer["fleet"];
        fleet["arrivesAt"].as_i64().unwrap() - fleet["departedAt"].as_i64().unwrap()
    };
    let slow = player.order("/api/fleet/send", &flight("slow")).await;

    // Ten hours not looked at, all at the old speed, for a planet without mines.
    let unread = "UPDATE planets SET metal = 0,
                  last_resource_update = clock_timestamp() - INTERVAL '10 hours'";
    client.batch_execute(unread).await.unwrap();
    patch(&admin, "/api/universe/1/speed", json!({ "speed": 2 })).await;
    let metal = |planet: Value| planet[0]["metal"].as_i64().unwrap();
    let earned = metal(player.data("/api/planets").await);
    assert!((300..=301).contains(&earned), "10 h at 30: {earned}");

    // The same ten hours with the change four hours ago: 6 * 30 + 4 * 60.
    client.batch_execute(unread).await.unwrap();
    client
        .batch_execute(
            "DELETE FROM production_rate_changes WHERE value_after <> 2;
             UPDATE production_rate_changes
             SET changed_at = clock_timestamp() - INTERVAL '4 hours'",
        )
        .await
        .unwrap();
    let earned = metal(player.data("/api/planets").await);
    assert!(
        (419..=421).contains(&earned),
        "6 h at 30, 4 h at 60: {earned}"
    );

    let fast = player.order("/api/fleet/send", &flight("fast")).await;
    let (slow_time, fast_time) = (seconds(&slow), seconds(&fast));
    assert!(
        (fast_time * 2 - slow_time).abs() <= 20,
        "{fast_time} s is not half of {slow_time} s"
    );
    let path = format!("/api/fleet/{}", slow["fleet"]["fleetId"].as_str().unwrap());
    assert_eq!(
        player.data(&path).await["arrivesAt"],
        slow["fleet"]["arrivesAt"],
        "a flight under way keeps its time"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn maintenance_holds_events_and_a_closed_universe_takes_nobody_in() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let player = Player::register(&base, &client, "Raider").await;
    let other = Player::register(&base, &client, "Settler").await;
    let admin = administrator(&base, &db, &client).await;
    stock(&client).await;
    let order =
        |command: &str| player.flight(command, "transport", other.coordinates, "battleship", 1);
    player.order("/api/fleet/send", &order("before")).await;
    client
        .execute(
            "INSERT INTO construction_queue (planet_id, building_type, level, metal_cost,
                 crystal_cost, deuterium_cost, start_time, end_time)
             VALUES ($1, 'metal_mine', 1, 1, 1, 0, now() - INTERVAL '2 hours',
                     now() - INTERVAL '1 hour')",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    let state = "SELECT (SELECT status FROM fleets)
                     || ' ' || (SELECT status FROM construction_queue)";
    let state = || async {
        client
            .query_one(state, &[])
            .await
            .unwrap()
            .get::<_, String>(0)
    };

    admin
        .order("/api/universe/1/maintenance/start", &json!({}))
        .await;
    let play = [
        player.get("/api/galaxy").await,
        player.get("/api/planets").await,
        player.get("/api/reports/combat").await,
        player.get("/api/alliances").await,
        player.post("/api/fleet/send", &order("during")).await,
    ];
    for (status, answer) in play {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
        assert_eq!(answer["code"], "universe_maintenance", "{answer}");
    }
    let (status, answer) = sign_up(&base, "Early").await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["code"], "no_universe_open", "{answer}");
    finish_phase(&db, &client).await;
    assert_eq!(state().await, "outbound queued", "due events wait");

    admin
        .order("/api/universe/1/maintenance/stop", &json!({}))
        .await;
    finish_phase(&db, &client).await;
    assert_eq!(state().await, "returning completed");
    player.data("/api/galaxy").await;

    patch(
        &admin,
        "/api/universe/1/registration",
        json!({ "open": false }),
    )
    .await;
    let (status, answer) = sign_up(&base, "Late").await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["code"], "no_universe_open", "{answer}");
    let late = "SELECT COUNT(*) FROM users WHERE username IN ('Early', 'Late')";
    assert_eq!(count(&client, late).await, 0);

    // A new universe takes players in once a superadmin puts it online. By now
    // this address has used up its five sign-ups.
    client
        .execute(
            "DELETE FROM auth_login_throttles WHERE scope = 'registration_ip'",
            &[],
        )
        .await
        .unwrap();
    let vega = admin
        .order("/api/universe/create", &json!({ "name": "Vega" }))
        .await;
    let (status, answer) = sign_up(&base, "Late").await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let lifecycle = format!("/api/universe/{}/lifecycle", vega["universe"]["id"]);
    let (status, answer) = player
        .send(Method::PATCH, &lifecycle, &json!({ "state": "online" }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    patch(&admin, &lifecycle, json!({ "state": "online" })).await;
    let (status, answer) = sign_up(&base, "Late").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_player_in_another_universe_sees_nothing() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let attacker = Player::register(&base, &client, "Raider").await;
    let defender = Player::register(&base, &client, "Settler").await;
    client
        .batch_execute(
            "UPDATE universes SET registration_open = FALSE;
             INSERT INTO universes (name, speed, registration_open) VALUES ('Vega', 1, TRUE)",
        )
        .await
        .unwrap();
    let stranger = Player::register(&base, &client, "Stranger").await;
    let elsewhere = "SELECT COUNT(DISTINCT universe_id) FROM users";
    assert_eq!(count(&client, elsewhere).await, 2);
    stock(&client).await;
    client
        .execute(
            "UPDATE planets SET battleship = 0, espionage_probe = 0, light_fighter = 50
             WHERE id = $1",
            &[&defender.planet_id],
        )
        .await
        .unwrap();
    let alliance = found(&attacker, "AAA").await;
    let target = defender.coordinates;
    let order = attacker.flight("raid", "attack", target, "battleship", 100);
    let sent = attacker.order("/api/fleet/send", &order).await;
    let fleet = sent["fleet"]["fleetId"].as_str().unwrap();
    finish_phase(&db, &client).await;
    let report = attacker.data("/api/reports/combat").await[0]["reportId"].clone();
    let debris = attacker.data("/api/debris").await;
    assert!(debris.to_string().contains("metal"), "{debris}");
    let field = count(&client, "SELECT id::BIGINT FROM debris_fields").await;

    for path in [
        format!("/api/fleet/{fleet}"),
        format!("/api/reports/combat/{report}"),
        format!("/api/planets/{}", defender.planet_id),
        format!("/api/planets/{}/resources", defender.planet_id),
        format!("/api/planets/{}/space-dock", defender.planet_id),
        format!("/api/debris/{field}"),
        format!("/api/alliances/{alliance}"),
        format!("/api/alliances/{alliance}/members"),
    ] {
        let (status, answer) = stranger.get(&path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {answer}");
    }
    let apply = format!("/api/alliances/{alliance}/applications");
    let (status, answer) = stranger.post(&apply, &json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    let (galaxy, system, _) = target;
    for path in [
        format!("/api/galaxy/{galaxy}/{system}"),
        "/api/debris".to_string(),
        "/api/alliances".to_string(),
        "/api/fleet".to_string(),
        "/api/reports/combat".to_string(),
        "/api/notifications".to_string(),
    ] {
        let seen = stranger.data(&path).await.to_string();
        for secret in ["Raider", "Settler", "AAA", "battleship", "combat"] {
            assert!(!seen.contains(secret), "{path} shows {secret}: {seen}");
        }
        if path == "/api/debris" {
            assert!(!seen.contains(&format!("\"id\":{field}")), "{seen}");
        }
    }
    // The same coordinates are another place there.
    let own = stranger.flight("own", "attack", target, "battleship", 100);
    let (status, answer) = stranger.post("/api/fleet/send", &own).await;
    assert_ne!(status, StatusCode::OK, "{answer}");
    assert_eq!(count(&client, FLIGHTS).await, 1);
}
