#[path = "support/signed_in.rs"]
mod signed_in;

use platform_testkit::TestDatabase;
use serde_json::json;
use signed_in::{call, router, sign_in};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_check_in_is_server_priced_scoped_and_exactly_once() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Ada", "player").await;
    let other = sign_in(&db, "Ben", "player").await;
    let sql = db.client().await;
    let path = "/api/achievements/check-in";
    let (status, preview) = call(&app, "GET", path, &player, None).await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["data"]["amount"], 5, "{preview}");
    let day = &preview["data"]["day"];
    let payload = Some(json!({"day":day}));
    let (_, yesterday) = call(
        &app,
        "POST",
        path,
        &player,
        Some(json!({"day":"2000-01-01"})),
    )
    .await;
    assert_eq!(yesterday["data"]["claimed"], false);
    assert_eq!(
        call(
            &app,
            "POST",
            path,
            &player,
            Some(json!({"day":day,"amount":9999}))
        )
        .await
        .0,
        400
    );
    sql.batch_execute("UPDATE config_parameters SET current_value='false' WHERE parameter_key='gameplay.daily_reward_enabled'").await.unwrap();
    assert_eq!(
        call(&app, "POST", path, &player, payload.clone()).await.1["data"]["enabled"],
        false
    );
    sql.batch_execute(
        "UPDATE universes SET game_settings=game_settings||jsonb_build_object(
       'gameplay.daily_reward_enabled','true','gameplay.daily_reward_dm','7',
       'gameplay.daily_bonus_dates',to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD')) WHERE id=1",
    )
    .await
    .unwrap();
    let (a, b) = tokio::join!(
        call(&app, "POST", path, &player, payload.clone()),
        call(&app, "POST", path, &player, payload.clone())
    );
    assert_ne!(
        a.1["data"]["credited"], b.1["data"]["credited"],
        "{a:?} {b:?}"
    );
    for (status, body) in [a, b] {
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["data"]["claimed"], true);
        assert_eq!(body["data"]["amount"], 12);
    }
    let amount:i64=sql.query_one("SELECT sum(amount)::BIGINT FROM dark_matter_ledger WHERE kind='daily_check_in' AND user_id=$1",&[&player.id]).await.unwrap().get(0);
    assert_eq!(amount, 12);
    sql.batch_execute("INSERT INTO ladders(code,name,description,universe_id,start_time,end_time)
        VALUES('season-event','Season','','1',(now() AT TIME ZONE 'UTC')-interval '1 day',(now() AT TIME ZONE 'UTC')+interval '1 day');
        UPDATE universes SET season_id=(SELECT id FROM ladders WHERE code='season-event') WHERE id=1").await.unwrap();
    let overlapping = call(&app, "GET", path, &other, None).await.1;
    assert_eq!(overlapping["data"]["amount"], 12);
    sql.batch_execute(
        "UPDATE universes SET game_settings=game_settings-'gameplay.daily_bonus_dates' WHERE id=1",
    )
    .await
    .unwrap();
    let seasonal = call(&app, "POST", path, &other, payload).await.1;
    assert_eq!(seasonal["data"]["credited"], true, "{seasonal}");
    assert_eq!(seasonal["data"]["amount"], 12);
}
