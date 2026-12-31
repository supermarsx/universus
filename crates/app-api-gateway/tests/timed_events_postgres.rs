#[path = "support/signed_in.rs"]
mod signed_in;

use platform_testkit::TestDatabase;
use serde_json::json;
use signed_in::{call, router, sign_in};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn event_audiences_clocks_and_claims_are_server_enforced() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let sql = db.client().await;
    sql.batch_execute("INSERT INTO universes(name,speed) VALUES ('Other',1)")
        .await
        .unwrap();
    let list = "/api/achievements/events";
    let claim = |id: i32| format!("{list}/{id}/claim");
    let mut ids = Vec::new();
    for (name, universe, from, to, reward, targets, staff) in [
        ("Gift", 1i64, -5i32, 30i32, 75, vec![ada.id], None),
        ("Preview", 1, 5, 30, 50, vec![], None),
        ("Ended", 1, -30, -5, 50, vec![], None),
        ("Notice", 1, -5, 30, 0, vec![], None),
        ("Away", 2, -5, 30, 50, vec![], None),
        ("Staff", 1, -5, 30, 50, vec![], Some(ada.id)),
        ("Cancelled", 1, -5, 30, 50, vec![], None),
    ] {
        ids.push(sql.query_one("INSERT INTO timed_player_events
            (universe_id,title,message,starts_at,ends_at,reward_dm,player_ids,created_by,cancelled_at)
            VALUES($1,$2,'A message',now()+$3::int*interval '1 minute',now()+$4::int*interval '1 minute',
                   $5,$6,$7,CASE WHEN $2='Cancelled' THEN now() END) RETURNING id",
            &[&universe,&name,&from,&to,&reward,&targets,&staff]).await.unwrap().get::<_,i32>(0));
    }
    let (status, view) = call(&app, "GET", list, &ada, None).await;
    assert_eq!(status, 200, "{view}");
    let rows = view["data"]["events"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{view}");
    assert_eq!(rows[0]["title"], "Gift");
    assert_eq!(rows[2]["title"], "Preview");
    assert!(rows.iter().all(|row| row.get("playerIds").is_none()));
    for id in &ids[1..] {
        assert_eq!(
            call(&app, "POST", &claim(*id), &ada, Some(json!({})))
                .await
                .0,
            409,
            "{id}"
        );
    }
    let gift = claim(ids[0]);
    assert_eq!(
        call(&app, "POST", &gift, &ben, Some(json!({}))).await.0,
        409
    );
    assert_eq!(
        call(&app, "POST", &gift, &ada, Some(json!({"rewardDm":500})))
            .await
            .0,
        400
    );
    let (a, b) = tokio::join!(
        call(&app, "POST", &gift, &ada, Some(json!({}))),
        call(&app, "POST", &gift, &ada, Some(json!({})))
    );
    assert_ne!(
        a.1["data"]["credited"], b.1["data"]["credited"],
        "{a:?} {b:?}"
    );
    for (status, v) in [a, b] {
        assert_eq!(status, 200, "{v}");
        assert_eq!(v["data"]["rewardDm"], 75);
    }
    assert_eq!(
        call(&app, "GET", list, &ada, None).await.1["data"]["events"][0]["claimed"],
        true
    );
    assert_eq!(
        sql.query_one(
            "SELECT sum(amount) FROM dark_matter_ledger WHERE kind='player_event' AND user_id=$1",
            &[&ada.id]
        )
        .await
        .unwrap()
        .get::<_, i64>(0),
        75
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn event_overrides_reach_rules_feed_and_restore_latest_defaults() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let sql = db.client().await;
    sql.batch_execute(r#"UPDATE universes SET game_settings='{"resources.production_multiplier":"1.5"}' WHERE id=1;
        INSERT INTO timed_player_events(universe_id,title,message,starts_at,ends_at,reward_dm,rule_overrides)
        VALUES(1,'Foundry','Faster production',now()-interval '2 seconds',timestamptz '9999-12-31 23:59:59+00',0,
        '{"resources.production_multiplier":"2","buildings.time_multiplier":"0.5","combat.rapid_fire_enabled":"false","gameplay.achievement_points_multiplier":"3"}')"#).await.unwrap();
    let path = "/api/universe/1";
    let world = call(&app, "GET", path, &ada, None).await.1;
    let rules = &world["data"]["rules"];
    assert_eq!(
        rules["resources.production_multiplier"].as_f64(),
        Some(2.0),
        "{world}"
    );
    assert_eq!(rules["combat.rapid_fire_enabled"], false);
    assert_eq!(rules["buildings.time_multiplier"], 0.5);
    assert_eq!(
        sql.query_one("SELECT achievement_points_multiplier($1)::int", &[&ada.id])
            .await
            .unwrap()
            .get::<_, i32>(0),
        3
    );
    for (url, key) in [
        ("/api/achievements/events", "events"),
        ("/api/universe-feed", "announcements"),
    ] {
        let view = call(&app, "GET", url, &ada, None).await.1;
        let item = view["data"][key]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "Foundry")
            .unwrap();
        assert_eq!(item.get("endsAt"), Some(&serde_json::Value::Null), "{view}");
        assert_eq!(
            item["ruleChanges"]["resources.production_multiplier"],
            json!(["1.5", "2"]),
            "{view}"
        );
    }
    sql.batch_execute(r#"UPDATE universes SET game_settings='{"resources.production_multiplier":"1.25"}' WHERE id=1;
        UPDATE timed_player_events SET enabled=false WHERE title='Foundry'"#).await.unwrap();
    let restored = call(&app, "GET", path, &ada, None).await.1;
    assert_eq!(
        restored["data"]["rules"]["resources.production_multiplier"],
        1.25
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn conditional_events_gate_feed_claims_and_rule_periods_but_keep_latched_rewards() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let bot = sign_in(&db, "Robot", "player").await;
    let gone = sign_in(&db, "Gone", "player").await;
    let sql = db.client().await;
    sql.execute(
        "UPDATE users SET is_bot=true,show_bot_badge=false WHERE id=$1",
        &[&bot.id],
    )
    .await
    .unwrap();
    sql.execute("UPDATE users SET deleted_at=now() WHERE id=$1", &[&gone.id])
        .await
        .unwrap();
    // Both endpoints of the score range qualify. Bots and deleted accounts
    // have qualifying scores but must never contribute to the two-player goal.
    for (id, score) in [
        (ada.id, 100_i64),
        (ben.id, 99),
        (bot.id, 150),
        (gone.id, 150),
    ] {
        sql.execute("INSERT INTO player_scores(user_id,economy_score,military_score,research_score,total_score)
            VALUES($1,$2,0,0,$2) ON CONFLICT(user_id) DO UPDATE SET
            economy_score=EXCLUDED.economy_score,total_score=EXCLUDED.total_score", &[&id,&score]).await.unwrap();
    }
    let mut ids = Vec::new();
    for (title, latch, rules) in [
        (
            "Rolling",
            false,
            json!({"resources.production_multiplier":"2"}),
        ),
        (
            "Milestone",
            true,
            json!({"buildings.time_multiplier":"0.5"}),
        ),
    ] {
        let condition = json!({"metric":"economy","min":100,"max":200,"players":2,"latch":latch});
        let row = sql.query_one("INSERT INTO timed_player_events
            (universe_id,title,message,starts_at,ends_at,reward_dm,rule_overrides,activation_condition)
            VALUES(1,$1,'New milestone',now()-interval '1 minute',timestamptz '9999-12-31 23:59:59+00',5,$2,$3)
            RETURNING id,condition_met", &[&title,&rules,&condition]).await.unwrap();
        assert!(!row.get::<_, bool>(1));
        ids.push(row.get::<_, i32>(0));
    }
    sql.batch_execute(
        r#"INSERT INTO timed_player_events
        (universe_id,title,message,announce_at,starts_at,ends_at,reward_dm,activation_condition)
        VALUES(1,'Teaser','Coming soon',now()-interval '5 minutes',now()+interval '1 hour',
        now()+interval '2 hours',5,'{"metric":"population","min":99999}')"#,
    )
    .await
    .unwrap();
    let claim = |id| format!("/api/achievements/events/{id}/claim");
    for (stage, score, changes) in [(0, 99_i64, 0_i64), (1, 200, 2), (2, 201, 1)] {
        sql.execute(
            "UPDATE player_scores SET economy_score=$2,total_score=$2 WHERE user_id=$1",
            &[&ben.id, &score],
        )
        .await
        .unwrap();
        let refresh = "SELECT refresh_event_conditions()";
        assert_eq!(
            sql.query_one(refresh, &[]).await.unwrap().get::<_, i64>(0),
            changes
        );
        assert_eq!(
            sql.query_one(refresh, &[]).await.unwrap().get::<_, i64>(0),
            0
        );
        let rules: serde_json::Value = sql
            .query_one("SELECT active_event_rules(1)", &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(
            rules.get("resources.production_multiplier").is_some(),
            stage == 1
        );
        assert_eq!(rules.get("buildings.time_multiplier").is_some(), stage != 0);
        for (url, key) in [
            ("/api/achievements/events", "events"),
            ("/api/universe-feed", "announcements"),
        ] {
            let view = call(&app, "GET", url, &ada, None).await.1;
            let rows = view["data"][key].as_array().unwrap();
            let find = |name: &str| rows.iter().find(|row| row["title"] == name);
            let preview = find("Teaser").unwrap();
            assert_eq!(preview["condition"]["metric"], "population");
            assert_eq!(preview["conditionMet"], false);
            for (name, visible) in [("Rolling", stage == 1), ("Milestone", stage != 0)] {
                let event = find(name);
                assert_eq!(event.is_some(), visible, "{view}");
                if let Some(item) = event {
                    assert_eq!(item["condition"]["players"], 2);
                    assert_eq!(item["conditionMet"], true);
                }
            }
        }
        for (id, available) in [(ids[0], stage == 1), (ids[1], stage != 0)] {
            let (status, result) = call(&app, "POST", &claim(id), &ada, Some(json!({}))).await;
            assert_eq!(status, if available { 200 } else { 409 }, "{result}");
            if available {
                assert_eq!(result["data"]["credited"], stage == 1);
            }
        }
    }
    // Once the score drops out of range, a new player can claim only the latched event.
    assert_eq!(
        call(&app, "POST", &claim(ids[0]), &ben, Some(json!({})))
            .await
            .0,
        409
    );
    assert_eq!(
        call(&app, "POST", &claim(ids[1]), &ben, Some(json!({})))
            .await
            .1["data"]["credited"],
        true
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grouped_events_refresh_each_threshold_and_latch_only_the_complete_group() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let sql = db.client().await;
    // Different players can meet the two goals. Neither alone satisfies "all".
    for (user, economy) in [(ada.id, 100_i64), (ben.id, 0_i64)] {
        sql.execute("INSERT INTO player_scores(user_id,economy_score,military_score,research_score,total_score)
            VALUES($1,$2,0,0,$2) ON CONFLICT(user_id) DO UPDATE SET economy_score=$2,
            military_score=0,research_score=0,total_score=$2",&[&user,&economy]).await.unwrap();
    }
    let goals = json!([{"metric":"economy","min":100},{"metric":"research","min":50}]);
    let mut ids = Vec::new();
    for (mode, initial) in [("all", false), ("any", true)] {
        let group = json!({"mode":mode,"conditions":goals,"latch":mode=="all"});
        let row = sql
            .query_one(
                "INSERT INTO timed_player_events
            (universe_id,title,message,starts_at,ends_at,reward_dm,activation_condition)
            VALUES(1,$1,'New milestone',now()-interval '1 minute',now()+interval '1 day',5,$2)
            RETURNING id,condition_met",
                &[&mode, &group],
            )
            .await
            .unwrap();
        assert_eq!(row.get::<_, bool>(1), initial);
        ids.push(row.get::<_, i32>(0));
    }
    let claim = |id| format!("/api/achievements/events/{id}/claim");
    assert_eq!(
        call(&app, "POST", &claim(ids[0]), &ada, Some(json!({})))
            .await
            .0,
        409
    );
    for (economy, research, changes, all, any) in [
        (0_i64, 50_i64, 0_i64, false, true),
        (100, 50, 1, true, true),
        (0, 0, 1, true, false),
    ] {
        sql.execute(
            "UPDATE player_scores SET economy_score=$2,total_score=$2 WHERE user_id=$1",
            &[&ada.id, &economy],
        )
        .await
        .unwrap();
        sql.execute(
            "UPDATE player_scores SET research_score=$2,total_score=$2 WHERE user_id=$1",
            &[&ben.id, &research],
        )
        .await
        .unwrap();
        assert_eq!(
            sql.query_one("SELECT refresh_event_conditions()", &[])
                .await
                .unwrap()
                .get::<_, i64>(0),
            changes
        );
        for (path, key) in [
            ("/api/achievements/events", "events"),
            ("/api/universe-feed", "announcements"),
        ] {
            let body = call(&app, "GET", path, &ada, None).await.1;
            let rows = body["data"][key].as_array().unwrap();
            for (mode, visible) in [("all", all), ("any", any)] {
                let row = rows.iter().find(|r| r["title"] == mode);
                assert_eq!(row.is_some(), visible, "{body}");
                if let Some(event) = row {
                    assert_eq!(event["condition"]["mode"], mode);
                    assert_eq!(event["condition"]["conditions"], goals);
                    assert_eq!(event["conditionMet"], true);
                }
            }
        }
    }
    assert_eq!(
        call(&app, "POST", &claim(ids[0]), &ada, Some(json!({})))
            .await
            .1["data"]["credited"],
        true
    );
    assert_eq!(
        call(&app, "POST", &claim(ids[1]), &ada, Some(json!({})))
            .await
            .0,
        409
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn event_previews_wait_for_publication_and_never_award_early() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let sql = db.client().await;
    let id: i32 = sql.query_one(
        "INSERT INTO timed_player_events (universe_id,title,message,announce_at,starts_at,ends_at,reward_dm,player_ids)
         VALUES (1,'Preview','A message',now()+interval '5 minutes',now()+interval '1 hour',now()+interval '2 hours',50,ARRAY[$1::integer]) RETURNING id",
        &[&ada.id]).await.unwrap().get(0);
    let feed = "/api/universe-feed";
    let events = "/api/achievements/events";
    let find = |view: serde_json::Value, key: &str| {
        view["data"][key]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["title"] == "Preview")
            .cloned()
    };
    for (url, key) in [(feed, "announcements"), (events, "events")] {
        assert!(find(call(&app, "GET", url, &ada, None).await.1, key).is_none());
    }
    sql.execute(
        "UPDATE timed_player_events SET announce_at=now()-interval '5 minutes' WHERE id=$1",
        &[&id],
    )
    .await
    .unwrap();
    for (url, key) in [(feed, "announcements"), (events, "events")] {
        assert!(find(call(&app, "GET", url, &ben, None).await.1, key).is_none());
        let shown = find(call(&app, "GET", url, &ada, None).await.1, key).unwrap();
        assert!(shown.get("playerIds").is_none());
    }
    let notice = find(call(&app, "GET", feed, &ada, None).await.1, "announcements").unwrap();
    assert_eq!(notice["kind"], "upcoming");
    let claim = format!("{events}/{id}/claim");
    assert_eq!(
        call(&app, "POST", &claim, &ada, Some(json!({}))).await.0,
        409
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/universe-feed/read",
            &ada,
            Some(json!({"ids":[notice["id"]]}))
        )
        .await
        .0,
        200
    );
    sql.execute(
        "UPDATE timed_player_events SET enabled=false WHERE id=$1",
        &[&id],
    )
    .await
    .unwrap();
    assert!(find(call(&app, "GET", feed, &ada, None).await.1, "announcements").is_none());
    sql.execute("UPDATE timed_player_events SET enabled=true,starts_at=now()-interval '1 minute' WHERE id=$1",&[&id]).await.unwrap();
    let live = find(call(&app, "GET", feed, &ada, None).await.1, "announcements").unwrap();
    assert_eq!(live["kind"], "event");
    assert_ne!(notice["id"], live["id"]);
    assert_eq!(live["unread"], true);
    sql.execute(
        "UPDATE timed_player_events SET cancelled_at=now() WHERE id=$1",
        &[&id],
    )
    .await
    .unwrap();
    assert!(find(call(&app, "GET", feed, &ada, None).await.1, "announcements").is_none());
}
