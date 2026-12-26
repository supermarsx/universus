//! Reproduce the load audit's post-battle moon losses independently of chance.
//! Exercise the real fleet and battle triggers with just the columns they read.
use platform_testkit::TestServer;

#[tokio::test(flavor = "multi_thread")]
async fn moon_losses_require_matching_evidence() {
    let server = TestServer::start().await;
    let database = server.create_empty_database().await;
    let client = database.client().await;
    let sql = include_str!("../src/ledger.sql");
    let schema = sql.split_once("-- Planets and moons").unwrap().0;
    let triggers = &sql[sql
        .find("CREATE FUNCTION load_ledger.fleet_ships()")
        .unwrap()..sql.find("-- The report itself").unwrap()];
    client.batch_execute(schema).await.unwrap();
    client.batch_execute("
        CREATE TABLE fleets(id int, universe_id int, user_id int, mission_type text, target_moon_id int);
        CREATE TABLE fleet_mission_ships(fleet_id int, ship_type text, current_count bigint);
        CREATE TABLE combat_reports(id serial, target_kind text, fleet_id int, attacker_id int,
            universe_id int, target_moon_id int, winner text, attacker_forces jsonb,
            attacker_losses jsonb, defender_losses jsonb, defense_rebuilt jsonb,
            moon_destruction jsonb, loot_metal bigint, loot_crystal bigint, loot_deuterium bigint,
            debris_metal bigint default 0, debris_crystal bigint default 0);
    ").await.unwrap();
    client.batch_execute(triggers).await.unwrap();

    const MISSING: [i64; 4] = [-1, -50000, -50000, -122500];
    const LOOT: [i64; 4] = [0, -50000, -50000, -122500];
    for (case, expected) in [
        ("reported", [0; 4]),
        ("missing report", MISSING),
        ("ordinary attack", MISSING),
        ("extra loss", [0, -9, 0, 0]),
        ("wrong moon", LOOT),
        ("wrong loot", LOOT),
        ("extra ship missing", [-2, -50000, -50000, -122500]),
        ("escort survived", LOOT),
        ("partial loss", LOOT),
        ("battle and attempt losses", [0; 4]),
    ] {
        let ships = match case {
            "extra ship missing" | "partial loss" | "battle and attempt losses" => 2,
            _ => 1,
        };
        let battle = i32::from(case == "battle and attempt losses");
        let mission = if case == "ordinary attack" {
            "attack"
        } else {
            "destroy"
        };
        let left = i32::from(case == "partial loss");
        let escort = if case == "escort survived" {
            ",(32764,'cruiser',1)"
        } else {
            ""
        };
        let moon = if case == "wrong moon" { 77 } else { 45 };
        let loot = if case == "wrong loot" { 40000 } else { 50000 };
        let extra = if case == "extra loss" { 9 } else { 0 };
        let attempt = if case == "missing report" {
            "NULL".to_string()
        } else {
            format!(
                "'{}'",
                serde_json::json!({
                    "moonDestroyed": false, "deathstarsLost": 1,
                    "deathstars": ships - battle, "fleetDestroyed": left == 0,
                })
            )
        };
        client.batch_execute(&format!(r#"
            BEGIN;
            INSERT INTO fleets VALUES(32764,1,1,'{mission}',45);
            INSERT INTO fleet_mission_ships VALUES(32764,'deathstar',{ships}){escort};
            DELETE FROM load_ledger.units;
            UPDATE fleet_mission_ships SET current_count={left} WHERE ship_type='deathstar';
            SELECT load_ledger.note('moon',{moon},-50000,-50000,-122500);
            INSERT INTO combat_reports(target_kind,fleet_id,attacker_id,universe_id,target_moon_id,
                winner,attacker_forces,attacker_losses,moon_destruction,loot_metal,loot_crystal,loot_deuterium)
            VALUES('moon',32764,1,1,45,'attacker','{{"deathstar":{ships}}}','{{"deathstar":{battle}}}',
                {attempt},{loot},50000,122500);
            SELECT load_ledger.note('moon',45,-{extra},0,0);
        "#)).await.unwrap();
        let row = client.query_one(
            "SELECT (SELECT sum(amount)::bigint FROM load_ledger.units),
             sum(metal)::bigint, sum(crystal)::bigint, sum(deuterium)::bigint FROM load_ledger.stock",
            &[],
        ).await.unwrap();
        let actual: [i64; 4] = std::array::from_fn(|i| row.get(i));
        assert_eq!(actual, expected, "{case}");
        client.batch_execute("ROLLBACK").await.unwrap();
    }
}
