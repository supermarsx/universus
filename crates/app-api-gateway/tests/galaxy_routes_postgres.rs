//! Map, debris and universe routes on PostgreSQL.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use game_universe::{LocalizedText, UniverseState};
use platform_db::{UniverseActor, UniverseChange};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};

async fn staff_change(app: &axum::Router, admin: &Actor, method: &str, path: &str, body: Value) {
    let uri = format!("/api/universe/{path}");
    let (status, answer) = call(app, method, &uri, admin, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}: {answer}");
}

/// A second universe that is online, and the only one open for registration.
async fn open_second_universe(db: &TestDatabase, app: &axum::Router, admin: &Actor) -> i64 {
    let (status, body) = call(
        app,
        "POST",
        "/api/universe/create",
        admin,
        Some(json!({"name": "Vega", "speed": 2})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["data"]["universe"]["id"].as_i64().unwrap();
    assert_eq!(body["data"]["universe"]["state"], "creating");
    assert_eq!(body["data"]["universe"]["registrationOpen"], false);
    // Going online is for superadmins, tested with the handler.
    let next = UniverseState::Online;
    db.database()
        .change_universe(
            id,
            UniverseChange::State {
                next,
                notice: LocalizedText::new(),
            },
            UniverseActor {
                user_id: admin.id,
                universe_id: Some(1),
            },
        )
        .await
        .unwrap();
    staff_change(
        app,
        admin,
        "PATCH",
        "1/registration",
        json!({"open": false}),
    )
    .await;
    id
}

#[tokio::test]
async fn two_players_see_each_other_and_nobody_from_another_universe() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let admin = sign_in(&db, "Admin", "superadmin").await;
    let ada = sign_in(&db, "Ada", "player").await;
    let bertil = sign_in(&db, "Bertil", "player").await;
    let vega = open_second_universe(&db, &app, &admin).await;
    let clara = sign_in(&db, "Clara", "player").await;
    // Everybody in the first system of their universe, in the order they came.
    db.client()
        .await
        .batch_execute(
            "UPDATE planets SET galaxy = 1, system = 1, position = place.number
             FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY universe_id ORDER BY id)::INTEGER
                          AS number FROM planets) AS place
             WHERE place.id = planets.id",
        )
        .await
        .unwrap();
    let debris = db
        .client()
        .await
        .query_one(
            "INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES (1, 1, 1, 2, 300, 200) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get::<_, i32>(0);

    db.client()
        .await
        .execute(
            "INSERT INTO construction_queue (planet_id,building_type,level,start_time,end_time,
               metal_cost,crystal_cost,deuterium_cost,energy_required,status,paid)
             SELECT id,'metal_mine',1,now(),now()+interval '1 hour',60,15,0,0,'queued',TRUE
             FROM planets WHERE user_id=$1",
            &[&bertil.id],
        )
        .await
        .unwrap();
    let (_, own_board) = call(&app, "GET", "/api/galaxy/colonies", &bertil, None).await;
    assert_eq!(own_board["data"]["orders"][0]["item"], "metal_mine");
    assert_eq!(own_board["data"]["orders"][0]["status"], "queued");
    let (status, board) = call(&app, "GET", "/api/galaxy/colonies", &ada, None).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let nearby = board["data"]["neighbors"].as_array().unwrap();
    assert_eq!(nearby.len(), 2);
    assert_eq!(nearby[0]["occupant"], "Admin");
    assert_eq!(nearby[1]["occupant"], "Bertil");
    assert_eq!(nearby[1]["playerId"], bertil.id);
    assert_eq!(board["data"]["orders"], json!([]));
    let system = "/api/galaxy/1/1";
    let names = |body: &Value| {
        body["data"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|slot| slot["occupant"].as_str().unwrap_or("-").to_string())
            .collect::<Vec<_>>()
    };
    let (status, seen_by_ada) = call(&app, "GET", system, &ada, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(names(&seen_by_ada), ["Admin", "Ada", "Bertil"]);
    assert_eq!(seen_by_ada["data"]["slots"][2]["playerId"], bertil.id);
    let star = &seen_by_ada["data"]["star"];
    assert_eq!(
        (&star["letter"], &star["kelvin"], &star["radius"]),
        (&json!("A"), &json!(7_883), &json!(1.735))
    );
    let orbits = star["orbits"].as_array().unwrap();
    assert_eq!(orbits.len(), 15, "one for every position");
    let (_, overview) = call(&app, "GET", "/api/galaxy", &ada, None).await;
    let stars = overview["data"][0]["stars"].as_str().unwrap();
    assert_eq!(stars.len(), 499, "one letter for every system");
    assert!(stars.starts_with('A'), "the same star as in the system");
    let slot = &seen_by_ada["data"]["slots"][1];
    assert_eq!(slot["isOwn"], true);
    assert_eq!(
        (&slot["debrisMetal"], &slot["debrisCrystal"]),
        (&json!(300), &json!(200))
    );
    let (_, seen_by_bertil) = call(&app, "GET", system, &bertil, None).await;
    assert_eq!(names(&seen_by_bertil), ["Admin", "Ada", "Bertil"]);
    let foreign = &seen_by_bertil["data"]["slots"][1];
    assert_eq!(foreign["isOwn"], false);
    let mut keys = foreign.as_object().unwrap().keys().collect::<Vec<_>>();
    keys.sort();
    assert_eq!(
        keys,
        [
            "allianceTag",
            "day",
            "debrisCrystal",
            "debrisDeuterium",
            "debrisMetal",
            "globeUrl",
            "iconUrl",
            "isOwn",
            "isVacation",
            "moon",
            "occupant",
            "picturesPending",
            "planetName",
            "playerId",
            "position",
            "status",
            "worldKind"
        ],
        "a stranger learns only what the map shows; the pictures say nothing of buildings"
    );
    // The type follows from the picture that he sees anyway, and is the same
    // for the owner, on the map and on his own pages.
    let archetype = db
        .client()
        .await
        .query_one(
            "SELECT visual_archetype FROM planets WHERE universe_id = 1 AND position = 2",
            &[],
        )
        .await
        .unwrap()
        .get::<_, String>(0);
    let kind = game_planet_visuals::WorldKind::of(&archetype)
        .unwrap()
        .key();
    let (_, own) = call(&app, "GET", "/api/planets", &ada, None).await;
    assert_eq!(foreign["worldKind"], kind, "{archetype}");
    assert_eq!(slot["worldKind"], kind);
    assert_eq!(own["data"][0]["worldKind"], kind);
    assert_eq!(foreign["day"], own["data"][0]["day"]);
    assert_eq!(foreign["day"].as_object().unwrap().len(), 4);
    assert_eq!(foreign["day"]["moon"], false);
    assert!(foreign["day"]["tidallyLocked"].is_boolean());

    let (_, seen_by_clara) = call(&app, "GET", system, &clara, None).await;
    assert_eq!(names(&seen_by_clara), ["Clara"]);
    let field = format!("/api/debris/{debris}");
    assert_eq!(
        call(&app, "GET", &field, &ada, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, "GET", &field, &clara, None).await.0,
        StatusCode::NOT_FOUND
    );
    let (_, body) = call(&app, "GET", "/api/debris", &clara, None).await;
    assert_eq!(body["data"], json!([]));
    let (_, body) = call(&app, "GET", "/api/debris/system/stats", &ada, None).await;
    assert_eq!(body["data"]["totalMetal"], 300);

    let (_, body) = call(&app, "GET", "/api/galaxy", &clara, None).await;
    assert_eq!(body["data"][0]["players"], 1);
    let (_, body) = call(&app, "GET", "/api/galaxy/1/1/9", &ada, None).await;
    assert_eq!(body["data"]["status"], "empty");
    for outside in [
        "/api/galaxy/10/1",
        "/api/galaxy/1/500",
        "/api/galaxy/0/1",
        "/api/galaxy/1/1/16",
        "/api/debris/location/1/1/16",
        "/api/debris?galaxy=10",
    ] {
        let (status, _) = call(&app, "GET", outside, &ada, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{outside}");
    }

    let (_, body) = call(&app, "GET", "/api/universe", &ada, None).await;
    assert_eq!(body["data"][0]["playerCount"], 3);
    assert_eq!(body["data"][0]["registrationOpen"], false);
    assert_eq!(body["data"][1]["id"], vega);
    assert!(
        body["data"][1].get("seed").is_none(),
        "settings are for staff"
    );
    let stats = format!("/api/universe/{vega}/stats");
    let (_, body) = call(&app, "GET", &stats, &admin, None).await;
    assert_eq!(
        (&body["data"]["players"], &body["data"]["occupiedPlanets"]),
        (&json!(1), &json!(1))
    );
}

#[tokio::test]
async fn maintenance_stops_players_and_not_staff() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let admin = sign_in(&db, "Admin", "superadmin").await;
    let ada = sign_in(&db, "Ada", "player").await;
    let start = "1/maintenance/start";
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/universe/{start}"),
        &ada,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let notice = json!({"en-US": "Back at noon"});
    staff_change(&app, &admin, "POST", start, json!({"text": notice})).await;

    let (status, body) = call(&app, "GET", "/api/galaxy", &ada, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], "universe_maintenance");
    assert_eq!(body["notice"], notice);
    assert_eq!(
        call(&app, "GET", "/api/galaxy", &admin, None).await.0,
        StatusCode::OK
    );
    let (_, body) = call(&app, "GET", "/api/universe", &ada, None).await;
    assert_eq!(body["data"][0]["state"], "maintenance");

    staff_change(&app, &admin, "POST", "1/maintenance/stop", json!({})).await;
    assert_eq!(
        call(&app, "GET", "/api/galaxy", &ada, None).await.0,
        StatusCode::OK
    );
    let stop = "/api/universe/1/maintenance/stop";
    assert_eq!(
        call(&app, "POST", stop, &admin, Some(json!({}))).await.0,
        StatusCode::CONFLICT
    );
}

/// The handlers are tested in `routes::universe`; this is the way to them.
#[tokio::test]
async fn only_a_superadmin_may_merge_or_close_a_universe() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let mut lower: Vec<String> = db
        .client()
        .await
        .query("SELECT name FROM roles WHERE name <> 'superadmin'", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert!(lower.iter().any(|role| role == "game_master"), "{lower:?}");
    lower.push("player".to_string());
    let orders = [
        ("1/merge", json!({"targetUniverseId": 2})),
        ("1/lifecycle", json!({"state": "closed"})),
    ];
    for (number, role) in lower.iter().enumerate() {
        let actor = sign_in(&db, &format!("Staff{number}"), role).await;
        for (path, body) in &orders {
            let uri = format!("/api/universe/{path}");
            let (status, _) = call(&app, "PATCH", &uri, &actor, Some(body.clone())).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{role} {uri}");
        }
        for method in ["GET", "DELETE"] {
            let (status, _) = call(&app, method, "/api/universe/1/merge", &actor, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{role} {method}");
        }
    }
    let superadmin = sign_in(&db, "Owner", "superadmin").await;
    let (status, body) = call(
        &app,
        "PATCH",
        "/api/universe/1/merge",
        &superadmin,
        Some(orders[0].1.clone()),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "there is no universe 2: {body}"
    );
    let (status, body) = call(
        &app,
        "PATCH",
        "/api/universe/1/lifecycle",
        &superadmin,
        Some(orders[1].1.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// UNI-008: the request starts the merge and does not wait for it.
#[tokio::test]
async fn a_merge_is_started_watched_cancelled_and_finished() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let owner = sign_in(&db, "Owner", "superadmin").await;
    let vega = open_second_universe(&db, &app, &owner).await;
    let ada = sign_in(&db, "Ada", "player").await;
    let uri = format!("/api/universe/{vega}/merge");
    let ask = |method: &'static str, body: Option<Value>| {
        let (app, uri, owner) = (&app, &uri, &owner);
        async move { call(app, method, uri, owner, body).await }
    };
    assert_eq!(ask("GET", None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(ask("DELETE", None).await.0, StatusCode::NOT_FOUND);
    for id in [vega, 1] {
        let path = format!("{id}/maintenance/start");
        staff_change(&app, &owner, "POST", &path, json!({})).await;
    }

    for cancelled in [true, false] {
        let (status, body) = ask("PATCH", Some(json!({"targetUniverseId": 1}))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let order = json!({"targetUniverseId": 1, "dryRun": false,
                           "planId": body["data"]["plan"]["planId"]});
        let (status, body) = ask("PATCH", Some(order.clone())).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["data"]["merged"], false);
        assert_eq!(body["data"]["progress"]["phase"], "settling");
        let (status, body) = ask("PATCH", Some(order)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "merge_running");
        if cancelled {
            let (status, body) = ask("DELETE", None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let progress = &body["data"]["progress"];
            assert_eq!(progress["phase"], "cancelled");
            assert!(progress["cancelReason"].as_str().unwrap().contains("Owner"));
        }
    }

    let database = db.database();
    let mut switched = false;
    while database.advance_universe_merge().await.unwrap().is_some() {
        let (status, body) = ask("GET", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if body["data"]["progress"]["phase"] == "moving" {
            switched = true;
            assert_eq!(body["data"]["progress"]["canCancel"], false);
            assert_eq!(ask("DELETE", None).await.0, StatusCode::CONFLICT);
        }
        if body["data"]["merged"] == true {
            break;
        }
    }
    assert!(switched);
    let (_, body) = ask("GET", None).await;
    let progress = &body["data"]["progress"];
    assert_eq!(progress["phase"], "done");
    assert_eq!(
        progress["rows"]["moved"], progress["rows"]["total"],
        "{progress}"
    );
    let universe: i64 = db
        .client()
        .await
        .query_one("SELECT universe_id FROM users WHERE id = $1", &[&ada.id])
        .await
        .unwrap()
        .get(0);
    assert_eq!(universe, 1);
}

/// DB-7: a failing query is not an empty universe.
#[tokio::test]
async fn a_database_error_is_a_503() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let admin = sign_in(&db, "Admin", "superadmin").await;
    db.client()
        .await
        .batch_execute(
            "ALTER TABLE debris_fields RENAME TO debris_away;
             ALTER TABLE universe_changes RENAME TO changes_away;",
        )
        .await
        .unwrap();
    for (method, uri, body) in [
        ("GET", "/api/debris", None),
        ("GET", "/api/debris/1", None),
        ("GET", "/api/debris/system/stats", None),
        ("GET", "/api/galaxy/1/1", None),
        ("PATCH", "/api/universe/1/speed", Some(json!({"speed": 5}))),
        (
            "POST",
            "/api/universe/create",
            Some(json!({"name": "Vega"})),
        ),
    ] {
        let (status, body) = call(&app, method, uri, &admin, body).await;
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {uri}: {body}"
        );
        assert!(!body.to_string().contains("relation"), "{body}");
    }
    db.client()
        .await
        .batch_execute("ALTER TABLE universes RENAME TO universes_away")
        .await
        .unwrap();
    for uri in ["/api/universe", "/api/universe/1", "/api/universe/1/stats"] {
        let (status, _) = call(&app, "GET", uri, &admin, None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}");
    }
}
