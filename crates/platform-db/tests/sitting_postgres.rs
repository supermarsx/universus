mod fleet_support;
use fleet_support::World;
use platform_db::SittingAction::*;

#[tokio::test]
async fn sitting_is_named_limited_and_revocable() {
    let w = World::create().await;
    let db = &w.database;
    let owner = w.attacker.user_id;
    let helper = w.defender.user_id;
    let invite = || {
        Some(Invite {
            player: "Settler".into(),
        })
    };
    assert!(db.sitting(owner, invite()).await.is_err());
    w.setting("fair_play.sitting_enabled", "true").await;
    let result = db.sitting(owner, invite()).await.unwrap();
    let code = result["code"].as_str().unwrap();
    let accept = || Some(Accept { code: code.into() });
    assert!(db.sitting(w.outsider.user_id, accept()).await.is_err());
    db.sitting(helper, accept()).await.unwrap();
    assert!(db.sitting(helper, accept()).await.is_err());
    let state = db.sitting(helper, None).await.unwrap();
    let grant = state["grants"][0]["id"].as_i64().unwrap();
    assert!(state["grants"][0]["active"].as_bool().unwrap());
    assert!(db
        .sitting(w.outsider.user_id, Some(Vacation { grant }))
        .await
        .is_err());
    assert!(db
        .sitting(
            helper,
            Some(Deploy {
                grant,
                origin: w.attacker.planet_id,
                destination: w.defender.planet_id,
                speed: 100,
                command: "a".repeat(32)
            })
        )
        .await
        .is_err());
    w.setting("fair_play.sitting_vacation", "false").await;
    assert!(db.sitting(helper, Some(Vacation { grant })).await.is_err());
    w.setting("fair_play.sitting_vacation", "true").await;
    db.sitting(helper, Some(Vacation { grant })).await.unwrap();
    assert!(db.gameplay_vacation(&w.attacker.id).await.unwrap().active);
    assert!(!db.gameplay_vacation(&w.defender.id).await.unwrap().active);
    db.sitting(owner, Some(End { grant })).await.unwrap();
    assert!(db.sitting(helper, Some(Vacation { grant })).await.is_err());
    assert!(db.sitting(owner, invite()).await.is_err());
}

#[tokio::test]
async fn fair_play_exceptions_are_scoped_and_expire() {
    let w = World::create().await;
    w.setting(
        "fair_play.exceptions",
        "bash:0:2000-01-01,transfer:0:2099-12-31",
    )
    .await;
    let r = w
        .client
        .query_one(
            "SELECT fair_play_exempt($1,$2,'bash'),fair_play_exempt($1,$2,'transfer')",
            &[&w.attacker.user_id, &w.universe_id],
        )
        .await
        .unwrap();
    assert!(!r.get::<_, bool>(0));
    assert!(r.get::<_, bool>(1));
}

#[tokio::test]
async fn a_sitter_can_save_a_fleet_to_another_owned_colony() {
    let w = World::create().await;
    w.setting("fair_play.sitting_enabled", "true").await;
    let owner = w.attacker.user_id;
    let helper = w.defender.user_id;
    let invite = w
        .database
        .sitting(
            owner,
            Some(Invite {
                player: "Settler".into(),
            }),
        )
        .await
        .unwrap();
    let code = invite["code"].as_str().unwrap().to_string();
    w.database
        .sitting(helper, Some(Accept { code }))
        .await
        .unwrap();
    let grant = w.database.sitting(helper, None).await.unwrap()["grants"][0]["id"]
        .as_i64()
        .unwrap();
    let destination=w.client.query_one("INSERT INTO planets(user_id,universe_id,name,galaxy,system,position) VALUES ($1,$2,'Sitter colony',1,5,8) RETURNING id",&[&owner,&w.universe_id]).await.unwrap().get(0);
    let origin = w.attacker.planet_id;
    w.stock(origin, "cruiser=1").await;
    let task = || {
        Some(Deploy {
            grant,
            origin,
            destination,
            speed: 100,
            command: "b".repeat(32),
        })
    };
    w.setting("fair_play.sitting_deploy", "false").await;
    assert!(w.database.sitting(helper, task()).await.is_err());
    w.setting("fair_play.sitting_deploy", "true").await;
    w.database.sitting(helper, task()).await.unwrap();
    assert!(w
        .client
        .query_one("SELECT cruiser=0 FROM planets WHERE id=$1", &[&origin])
        .await
        .unwrap()
        .get::<_, bool>(0));
}
