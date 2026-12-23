//! The battle simulator over HTTP (CMB-020).

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in};
use tokio_postgres::Client;

const PATH: &str = "/api/combat/simulate";

async fn setting(client: &Client, key: &str, value: &str) {
    let changed = client
        .execute(
            "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
            &[&key, &value],
        )
        .await
        .unwrap();
    assert_eq!(changed, 1, "{key}");
}

fn part(units: Value) -> Value {
    json!({ "units": units })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn several_on_both_sides_fight_under_the_settings_of_the_game() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let client = db.client().await;
    let player = sign_in(&db, "Planner", "player").await;
    let simulate = |body: Value| call(&app, "POST", PATH, &player, Some(body));

    // Two raiders, and a planet whose ally holds there. It ends the same way
    // whatever the seed is.
    let raid = json!({
        "attackers": [
            part(json!({ "deathstar": 5 })),
            part(json!({ "deathstar": 15 })),
        ],
        "defenders": [
            part(json!({ "rocket_launcher": 10, "solar_satellite": 2 })),
            part(json!({ "cruiser": 100 })),
        ],
        "stock": { "metal": 100_000, "crystal": 0, "deuterium": 0 }
    });
    let (status, body) = simulate(raid.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fought = &body["data"];
    assert_eq!(fought["winner"], "attacker");
    assert_eq!(fought["attackers"].as_array().unwrap().len(), 2);
    assert_eq!(fought["defenders"][1]["units"]["cruiser"]["lost"], 100);
    assert_eq!(fought["loot"]["metal"], 50_000);
    let share = |of: usize| fought["attackers"][of]["loot"]["metal"].as_i64().unwrap();
    assert_eq!(share(0) + share(1), 50_000);
    assert!(share(1) > share(0));
    // 100 cruisers of 20,000 and two satellites of nothing: 30%.
    assert_eq!(fought["debris"]["metal"], 600_000);
    assert!(fought.get("seed").is_none());

    // What staff change counts here too.
    setting(&client, "combat.loot_percentage", "0.25").await;
    setting(&client, "combat.debris_field_percentage", "0.5").await;
    let (_, body) = simulate(raid.clone()).await;
    assert_eq!(body["data"]["loot"]["metal"], 25_000);
    assert_eq!(body["data"]["debris"]["metal"], 1_000_000);
    let mut protected = raid.clone();
    protected["protection"] = json!(true);
    let (_, body) = simulate(protected).await;
    assert_eq!(body["data"]["loot"]["metal"], 16_660);
    setting(&client, "combat.max_battle_rounds", "1").await;
    let even = json!({
        "attackers": [part(json!({ "large_shield_dome": 0, "battleship": 50 }))],
        "defenders": [part(json!({ "battleship": 50 }))]
    });
    let (_, body) = simulate(even).await;
    assert_eq!(body["data"]["winner"], "draw");
    assert_eq!(body["data"]["rounds"], 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_cannot_load_the_server() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Planner", "player").await;
    let simulate = |body: Value| call(&app, "POST", PATH, &player, Some(body));
    let against = |attackers: Vec<Value>| json!({ "attackers": attackers, "defenders": [part(json!({ "cruiser": 1 }))] });
    let one = part(json!({ "cruiser": 1 }));
    for (wrong, code) in [
        (
            against(vec![part(json!({ "cruiser": 1_000_001 }))]),
            "too_large",
        ),
        (
            against(vec![part(json!({ "cruiser": 600_000 })); 2]),
            "too_large",
        ),
        (against(vec![one.clone(); 11]), "too_large"),
        (against(vec![]), "invalid"),
        (against(vec![part(json!({ "time_machine": 1 }))]), "invalid"),
        (
            against(vec![part(json!({ "rocket_launcher": 1 }))]),
            "invalid",
        ),
        (against(vec![part(json!({ "cruiser": -1 }))]), "invalid"),
        (
            against(vec![part(
                json!({ "cruiser": i64::MAX, "battleship": i64::MAX }),
            )]),
            "too_large",
        ),
    ] {
        let (status, body) = simulate(wrong.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{wrong}: {body}");
        assert_eq!(body["code"], code, "{wrong}: {body}");
    }
    // Eight of the ten requests that a player has in a minute are used.
    for _ in 0..2 {
        assert_eq!(simulate(against(vec![one.clone()])).await.0, StatusCode::OK);
    }
    assert_eq!(
        simulate(against(vec![one.clone()])).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
}
