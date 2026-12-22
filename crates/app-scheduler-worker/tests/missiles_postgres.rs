//! A missile attack from the order to the reports: the gateway over HTTP, two
//! copies of the real scheduler program and PostgreSQL. Rows are written
//! directly only to stock the planets and to let the flight end early.

mod support;

use platform_testkit::TestDatabase;
use reqwest::StatusCode;
use serde_json::json;
use support::{finish_phase, serve_gateway, Player};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missiles_ordered_over_http_strike_once_and_both_players_read_of_it() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let attacker = Player::register(&base, &client, "Raider").await;
    let defender = Player::register(&base, &client, "Settler").await;
    let outsider = Player::register(&base, &client, "Bystander").await;
    client
        .batch_execute(&format!(
            "UPDATE planets SET galaxy = 2, system = 30, position = 5, missile_silo = 4,
                    interplanetary_missile = 6 WHERE id = {};
             UPDATE planets SET galaxy = 2, system = 32, position = 5, rocket_launcher = 500,
                    anti_ballistic_missile = 1 WHERE id = {};
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET impulse_drive = 1;",
            attacker.planet_id, defender.planet_id
        ))
        .await
        .unwrap();

    let mut request = json!({
        "originPlanetId": attacker.planet_id.to_string(),
        "targetGalaxy": 2,
        "targetSystem": 32,
        "targetPosition": 5,
        "missiles": 2,
        "primaryTarget": "rocketLauncher"
    });
    let preview = attacker.order("/api/missiles/preview", &request).await;
    assert_eq!(preview["distanceSystems"], 2);
    assert_eq!(preview["rangeSystems"], 4);
    assert_eq!(preview["missilesAvailable"], 6);
    assert_eq!(preview["durationSeconds"], 150);
    let (status, body) = attacker.post("/api/missiles/launch", &request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no command id: {body}");

    request["commandId"] = json!("strike-1");
    let launched = attacker.order("/api/missiles/launch", &request).await;
    assert_eq!(launched["idempotentReplay"], false);
    let again = attacker.order("/api/missiles/launch", &request).await;
    assert_eq!(again["idempotentReplay"], true);
    assert_eq!(again["attack"], launched["attack"]);
    request["missiles"] = json!(3);
    let (status, _) = attacker.post("/api/missiles/launch", &request).await;
    assert_eq!(status, StatusCode::CONFLICT);
    request["commandId"] = json!("strike-2");
    request["targetSystem"] = json!(31);
    let (status, _) = attacker.post("/api/missiles/launch", &request).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nobody lives there");
    let (status, _) = outsider.post("/api/missiles/launch", &request).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not the outsider's silo");

    assert_eq!(
        attacker.data("/api/missiles").await,
        json!([launched["attack"]])
    );
    assert_eq!(defender.data("/api/missiles").await, json!([]));
    assert_eq!(defender.notice_types().await, ["under_attack"]);

    client
        .batch_execute(
            "UPDATE missile_attacks SET launched_at = launched_at - INTERVAL '1 hour',
                                        arrives_at = arrives_at - INTERVAL '1 hour'",
        )
        .await
        .unwrap();
    let second = db.client().await;
    tokio::join!(finish_phase(&db, &client), finish_phase(&db, &second));

    assert_eq!(attacker.data("/api/missiles").await, json!([]));
    let mine = attacker.data("/api/missiles/reports").await;
    let theirs = defender.data("/api/missiles/reports").await;
    assert_eq!(mine.as_array().unwrap().len(), 1, "{mine}");
    assert_eq!(theirs.as_array().unwrap().len(), 1, "{theirs}");
    let (mine, theirs) = (&mine[0], &theirs[0]);
    assert_eq!(mine["role"], "attacker");
    assert_eq!(mine["opponent"], "Settler");
    assert_eq!(mine["primaryTarget"], "rocket_launcher");
    assert_eq!(theirs["role"], "defender");
    assert_eq!(theirs["opponent"], "Raider");
    assert!(theirs.get("primaryTarget").is_none(), "{theirs}");
    for report in [mine, theirs] {
        assert_eq!(report["outcome"], "hit");
        assert_eq!(report["missiles"], 2);
        assert_eq!(report["intercepted"], 1);
    }
    let fallen = mine["destroyed"]["rocket_launcher"].as_i64().unwrap();
    assert!(fallen > 0);
    let row = client
        .query_one(
            "SELECT origin.interplanetary_missile::BIGINT AS missiles,
                    target.rocket_launcher::BIGINT AS launchers,
                    target.anti_ballistic_missile::BIGINT AS interceptors
             FROM planets AS origin, planets AS target WHERE origin.id = $1 AND target.id = $2",
            &[&attacker.planet_id, &defender.planet_id],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, i64>("missiles"), 4);
    assert_eq!(row.get::<_, i64>("launchers"), 500 - fallen, "hit once");
    assert_eq!(row.get::<_, i64>("interceptors"), 0);

    let path = format!("/api/missiles/reports/{}", mine["reportId"]);
    assert_eq!(attacker.data(&path).await, *mine);
    assert_eq!(defender.data(&path).await, *theirs);
    let (status, _) = outsider.get(&path).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        defender.notice_types().await,
        ["combat_report", "under_attack"]
    );
    assert_eq!(attacker.notice_types().await, ["combat_report"]);
}
