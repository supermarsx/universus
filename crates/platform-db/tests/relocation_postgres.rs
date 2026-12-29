mod fleet_support;

use fleet_support::World;
use platform_db::{PlanetRelocation, PremiumShopError as Error};

#[tokio::test]
async fn relocation_is_scoped_timed_and_paid_exactly_once() {
    let mut world = World::create().await;
    let player = &world.attacker;
    let user = player.user_id;
    let planet = player.planet_id;
    let (from_galaxy, from_system, from_position) = player.coordinates;
    let db = &world.database;
    let preview = || db.planet_relocation(user, planet, None);
    let mut r = PlanetRelocation {
        command_id: "order1".into(),
        from_galaxy,
        from_system,
        from_position,
        galaxy: 1,
        system: 2,
        position: 5,
        cost: 0,
    };
    assert_eq!(preview().await.unwrap()["enabled"], false);
    assert!(matches!(
        db.planet_relocation(user, planet, Some(&r)).await,
        Err(Error::Conflict("relocation_disabled"))
    ));
    assert!(matches!(
        db.planet_relocation(world.defender.user_id, planet, None)
            .await,
        Err(Error::NotFound(_))
    ));
    world.setting("planets.relocation_enabled", "true").await;
    let q = preview().await.unwrap();
    assert_eq!(q["hours"], 48);
    assert_eq!(q["eligible"], true, "{q}");
    world
        .client
        .batch_execute(&format!(
            "UPDATE users SET created_at=now()-interval '48 hours' WHERE id={user}"
        ))
        .await
        .unwrap();
    assert_eq!(preview().await.unwrap()["reason"], "relocation_expired");
    assert!(matches!(
        db.planet_relocation(user, planet, Some(&r)).await,
        Err(Error::Conflict("relocation_expired"))
    ));
    world.setting("planets.relocation_hours", "0").await;
    world.setting("planets.relocation_cost", "50").await;
    let tx = world.client.transaction().await.unwrap();
    platform_db::post_dark_matter(&tx, world.universe_id, user, 100, "achievement", "prize")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let balance = preview().await.unwrap()["balance"].as_i64().unwrap();
    assert!(matches!(
        db.planet_relocation(user, planet, Some(&r)).await,
        Err(Error::Conflict("relocation_changed"))
    ));
    r.cost = 50;
    r.system = 1;
    r.position = world.defender.coordinates.2;
    assert!(matches!(
        db.planet_relocation(user, planet, Some(&r)).await,
        Err(Error::Conflict("relocation_taken"))
    ));
    r.position = 0;
    assert!(matches!(
        db.planet_relocation(user, planet, Some(&r)).await,
        Err(Error::Conflict("relocation_position"))
    ));
    assert_eq!(preview().await.unwrap()["balance"], balance);
    r.system = 2;
    r.position = 5;
    let (a, b) = tokio::join!(
        db.planet_relocation(user, planet, Some(&r)),
        db.planet_relocation(user, planet, Some(&r))
    );
    let result = a.unwrap();
    assert_eq!(result, b.unwrap());
    assert_eq!(result["balance"], balance - 50);
    assert_eq!(result["reason"], "relocation_limit");
    assert_eq!(result["position"], 5);
    assert_eq!(
        world
            .number("SELECT count(*) FROM planet_relocations")
            .await,
        1
    );
    assert_eq!(
        world
            .number("SELECT count(*) FROM dark_matter_ledger WHERE kind='planet_relocation'")
            .await,
        1
    );
    world.setting("planets.relocation_limit", "0").await;
    world
        .setting("planets.relocation_cooldown_hours", "2")
        .await;
    assert_eq!(preview().await.unwrap()["reason"], "relocation_cooldown");
    world
        .setting("planets.relocation_cooldown_hours", "0")
        .await;
    world.setting("planets.relocation_cost", "0").await;
    let back = PlanetRelocation {
        command_id: "order2".into(),
        from_galaxy: 1,
        from_system: 2,
        from_position: 5,
        galaxy: from_galaxy,
        system: from_system,
        position: from_position,
        cost: 0,
    };
    let moved = db
        .planet_relocation(user, planet, Some(&back))
        .await
        .unwrap();
    assert_eq!(moved["balance"], balance - 50);
    assert_eq!(moved["eligible"], true);
    world.setting("planets.relocation_cost", "1000000").await;
    assert_eq!(preview().await.unwrap()["reason"], "relocation_funds");
    world
        .setting("auth.require_2fa_for_purchases", "true")
        .await;
    assert_eq!(
        preview().await.unwrap()["reason"],
        "relocation_verification"
    );
    world.setting("planets.relocation_cost", "0").await;
    world.stock(planet, "cruiser = 1").await;
    let flight = world.mission("attack", "attack", "planet", &[("cruiser", 1)]);
    world.launch(flight).await.unwrap();
    assert_eq!(preview().await.unwrap()["reason"], "relocation_busy");
    let target = &world.defender;
    let incoming = db
        .planet_relocation(target.user_id, target.planet_id, None)
        .await
        .unwrap();
    assert_eq!(incoming["reason"], "relocation_busy");
}
