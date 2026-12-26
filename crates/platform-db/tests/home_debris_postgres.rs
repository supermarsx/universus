//! Debris in the picture of a planet: the amounts for its owner, and the hint
//! that they changed (IMG-020, step 297).

mod fleet_support;

use fleet_support::World;
use platform_db::{HomeDebris, LiveAudience, LiveContent, LiveCursor};

/// Who was told since the cursor, and what.
async fn told(world: &World, cursor: &mut LiveCursor) -> Vec<(i32, serde_json::Value)> {
    let (events, next) = world.database.read_live_events(cursor).await.unwrap();
    *cursor = next;
    events
        .into_iter()
        .filter(|event| event.event_type == "debris.changed")
        .map(|event| match (event.audience, event.content) {
            (LiveAudience::Player { user_id, .. }, LiveContent::Hint(payload)) => {
                (user_id, payload)
            }
            _ => panic!("debris is told to one player"),
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn debris_is_told_to_its_owner_and_nobody_else() {
    let world = World::create().await;
    let owner = &world.defender;
    let (galaxy, system, position) = owner.coordinates;
    let at = format!(
        "universe_id = {} AND galaxy = {galaxy} AND system = {system} AND position = {position}",
        world.universe_id
    );
    let mut cursor = world.database.live_cursor().await.unwrap();
    let none = world.database.debris_at_planets_of(&owner.id).await;
    assert!(none.unwrap().is_empty());

    world
        .client
        .batch_execute(&format!(
            "INSERT INTO debris_fields
                 (universe_id, galaxy, system, position, metal, crystal, deuterium)
             VALUES ({}, {galaxy}, {system}, {position}, 5000, 400, 30)",
            world.universe_id
        ))
        .await
        .unwrap();
    let field = HomeDebris {
        metal: 5000,
        crystal: 400,
        deuterium: 30,
    };
    let mine = world.database.debris_at_planets_of(&owner.id).await;
    assert_eq!(mine.unwrap().get(&owner.planet_id), Some(&field));
    let others = world.database.debris_at_planets_of(&world.attacker.id);
    assert!(others.await.unwrap().is_empty());
    let hint = [(
        owner.user_id,
        serde_json::json!({ "planetId": owner.planet_id }),
    )];
    let events = told(&world, &mut cursor).await;
    assert_eq!(events, hint, "no amounts and no names");

    // Written again with the same amounts, nobody is told.
    let write = |amount: i64| format!("UPDATE debris_fields SET metal = {amount} WHERE {at}");
    world.client.batch_execute(&write(5000)).await.unwrap();
    assert_eq!(told(&world, &mut cursor).await, []);

    // Taken away by somebody else, it is told, and nothing is left.
    world
        .client
        .batch_execute(&format!(
            "UPDATE debris_fields SET metal = 0, crystal = 0, deuterium = 0 WHERE {at}"
        ))
        .await
        .unwrap();
    assert_eq!(told(&world, &mut cursor).await, hint);
    let gone = world.database.debris_at_planets_of(&owner.id).await;
    assert!(gone.unwrap().is_empty());

    // A field where no planet is concerns nobody's picture.
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES ({}, {galaxy}, {system} + 77, 15, 9000, 9000)",
            world.universe_id
        ))
        .await
        .unwrap();
    assert_eq!(told(&world, &mut cursor).await, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aftermath_tracks_only_the_newest_readable_planet_report() {
    let world = World::create().await;
    let owner = &world.defender;
    let add = |defender: i32, age: i32| {
        format!(
        "INSERT INTO combat_reports(universe_id,attacker_id,defender_id,planet_galaxy,planet_system,planet_position,
            rounds,winner,attacker_losses,defender_losses,target_kind,target_planet_id,fought_at)
         SELECT universe_id,{}, {defender},galaxy,system,position,'[]','draw','{{}}','{{}}','planet',id,
                NOW() - INTERVAL '{age} seconds' FROM planets WHERE id={}
         RETURNING id,FLOOR(EXTRACT(EPOCH FROM fought_at))::BIGINT",
        world.attacker.user_id,owner.planet_id)
    };
    let insert = async |defender, age| {
        let row = world
            .client
            .query_one(&add(defender, age), &[])
            .await
            .unwrap();
        (row.get::<_, i32>(0), row.get::<_, i64>(1))
    };
    let latest = async || {
        world
            .database
            .home_scenes(&owner.id, true)
            .await
            .unwrap()
            .latest_battle_at
            .get(&owner.planet_id)
            .copied()
    };
    insert(owner.user_id, 21601).await;
    insert(world.outsider.user_id, 1).await;
    assert_eq!(latest().await, None);
    let (id, at) = insert(owner.user_id, 10).await;
    let (_, earlier) = insert(owner.user_id, 1700).await;
    assert_eq!(latest().await, Some(at));
    assert!(world
        .database
        .home_scenes(&world.attacker.id, true)
        .await
        .unwrap()
        .latest_battle_at
        .is_empty());
    assert!(world
        .database
        .debris_at_planets_of(&owner.id)
        .await
        .unwrap()
        .is_empty());
    world
        .client
        .execute("DELETE FROM combat_reports WHERE id=$1", &[&id])
        .await
        .unwrap();
    assert_eq!(latest().await, Some(earlier));
}
