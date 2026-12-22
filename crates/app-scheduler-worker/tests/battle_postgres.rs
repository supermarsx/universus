//! One battle from the order to the reports: the gateway over HTTP, the real
//! scheduler program, the combat engine and PostgreSQL. Rows are written
//! directly only to stock the planets and to let a flight end early.

mod support;

use platform_testkit::TestDatabase;
use reqwest::StatusCode;
use serde_json::json;
use support::{finish_phase, planet, serve_gateway, Player};

const BATTLESHIPS: i64 = 200;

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
        assert!(
            report["moonCreation"].is_object(),
            "a roll was made: {report}"
        );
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
