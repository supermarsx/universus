//! The same hostile-mission checks apply to launches and previews.
mod fleet_support;
use fleet_support::World;

#[tokio::test]
async fn optional_truce_and_second_tier_respect_local_policy() {
    let w = World::create().await;
    w.setting("combat.noob_protection_enabled", "true").await;
    w.stock(w.attacker.planet_id, "cruiser = 20").await;
    let input = |key| w.mission(key, "attack", "planet", &[("cruiser", 1)]);
    assert!(!w.database.honor_enabled(&w.attacker.id).await.unwrap());
    w.setting("combat.noob_protection_hours", "24").await;
    assert_eq!(
        w.launch(input("truce")).await.unwrap_err(),
        "TargetProtected"
    );
    w.client.batch_execute(&format!(
        "UPDATE universes SET game_settings = game_settings || '{{\"combat.noob_protection_hours\":\"0\",\"combat.noob_protection_extended_points\":\"20000\"}}'::jsonb WHERE id = {};
         INSERT INTO player_scores (user_id,total_score)
             SELECT id, CASE WHEN id={} THEN 200000 ELSE 10000 END FROM users
             ON CONFLICT (user_id) DO UPDATE SET total_score=EXCLUDED.total_score;",
        w.universe_id,w.attacker.user_id
    )).await.unwrap();
    assert_eq!(
        w.launch(input("extended")).await.unwrap_err(),
        "TargetProtected"
    );
    w.setting("combat.noob_protection_extended_multiplier", "20")
        .await;
    w.launch(input("equal-boundary")).await.unwrap();
}

#[tokio::test]
async fn real_battles_score_once_and_boards_obey_visibility() {
    let w = World::create().await;
    let a = w.attacker.user_id;
    w.stock(w.attacker.planet_id, "cruiser = 20").await;
    w.stock(w.defender.planet_id, "light_fighter = 2").await;
    w.client.batch_execute(&format!(
        "UPDATE universes SET game_settings = game_settings || '{{\"combat.honor_enabled\":\"true\",\"combat.honor_cap\":\"1\"}}'::jsonb WHERE id = {};
         INSERT INTO player_scores (user_id,total_score,military_score)
             SELECT id, 100000,100000 FROM users
             ON CONFLICT (user_id) DO UPDATE SET total_score=100000,military_score=100000;",
        w.universe_id
    )).await.unwrap();
    assert!(w.database.honor_enabled(&w.attacker.id).await.unwrap());
    w.launch(w.mission("honorable", "attack", "planet", &[("cruiser", 20)]))
        .await
        .unwrap();
    w.make_due().await;
    w.tick().await;
    w.tick().await;
    let board = w.database.honor_board(a, false, None).await.unwrap();
    assert_eq!(board["honorPoints"], 1);
    assert_eq!(board["ownRank"], 1);
    assert_eq!(board["entries"][0]["id"], a);
    w.setting("combat.bandit_threshold", "1").await;
    w.client
        .batch_execute(&format!("UPDATE users SET honor_points=-1 WHERE id={a}"))
        .await
        .unwrap();
    assert_eq!(
        w.database.honor_board(a, true, None).await.unwrap()["ownRank"],
        1
    );
    w.client
        .batch_execute(&format!(
            "UPDATE users SET leaderboard_hidden=true WHERE id={a}"
        ))
        .await
        .unwrap();
    assert_eq!(
        w.database.honor_board(a, true, None).await.unwrap()["total"],
        0
    );
}
