//! Fleets under way and past flights of a player who has flown a lot (FLT-023).

#[path = "support/signed_in.rs"]
mod signed_in;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in};

const FINISHED: i64 = 3_000;
/// A few milliseconds are normal. Reading every finished fleet took 2,500.
const LONGEST: Duration = Duration::from_millis(500);

#[tokio::test]
async fn finished_fleets_are_not_under_way_and_past_flights_come_in_pages() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let bert = sign_in(&db, "Bert", "player").await;
    let client = db.client().await;
    client
        .batch_execute(
            "UPDATE planets SET galaxy = 1, system = 1, position = id, small_cargo = 10,
                 deuterium = 100000;
             UPDATE config_parameters SET current_value = '50'
             WHERE parameter_key = 'fleet.max_active_per_planet'",
        )
        .await
        .unwrap();
    let planet = |player: i32| {
        let client = &client;
        async move {
            client
                .query_one(
                    "SELECT id, position FROM planets WHERE user_id = $1",
                    &[&player],
                )
                .await
                .unwrap()
        }
    };
    let (home, target) = (planet(ada.id).await, planet(bert.id).await);
    let (status, sent) = call(
        &app,
        "POST",
        "/api/fleet/send",
        &ada,
        Some(json!({
            "commandId": "first", "mission": "transport",
            "originPlanetId": home.get::<_, i32>("id").to_string(), "targetKind": "planet",
            "targetGalaxy": 1, "targetSystem": 1, "targetPosition": target.get::<_, i32>("position"),
            "ships": [{"shipType": "small_cargo", "count": 3}]
        })),
    )
    .await;
    assert!(status.is_success(), "{sent}");
    // The same flight, over long ago, many times.
    client
        .batch_execute(&format!(
            "INSERT INTO fleets
             SELECT past.* FROM fleets AS fleet, generate_series(1, {FINISHED}) AS number,
             LATERAL jsonb_populate_record(fleet, jsonb_build_object(
                 'id', nextval(pg_get_serial_sequence('fleets', 'id')),
                 'command_id', 'past-' || number, 'status', 'completed',
                 'arrival_resolved_at', now(), 'return_resolved_at', now(), 'terminal_at', now(),
                 'cargo_metal', 0)) AS past;
             INSERT INTO fleet_mission_ships (fleet_id, ship_type, initial_count, current_count)
             SELECT id, 'small_cargo', 3, 0 FROM fleets WHERE status = 'completed';
             ANALYZE fleets; ANALYZE fleet_mission_ships;"
        ))
        .await
        .unwrap();

    let ask = |path: String| {
        let (app, ada) = (&app, &ada);
        async move {
            let start = Instant::now();
            let (status, body) = call(app, "GET", &path, ada, None).await;
            let took = start.elapsed();
            assert!(took < LONGEST, "{path} took {took:?}");
            (status, body)
        }
    };
    let (status, body) = ask("/api/fleet".into()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let under_way = body["data"].as_array().unwrap();
    assert_eq!(under_way.len(), 1);
    assert_eq!(under_way[0]["commandId"], "first");
    assert_eq!(under_way[0]["totalShips"], 3);

    let mut seen = Vec::new();
    let mut before = Value::Null;
    loop {
        let after = before
            .as_str()
            .map_or_else(String::new, |id| format!("&before={id}"));
        let (status, body) = ask(format!("/api/fleet/past?limit=100{after}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let page = &body["data"];
        for fleet in page["fleets"].as_array().unwrap() {
            assert_eq!(fleet["status"], "completed");
            assert_eq!(fleet["totalShips"], 3, "the ships that were sent");
            // The same entry as in the list of fleets under way.
            assert!(fleet
                .as_object()
                .unwrap()
                .keys()
                .eq(under_way[0].as_object().unwrap().keys()));
            seen.push(fleet["fleetId"].as_str().unwrap().parse::<i32>().unwrap());
        }
        before = page["nextBefore"].clone();
        if before.is_null() {
            break;
        }
    }
    assert_eq!(seen.len() as i64, FINISHED);
    assert!(seen.windows(2).all(|pair| pair[0] > pair[1]));

    let (_, body) = ask("/api/fleet/past".into()).await;
    assert_eq!(body["data"]["fleets"].as_array().unwrap().len(), 20);
    for wrong in ["limit=0", "limit=101", "before=0", "before=x", "page=2"] {
        let (status, body) = ask(format!("/api/fleet/past?{wrong}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}: {body}");
    }
    let (_, body) = call(&app, "GET", "/api/fleet/past", &bert, None).await;
    assert_eq!(body["data"], json!({"fleets": [], "nextBefore": null}));
}
