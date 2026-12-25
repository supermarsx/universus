//! PostgreSQL gives demolition the same ownership, settlement and command
//! semantics as orders, including duplicate requests arriving together.
mod fleet_support;

use fleet_support::World;
use platform_db::GameplayWriteError as Error;

fn conflict(key: &str) -> Result<i32, Error> {
    Err(Error::Conflict(key.to_string()))
}

#[tokio::test]
async fn demolition_is_atomic_scoped_and_replayable() {
    let world = World::create().await;
    let db = &world.database;
    let player = &world.attacker;
    let id = &player.id;
    let planet = player.planet_id.to_string();
    let demolish = |expected, command| {
        db.gameplay_demolish_building(id, &planet, None, "metal_mine", expected, command)
    };
    let client = &world.client;
    client.batch_execute(&format!(
        "UPDATE planets SET metal_mine = 2 WHERE id = {planet};
         INSERT INTO construction_queue (planet_id, building_type, level, end_time, metal_cost, crystal_cost, deuterium_cost, status)
         VALUES ({planet}, 'metal_mine', 2, now(), 1700, 200, 150, 'completed');
         INSERT INTO player_scores (user_id,total_score,economy_score,economy_remainder)
         VALUES ({id},5,5,50) ON CONFLICT (user_id) DO UPDATE SET total_score=5, economy_score=5, economy_remainder=50;"
    )).await.unwrap();
    assert_eq!(
        db.gameplay_demolition_state(id, &planet, None)
            .await
            .unwrap(),
        (true, false)
    );
    assert_eq!(
        db.gameplay_demolish_building(&world.defender.id, &planet, None, "metal_mine", 2, "other")
            .await,
        Err(Error::NotFound)
    );
    assert_eq!(demolish(1, "wrong").await, Err(Error::StaleState));
    assert!(matches!(demolish(0, "zero").await, Err(Error::Invalid(_))));
    assert!(matches!(demolish(2, "").await, Err(Error::Invalid(_))));
    client.execute("UPDATE universes SET game_settings = game_settings || '{\"buildings.demolition_enabled\":false}'::jsonb WHERE id = $1", &[&world.universe_id]).await.unwrap();
    assert_eq!(
        db.gameplay_demolition_state(id, &planet, None)
            .await
            .unwrap(),
        (false, false)
    );
    assert_eq!(demolish(2, "same").await, conflict("demolition_disabled"));
    client.execute("UPDATE universes SET game_settings = game_settings - 'buildings.demolition_enabled' WHERE id = $1", &[&world.universe_id]).await.unwrap();
    let (a, b) = tokio::join!(demolish(2, "same"), demolish(2, "same"));
    assert_eq!((a, b), (Ok(1), Ok(1)));
    assert_eq!(demolish(2, "new").await, Err(Error::StaleState));
    assert!(matches!(demolish(1, "same").await, Err(Error::Conflict(_))));
    let row = client.query_one("SELECT metal_mine, metal, crystal, deuterium, total_score, economy_score, economy_remainder
        FROM planets JOIN player_scores USING(user_id) WHERE planets.id=$1", &[&player.planet_id]).await.unwrap();
    assert_eq!(row.get::<_, i32>(0), 1);
    assert_eq!(
        [1, 2, 3, 4, 5].map(|i| row.get::<_, i64>(i)),
        [1_000_000, 1_000_000, 100_000_000, 3, 3]
    );
    assert_eq!(row.get::<_, i32>(6), 0);
    let (a, b) = tokio::join!(demolish(1, "one"), demolish(1, "two"));
    assert!(matches!(
        (a, b),
        (Ok(0), Err(Error::StaleState)) | (Err(Error::StaleState), Ok(0))
    ));
    assert_eq!(demolish(2, "same").await, Ok(1));
}

#[tokio::test]
async fn demolition_checks_capacity_work_and_building_dependencies() {
    let world = World::create().await;
    let db = &world.database;
    let player = &world.attacker;
    let id = &player.id;
    let planet = player.planet_id.to_string();
    let demolish =
        |key, level| db.gameplay_demolish_building(id, &planet, None, key, level, "retry");
    let client = &world.client;
    client
        .batch_execute(&format!(
        "UPDATE planets SET metal_storage = 1, shipyard = 1, robotics_factory = 2, missile_silo = 2,
            interplanetary_missile = 6, terraformer = 1, metal_mine = fields_base,
            space_dock = 1 WHERE id = {planet};
         INSERT INTO space_dock_wrecks (planet_id, user_id, ships, expires_at)
         VALUES ({planet}, {id}, '{{\"cruiser\":1}}', now() + interval '1 day');"
    ))
        .await
        .unwrap();
    for (building, level, reason) in [
        ("metal_storage", 1, "demolition_storage"),
        ("robotics_factory", 2, "demolition_dependency"),
        ("shipyard", 1, "demolition_dependency"),
        ("missile_silo", 2, "demolition_silo"),
        ("terraformer", 1, "demolition_fields"),
        ("space_dock", 1, "demolition_wrecks"),
    ] {
        assert_eq!(
            demolish(building, level).await,
            conflict(reason),
            "{building}"
        );
    }
    for (table, sql) in [
        ("construction_queue",format!("INSERT INTO construction_queue (planet_id,building_type,level,end_time,metal_cost,crystal_cost,deuterium_cost,status,paid)
          VALUES ({planet},'solar_plant',1,now(),0,0,0,'waiting',false)")),
        ("shipyard_queue",format!("INSERT INTO shipyard_queue (planet_id,unit_type,quantity,end_time,metal_cost,crystal_cost,deuterium_cost,status)
          VALUES ({planet},'small_cargo',1,now(),1,1,1,'queued')")),
        ("research_queue",format!("INSERT INTO research_queue (user_id,planet_id,research_type,level,end_time,metal_cost,crystal_cost,deuterium_cost,status)
          VALUES ({id},{planet},'energy_technology',1,now(),1,1,1,'queued')")),
    ] {
        client.batch_execute(&sql).await.unwrap();
        assert_eq!(db.gameplay_demolition_state(id,&planet,None).await.unwrap(),(true,true),"{table}");
        assert_eq!(demolish("metal_storage",1).await,conflict("demolition_busy"));
        client.batch_execute(&format!("DELETE FROM {table}")).await.unwrap();
    }
    client.batch_execute(&format!(
        "WITH remote AS (
            INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
            VALUES ({id}, {}, 'Research', 1, 2, 4) RETURNING id
        )
        INSERT INTO research_queue (user_id, planet_id, research_type, level, end_time,
                                    metal_cost, crystal_cost, deuterium_cost, status, linked_planet_ids)
        SELECT {id}, remote.id, 'energy_technology', 1, now(), 1, 1, 1, 'queued', ARRAY[{planet}]
        FROM remote", world.universe_id
    )).await.unwrap();
    assert_eq!(
        demolish("metal_storage", 1).await,
        conflict("demolition_busy")
    );
    client
        .batch_execute(&format!(
            "DELETE FROM research_queue;
         UPDATE planets SET metal=0, last_resource_update=clock_timestamp() - interval '1 hour'
         WHERE id={planet}"
        ))
        .await
        .unwrap();
    assert_eq!(demolish("metal_storage", 1).await, Ok(0));
    assert!(
        client
            .query_one(
                "SELECT metal FROM planets WHERE id=$1",
                &[&player.planet_id]
            )
            .await
            .unwrap()
            .get::<_, i64>(0)
            > 0
    );
}

#[tokio::test]
async fn demolition_respects_moon_ownership_fields_and_vacation() {
    let world = World::create().await;
    let db = &world.database;
    let player = &world.attacker;
    let id = &player.id;
    let moon = world.moon_for(player, 5000).await.to_string();
    let demolish =
        |key, level| db.gameplay_demolish_building(id, "", Some(&moon), key, level, "moon");
    let client = &world.client;
    client
        .batch_execute(&format!(
            "UPDATE moons SET lunar_base=2, moon_robotics_factory=4 WHERE id={moon}"
        ))
        .await
        .unwrap();
    assert_eq!(
        db.gameplay_demolition_state(id, "", Some(&moon))
            .await
            .unwrap(),
        (true, false)
    );
    assert_eq!(
        db.gameplay_demolish_building(
            &world.defender.id,
            "",
            Some(&moon),
            "lunar_base",
            2,
            "other"
        )
        .await,
        Err(Error::NotFound)
    );
    assert_eq!(
        db.gameplay_demolish_building(
            id,
            &world.defender.planet_id.to_string(),
            Some(&moon),
            "lunar_base",
            2,
            "other"
        )
        .await,
        Err(Error::NotFound)
    );
    assert!(matches!(
        demolish("metal_mine", 1).await,
        Err(Error::Invalid(_))
    ));
    assert_eq!(
        demolish("lunar_base", 2).await,
        conflict("demolition_fields")
    );
    client
        .batch_execute(&format!(
            "UPDATE moons SET lunar_base=1, moon_robotics_factory=1 WHERE id={moon}"
        ))
        .await
        .unwrap();
    assert_eq!(
        demolish("lunar_base", 1).await,
        conflict("demolition_dependency")
    );
    db.gameplay_start_vacation(id).await.unwrap();
    assert!(
        matches!(demolish("robotics_factory",1).await,Err(Error::Conflict(reason)) if reason.contains("vacation"))
    );
    client
        .batch_execute(&format!(
            "UPDATE users SET vacation_started_at=now()-interval '3 days' WHERE id={id}"
        ))
        .await
        .unwrap();
    db.gameplay_end_vacation(id).await.unwrap();
    assert_eq!(demolish("robotics_factory", 1).await, Ok(0));
    assert_eq!(
        db.gameplay_demolish_building(id, "", Some(&moon), "lunar_base", 1, "last")
            .await,
        Ok(0)
    );
}
