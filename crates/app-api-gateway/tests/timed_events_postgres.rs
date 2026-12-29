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
        VALUES(1,'Foundry','Faster production',now()-interval '2 seconds',now()+interval '1 hour',0,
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
