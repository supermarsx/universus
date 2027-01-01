mod bot_support;
use bot_support::Yard;
use platform_db::{AccountCreateInput, Database, GameplayPlanetRow};
async fn home(game: &Database, name: &str, universe_id: i64) -> GameplayPlanetRow {
    let account = game
        .register_account_in_universe(
            AccountCreateInput {
                username: name.into(),
                email: format!("{name}@example.test"),
                password_hash: "!test!".into(),
            },
            Some(universe_id),
        )
        .await
        .unwrap();
    let planet = game
        .gameplay_planets_for_user(&account.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(planet.universe_id, universe_id);
    planet
}
#[tokio::test]
async fn optional_specializations() {
    let site = Yard::create().await;
    let game = &site.database;
    let a = home(game, "FirstShip", 1).await;
    let b = home(game, "NextShip", 1).await;
    let u: i32 = a.user_id.parse().unwrap();
    let v: i32 = b.user_id.parse().unwrap();
    let p: i32 = a.id.parse().unwrap();
    let q: i32 = b.id.parse().unwrap();
    assert_eq!(
        game.specializations(u).await.unwrap()["playerEnabled"],
        false
    );
    assert_eq!(game.auction(u).await.unwrap()["enabled"], false);
    assert!(game.specialize(u, "collector").await.is_err());
    site.run(&format!("UPDATE users SET email_verified=true WHERE id IN ({u},{v});
        INSERT INTO alliances(name,tag,founder_id) VALUES('TrialCompany','TRC',{u});
        UPDATE users SET alliance_id=(SELECT id FROM alliances WHERE tag='TRC') WHERE id IN ({u},{v});
        UPDATE universes SET game_settings=game_settings||jsonb_build_object('gameplay.player_classes',true,
        'gameplay.auctioneer',true,'gameplay.alliance_classes',true) WHERE id=1;")).await;
    game.specialize(u, "collector").await.unwrap();
    assert!(game.specialize(u, "general").await.is_err());
    assert!(game.specialize(v, "trader").await.is_err());
    game.specialize(u, "trader").await.unwrap();
    game.specialize(v, "general").await.unwrap();
    assert_eq!(game.specializations(v).await.unwrap()["alliance"], "trader");
    let count = || async {
        site.client.query_one("SELECT COUNT(*) FROM gameplay_modifiers WHERE user_id=$1 AND source LIKE 'class:%' AND ends_at IS NULL",&[&u]).await.unwrap().get::<_,i64>(0)
    };
    assert_eq!(count().await, 8);
    site.run("UPDATE universes SET game_settings='{}' WHERE id=1")
        .await;
    assert_eq!(count().await, 0);
    site.run("UPDATE universes SET game_settings=jsonb_build_object('gameplay.player_classes',true,'gameplay.auctioneer',true) WHERE id=1").await;
    assert_eq!(count().await, 5);
    let close = game.auction(u).await.unwrap()["close"].as_i64().unwrap();
    assert!(game.auction_bid(u, q, close, 30).await.is_err());
    assert!(game.auction_bid(u, p, close - 3600, 30).await.is_err());
    game.auction_bid(u, p, close, 30).await.unwrap();
    assert!(game.auction_bid(u, p, close, 30).await.is_err());
    assert!(game.auction_bid(v, q, close, 29).await.is_err());
    game.auction_bid(v, q, close, 45).await.unwrap();
    assert_eq!(game.auction(v).await.unwrap()["leading"], true);
    assert_eq!(game.auction(u).await.unwrap()["bid"], 45);
}

#[tokio::test]
async fn offline_storage_alerts_are_projected_and_rearmed() {
    let site = Yard::create().await;
    let game = &site.database;
    let a = home(game, "OrbitalOre", 1).await;
    let user: i32 = a.user_id.parse().unwrap();
    let planet: i32 = a.id.parse().unwrap();
    let count = || async {
        game.list_notifications(user, false, 50)
            .await
            .unwrap()
            .into_iter()
            .filter(|item| item.type_name.starts_with("storage_"))
            .count()
    };
    site.run(&format!("UPDATE planets SET metal=8999, crystal=10000, last_resource_update=now()-interval '1 hour' WHERE id={planet}")).await;
    game.check_storage_alerts(50).await.unwrap();
    assert_eq!(count().await, 2);
    site.run(&format!(
        "UPDATE planets SET storage_due=now() WHERE id={planet}"
    ))
    .await;
    game.check_storage_alerts(50).await.unwrap();
    assert_eq!(count().await, 2);
    site.run(&format!("UPDATE planets SET metal=10001 WHERE id={planet}"))
        .await;
    game.check_storage_alerts(50).await.unwrap();
    assert_eq!(count().await, 3);
    site.run(&format!("UPDATE planets SET metal=500 WHERE id={planet}"))
        .await;
    game.check_storage_alerts(50).await.unwrap();
    site.run(&format!("UPDATE planets SET metal=9010 WHERE id={planet}"))
        .await;
    game.check_storage_alerts(50).await.unwrap();
    assert_eq!(count().await, 4);
}
