//! Generated from the list of tools: whatever a tool answers, the route behind
//! it answers the same person the same (MCP-002). For the tools that change
//! something, see `writes_postgres.rs` and `approvals_postgres.rs`.

mod support;

use std::collections::BTreeMap;

use axum::http::StatusCode;
use axum::Router;
use platform_mcp::{mark_untrusted, tools_of, Tool, Wire};
use platform_policy::Server;
use platform_testkit::TestDatabase;
use serde_json::{json, Map, Value};
use support::signed_in::{call, router, sign_in, Actor};
use support::{
    call_tool, connect, everything, is_refused, names, player_token, set_policy, staff_token,
    Client, Servers,
};

async fn ok(app: &Router, method: &str, uri: &str, actor: &Actor, body: Option<Value>) -> Value {
    let (status, body) = call(app, method, uri, actor, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
    body["data"].clone()
}

/// Something behind every tool, all of it Anna's. Returns the arguments.
async fn seed(
    db: &TestDatabase,
    app: &Router,
    anna: &Actor,
    ben: &Actor,
    cyn: &Actor,
) -> BTreeMap<&'static str, i64> {
    let client = db.client().await;
    let one = |statement: &'static str| {
        let client = &client;
        let (anna, ben) = (anna.id, ben.id);
        async move {
            i64::from(
                client
                    .query_one(statement, &[&anna, &ben])
                    .await
                    .expect(statement)
                    .get::<_, i32>(0),
            )
        }
    };
    client
        .batch_execute(
            "UPDATE planets SET galaxy = 3, system = 77, position = 4 + user_id % 10,
                 metal = 1000000, crystal = 1000000, deuterium = 1000000, metal_mine = 0,
                 crystal_mine = 0, deuterium_synthesizer = 0, large_cargo = 20, small_cargo = 20,
                 space_dock = 1, alliance_depot = 1, missile_silo = 5,
                 interplanetary_missile = 5, cruiser = 50, robotics_factory = 2, shipyard = 12;
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 20, impulse_drive = 5, combustion_drive = 6;
             UPDATE config_parameters SET current_value = 'false'
             WHERE parameter_key = 'combat.noob_protection_enabled';
             INSERT INTO ladders (code, name, description, universe_id, start_time, end_time)
             VALUES ('s', 'Spring', '', 1, now() AT TIME ZONE 'UTC' - INTERVAL '1 day',
                     now() AT TIME ZONE 'UTC' + INTERVAL '1 day');
             INSERT INTO space_dock_wrecks (planet_id, user_id, ships, expires_at)
             SELECT id, user_id, '{\"light_fighter\": 4}', now() + INTERVAL '1 hour' FROM planets;
             INSERT INTO moons (universe_id, planet_id, user_id, name, diameter, total_fields,
                                used_fields, metal)
             SELECT universe_id, id, user_id, 'Secret moon', 5000, 20, 0, 77 FROM planets;",
        )
        .await
        .unwrap();
    let mut ids = BTreeMap::new();
    ids.insert(
        "planetId",
        one("SELECT id FROM planets WHERE user_id = $1 AND $2 > 0").await,
    );
    ids.insert(
        "moonId",
        one("SELECT id FROM moons WHERE user_id = $1 AND $2 > 0").await,
    );
    let planet = ids["planetId"];
    // Cyn's place: fleets and missiles of Anna can fly there.
    let position = i64::from(4 + cyn.id % 10);
    ids.extend([("galaxy", 3), ("system", 77), ("position", position)]);
    ids.insert(
        "seasonId",
        one("SELECT id FROM ladders WHERE $1 > 0 AND $2 > 0").await,
    );

    ids.insert(
        "combat",
        one(
            "INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                 planet_system, planet_position, rounds, winner, attacker_losses, defender_losses)
             VALUES (1, $1, $2, 1, 2, 3, '[]', 'attacker', '{}', '{}') RETURNING id",
        )
        .await,
    );
    ids.insert(
        "espionage",
        one(
            "INSERT INTO espionage_reports (universe_id, spy_id, target_owner_id, target_kind,
                 target_galaxy, target_system, target_position, detail_level, probes_sent,
                 counter_espionage_chance, resources)
             VALUES (1, $1, $2, 'planet', 4, 5, 6, 'resources', 1, 0, '{\"metal\": 987654}')
             RETURNING id",
        )
        .await,
    );
    ids.insert(
        "missile",
        one(
            "INSERT INTO missile_attacks (universe_id, attacker_id, defender_id, command_id,
                 request_fingerprint, origin_galaxy, origin_system, origin_position,
                 target_galaxy, target_system, target_position, missiles, duration_seconds,
                 launched_at, arrives_at, status, outcome, intercepted, destroyed, resolved_at)
             VALUES (1, $1, $2, 'm', decode(repeat('01', 32), 'hex'), 3, 77, 5, 3, 77, 6, 4, 60,
                 now() - interval '1 hour', now() - interval '59 minutes', 'resolved', 'hit', 1,
                 '{}', now() - interval '59 minutes')
             RETURNING id",
        )
        .await,
    );
    let letter = json!({"commandId": "l", "to": "Anna", "subject": "Hello", "body": "A secret"});
    ok(app, "POST", "/api/messages/send", ben, Some(letter)).await;
    ids.insert(
        "messageId",
        one("SELECT id FROM messages WHERE to_user_id = $1 AND from_user_id = $2").await,
    );
    // Reading it changes it, once.
    ok(
        app,
        "GET",
        &format!("/api/messages/{}", ids["messageId"]),
        anna,
        None,
    )
    .await;

    let order = json!({
        "commandId": "t", "mission": "transport", "originPlanetId": planet.to_string(),
        "targetKind": "planet", "targetGalaxy": 3, "targetSystem": 77,
        "targetPosition": 4 + ben.id % 10,
        "ships": [{"shipType": "smallCargo", "count": 2}]
    });
    ok(app, "POST", "/api/fleet/send", anna, Some(order)).await;
    ids.insert(
        "fleetId",
        one("SELECT id FROM fleets WHERE user_id = $1 AND $2 > 0").await,
    );

    let input = json!({"name": "Alliance", "tag": "AAA", "planetId": planet});
    let alliance = ok(app, "POST", "/api/alliances", anna, Some(input)).await;
    ids.insert("allianceId", alliance["id"].as_i64().unwrap());
    let apply = format!("/api/alliances/{}/applications", ids["allianceId"]);
    // Only allies attack together. The application of Cyn stays open.
    ok(app, "POST", &apply, ben, Some(json!({}))).await;
    let application = one("SELECT id FROM alliance_applications WHERE user_id = $2 AND $1 > 0");
    let accept = format!("/api/alliance/applications/{}/accept", application.await);
    ok(app, "POST", &accept, anna, Some(json!({}))).await;
    ok(app, "POST", &apply, cyn, Some(json!({}))).await;

    // Slow, so that Ben can still join after all tools were tried as Anna: a
    // fleet may delay the others only by a share of the time that is left.
    let attack = json!({
        "commandId": "a", "mission": "attack", "originPlanetId": planet.to_string(),
        "speedPercent": 10,
        "targetKind": "planet", "targetGalaxy": 3, "targetSystem": 77, "targetPosition": position,
        "ships": [{"shipType": "cruiser", "count": 5}]
    });
    let attack = ok(app, "POST", "/api/fleet/send", anna, Some(attack)).await;
    let fleet = json!({"fleetId": attack["fleet"]["fleetId"]});
    let group = ok(app, "POST", "/api/acs", anna, Some(fleet)).await;
    ids.insert("groupId", group["groupId"].as_i64().unwrap());
    let invite = format!("/api/acs/{}/invitations", ids["groupId"]);
    ok(app, "POST", &invite, anna, Some(json!({"username": "Ben"}))).await;
    ids.insert(
        "bensPlanet",
        one("SELECT id FROM planets WHERE user_id = $2 AND $1 > 0").await,
    );

    let offer = json!({
        "commandId": "o", "planetId": planet,
        "offered": {"resource": "metal", "amount": 3000},
        "wanted": {"resource": "crystal", "amount": 2000}, "ships": {"large_cargo": 1}
    });
    let listing = ok(app, "POST", "/api/marketplace/listings", anna, Some(offer)).await;
    ids.insert("listingId", listing["listing"]["id"].as_i64().unwrap());
    ids
}

/// Arguments that are no ids.
fn other_example(name: &str) -> Option<Value> {
    Some(match name {
        "buildingType" => json!("metal_mine"),
        "unitType" => json!("small_cargo"),
        "quantity" | "missiles" | "deathstars" => json!(2),
        "mission" => json!("transport"),
        "target" => json!("planet"),
        "ships" => json!({"small_cargo": 1}),
        "offeredResource" => json!("metal"),
        "wantedResource" => json!("crystal"),
        "offeredAmount" => json!(3_000),
        "wantedAmount" => json!(2_000),
        _ => return None,
    })
}

fn arguments(tool: &Tool, ids: &BTreeMap<&'static str, i64>) -> Map<String, Value> {
    tool.params
        .iter()
        .filter(|param| param.required)
        .map(|param| {
            let key = match (param.name, tool.name) {
                ("reportId", "get_combat_report") => "combat",
                ("reportId", "get_espionage_report") => "espionage",
                ("reportId", "get_missile_report") => "missile",
                (name, _) => name,
            };
            let example = ids
                .get(key)
                .map(|id| json!(id))
                .or_else(|| other_example(key));
            let example =
                example.unwrap_or_else(|| panic!("no example for {key} of {}", tool.name));
            (param.name.to_string(), example)
        })
        .collect()
}

/// Data and status of a route as the tool would hand them on.
async fn by_route(app: &Router, actor: &Actor, wire: &Wire) -> (u16, Value) {
    let (status, mut body) = call(app, wire.method, &wire.target, actor, wire.body.clone()).await;
    let status = status.as_u16();
    let data = if status == 200 {
        match body.get_mut("data") {
            Some(data) => data.take(),
            None => body,
        }
    } else {
        json!({"httpStatus": status, "answer": body})
    };
    (status, mark_untrusted(data))
}

async fn by_tool(client: &Client, name: &str, arguments: &Map<String, Value>) -> (bool, Value) {
    let result = call_tool(client, name, Value::Object(arguments.clone()))
        .await
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    (
        result.is_error == Some(true),
        result.structured_content.unwrap()["data"].clone(),
    )
}

/// Compares both ways. Clocks run on meanwhile, so the tool has to agree with
/// the route just before or just after it, in one of a few attempts.
async fn compare(
    app: &Router,
    actor: &Actor,
    client: &Client,
    tool: &Tool,
    given: &Map<String, Value>,
) -> u16 {
    let target = tool.request(given, i64::from(actor.id)).unwrap();
    let mut last = (Value::Null, Value::Null);
    for _ in 0..5 {
        let before = by_route(app, actor, &target).await;
        let (failed, data) = by_tool(client, tool.name, given).await;
        let after = by_route(app, actor, &target).await;
        assert_eq!(before.0, after.0, "{target:?}");
        assert_eq!(failed, before.0 != 200, "{}: {data}", tool.name);
        if data == before.1 || data == after.1 {
            return before.0;
        }
        last = (data, after.1);
    }
    panic!(
        "{} differs from {target:?}:\n{}\n{}",
        tool.name, last.0, last.1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_player_tool_answers_as_its_route() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    // A stranger, and one whose rights on the staff side must not matter here.
    let cyn = sign_in(&db, "Cyn", "player").await;
    let boss = sign_in(&db, "Boss", "superadmin").await;
    let ids = seed(&db, &app, &anna, &ben, &cyn).await;
    set_policy(&db, &everything()).await;
    let servers = Servers::of(&db).await;

    let reading = || tools_of(Server::Player).filter(|tool| !tool.writes);
    let mut private = 0;
    for actor in [&anna, &ben, &cyn, &boss] {
        let secret = player_token(&db.database(), actor.id, 1).await;
        let client = connect(&servers.player, &secret).await;
        let offered = names(&client).await;
        assert_eq!(offered.len(), tools_of(Server::Player).count());
        for tool in reading() {
            let mut given = arguments(tool, &ids);
            // Nobody joins their own attack or accepts their own offer.
            let for_ben = ["get_joint_attack_preview", "get_market_acceptance_quote"];
            let owner = if for_ben.contains(&tool.name) {
                given.insert("planetId".to_string(), json!(ids["bensPlanet"]));
                &ben
            } else {
                &anna
            };
            let status = compare(&app, actor, &client, tool, &given).await;
            if actor.id == owner.id {
                assert_eq!(status, 200, "{} has nothing to compare", tool.name);
            } else if status != 200 {
                let own_offer = tool.name == for_ben[1] && actor.id == anna.id;
                let expected: &[u16] = if own_offer { &[409] } else { &[403, 404] };
                assert!(expected.contains(&status), "{}: {status}", tool.name);
                private += 1;
            }
            // Filters reach the route under the right name: it refuses others.
            if actor.id == anna.id {
                compare_filters(&app, actor, &client, tool, &given).await;
            }
        }
        client.cancel().await.unwrap();
    }
    assert!(private > 20, "only {private} answers were refused");
}

/// Each optional argument by itself, at both of its ends.
async fn compare_filters(
    app: &Router,
    actor: &Actor,
    client: &Client,
    tool: &Tool,
    given: &Map<String, Value>,
) {
    use platform_mcp::Kind;
    for param in tool.params.iter().filter(|param| !param.required) {
        let values = match param.kind {
            Kind::Number { min, max } => vec![json!(min), json!(max)],
            // A number or one word.
            Kind::Text { .. } if param.name == "page" => vec![json!("1"), json!("own")],
            Kind::Text { max } => vec![json!("a"), json!("x".repeat(max))],
            Kind::Choice(words) => words.iter().map(|word| json!(word)).collect(),
            Kind::Flag => vec![json!(true), json!(false)],
            Kind::NumberOrNull { .. } | Kind::Units { .. } => {
                unreachable!("no filter of {} has such a value", tool.name)
            }
        };
        for value in values {
            let mut given = given.clone();
            given.insert(param.name.to_string(), value.clone());
            let status = compare(app, actor, client, tool, &given).await;
            // What the schema of the tool allows, the route understands.
            // An id may belong to nobody, and universes differ in size.
            let expected = match param.name {
                "galaxy" | "system" => 400,
                name if name.ends_with("Id") && tool.method == "GET" => 404,
                // A fleet or an offer can be impossible in many ways.
                _ if tool.method == "POST" => status,
                _ => 200,
            };
            assert!(
                status == 200 || status == expected,
                "{} {}={value}: {status}",
                tool.name,
                param.name
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_staff_tool_asks_for_the_right_of_its_route() {
    // The table that the guard of the admin API goes by.
    use app_admin_api::auth::AdminPolicy;
    let table = app_admin_api::route_policies();
    for tool in tools_of(Server::Staff) {
        let entry = table
            .iter()
            .find(|entry| entry.method == tool.method && entry.path == tool.route)
            .unwrap_or_else(|| panic!("{} has no route", tool.name));
        let AdminPolicy::Permission {
            permission,
            step_up,
            ..
        } = entry.policy
        else {
            panic!("{} leads to a route without a permission", tool.name);
        };
        assert_eq!(Some(permission), tool.permission, "{}", tool.name);
        // What the route wants a proof for never happens without a second person.
        assert!(!step_up || tool.approval, "{}", tool.name);
    }

    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = app_admin_api::build_router(app_admin_api::state::AppState::new(db.database()));
    let subject = sign_in(&db, "Subject", "player").await;
    let case: i64 = client
        .query_one(
            "INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
             VALUES (1, 'player_name', $1::INTEGER, $1) RETURNING id",
            &[&subject.id],
        )
        .await
        .unwrap()
        .get(0);
    let bot: i32 = client
        .query_one(
            "WITH account AS (
                INSERT INTO users (username, email, password_hash, universe_id, is_bot)
                VALUES ('Vega [BOT]', 'vega@bots.invalid', '!', 1, TRUE) RETURNING id)
             INSERT INTO bots (user_id, personality, difficulty, seed, active_from_hour,
                               active_hours, actions_per_hour, created_by)
             SELECT id, 'miner', 5, 1, 0, 24, 6, $1 FROM account RETURNING user_id",
            &[&subject.id],
        )
        .await
        .unwrap()
        .get(0);
    client
        .execute(
            "INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
             VALUES (1, 'anticheat', $1::INTEGER, $1)",
            &[&subject.id],
        )
        .await
        .unwrap();
    let cheat_case: i64 = client
        .query_one(
            "SELECT id FROM moderation_cases WHERE subject_kind = 'anticheat'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let mut ids = BTreeMap::from([
        ("userId", i64::from(subject.id)),
        ("caseId", case),
        ("universeId", 1),
        ("botId", i64::from(bot)),
    ]);
    set_policy(&db, &everything()).await;
    let servers = Servers::of(&db).await;
    let roles: Vec<String> = db
        .database()
        .list_staff_roles()
        .await
        .unwrap()
        .into_iter()
        .map(|role| role.name)
        .collect();
    assert!(roles.len() >= 4, "{roles:?}");
    let (mut may, mut may_not) = (0, 0);
    for role in &roles {
        let actor = sign_in(&db, &format!("S{role}"), role).await;
        let secret = staff_token(&db, &actor).await;
        let request: i64 = client
            .query_one(
                "INSERT INTO mcp_approvals (user_id, tool, permission, command_id, arguments)
                 VALUES ($1, 'ban_player', 'user:ban', 'request-1', '{}') RETURNING id",
                &[&actor.id],
            )
            .await
            .unwrap()
            .get(0);
        ids.insert("approvalId", request);
        let connection = connect(&servers.staff, &secret).await;
        let offered = names(&connection).await;
        for tool in tools_of(Server::Staff).filter(|tool| !tool.writes) {
            let mut given = arguments(tool, &ids);
            if tool.name == "get_cheat_case" {
                given.insert("caseId".to_string(), json!(cheat_case));
            }
            let wire = tool.request(&given, i64::from(actor.id)).unwrap();
            let (status, answer) = call(&app, "GET", &wire.target, &actor, None).await;
            let listed = offered.iter().any(|name| name == tool.name);
            assert_eq!(
                listed,
                status != 403,
                "{role} {}: {status} {answer}",
                tool.name
            );
            if listed {
                may += 1;
                assert_eq!(status, 200, "{role} {}: {answer}", tool.name);
                // The log grows with every look at it.
                if tool.name == "search_audit" {
                    let mut given = given.clone();
                    given.insert("untilUnix".to_string(), json!(1));
                    compare(&app, &actor, &connection, tool, &given).await;
                    continue;
                }
                compare(&app, &actor, &connection, tool, &given).await;
                if role == "superadmin" {
                    compare_filters(&app, &actor, &connection, tool, &given).await;
                }
            } else {
                may_not += 1;
                assert!(
                    is_refused(&connection, tool.name).await,
                    "{role} {}",
                    tool.name
                );
            }
        }
        connection.cancel().await.unwrap();
    }
    assert!(may > 20 && may_not > 10, "{may} {may_not}");
}
