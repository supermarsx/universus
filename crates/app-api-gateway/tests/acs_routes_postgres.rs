//! A joint attack, joint defence and the depot over HTTP, and the recall of a
//! participant by staff. The scheduler's part is one call of the same
//! repository method.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use platform_db::{StaffActor, StaffChange, StaffRequest};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;
use tower::ServiceExt;

struct Scene {
    db: TestDatabase,
    client: Client,
    app: axum::Router,
    /// Leader, wingman, target, guard and stranger, at positions 5 to 9.
    players: Vec<Actor>,
    planets: Vec<i32>,
}

const LEADER: usize = 0;
const WINGMAN: usize = 1;
const TARGET: usize = 2;
const GUARD: usize = 3;
const STRANGER: usize = 4;

#[tokio::test]
async fn settings_follow_the_signed_in_universe_and_inherit_removed_overrides() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let actor = sign_in(&db, "commander", "player").await;
    let read = || call(&app, "GET", "/api/acs/settings", &actor, None);
    let (status, defaults) = read().await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(defaults["data"]["acsAttackEnabled"], true);
    assert_eq!(defaults["data"]["acsMaxInvitations"], 32);
    client.execute(
        r#"UPDATE universes SET game_settings = game_settings ||
            '{"fleet.acs_enabled":false,"fleet.acs_max_hold_seconds":7200,"fleet.acs_max_holding_fleets":3}'::jsonb
            WHERE id=(SELECT universe_id FROM users WHERE id=$1)"#, &[&actor.id],
    ).await.unwrap();
    let (_, scoped) = read().await;
    for key in ["acsAttackEnabled", "acsDefendEnabled", "acsPactsEnabled"] {
        assert_eq!(scoped["data"][key], false);
    }
    assert_eq!(scoped["data"]["acsMaxHoldSeconds"], 7200);
    assert_eq!(scoped["data"]["acsMaxHoldingFleets"], 3);
    client
        .execute(
            "UPDATE universes SET game_settings = game_settings - 'fleet.acs_enabled'
         WHERE id=(SELECT universe_id FROM users WHERE id=$1)",
            &[&actor.id],
        )
        .await
        .unwrap();
    let (_, inherited) = read().await;
    assert_eq!(inherited["data"]["acsAttackEnabled"], true);
    assert_eq!(inherited["data"]["acsMaxHoldingFleets"], 3);
}

impl Scene {
    async fn create() -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let app = router(&db);
        let (mut players, mut planets) = (Vec::new(), Vec::new());
        for (place, name) in ["leader", "wingman", "target", "guard", "stranger"]
            .into_iter()
            .enumerate()
        {
            let player = sign_in(&db, name, "player").await;
            let position = i32::try_from(place).unwrap() + 5;
            planets.push(
                client
                    .query_one(
                        "UPDATE planets SET galaxy = 3, system = 77, position = $2,
                             metal = 1000000, crystal = 1000000, deuterium = 1000000,
                             metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                             cruiser = 50, large_cargo = 10, alliance_depot = 1,
                             last_resource_update = clock_timestamp()
                         WHERE user_id = $1 RETURNING id",
                        &[&player.id, &position],
                    )
                    .await
                    .unwrap()
                    .get("id"),
            );
            players.push(player);
        }
        client
            .batch_execute(&format!(
                "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
                 UPDATE research SET computer_technology = 20;
                 UPDATE config_parameters SET current_value = 'false'
                 WHERE parameter_key = 'combat.noob_protection_enabled';
                 UPDATE planets SET cruiser = 0, large_cargo = 0 WHERE id = {target_planet};
                 INSERT INTO alliances (id, name, tag, founder_id) VALUES
                    (1, 'Raiders', 'RAID', {leader}), (2, 'Settlers', 'SETT', {target});
                 INSERT INTO alliance_members (alliance_id, user_id) VALUES
                    (1, {leader}), (1, {wingman}), (2, {target}), (2, {guard})
                 ON CONFLICT DO NOTHING;
                 UPDATE users SET alliance_id = member.alliance_id
                 FROM alliance_members AS member WHERE member.user_id = users.id;",
                target_planet = planets[TARGET],
                leader = players[LEADER].id,
                wingman = players[WINGMAN].id,
                target = players[TARGET].id,
                guard = players[GUARD].id,
            ))
            .await
            .unwrap();
        Self {
            db,
            client,
            app,
            players,
            planets,
        }
    }

    async fn get(&self, who: usize, path: &str) -> (StatusCode, Value) {
        call(&self.app, "GET", path, &self.players[who], None).await
    }

    async fn post(&self, who: usize, path: &str, body: Value) -> (StatusCode, Value) {
        call(&self.app, "POST", path, &self.players[who], Some(body)).await
    }

    fn fleet_order(&self, who: usize, command: &str) -> Value {
        json!({
            "commandId": command,
            "originPlanetId": self.planets[who].to_string(),
            "ships": [{"shipType": "cruiser", "count": 40},
                      {"shipType": "large_cargo", "count": 5}]
        })
    }

    async fn send(&self, who: usize, mission: &str, hold_seconds: i64) -> String {
        let mut order = self.fleet_order(who, mission);
        order["mission"] = json!(mission);
        order["targetKind"] = json!("planet");
        order["targetGalaxy"] = json!(3);
        order["targetSystem"] = json!(77);
        order["targetPosition"] = json!(7);
        order["holdSeconds"] = json!(hold_seconds);
        let (status, body) = self.post(who, "/api/fleet/send", order).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["data"]["fleet"]["fleetId"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Fleets on their way arrive.
    async fn arrive(&self) {
        self.client
            .batch_execute("UPDATE fleets SET phase_due_at = departed_at WHERE status = 'outbound'")
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let tick = self
            .db
            .database()
            .process_due_fleet_missions("acs-routes", 10, 30)
            .await
            .unwrap();
        assert_eq!(tick.failed, 0, "{tick:?}");
    }

    /// The leader's group with an invitation for the wingman.
    async fn group(&self) -> String {
        let fleet = self.send(LEADER, "attack", 0).await;
        let (status, body) = self
            .post(LEADER, "/api/acs", json!({ "fleetId": fleet }))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let path = format!("/api/acs/{}", body["data"]["groupId"]);
        let (status, body) = self
            .post(
                LEADER,
                &format!("{path}/invitations"),
                json!({"username": "wingman"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["invitations"][0]["status"], "open");
        path
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_joint_attack_goes_over_http_from_the_invitation_to_the_report() {
    let scene = Scene::create().await;
    let path = scene.group().await;
    let join = format!("{path}/join");

    // Nobody else sees the group or joins it.
    for who in [TARGET, GUARD, STRANGER] {
        assert_eq!(scene.get(who, &path).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            scene.get(who, "/api/acs").await.1["data"],
            json!([]),
            "{who}"
        );
        let order = scene.fleet_order(who, "intruder");
        assert_eq!(scene.post(who, &join, order).await.0, StatusCode::NOT_FOUND);
    }
    let (_, listed) = scene.get(WINGMAN, "/api/acs").await;
    let seen = &listed["data"][0];
    assert_eq!(seen["role"], "invited");
    assert_eq!(seen["members"][0]["username"], "leader");
    assert!(seen["members"][0]["ownFleetId"].is_null());
    assert!(seen.get("invitations").is_none());
    assert!(!seen.to_string().contains("cruiser"));

    // The order cannot name another mission or target.
    let mut other = scene.fleet_order(WINGMAN, "other");
    other["targetPosition"] = json!(9);
    let request = Request::post(&join)
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", scene.players[WINGMAN].token),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(other.to_string()))
        .unwrap();
    assert_eq!(
        scene.app.clone().oneshot(request).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );

    let order = scene.fleet_order(WINGMAN, "join");
    let (status, preview) = scene
        .post(WINGMAN, &format!("{path}/preview"), order.clone())
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(preview["data"]["latestDepartureAt"].is_number());
    let (status, joined) = scene.post(WINGMAN, &join, order.clone()).await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    let (status, again) = scene.post(WINGMAN, &join, order).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["data"]["idempotentReplay"], true);
    let (_, group) = scene.get(WINGMAN, &path).await;
    assert_eq!(group["data"]["role"], "member");
    assert_eq!(group["data"]["members"].as_array().unwrap().len(), 2);

    // The target sees one attack from two places, and nothing about the ships.
    let (status, coming) = scene.get(TARGET, "/api/fleet/incoming").await;
    assert_eq!(status, StatusCode::OK, "{coming}");
    let attacks = &coming["data"]["attacks"];
    assert_eq!(
        *attacks,
        json!([{
            "arrivesAt": group["data"]["arrivesAt"],
            "target": {"kind": "planet", "galaxy": 3, "system": 77, "position": 7},
            "ownTarget": true,
            "fleets": [
                {"fleetId": attacks[0]["fleets"][0]["fleetId"],
                 "origin": {"kind": "planet", "galaxy": 3, "system": 77, "position": 5}},
                {"fleetId": joined["data"]["fleet"]["fleetId"],
                 "origin": {"kind": "planet", "galaxy": 3, "system": 77, "position": 6}}
            ]
        }])
    );
    for who in [LEADER, WINGMAN, GUARD, STRANGER] {
        let (status, coming) = scene.get(who, "/api/fleet/incoming").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(coming["data"]["attacks"], json!([]));
    }

    scene.arrive().await;
    let mut reports = Vec::new();
    for (who, role) in [
        (LEADER, "attacker"),
        (WINGMAN, "attacker"),
        (TARGET, "defender"),
    ] {
        let (_, list) = scene.get(who, "/api/reports/combat").await;
        assert_eq!(list["data"].as_array().unwrap().len(), 1);
        assert_eq!(list["data"][0]["role"], role);
        let report = format!("/api/reports/combat/{}", list["data"][0]["reportId"]);
        let (status, body) = scene.get(who, &report).await;
        assert_eq!(status, StatusCode::OK);
        let parts = body["data"]["participants"].as_array().unwrap();
        assert_eq!(parts.len(), 3);
        for part in parts {
            let own = part["playerId"] == scene.players[who].id && role == "attacker";
            assert_eq!(part.get("ownLoot").is_some(), own, "{part}");
        }
        assert!(!body.to_string().contains("cargoCapacity"));
        reports.push(report);
    }
    reports.dedup();
    assert_eq!(reports.len(), 1, "one report for all");
    for who in [GUARD, STRANGER] {
        assert_eq!(scene.get(who, &reports[0]).await.0, StatusCode::NOT_FOUND);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invitation_can_be_declined_and_needs_a_verified_address() {
    let scene = Scene::create().await;
    let path = scene.group().await;
    let verified = |yes: bool| {
        let sql = format!(
            "UPDATE users SET email_verified = {yes} WHERE id = {}",
            scene.players[WINGMAN].id
        );
        let client = &scene.client;
        async move { client.batch_execute(&sql).await.unwrap() }
    };
    verified(false).await;
    let order = scene.fleet_order(WINGMAN, "join");
    let (status, body) = scene.post(WINGMAN, &format!("{path}/join"), order).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.to_string().contains("email_unverified"), "{body}");
    verified(true).await;

    let decline = format!("{path}/decline");
    assert_eq!(
        scene.post(STRANGER, &decline, json!({})).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        scene.post(WINGMAN, &decline, json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(scene.get(WINGMAN, &path).await.0, StatusCode::NOT_FOUND);
    let order = scene.fleet_order(WINGMAN, "late");
    assert_eq!(
        scene.post(WINGMAN, &format!("{path}/join"), order).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_supplies_a_guest_and_staff_recalls_participants() {
    let scene = Scene::create().await;
    let guest = scene.send(GUARD, "acs_defend", 7_200).await;
    scene.arrive().await;
    let depot = format!("/api/depot/{}", scene.planets[TARGET]);
    for who in [GUARD, STRANGER] {
        assert_eq!(scene.get(who, &depot).await.0, StatusCode::NOT_FOUND);
    }
    let (status, view) = scene.get(TARGET, &depot).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["data"]["available"], 10_000);
    assert_eq!(view["data"]["fleets"][0]["username"], "guard");
    assert!(!view.to_string().contains("cruiser"));
    let order = json!({"commandId": "supply", "fleetId": guest, "holdSeconds": 3_600});
    let supply = format!("{depot}/supply");
    let (status, given) = scene.post(TARGET, &supply, order.clone()).await;
    assert_eq!(status, StatusCode::OK, "{given}");
    assert_eq!(given["data"]["idempotentReplay"], false);
    let (_, given) = scene.post(TARGET, &supply, order).await;
    assert_eq!(given["data"]["idempotentReplay"], true);

    // Staff recalls the holding fleet and one of a joint attack. The other goes on.
    let path = scene.group().await;
    let (status, joined) = scene
        .post(
            WINGMAN,
            &format!("{path}/join"),
            scene.fleet_order(WINGMAN, "join"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    let second = joined["data"]["fleet"]["fleetId"].as_str().unwrap();
    let boss = sign_in(&scene.db, "boss", "superadmin").await;
    let session: String = scene
        .client
        .query_one(
            "SELECT session_id::TEXT FROM auth_sessions WHERE user_id = $1
             ORDER BY created_at DESC LIMIT 1",
            &[&boss.id],
        )
        .await
        .unwrap()
        .get(0);
    let staff = StaffActor::session(boss.id, &session, None);
    let audited = "SELECT COUNT(*) FROM staff_audit_log";
    let before: i64 = scene.client.query_one(audited, &[]).await.unwrap().get(0);
    for fleet in [guest.as_str(), second] {
        scene
            .db
            .database()
            .staff_change(
                &staff,
                &StaffRequest {
                    command_id: format!("recall-{fleet}-x"),
                    reason: Some("A test".to_string()),
                    change: StaffChange::RecallFleet {
                        fleet_id: fleet.parse().unwrap(),
                    },
                },
            )
            .await
            .unwrap();
        let status: String = scene
            .client
            .query_one(
                "SELECT status FROM fleets WHERE id = $1::TEXT::INTEGER",
                &[&fleet],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(status, "returning");
    }
    let after: i64 = scene.client.query_one(audited, &[]).await.unwrap().get(0);
    assert_eq!(after - before, 2, "one audit row per recall");
    scene.arrive().await;
    let fought: i64 = scene
        .client
        .query_one("SELECT COUNT(*) FROM combat_report_participants", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(fought, 2, "the leader and the garrison");
}
