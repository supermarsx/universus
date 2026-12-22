//! The inbox after a real battle, scan and missile impact: orders over HTTP, the
//! real scheduler program and PostgreSQL. Rows are written directly only to
//! stock the planets and to let flights end early.

mod support;

use platform_testkit::TestDatabase;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use support::{finish_phase, serve_gateway, Player};

/// `(kind, report kind, role)` of each message, sorted.
fn kinds(messages: &Value) -> Vec<(String, String, String)> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let mut kinds = messages
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            let report = &message["report"];
            (
                text(&message["kind"]),
                text(&report["kind"]),
                text(&report["role"]),
            )
        })
        .collect::<Vec<_>>();
    kinds.sort();
    kinds
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_battle_a_scan_and_an_impact_are_in_the_inboxes_of_those_they_concern() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let attacker = Player::register(&base, &client, "Raider").await;
    let defender = Player::register(&base, &client, "Settler").await;
    let outsider = Player::register(&base, &client, "Bystander").await;
    client
        .batch_execute(&format!(
            "UPDATE planets SET metal = 200000, crystal = 200000, deuterium = 10000000;
             UPDATE planets SET galaxy = 2, system = 30, position = 5, battleship = 200,
                    espionage_probe = 20, missile_silo = 4, interplanetary_missile = 6
             WHERE id = {};
             UPDATE planets SET galaxy = 2, system = 32, position = 5, rocket_launcher = 500,
                    anti_ballistic_missile = 1
             WHERE id = {};
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET impulse_drive = 1, computer_technology = 5;
             UPDATE research SET espionage_technology = 8 WHERE user_id = {};",
            attacker.planet_id, defender.planet_id, attacker.id
        ))
        .await
        .unwrap();
    let target = (2, 32, 5);
    for order in [
        attacker.flight("spy", "espionage", target, "espionage_probe", 20),
        attacker.flight("raid", "attack", target, "battleship", 200),
    ] {
        attacker.order("/api/fleet/send", &order).await;
    }
    let missiles = json!({
        "commandId": "strike", "originPlanetId": attacker.planet_id.to_string(),
        "targetGalaxy": 2, "targetSystem": 32, "targetPosition": 5,
        "missiles": 2, "primaryTarget": "rocketLauncher"
    });
    attacker.order("/api/missiles/launch", &missiles).await;
    for player in [&attacker, &defender] {
        assert_eq!(player.data("/api/messages").await, json!([]));
    }

    client
        .batch_execute(
            "UPDATE missile_attacks SET launched_at = launched_at - INTERVAL '1 hour',
                                        arrives_at = arrives_at - INTERVAL '1 hour'",
        )
        .await
        .unwrap();
    finish_phase(&db, &client).await;

    let mine = attacker.data("/api/messages").await;
    let theirs = defender.data("/api/messages").await;
    let entry = |kind: &str, report: &str, role: &str| {
        (kind.to_string(), report.to_string(), role.to_string())
    };
    assert_eq!(
        kinds(&mine),
        [
            entry("battle", "battle", "attacker"),
            entry("battle", "missiles", "attacker"),
            entry("espionage", "espionage", ""),
        ]
    );
    // The target of a scan is warned by a notification, and has no report.
    assert_eq!(
        kinds(&theirs),
        [
            entry("battle", "battle", "defender"),
            entry("battle", "missiles", "defender"),
        ]
    );
    assert_eq!(outsider.data("/api/messages").await, json!([]));

    for (player, other, messages) in [
        (&attacker, &defender, &mine),
        (&defender, &attacker, &theirs),
    ] {
        let messages = messages.as_array().unwrap();
        let unread = player.data("/api/messages/unread-count").await;
        assert_eq!(unread["unreadCount"], messages.len());
        assert_eq!(unread["byKind"]["battle"], 2);
        for message in messages {
            let report = &message["report"];
            assert_eq!(
                (&report["galaxy"], &report["system"], &report["position"]),
                (&json!(2), &json!(32), &json!(5))
            );
            // The message tells no more than where the report is.
            let mut fields = report.as_object().unwrap().keys().collect::<Vec<_>>();
            fields.sort();
            assert_eq!(
                fields,
                [
                    "galaxy", "id", "kind", "outcome", "position", "role", "system", "url",
                    "winner"
                ]
            );
            assert_eq!(message["from"], Value::Null, "{message}");

            let path = format!("/api/messages/{}", message["id"]);
            assert_eq!(player.data(&path).await["unread"], false);
            for stranger in [other, &outsider] {
                let (status, body) = stranger.get(&path).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
            }
            // The link opens the reader's own view, and nobody else's.
            let url = report["url"].as_str().unwrap();
            let opened = player.data(url).await;
            assert_eq!(opened["reportId"], report["id"]);
            if report["kind"] != "espionage" {
                assert_eq!(opened["role"], report["role"]);
            } else {
                let (status, _) = other.get(url).await;
                assert_eq!(status, StatusCode::NOT_FOUND);
            }
            if report["kind"] == "missiles" {
                assert_eq!(report["outcome"], "hit");
                assert_eq!(
                    opened.get("primaryTarget").is_some(),
                    report["role"] == "attacker",
                    "{opened}"
                );
            }
            let (status, _) = outsider.get(url).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
        let unread = player.data("/api/messages/unread-count").await;
        assert_eq!(unread["unreadCount"], 0);
    }

    // Deleting it from one inbox leaves the other one, and the report.
    for message in mine.as_array().unwrap() {
        let path = format!("/api/messages/{}", message["id"]);
        let (status, body) = attacker.send(Method::DELETE, &path, &json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        attacker
            .data(message["report"]["url"].as_str().unwrap())
            .await;
    }
    assert_eq!(attacker.data("/api/messages").await, json!([]));
    assert_eq!(kinds(&defender.data("/api/messages").await).len(), 2);

    // The way home adds nothing.
    finish_phase(&db, &client).await;
    assert_eq!(attacker.data("/api/messages").await, json!([]));
    assert_eq!(kinds(&defender.data("/api/messages").await).len(), 2);
}
