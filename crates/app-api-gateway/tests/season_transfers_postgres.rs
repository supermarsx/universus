#[path = "support/signed_in.rs"]
mod signed_in;

use axum::{
    body::Body,
    http::{header, Request},
};
use hyper::body::to_bytes;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{router, sign_in, Actor};
use tower::ServiceExt;
const PROOF: &str = "x-universus-prize-proof";

async fn ask(
    app: &axum::Router,
    actor: &Actor,
    path: &str,
    proof: &str,
    body: Value,
) -> (u16, String, Value) {
    let req = Request::builder()
        .method(if body.is_null() { "GET" } else { "POST" })
        .uri(format!("/api/achievements/prizes{path}"))
        .header(header::AUTHORIZATION, format!("Bearer {}", actor.token))
        .header(header::CONTENT_TYPE, "application/json")
        .header(PROOF, proof)
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let secret = response
        .headers()
        .get(PROOF)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let bytes = to_bytes(response.into_body()).await.unwrap();
    (status, secret, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn two_verified_logins_move_a_paid_prize_only_once() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let winner = sign_in(&db, "Winner", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let sql = db.client().await;
    sql.batch_execute(
        "UPDATE universes SET registration_open=FALSE;
        INSERT INTO universes (id,name,speed,registration_open) VALUES (2,'Destination',1,TRUE)",
    )
    .await
    .unwrap();
    let receiver = sign_in(&db, "Receiver", "player").await;
    let id:i32=sql.query_one("INSERT INTO ladders (code,name,description,universe_id,start_time,end_time,closed_at)
        VALUES ('paid','Prize','','1',now()-interval '10 days',now()-interval '1 day',now()) RETURNING id",&[]).await.unwrap().get(0);
    sql.execute("INSERT INTO ladder_entries(ladder_id,user_id,rank,reward_paid_at,reward_dark_matter,reward_cosmetic,reward_cosmetic_granted)
        VALUES ($1,$2,1,now(),123,'veteran-avatar',TRUE)",&[&id,&winner.id]).await.unwrap();
    sql.execute(
        "INSERT INTO player_cosmetics(user_id,cosmetic_code,kind,source,reference,worn)
        VALUES ($1,'veteran-avatar','avatar','season',$2,TRUE)",
        &[&winner.id, &id.to_string()],
    )
    .await
    .unwrap();
    let input = json!({"winnerName":"Winner"});
    let change = json!({"seasonId":id,"destinationId":receiver.id});
    for who in [&winner, &receiver] {
        let (status, _, response) = ask(&app, who, "", "", Value::Null).await;
        assert_eq!(status, 200);
        assert_eq!(
            response["data"],
            json!({"enabled":false, "prizes":[], "destination":null})
        );
    }
    let refused = ask(&app, &receiver, "/prepare", "", input.clone()).await;
    assert_eq!(refused.0, 409);
    assert_eq!(refused.1, "");
    assert_eq!(refused.2["code"], "prize_invalid");
    assert_eq!(
        refused.2,
        ask(
            &app,
            &receiver,
            "/prepare",
            "",
            json!({"winnerName":"Unknown"})
        )
        .await
        .2
    );
    sql.batch_execute(
        "UPDATE universes SET game_settings = game_settings ||
        jsonb_build_object('gameplay.season_prize_transfers_enabled', 'true'),
        game_settings_revision=game_settings_revision+1 WHERE id=1",
    )
    .await
    .unwrap();
    assert_eq!(
        ask(&app, &receiver, "", "", Value::Null).await.2["data"]["enabled"],
        true
    );
    assert_eq!(
        ask(&app, &other, "/prepare", "", input.clone()).await.0,
        409
    );
    let (status, proof, result) = ask(&app, &receiver, "/prepare", "", input.clone()).await;
    assert_eq!(status, 200, "{result}");
    assert!(!proof.is_empty() && !result.to_string().contains(&proof));
    let (_, _, list) = ask(&app, &winner, "", &proof, Value::Null).await;
    assert_eq!(list["data"]["enabled"], true);
    assert_eq!(list["data"]["destination"]["id"], receiver.id, "{list}");
    assert_eq!(list["data"]["prizes"][0]["darkMatter"], 123);
    assert_eq!(
        ask(&app, &winner, "/transfer", "", change.clone()).await.0,
        409
    );
    assert_eq!(
        ask(&app, &other, "/transfer", &proof, change.clone())
            .await
            .0,
        409
    );
    let (_, fresh, _) = ask(&app, &receiver, "/prepare", "", input.clone()).await;
    assert_eq!(
        ask(&app, &winner, "/transfer", &proof, change.clone())
            .await
            .0,
        409
    );
    sql.execute(
        "INSERT INTO player_cosmetics(user_id,cosmetic_code,kind,source)
        VALUES ($1,'veteran-avatar','avatar','purchase')",
        &[&receiver.id],
    )
    .await
    .unwrap();
    let blocked = ask(&app, &winner, "/transfer", &fresh, change.clone()).await;
    assert_eq!(blocked.2["code"], "prize_cosmetic", "{blocked:?}");
    sql.execute(
        "DELETE FROM player_cosmetics WHERE user_id=$1",
        &[&receiver.id],
    )
    .await
    .unwrap();
    let (a, b) = tokio::join!(
        ask(&app, &winner, "/transfer", &fresh, change.clone()),
        ask(&app, &winner, "/transfer", &fresh, change.clone())
    );
    assert!(
        matches!((a.0, b.0), (200, 409) | (409, 200)),
        "{:?} {:?}",
        a.2,
        b.2
    );
    let ledger=sql.query("SELECT user_id,amount FROM dark_matter_ledger WHERE kind='season_transfer' ORDER BY amount",&[]).await.unwrap();
    assert_eq!(ledger.len(), 2);
    assert_eq!(ledger[0].get::<_, i32>(0), winner.id);
    assert_eq!(ledger[0].get::<_, i32>(1), -123);
    assert_eq!(ledger[1].get::<_, i32>(0), receiver.id);
    assert_eq!(ledger[1].get::<_, i32>(1), 123);
    let row = sql
        .query_one(
            "SELECT user_id,worn FROM player_cosmetics WHERE cosmetic_code='veteran-avatar'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, i32>(0), receiver.id);
    assert!(!row.get::<_, bool>(1));
    let (_, again, _) = ask(&app, &receiver, "/prepare", "", input).await;
    assert_eq!(ask(&app, &winner, "/transfer", &again, change).await.0, 409);
    let (_, _, list) = ask(&app, &winner, "", &again, Value::Null).await;
    assert_eq!(list["data"]["prizes"], json!([]));
}
