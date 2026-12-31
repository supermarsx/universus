//! The catalogue, seasons and score checks in the hands of staff.

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use platform_db::{AccountCreateInput, AuthSessionCreateInput};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn sign_in(db: &TestDatabase, name: &str, role: Option<&str>) -> (i32, String) {
    let database = db.database();
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{}@example.test", name.to_lowercase()),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .unwrap();
    let id: i32 = account.id.parse().unwrap();
    if let Some(role) = role {
        db.grant_staff_role(id, role).await;
    }
    let session = platform_auth::generate_secure_id();
    let issue = database
        .create_auth_session(AuthSessionCreateInput {
            account_id: account.id,
            session_id: session.clone(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![1; 32],
        })
        .await
        .unwrap();
    if role.is_some() {
        db.open_staff_session(&session).await;
    }
    let token = platform_auth::generate_session_token_with_email(
        &platform_auth::AuthConfig::from_env(),
        &issue.principal.user_id,
        name,
        None,
        "player",
        Some(issue.principal.universe_id),
        &session,
        issue.principal.auth_epoch,
    )
    .unwrap();
    (id, token)
}

async fn call(app: &Router, route: &str, token: &str, body: Value) -> (u16, Value) {
    let (method, path) = route.split_once(' ').unwrap();
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// ACH-011.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changing_an_entry_takes_nothing_away() {
    let db = TestDatabase::create().await;
    let (database, sql) = (db.database(), db.client().await);
    let app = app_admin_api::build_router(AppState::new(database.clone()));
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (early, player) = sign_in(&db, "Early", None).await;
    let (late, _) = sign_in(&db, "Late", None).await;
    let event = |user: i32| format!("SELECT note_game_event({user}, 'fleets_sent', 'fleet:1')");
    sql.batch_execute(&event(early)).await.unwrap();
    database.process_achievements().await.unwrap();

    let change = json!({"commandId": "change-0001", "reason": "Balance", "points": 20,
                        "reward": {"type": "darkMatter", "amount": 50}});
    let route = "PATCH /api/admin/achievements/1";
    let (status, _) = call(&app, route, &player, change.clone()).await;
    assert!(matches!(status, 401 | 403), "{status}");
    for (body, error) in [
        (
            json!({"commandId": "change-0002", "points": 5}),
            "reason_required",
        ),
        (
            json!({"commandId": "change-0003", "reason": "x", "points": -1}),
            "points",
        ),
        (
            json!({"commandId": "change-0004", "reason": "x",
                   "reward": {"type": "darkMatter", "amount": 99_999}}),
            "reward",
        ),
        (
            json!({"commandId": "change-0005", "reason": "x",
                   "reward": {"type": "booster", "effect": "luck", "percent": 5, "hours": 1}}),
            "reward",
        ),
    ] {
        let (status, answer) = call(&app, route, &boss, body).await;
        assert_eq!((status, answer["error"].as_str()), (400, Some(error)));
    }
    let (status, answer) = call(&app, route, &boss, change).await;
    assert_eq!(status, 200, "{answer}");
    let audit = sql
        .query_one(
            "SELECT action, before_state, after_state FROM staff_audit_log ORDER BY id DESC LIMIT 1",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(audit.get::<_, String>(0), "achievement.change");
    assert_eq!(audit.get::<_, Value>(1)["reward"]["darkMatter"], 500);
    assert_eq!(audit.get::<_, Value>(2)["reward"]["darkMatter"], 50);

    sql.batch_execute(&event(late)).await.unwrap();
    database.process_achievements().await.unwrap();
    let first = |rows: Vec<platform_db::AchievementRow>| rows[0].clone();
    let kept = first(database.achievements_of(early).await.unwrap());
    assert_eq!(
        (kept.points, kept.unlocked_at_unix.is_some()),
        (Some(10), true)
    );
    assert_eq!(database.rewards_of(early).await.unwrap()[0].2, Some(500));
    assert_eq!(
        first(database.achievements_of(late).await.unwrap()).points,
        Some(20)
    );
    assert_eq!(database.rewards_of(late).await.unwrap()[0].2, Some(50));

    let off = json!({"commandId": "change-0006", "reason": "Off", "active": false, "reward": null});
    assert_eq!(call(&app, route, &boss, off).await.0, 200);
    assert!(database.achievements_of(early).await.unwrap()[0]
        .unlocked_at_unix
        .is_some());
    assert_eq!(database.achievement_catalogue().await.unwrap().len(), 174);
    let (_, list) = call(&app, "GET /api/admin/achievements", &boss, json!({})).await;
    assert_eq!(list["data"]["achievements"].as_array().unwrap().len(), 175);
    assert_eq!(list["data"]["achievements"][0]["reward"], Value::Null);
}

/// ACH-008 and RNK-010.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seasons_are_created_once_and_score_checks_are_shown() {
    let db = TestDatabase::create().await;
    let (database, sql) = (db.database(), db.client().await);
    let app = app_admin_api::build_router(AppState::new(database.clone()));
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (ada, _) = sign_in(&db, "Ada", None).await;
    let season = |id: &str, start: i64, end: i64, rewards: Value| {
        json!({"commandId": id, "reason": "Spring", "name": "Spring", "category": "economy",
               "rewards": rewards, "startsAtUnix": start, "endsAtUnix": end})
    };
    let route = "POST /api/admin/seasons/1";
    let fair = json!([{"toRank": 1, "darkMatter": 500,"cosmetic":"redditor-avatar"}, {"toRank": 10, "darkMatter": 50}]);
    for (body, error) in [
        (
            season(
                "season-invalid-cosmetic",
                now(),
                now() + 900,
                json!([{"toRank":1,"darkMatter":10,"cosmetic":"a-made-up-cosmetic"}]),
            ),
            "rewards",
        ),
        (
            season("season-0001", now() - 90_000, now() + 9, json!([])),
            "dates",
        ),
        (
            season("season-0002", now() + 9, now() + 8, json!([])),
            "dates",
        ),
        (
            season(
                "season-0003",
                now(),
                now() + 900,
                json!([{"toRank": 5, "darkMatter": 5}, {"toRank": 9, "darkMatter": 6}]),
            ),
            "rewards",
        ),
    ] {
        let (status, answer) = call(&app, route, &boss, body).await;
        assert_eq!((status, answer["error"].as_str()), (400, Some(error)));
    }
    let body = season(
        "season-0004-with-a-number-that-is-rather-long-indeed",
        now(),
        now() + 900,
        fair,
    );
    let (status, created) = call(&app, route, &boss, body.clone()).await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(call(&app, route, &boss, body).await.1, created, "once");
    let (status, _) = call(
        &app,
        "POST /api/admin/seasons/99",
        &boss,
        season("season-0005", now(), now() + 900, json!([])),
    )
    .await;
    assert_eq!(status, 404);
    let (_, list) = call(&app, "GET /api/admin/seasons/1", &boss, json!({})).await;
    let seasons = list["data"]["seasons"].as_array().unwrap();
    assert_eq!(seasons.len(), 1);
    assert_eq!(seasons[0]["rewards"][0]["cosmetic"], "redditor-avatar");
    assert!(list["data"]["cosmetics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["code"] == "redditor-avatar"));
    assert_eq!(
        (&seasons[0]["state"], &seasons[0]["basis"]),
        (&json!("running"), &json!("gain"))
    );

    let cancel = format!("POST /api/admin/seasons/1/{}/cancel", created["data"]["id"]);
    let command = |id: &str| json!({"commandId": id, "reason": "Wrong dates"});
    assert_eq!(
        call(&app, &cancel, &boss, command("cancel-0001")).await.0,
        200
    );
    let (status, answer) = call(&app, &cancel, &boss, command("cancel-0002")).await;
    assert_eq!(
        (status, answer["error"].as_str()),
        (409, Some("season_is_over"))
    );
    assert_eq!(database.advance_seasons().await.unwrap().closed, 0);

    sql.execute(
        "UPDATE player_scores SET research_score = 7 WHERE user_id = $1",
        &[&ada],
    )
    .await
    .unwrap();
    database.check_scores().await.unwrap();
    let (status, report) = call(&app, "GET /api/admin/score-checks/1", &boss, json!({})).await;
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["data"]["checks"][0]["differences"], 1);
    assert_eq!(
        report["data"]["differences"][0],
        json!({"userId": ada, "category": "research", "storedResources": 7000,
               "recountedResources": 0})
    );
}

#[tokio::test]
async fn event_recipient_lookup_is_scoped_minimal_and_literal() {
    let db = TestDatabase::create().await;
    let app = app_admin_api::build_router(AppState::new(db.database()));
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (_, reader) = sign_in(&db, "Reader", Some("mod")).await;
    let (alice, _) = sign_in(&db, "Alice", None).await;
    let sql = db.client().await;
    sql.batch_execute("INSERT INTO universes (id,name,speed) VALUES(2,'Second',1);
        INSERT INTO users (username,email,password_hash,universe_id)
        SELECT name,name || '@example.test','!test!',CASE WHEN name='AlAway' THEN 2 ELSE 1 END
        FROM unnest(ARRAY['AlAway','AlGone','AlBot','AlBanned','AlPrivate','AlErased','AlPending','Al_One','Al-Two']) AS names(name);
        INSERT INTO users (username,email,password_hash,universe_id)
        SELECT 'Alice'||n,n||'@example.test','!test!',1 FROM generate_series(1,12) n;
        UPDATE users SET is_bot=true,show_bot_badge=false WHERE username='AlBot';
        UPDATE users SET deleted_at=now() WHERE username='AlGone';
        UPDATE users SET is_banned=true WHERE username='AlBanned';
        UPDATE users SET privacy_restriction_active=true WHERE username='AlPrivate';
        INSERT INTO gdpr_requests (user_id,universe_id,request_type,idempotency_key)
            SELECT id,universe_id,'erasure','event-lookup-erasure' FROM users WHERE username='AlErased';
        SELECT set_config('app.communication_actor_subject_hmac',repeat('a',64),true),
               set_config('app.communication_change_reason','test.event_recipient_erasure',true);
        UPDATE users SET privacy_erased_at=now(),privacy_subject_hmac=decode(repeat('11',32),'hex'),
            privacy_erasure_request_id=(SELECT id FROM gdpr_requests WHERE idempotency_key='event-lookup-erasure'),
            account_status='deleted',is_banned=true,privacy_restriction_active=true,
            email_verified=false,phone_verified=false,phone_number=NULL WHERE username='AlErased';
        UPDATE users SET privacy_erasure_pending=true WHERE username='AlPending';").await.unwrap();
    let path = "GET /api/admin/users?universeId=1";
    let exact = format!("{path}&eventMentions=aLICE%2CAlAway,AlGone,AlBot,AlBanned,AlPrivate,AlErased,AlPending,Unknown");
    let prefix = format!("{path}&eventPrefix=ALicE");
    for route in [&prefix, &exact] {
        assert_eq!(call(&app, route, &reader, Value::Null).await.0, 403);
    }
    let (status, result) = call(&app, &exact, &boss, Value::Null).await;
    assert_eq!(status, 200, "{result}");
    let player = json!({"username":"Alice","id":alice,"universeId":1});
    assert_eq!(result["data"], json!({"players":[player]}));
    let (status, result) = call(&app, &prefix, &boss, Value::Null).await;
    assert_eq!(status, 200, "{result}");
    let rows = result["data"]["players"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    assert_eq!(rows[0], player);
    assert_eq!(rows[1]["username"], "Alice1");
    assert_eq!(rows[2]["username"], "Alice10");
    for (term, expected) in [("al_", "Al_One"), ("AL-", "Al-Two")] {
        let (_, v) = call(
            &app,
            &format!("{path}&eventPrefix={term}"),
            &boss,
            Value::Null,
        )
        .await;
        let rows = v["data"]["players"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["username"], expected);
    }
    for route in [
        "GET /api/admin/users?eventPrefix=al".to_owned(),
        format!("{path}&eventPrefix=a"),
        format!("{path}&eventPrefix=al%25"),
        format!("{path}&eventPrefix=al&eventMentions=Alice"),
        format!("{path}&eventMentions=Alice,,Bob"),
        format!("{path}&eventMentions=Alice&count=true"),
        format!("{path}&eventMentions={}", vec!["Alice"; 101].join(",")),
    ] {
        assert_eq!(
            call(&app, &route, &boss, Value::Null).await.0,
            400,
            "{route}"
        );
    }
}

#[tokio::test]
async fn timed_player_event_conditions_validate_bounds_and_report_initial_state() {
    let db = TestDatabase::create().await;
    let app = app_admin_api::build_router(AppState::new(db.database()));
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let create = "POST /api/admin/events";
    let input = |condition: &Value, id: usize| {
        json!({"universeId":1,"title":"Threshold","message":"Milestone",
            "startsAt":now()-1,"rewardDm":0,"playerIds":[],"condition":condition,
            "commandId":format!("event-condition-{id}"),"reason":"Check threshold"})
    };
    for (i, invalid) in [
        json!({"metric":"invalid","min":1}),
        json!({"metric":"research"}),
        json!({"metric":"military","min":-1}),
        json!({"metric":"total","max":1_000_000_000_001_i64}),
        json!({"metric":"economy","min":10,"max":9}),
        json!({"metric":"population","min":1,"players":2}),
        json!({"metric":"utcHour","max":23,"players":1}),
        json!({"metric":"utcHour","min":24}),
        json!({"metric":"total","min":10,"players":0}),
    ]
    .iter()
    .enumerate()
    {
        let (status, result) = call(&app, create, &boss, input(invalid, i)).await;
        assert_eq!(status, 400, "{invalid}: {result}");
    }
    for (i, (condition, met)) in [
        (json!({"metric":"utcHour","min":0,"max":23}), true),
        (
            json!({"metric":"population","max":1_000_000_000_000_i64}),
            true,
        ),
        (
            json!({"metric":"research","min":100,"players":2,"latch":true}),
            false,
        ),
        (json!({"metric":"military","min":500}), false),
        (json!({"metric":"economy","min":123,"max":123}), false),
        (json!({"metric":"total","min":99999}), false),
    ]
    .into_iter()
    .enumerate()
    {
        let (status, result) = call(&app, create, &boss, input(&condition, 100 + i)).await;
        assert_eq!(status, 200, "{result}");
        let list = call(
            &app,
            "GET /api/admin/events?universeId=1",
            &boss,
            Value::Null,
        )
        .await
        .1;
        let row = list["data"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == result["data"]["id"])
            .unwrap();
        for data in [&result["data"], row] {
            assert_eq!(data["conditionMet"], met, "{data}");
            for (key, value) in condition.as_object().unwrap() {
                assert_eq!(&data["condition"][key], value, "{data}");
            }
        }
    }
}

#[tokio::test]
async fn grouped_event_conditions_validate_before_grants_and_survive_approval() {
    let db = TestDatabase::create().await;
    let app = app_admin_api::build_router(AppState::new(db.database()));
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (_, reviewer) = sign_in(&db, "Reviewer", Some("superadmin")).await;
    let path = "POST /api/admin/events";
    let create = |id: usize, condition: Value| {
        json!({
            "commandId":format!("conditional-grant-{id}"),"reason":"Approve milestone",
            "universeId":1,"title":"Shared goal","message":"Welcome","playerIds":[],
            "rewardDm":50,"startsAt":now()-1,"condition":condition
        })
    };
    let human = json!({"metric":"population","min":1,"latch":false});
    let score = json!({"metric":"research","min":100,"players":2,"latch":false});
    let group = json!({"mode":"any","conditions":[human,score],"latch":true});
    for (id, bad) in [
        json!({"mode":"all","conditions":[human]}),
        json!({"mode":"any","conditions":vec![human.clone();9]}),
        json!({"mode":"none","conditions":[human,score]}),
        json!({"mode":"all","conditions":[human,group]}),
        json!({"mode":"any","conditions":[human,{"metric":"total","min":10,"latch":true}]}),
        json!({"mode":"any","conditions":[human,{"metric":"utcHour","max":24}]}),
        json!({"mode":"any","conditions":[human,{"metric":"population","min":1,"players":1}]}),
        json!({"mode":"any","conditions":[human,score],"metric":"total","min":0}),
    ]
    .into_iter()
    .enumerate()
    {
        let (status, result) = call(&app, path, &boss, create(id, bad)).await;
        assert_eq!(status, 400, "{result}");
    }
    let mut max_group = create(20, json!({"mode":"all","conditions":vec![human.clone();8]}));
    max_group["rewardDm"] = json!(0);
    let (status, created) = call(&app, path, &boss, max_group).await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(created["data"]["conditionMet"], true);
    let (status, pending) = call(&app, path, &boss, create(21, group.clone())).await;
    assert_eq!(status, 200, "{pending}");
    assert_eq!(pending["data"]["waiting"], true);
    assert_eq!(
        db.database().timed_events_for_staff(1).await.unwrap().len(),
        1
    );
    let decision = format!(
        "POST /api/admin/grants/{}/decision",
        pending["data"]["grantId"]
    );
    let approval =
        json!({"commandId":"grouped-approval-1","reason":"Checked audience","approve":true});
    let (status, result) = call(&app, &decision, &reviewer, approval).await;
    assert_eq!(status, 200, "{result}");
    let rows = db.database().timed_events_for_staff(1).await.unwrap();
    assert_eq!(rows.len(), 2);
    let approved = rows.iter().find(|row| row["rewardDm"] == 50).unwrap();
    assert_eq!(approved["condition"], group);
    assert_eq!(approved["conditionMet"], true);
}

#[tokio::test]
async fn timed_player_events_require_authority_valid_targets_and_grant_approval() {
    let db = TestDatabase::create().await;
    let app = app_admin_api::build_router(AppState::new(db.database()));
    let sql = db.client().await;
    let (boss_id, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (_, gm) = sign_in(&db, "Master", Some("game_master")).await;
    let (pilot, _) = sign_in(&db, "Pilot", None).await;
    let create = "POST /api/admin/events";
    let list = "GET /api/admin/events?universeId=1";
    let input = json!({"universeId":1,"title":"Homecoming","message":"Welcome home",
        "startsAt":now(),"endsAt":now()+3600,"rewardDm":50,"playerIds":[pilot],
        "commandId":"event-create-1","reason":"Launch celebration"});
    assert_eq!(call(&app, create, &gm, input.clone()).await.0, 403);
    assert_eq!(call(&app, list, &gm, Value::Null).await.0, 403);
    for (field, value) in [
        ("announceAt", input["startsAt"].clone()),
        ("announceAt", json!(now() + 60)),
        ("rewardDm", json!(1001)),
        ("playerIds", json!([pilot, pilot])),
        ("playerIds", json!([9999999])),
        ("endsAt", json!(0)),
        ("title", json!(" ")),
    ] {
        let mut bad = input.clone();
        bad[field] = value;
        assert_eq!(call(&app, create, &boss, bad).await.0, 400, "{field}");
    }
    let mut own = input.clone();
    own["playerIds"] = json!([boss_id]);
    assert_eq!(call(&app, create, &boss, own).await.0, 403);
    let (status, result) = call(&app, create, &boss, input.clone()).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(
        call(&app, create, &boss, input.clone()).await.1["data"],
        result["data"]
    );
    let one = result["data"]["id"].as_i64().unwrap();
    let mut all = input.clone();
    all["commandId"] = json!("event-create-all");
    all["playerIds"] = json!([]);
    let (status, waiting) = call(&app, create, &boss, all.clone()).await;
    assert_eq!(status, 200, "{waiting}");
    assert_eq!(waiting["data"]["waiting"], true);
    let data = call(&app, list, &boss, Value::Null).await.1;
    assert_eq!(data["data"]["events"], json!([result["data"]]));
    sql.execute("INSERT INTO dark_matter_ledger(universe_id,user_id,kind,amount,reference) VALUES (1,$1,'player_event',50,$2)",&[&pilot,&one.to_string()]).await.unwrap();
    let cancel = format!("POST /api/admin/events/{one}/cancel");
    let request = json!({"universeId":1,"commandId":"cancel-event-1","reason":"End event"});
    let (status, cancelled) = call(&app, &cancel, &boss, request).await;
    assert_eq!(status, 200, "{cancelled}");
    let data = call(&app, list, &boss, Value::Null).await.1;
    assert_eq!(data["data"]["events"][0]["claims"], 1);
    assert_eq!(data["data"]["events"][0]["cancelled"], true);
    all["commandId"] = json!("announcement-1");
    all["announceAt"] = json!(now() + 60);
    all["startsAt"] = json!(now() + 600);
    let publication = all["announceAt"].clone();
    all["rewardDm"] = json!(0);
    assert_eq!(
        call(&app, create, &boss, all).await.1["data"]["rewardDm"],
        0
    );
    let listed = call(&app, list, &boss, Value::Null).await.1;
    assert_eq!(listed["data"]["events"][0]["announceAt"], publication);
    assert_eq!(sql.query_one("SELECT COUNT(*) FROM staff_audit_log WHERE action='player_event.cancel' AND reason='End event'", &[]).await.unwrap().get::<_,i64>(0),1);
    let (reviewer_id, reviewer) = sign_in(&db, "Reviewer", Some("superadmin")).await;
    let decision = format!(
        "POST /api/admin/grants/{}/decision",
        waiting["data"]["grantId"]
    );
    let approval =
        json!({"commandId":"event-approve-1","reason":"Confirmed launch","approve":true});
    assert_eq!(call(&app, &decision, &boss, approval.clone()).await.0, 409);
    let (status, approved) = call(&app, &decision, &reviewer, approval).await;
    assert_eq!(status, 200, "{approved}");
    assert_eq!(
        sql.query_one(
            "SELECT count(*) FROM timed_player_events WHERE created_by=$1 AND approved_by=$2
         AND player_ids='{}' AND reward_dm=50 AND cancelled_at IS NULL",
            &[&boss_id, &reviewer_id]
        )
        .await
        .unwrap()
        .get::<_, i64>(0),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timed_player_event_presets_gate_claims_and_keep_the_same_ledger_key() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let app = app_admin_api::build_router(AppState::new(db.database()));
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (reviewer_id, reviewer) = sign_in(&db, "Reviewer", Some("superadmin")).await;
    let (pilot, _) = sign_in(&db, "Pilot", None).await;
    let input = json!({"universeId":1,"title":"Homecoming","message":"Welcome home",
        "startsAt":now()-1,"endsAt":null,"rewardDm":50,"playerIds":[],"enabled":false,
        "commandId":"preset-create-1","reason":"Prepare launch"});
    let (status, result) = call(&app, "POST /api/admin/events", &boss, input).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["data"]["enabled"], false);
    assert_eq!(result["data"].get("endsAt"), Some(&Value::Null));
    let event = result["data"]["id"].as_i64().unwrap() as i32;
    let toggle = format!("POST /api/admin/events/{event}/enabled");
    let switch = |enabled: bool, i: i32| {
        json!({"universeId":1,"enabled":enabled,
        "commandId":format!("switch-event-{i}"),"reason":"Schedule launch"})
    };
    assert_eq!(
        database.timed_events_for_player(pilot).await.unwrap()["events"],
        json!([])
    );
    assert!(database
        .claim_timed_event(pilot, event)
        .await
        .unwrap()
        .is_none());
    // Two independent approvals may be requested, but the older one cannot override a pause.
    let request = |grant: &Value| {
        format!(
            "POST /api/admin/grants/{}/decision",
            grant["data"]["grantId"]
        )
    };
    let approve = |i: i32| json!({"commandId":format!("approve-event-{i}"),"reason":"Review launch","approve":true});
    let (_, older) = call(&app, &toggle, &boss, switch(true, 1)).await;
    assert_eq!(older["data"]["waiting"], true, "{older}");
    for i in [2, 4] {
        let (_, queued) = call(&app, &toggle, &boss, switch(true, i)).await;
        assert_eq!(queued["data"]["waiting"], true, "{queued}");
        assert!(database
            .claim_timed_event(pilot, event)
            .await
            .unwrap()
            .is_none());
        let (status, result) = call(&app, &request(&queued), &reviewer, approve(i)).await;
        assert_eq!(status, 200, "{result}");
        assert!(database
            .claim_timed_event(reviewer_id, event)
            .await
            .unwrap()
            .is_none());
        let claimed = database
            .claim_timed_event(pilot, event)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed["credited"], i == 2);
        if i == 2 {
            assert_eq!(call(&app, &toggle, &boss, switch(false, 3)).await.0, 200);
            assert_eq!(
                call(&app, &request(&older), &reviewer, approve(1)).await.0,
                409
            );
        }
    }
    let list = database.timed_events_for_staff(1).await.unwrap();
    assert_eq!(list[0]["claims"], 1);
    assert_eq!(list[0].get("endsAt"), Some(&Value::Null));
    assert_eq!(list[0]["enabled"], true);
    let cancel = format!("POST /api/admin/events/{event}/cancel");
    assert_eq!(
        call(
            &app,
            &cancel,
            &boss,
            json!({"universeId":1,"commandId":"preset-cancel-1","reason":"End event"})
        )
        .await
        .0,
        200
    );
    assert_eq!(call(&app, &toggle, &boss, switch(true, 5)).await.0, 409);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn achievement_editor_and_atomic_bulk_changes() {
    let db = TestDatabase::create().await;
    let app = app_admin_api::build_router(AppState::new(db.database()));
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (_, player) = sign_in(&db, "Ada", None).await;
    let single = "PATCH /api/admin/achievements/1";
    let bulk = "PATCH /api/admin/achievements";
    let list = "GET /api/admin/achievements";
    let edit = json!({"commandId":"edit-goal-0001","reason":"Refine the objective",
        "name":"New horizons", "description":"Dispatch two fleets.", "threshold":2,
        "art":"moonrise", "secret":true,
        "translations":{"pt-PT":{"name":"Novos horizontes","description":"Envia duas frotas."}}});
    let (status, response) = call(&app, single, &boss, edit).await;
    assert_eq!(status, 200, "{response}");
    let (_, result) = call(&app, list, &boss, json!({})).await;
    let first = &result["data"]["achievements"][0];
    assert_eq!(first["secret"], true);
    assert_eq!(first["threshold"], 2);
    let easier = json!({"commandId":"ease-goal-0001","reason":"Lower target","threshold":1});
    let (status, response) = call(&app, single, &boss, easier).await;
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["data"]["waiting"], true, "{response}");
    assert_eq!(first["art"], "moonrise");
    assert_eq!(first["translations"]["pt-PT"]["name"], "Novos horizontes");
    assert_eq!(first["translations"]["en-US"]["name"], "New horizons");
    assert_eq!(first["description"], "Dispatch two fleets.");
    for (index, (field, value)) in [
        ("threshold", json!(0)),
        ("name", json!("  ")),
        ("description", json!("a".repeat(1001))),
        ("art", json!("https://example.test/")),
        ("translations", json!({"pt-PT":{"name":"x"}})),
        (
            "translations",
            json!({"unknown":{"name":"x","description":"y"}}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (status, result) = call(
            &app,
            single,
            &boss,
            json!({"commandId":format!("bad-edit-{index}"),
            "reason":"Check input",field:value,"active":false}),
        )
        .await;
        assert_eq!(
            (status, result["error"].as_str()),
            (400, Some(field)),
            "{result}"
        );
    }
    let off = json!({"commandId":"batch-off-001","reason":"Pause","ids":[1,2],"active":false});
    assert!(matches!(
        call(&app, bulk, &player, off.clone()).await.0,
        401 | 403
    ));
    for (index, ids) in [json!([1, 1]), json!([]), json!([1, 999999])]
        .into_iter()
        .enumerate()
    {
        let mut bad = off.clone();
        bad["ids"] = ids;
        bad["commandId"] = json!(format!("bad-batch-{index}"));
        let (status, result) = call(&app, bulk, &boss, bad).await;
        assert!(matches!(status, 400 | 404), "{result}");
    }
    let (_, result) = call(&app, list, &boss, json!({})).await;
    assert_eq!(result["data"]["achievements"][0], *first);
    for _ in 0..2 {
        let (status, response) = call(&app, bulk, &boss, off.clone()).await;
        assert_eq!(status, 200, "{response}");
        assert_eq!(response["data"]["ids"], json!([1, 2]));
        assert_eq!(response["data"]["active"], false);
    }
    let (_, result) = call(&app, list, &boss, json!({})).await;
    for index in 0..2 {
        assert_eq!(result["data"]["achievements"][index]["active"], false);
    }
    let on = json!({"commandId":"batch-on-001","reason":"Resume","ids":[1,2],"active":true});
    assert_eq!(call(&app, bulk, &boss, on).await.0, 200);
    let clear =
        json!({"commandId":"reset-icon-001","reason":"Use default","art":"","translations":{}});
    assert_eq!(call(&app, single, &boss, clear).await.0, 200);
    let (_, result) = call(&app, list, &boss, json!({})).await;
    assert_eq!(result["data"]["achievements"][0]["art"], Value::Null);
    let labels = &result["data"]["achievements"][0]["translations"];
    assert_eq!(labels["en-US"]["name"], "New horizons");
    assert!(labels.get("pt-PT").is_none());
    assert_eq!(result["data"]["achievements"][0]["active"], true);
    assert_eq!(result["data"]["achievements"][1]["active"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timed_event_rules_follow_permissions_and_activation_intervals() {
    let db = TestDatabase::create().await;
    let app = app_admin_api::build_router(AppState::new(db.database()));
    let sql = db.client().await;
    let (_, boss) = sign_in(&db, "Boss", Some("superadmin")).await;
    let (pilot, _) = sign_in(&db, "Pilot", None).await;
    let (_, gm) = sign_in(&db, "Master", Some("game_master")).await;
    let settings = call(
        &app,
        "GET /api/admin/settings?universeId=1",
        &boss,
        Value::Null,
    )
    .await
    .1;
    let rows = settings["data"]["settings"].as_array().unwrap();
    for (key, eligible) in [
        ("resources.production_multiplier", true),
        ("navigation.keyboard_enabled", false),
    ] {
        assert_eq!(
            rows.iter().find(|r| r["key"] == key).unwrap()["eventEligible"],
            eligible
        );
    }
    let create = "POST /api/admin/events";
    let rules = json!({"resources.production_multiplier":"2"});
    let end = now() + 3600;
    let input = |command: &str| {
        json!({"universeId":1,"title":"Speed","message":"Production boost",
        "startsAt":end-3602,"endsAt":end,"rewardDm":0,"playerIds":[],
        "commandId":command,"reason":"Launch celebration","ruleOverrides":rules})
    };
    assert_eq!(call(&app, create, &gm, input("event-gm-1")).await.0, 403);
    for (i, (field, value)) in [
        (
            "ruleOverrides",
            json!({"navigation.keyboard_enabled":"false"}),
        ),
        (
            "ruleOverrides",
            json!({"resources.production_multiplier":"invalid"}),
        ),
        (
            "ruleOverrides",
            json!({"resources.production_multiplier":"101"}),
        ),
        ("playerIds", json!([pilot])),
        ("endsAt", json!(253_402_300_799_i64)),
        ("endsAt", json!(end + 31 * 86400)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut bad = input(&format!("event-bad-{i}"));
        bad[field] = value;
        let (status, result) = call(&app, create, &boss, bad).await;
        assert_eq!(status, 400, "{result}");
    }
    let (status, result) = call(&app, create, &boss, input("event-rules-a")).await;
    assert_eq!(status, 200, "{result}");
    let first = result["data"]["id"].as_i64().unwrap();
    assert_eq!(result["data"]["ruleOverrides"], rules);
    assert_eq!(
        call(&app, create, &boss, input("event-rules-b")).await.0,
        409
    );
    let mut next = input("event-adjacent");
    next["startsAt"] = json!(end);
    next.as_object_mut().unwrap().remove("endsAt");
    let (status, indefinite) = call(&app, create, &boss, next).await;
    assert_eq!(status, 200, "{indefinite}");
    assert_eq!(indefinite["data"].get("endsAt"), Some(&Value::Null));
    // A future reservation still conflicts long after the usual 30-day window.
    let mut later = input("event-after-indefinite");
    later["startsAt"] = json!(end + 90 * 86400);
    later["endsAt"] = json!(end + 91 * 86400);
    assert_eq!(call(&app, create, &boss, later).await.0, 409);
    let mut draft = input("event-draft");
    draft["enabled"] = json!(false);
    let (status, result) = call(&app, create, &boss, draft).await;
    assert_eq!(status, 200, "{result}");
    let second = result["data"]["id"].as_i64().unwrap();
    let toggle = |id: i64| format!("POST /api/admin/events/{id}/enabled");
    let switch = |enabled: bool, i: i32| {
        json!({"universeId":1,"enabled":enabled,
        "commandId":format!("event-toggle-{i}"),"reason":"Switch events"})
    };
    for (i, (id, enabled, expected, active)) in [
        (second, true, 409, true),
        (first, false, 200, false),
        (second, true, 200, true),
    ]
    .into_iter()
    .enumerate()
    {
        let (status, result) = call(&app, &toggle(id), &boss, switch(enabled, i as i32)).await;
        assert_eq!(status, expected, "{result}");
        let row = sql
            .query_one(
                "SELECT active_event_rules(id), game_settings FROM universes WHERE id=1",
                &[],
            )
            .await
            .unwrap();
        assert_eq!(
            row.get::<_, Value>(0),
            if active { rules.clone() } else { json!({}) }
        );
        assert!(row
            .get::<_, Value>(1)
            .get("resources.production_multiplier")
            .is_none());
    }
    let cancel = format!("POST /api/admin/events/{second}/cancel");
    let request = json!({"universeId":1,"commandId":"event-end-test","reason":"End event"});
    assert_eq!(call(&app, &cancel, &boss, request).await.0, 200);
    assert_eq!(
        sql.query_one("SELECT active_event_rules(1)", &[])
            .await
            .unwrap()
            .get::<_, Value>(0),
        json!({})
    );
}
