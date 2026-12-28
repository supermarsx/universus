//! Alliance routes on PostgreSQL. The rules are tested in
//! `platform-db/tests/alliance_postgres.rs`; this is who gets which answer.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use hyper::body::to_bytes;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tower::ServiceExt;

async fn ok(app: &Router, method: &str, uri: &str, actor: &Actor, body: Option<Value>) -> Value {
    let (status, body) = call(app, method, uri, actor, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
    assert_eq!(body["success"], true);
    body["data"].clone()
}

async fn status(
    app: &Router,
    method: &str,
    uri: &str,
    actor: &Actor,
    body: Option<Value>,
) -> StatusCode {
    let (status, body) = call(app, method, uri, actor, body).await;
    if status != StatusCode::OK {
        assert_eq!(body["success"], false);
        assert!(body["error"].is_string());
    }
    status
}

async fn full_planet(db: &TestDatabase, player: &Actor) -> i32 {
    db.client()
        .await
        .query_one(
            "UPDATE planets SET metal = 1000000, crystal = 1000000, deuterium = 1000000,
                 large_cargo = 10
             WHERE user_id = $1 RETURNING id",
            &[&player.id],
        )
        .await
        .unwrap()
        .get(0)
}

/// Founds an alliance over HTTP and lets the others in.
async fn found(
    db: &TestDatabase,
    app: &Router,
    founder: &Actor,
    tag: &str,
    others: &[&Actor],
) -> i64 {
    let planet = full_planet(db, founder).await;
    let input = json!({ "name": format!("Alliance {tag}"), "tag": tag, "planetId": planet });
    let alliance = ok(app, "POST", "/api/alliances", founder, Some(input)).await["id"]
        .as_i64()
        .unwrap();
    for other in others {
        let uri = format!("/api/alliances/{alliance}/applications");
        let application = ok(app, "POST", &uri, other, Some(json!({}))).await["id"].clone();
        let uri = format!("/api/alliance/applications/{application}/accept");
        ok(app, "POST", &uri, founder, None).await;
    }
    alliance
}

#[tokio::test]
async fn profile_art_keeps_layout_on_creation_and_leader_edits() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let founder = sign_in(&db, "Founder", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let planet = full_planet(&db, &founder).await;
    let create = |description: &str| {
        call(
            &app,
            "POST",
            "/api/alliances",
            &founder,
            Some(json!({"tag":"ART","name":"Stars","planetId":planet,"description":description})),
        )
    };
    let (status, rejection) = create("site[dot]xyz").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(rejection["code"], "unsafe_player_text");
    let art = "   /|\\  \n <--->  \n";
    let (status, created) = create(art).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let profile = format!("/api/alliances/{}", created["data"]["id"]);
    assert_eq!(
        ok(&app, "GET", &profile, &other, None).await["description"],
        art
    );
    let edit = |description: &str| {
        call(
            &app,
            "PUT",
            "/api/alliance",
            &founder,
            Some(json!({"description":description})),
        )
    };
    assert_eq!(
        edit("send me your password").await.0,
        StatusCode::BAD_REQUEST
    );
    let changed = "\n   +---+  \n   | * |  ";
    assert_eq!(edit(changed).await.0, StatusCode::OK);
    assert_eq!(
        ok(&app, "GET", &profile, &other, None).await["description"],
        changed
    );
}

#[tokio::test]
async fn members_without_the_right_get_403_and_leaving_ends_membership() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let founder = sign_in(&db, "Founder", "player").await;
    let member = sign_in(&db, "Member", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let outsider = sign_in(&db, "Outsider", "player").await;
    let alliance = found(&db, &app, &founder, "AAA", &[&member, &other]).await;

    let kick = format!("/api/alliance/members/{}/kick", other.id);
    let forbidden = StatusCode::FORBIDDEN;
    assert_eq!(status(&app, "POST", &kick, &member, None).await, forbidden);
    assert_eq!(
        status(&app, "POST", &kick, &outsider, None).await,
        StatusCode::NOT_FOUND
    );
    let rank = format!("/api/alliance/members/{}/rank", member.id);
    let leader = Some(json!({ "rank": "leader" }));
    for (method, uri, body) in [
        ("PUT", rank.as_str(), leader.clone()),
        ("PUT", "/api/alliance", Some(json!({ "description": "x" }))),
        ("GET", "/api/alliance/applications", None),
        ("GET", "/api/alliance/treasury", None),
        (
            "PUT",
            "/api/alliance/ranks/recruit",
            Some(json!({ "rights": ["kick_members"] })),
        ),
        (
            "POST",
            "/api/alliance/disband",
            Some(json!({ "tag": "AAA" })),
        ),
        (
            "POST",
            "/api/alliance/transfer",
            Some(json!({ "userId": other.id })),
        ),
    ] {
        assert_eq!(
            status(&app, method, uri, &member, body).await,
            forbidden,
            "{method} {uri}"
        );
    }
    ok(&app, "PUT", &rank, &founder, leader).await;
    ok(&app, "POST", &kick, &member, None).await;

    let own = ok(&app, "GET", "/api/alliance", &member, None).await;
    assert_eq!(own["id"], alliance);
    assert_eq!(
        (&own["tag"], &own["memberCount"]),
        (&json!("AAA"), &json!(2))
    );
    assert_eq!(own["myRank"], "leader");
    let roster = ok(&app, "GET", "/api/alliance/members", &member, None).await;
    assert_eq!(roster[0]["username"], "Founder");
    assert_eq!(roster[0]["role"], "founder");

    assert_eq!(
        status(&app, "POST", "/api/alliance/leave", &founder, None).await,
        StatusCode::CONFLICT
    );
    ok(&app, "POST", "/api/alliance/leave", &member, None).await;
    assert_eq!(
        status(&app, "GET", "/api/alliance", &member, None).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn treasury_over_http() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let founder = sign_in(&db, "Founder", "player").await;
    let member = sign_in(&db, "Member", "player").await;
    found(&db, &app, &founder, "AAA", &[&member]).await;
    let planet = full_planet(&db, &member).await;
    let ships = json!({ "large_cargo": 1 });
    let no_ships = json!({ "commandId": "one", "planetId": planet, "metal": 700 });
    let input = json!({ "commandId": "one", "planetId": planet, "metal": 700, "ships": ships });
    let deposit = "/api/alliance/treasury/deposit";
    let withdraw = "/api/alliance/treasury/withdraw";
    for wrong in [
        no_ships,
        json!({ "commandId": "x", "planetId": planet, "metal": 1, "ships": { "cruiser": 1 } }),
    ] {
        assert_eq!(
            status(&app, "POST", deposit, &member, Some(wrong)).await,
            StatusCode::BAD_REQUEST
        );
    }
    let first = ok(&app, "POST", deposit, &member, Some(input.clone())).await;
    let again = ok(&app, "POST", deposit, &member, Some(input.clone())).await;
    assert_eq!(first, again);
    assert_eq!(
        status(&app, "POST", withdraw, &member, Some(input)).await,
        StatusCode::FORBIDDEN
    );
    let view = ok(&app, "GET", "/api/alliance/treasury", &founder, None).await;
    assert_eq!((&view["metal"], &view["entries"]), (&json!(0), &json!([])));
    assert_eq!(view["place"]["position"], 16);
    assert_eq!(view["deliveries"][0]["username"], "Member");
    assert_eq!(view["deliveries"][0]["status"], "under_way");
    assert!(view["deliveries"][0].get("fleetId").is_none());
    db.client()
        .await
        .execute("UPDATE fleets SET phase_due_at = departed_at", &[])
        .await
        .unwrap();
    // Launch times are whole seconds, rounded, so up to half a second ahead.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let tick = db
        .database()
        .process_due_fleet_missions("test", 10, 30)
        .await
        .unwrap();
    assert_eq!((tick.arrivals, tick.errors), (1, Vec::new()));
    let view = ok(&app, "GET", "/api/alliance/treasury", &founder, None).await;
    assert_eq!(view["metal"], 700);
    assert_eq!(view["deliveries"], json!([]));
    assert_eq!(view["entries"][0]["username"], "Member");
    assert_eq!(view["entries"][0]["after"]["metal"], 700);
    let planet = full_planet(&db, &founder).await;
    let too_much = json!({ "commandId": "two", "planetId": planet, "metal": 701,
        "ships": ships });
    assert_eq!(
        status(&app, "POST", withdraw, &founder, Some(too_much)).await,
        StatusCode::CONFLICT
    );
    let negative = json!({ "commandId": "three", "planetId": planet, "metal": -1,
        "ships": ships });
    assert_eq!(
        status(&app, "POST", withdraw, &founder, Some(negative)).await,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn alliance_operations_are_private_by_side_and_sharing_ends_on_departure() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let officer = sign_in(&db, "Officer", "player").await;
    let spy = sign_in(&db, "Scout", "player").await;
    let ally = sign_in(&db, "Wing", "player").await;
    let rival = sign_in(&db, "Rival", "player").await;
    let ours = found(&db, &app, &officer, "AAA", &[&spy, &ally]).await;
    let theirs = found(&db, &app, &rival, "BBB", &[]).await;
    let war = ok(
        &app,
        "POST",
        "/api/alliance/diplomacy/wars",
        &officer,
        Some(json!({"allianceId":theirs})),
    )
    .await["id"]
        .clone();
    let ops = "/api/alliance/operations";
    let profile = format!("/api/alliances/{ours}");
    let orders = json!({"action":"orders","allianceId":ours,"warId":war,"orders":"Guard the moons","previous":""});
    assert_eq!(
        status(&app, "POST", ops, &spy, Some(orders.clone())).await,
        StatusCode::FORBIDDEN
    );
    ok(&app, "POST", ops, &officer, Some(orders.clone())).await;
    assert_eq!(
        status(&app, "POST", ops, &officer, Some(orders)).await,
        StatusCode::CONFLICT
    );
    let board = ok(&app, "GET", ops, &ally, None).await;
    assert_eq!(board["fronts"][0]["orders"], "Guard the moons");
    assert_eq!(board["fronts"][0]["enemies"][0]["id"], rival.id);
    assert_eq!(
        ok(&app, "GET", ops, &rival, None).await["fronts"][0]["orders"],
        ""
    );
    assert!(ok(&app, "GET", &profile, &rival, None)
        .await
        .get("publicRelations")
        .is_none());
    let publish = json!({"action":"publish","allianceId":ours,"enabled":true});
    assert_eq!(
        status(&app, "POST", ops, &spy, Some(publish.clone())).await,
        StatusCode::FORBIDDEN
    );
    ok(&app, "POST", ops, &officer, Some(publish)).await;
    let published = ok(&app, "GET", &profile, &rival, None).await;
    assert_eq!(published["publicRelations"][0]["kind"], "war");
    assert!(!published.to_string().contains("Guard the moons"));

    let sql = db.client().await;
    let report:i32=sql.query_one(
       "INSERT INTO espionage_reports(universe_id,spy_id,target_owner_id,target_kind,target_galaxy,target_system,target_position,detail_level,probes_sent,counter_espionage_chance,resources)
        VALUES(1,$1,$2,'planet',1,2,3,'resources',1,0,'{\"metal\":127}') RETURNING id",
       &[&spy.id,&rival.id]).await.unwrap().get(0);
    let path = format!("/api/reports/espionage/{report}");
    let share = |enabled: bool| {
        Some(json!({"action":"share","reportId":report,"allianceId":ours,"enabled":enabled}))
    };
    assert_eq!(
        status(&app, "GET", &path, &ally, None).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(&app, "POST", ops, &officer, share(true)).await,
        StatusCode::NOT_FOUND
    );
    ok(&app, "POST", ops, &spy, share(true)).await;
    assert_eq!(
        ok(&app, "GET", ops, &ally, None).await["reports"][0]["reportId"],
        report
    );
    let intel = ok(&app, "GET", &path, &ally, None).await;
    assert_eq!(intel["resources"]["metal"], 127);
    assert_eq!(intel["allianceShare"]["mine"], false);
    assert!(intel["ships"].is_null());
    assert_eq!(
        status(&app, "GET", &path, &rival, None).await,
        StatusCode::NOT_FOUND
    );
    ok(&app, "POST", ops, &spy, share(false)).await;
    assert_eq!(
        status(&app, "GET", &path, &ally, None).await,
        StatusCode::NOT_FOUND
    );
    ok(&app, "POST", ops, &spy, share(true)).await;
    ok(&app, "POST", "/api/alliance/leave", &ally, None).await;
    assert_eq!(
        status(&app, "GET", &path, &ally, None).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(&app, "GET", ops, &ally, None).await,
        StatusCode::NOT_FOUND
    );
    ok(&app, "POST", "/api/alliance/leave", &spy, None).await;
    assert_eq!(
        status(&app, "GET", &path, &officer, None).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        ok(&app, "GET", ops, &officer, None).await["reports"],
        json!([])
    );
    assert_eq!(
        ok(&app, "GET", &path, &spy, None).await["resources"]["metal"],
        127
    );
}

#[tokio::test]
async fn directory_diplomacy_and_logo() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let one = sign_in(&db, "One", "player").await;
    let two = sign_in(&db, "Two", "player").await;
    let first = found(&db, &app, &one, "AAA", &[]).await;
    let second = found(&db, &app, &two, "BBB", &[]).await;
    let list = ok(&app, "GET", "/api/alliances?search=bbb", &one, None).await;
    assert_eq!(
        (&list["total"], &list["alliances"][0]["id"]),
        (&json!(1), &json!(second))
    );

    let pact = Some(json!({ "allianceId": second }));
    let proposal = ok(&app, "POST", "/api/alliance/diplomacy/pacts", &one, pact).await;
    let accept = format!(
        "/api/alliance/diplomacy/proposals/{}/accept",
        proposal["id"]
    );
    assert_eq!(
        status(&app, "POST", &accept, &one, None).await,
        StatusCode::NOT_FOUND
    );
    ok(&app, "POST", &accept, &two, None).await;
    let view = ok(&app, "GET", "/api/alliance/diplomacy", &one, None).await;
    assert_eq!(
        view["relations"],
        json!([{ "allyTag": "BBB", "relation": "pact" }])
    );

    let logo = format!("/api/alliances/{first}/logo");
    assert_eq!(
        status(&app, "GET", &logo, &one, None).await,
        StatusCode::NOT_FOUND
    );
    for (picture, expected) in [
        (PIXEL.to_vec(), StatusCode::OK),
        (b"<svg onload=alert(1)>".to_vec(), StatusCode::BAD_REQUEST),
    ] {
        let request = Request::put("/api/alliance/logo")
            .header(header::AUTHORIZATION, format!("Bearer {}", one.token))
            .body(Body::from(picture))
            .unwrap();
        let answer = app.clone().oneshot(request).await.unwrap();
        assert_eq!(answer.status(), expected);
    }
    // As an <img> asks for it: without a token.
    let request = Request::get(&logo).body(Body::empty()).unwrap();
    let answer = app.clone().oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(answer.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(to_bytes(answer.into_body()).await.unwrap()[..], PIXEL[..]);
}

/// One transparent pixel.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x02, 0x00,
    0x00, 0x05, 0x00, 0x01, 0x7a, 0x5e, 0xab, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

#[tokio::test]
async fn a_database_error_is_a_503() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    db.client()
        .await
        .batch_execute("ALTER TABLE alliances RENAME TO alliances_gone")
        .await
        .unwrap();
    let (status, body) = call(&app, "GET", "/api/alliances", &player, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "Alliances are unavailable");
}
