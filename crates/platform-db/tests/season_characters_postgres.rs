//! Same-shard seasonal characters, invitation/review gates and ownership.
mod privacy_support;

use platform_auth::AcceptedTerms;
use platform_db::{AccountCreateError, RegistrationDetails, RegistrationUniverseError};
use platform_testkit::TestDatabase;
use privacy_support::{erase, ADMINS};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn season_characters_have_one_owner_and_independent_starting_state() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let database = db.database();
    sql.batch_execute(
        "INSERT INTO users (id,universe_id,username,email,password_hash,email_verified)
         VALUES (901,1,'AdminOne','one@example.test','!test!',true),
                (902,1,'AdminTwo','two@example.test','!test!',true),
                (903,1,'Outside','outside@example.test','!test!',false),
                (904,1,'Owner','owner@example.test','!test!',true);",
    )
    .await
    .unwrap();
    let world: i64 = sql.query_one(
        "INSERT INTO universes (name, speed, registration_open, invitation_only, approval_required)
         VALUES ('Arena', 1, TRUE, TRUE, TRUE) RETURNING id", &[],
    ).await.unwrap().get(0);
    let season:i32 = sql.query_one(
        "INSERT INTO ladders(code,name,description,universe_id,category,basis,rewards,start_time,end_time)
         VALUES('arena','Arena','Contest',$1,'total','score','[]',now()+interval '1 hour',now()+interval '1 day') RETURNING id",
        &[&world],
    ).await.unwrap().get(0);
    let details = RegistrationDetails {
        accepted_terms: Some(AcceptedTerms {
            version: "2026".to_owned(),
            minimum_age: 16,
        }),
        ..Default::default()
    };
    let join =
        |owner, sid, name, details| database.join_season_world(owner, world, sid, name, details);
    assert!(join(904, season, "Pilot", &details).await.is_err());
    sql.execute(
        "UPDATE universes SET season_id=$1,launch_at=now()+interval '1 hour',
                 preregistration_open=true, season_price=200 WHERE id=$2",
        &[&season, &world],
    )
    .await
    .unwrap();
    sql.execute(
        "INSERT INTO universe_invitations(universe_id,token_hash,expires_at,max_uses)
        VALUES($1,$2,now()+interval '1 day',3)",
        &[&world, &vec![12_u8; 32]],
    )
    .await
    .unwrap();
    let lobby = database.lobby_worlds(904, 904).await.unwrap();
    let arena = row_for(&lobby, world);
    assert_eq!(arena["seasonId"], season);
    assert_eq!(arena["season"]["price"], 200);
    assert_eq!(arena["preregistration"], true);
    assert_eq!(arena["canJoin"], true);
    assert!(join(904, 0, "Pilot", &details).await.is_err());
    let before = database.season_worlds(904).await.unwrap();
    assert_eq!(before["worlds"][0]["canJoin"], true);
    assert_eq!(before["worlds"][0]["preregistration"], true);
    assert_eq!(
        join(904, season, "Pilot", &details).await,
        Err(AccountCreateError::RegistrationRefused(
            RegistrationUniverseError::InvalidInvitation
        ))
    );
    let details = RegistrationDetails {
        invitation_hash: Some(vec![12; 32]),
        ..details.clone()
    };
    assert!(join(903, season, "Pilot", &details).await.is_err());
    assert!(join(904, season + 1, "Pilot", &details).await.is_err());
    assert!(join(904, season, "Owner", &details).await.is_err());
    let (a, b) = tokio::join!(
        join(904, season, "Pilot", &details),
        join(904, season, "PilotTwo", &details)
    );
    assert!(matches!(
        (a, b),
        (Ok(()), Err(AccountCreateError::Duplicate)) | (Err(AccountCreateError::Duplicate), Ok(()))
    ));
    assert_eq!(
        database.universe_invitations(world).await.unwrap()[0].uses,
        1
    );
    let after = database.season_worlds(904).await.unwrap();
    assert_eq!(after["worlds"][0]["review"], "pending");
    assert_eq!(after["worlds"][0]["joined"], true);
    assert_eq!(after["worlds"][0]["canEnter"], false);
    assert!(!after.to_string().contains("@"));
    assert!(database
        .season_character(904, world)
        .await
        .unwrap()
        .is_none());
    sql.execute(
        "UPDATE ladders SET start_time=now()-interval '1 hour' WHERE id=$1",
        &[&season],
    )
    .await
    .unwrap();
    sql.execute(
        "UPDATE universes SET launch_at=now()-interval '1 hour' WHERE id=$1",
        &[&world],
    )
    .await
    .unwrap();
    assert!(database
        .season_character(904, world)
        .await
        .unwrap()
        .is_none());
    sql.execute(
        "UPDATE users SET registration_review='approved' WHERE season_owner_id=904",
        &[],
    )
    .await
    .unwrap();
    let player = database
        .season_character(904, world)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(player.password_hash, "!season!");
    assert!(player.email.ends_with("@season.invalid"));
    let child = player.id.parse::<i32>().unwrap();
    assert!(database
        .season_character(901, world)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        database.season_worlds(child).await.unwrap()["isSeasonPlayer"],
        true
    );
    assert!(!database.season_worlds(child).await.unwrap()["eligible"]
        .as_bool()
        .unwrap());
    assert_eq!(database.season_access(world, child).await.unwrap(), "pass");
    let starter: bool = sql
        .query_one(
            "SELECT EXISTS(SELECT FROM users c JOIN planets p ON p.user_id=c.id
         JOIN research r ON r.user_id=c.id JOIN account_terms_acceptances t ON t.user_id=c.id
         WHERE c.id=$1 AND (SELECT dark_matter FROM users WHERE id=904)=0 AND c.email_verified AND c.dark_matter=1500 AND t.terms_version='2026')",
            &[&child],
        )
        .await
        .unwrap()
        .get(0);
    assert!(starter);
    sql.execute("UPDATE users SET is_banned=true WHERE id=904", &[])
        .await
        .unwrap();
    assert!(database
        .season_character(904, world)
        .await
        .unwrap()
        .is_none());
    sql.execute("UPDATE users SET is_banned=false WHERE id=904", &[])
        .await
        .unwrap();
    sql.execute("UPDATE ladders SET closed_at=now() WHERE id=$1", &[&season])
        .await
        .unwrap();
    assert_eq!(
        database.season_worlds(904).await.unwrap()["worlds"][0]["access"],
        "ended"
    );
    assert_eq!(
        database.season_worlds(901).await.unwrap()["worlds"],
        json!([])
    );
    let export = database.privacy_export_snapshot(1, 904).await.unwrap();
    assert_eq!(export["seasonCharacters"].as_array().unwrap().len(), 1);
    let only_child = database
        .privacy_export_snapshot(world, child)
        .await
        .unwrap();
    assert!(!only_child.to_string().contains("owner@example.test"));
    for admin in ADMINS {
        db.grant_staff_role(admin, "superadmin").await;
    }
    erase(&database, &sql, 904).await;
    let erased: i64 = sql
        .query_one(
            "SELECT COUNT(*) FROM users WHERE (id=904 OR season_owner_id=904)
        AND privacy_erased_at IS NOT NULL AND password_hash='!privacy-erased!'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(erased, 2);
}

fn row_for(list: &serde_json::Value, world: i64) -> &serde_json::Value {
    list["worlds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["universeId"] == world)
        .unwrap()
}

#[tokio::test]
async fn ordinary_lobby_characters_keep_their_owners_and_signup_gates() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let database = db.database();
    sql.batch_execute(
        "INSERT INTO users(id,universe_id,username,email,password_hash,email_verified)
        VALUES(901,1,'Alpha','alpha@example.test','!test!',true),
              (902,1,'Beta','beta@example.test','!test!',true),
              (903,1,'Gamma','gamma@example.test','!test!',false)",
    )
    .await
    .unwrap();
    let world:i64=sql.query_one("INSERT INTO universes(name,description,speed,state,registration_open,invitation_only,approval_required)
        VALUES('Aurora','Normal world',2,'online',true,true,true) RETURNING id",&[]).await.unwrap().get(0);
    let closed: i64 = sql
        .query_one(
            "INSERT INTO universes(name,speed,state,registration_open)
        VALUES('Closed',1,'closed',false) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let details = RegistrationDetails {
        accepted_terms: Some(AcceptedTerms {
            version: "2026".to_owned(),
            minimum_age: 16,
        }),
        ..Default::default()
    };
    let join =
        |owner, sid, details| database.join_season_world(owner, world, sid, "AuroraPilot", details);
    let before = database.lobby_worlds(901, 901).await.unwrap();
    let primary = row_for(&before, 1);
    assert_eq!(primary["home"], true);
    assert_eq!(primary["current"], true);
    assert_eq!(primary["username"], "Alpha");
    assert_eq!(primary["canJoin"], false);
    let aurora = row_for(&before, world);
    assert_eq!(aurora["season"], json!(null));
    assert_eq!(aurora["seasonId"], 0);
    assert_eq!(aurora["description"], "Normal world");
    assert_eq!(aurora["canJoin"], true);
    assert_eq!(aurora["invitationOnly"], true);
    assert_eq!(aurora["approvalRequired"], true);
    assert_eq!(
        aurora["rules"],
        database
            .get_universe(world)
            .await
            .unwrap()
            .unwrap()
            .public_rules
    );
    assert_eq!(row_for(&before, closed)["canJoin"], false);
    assert!(!before.to_string().contains("@"));
    assert!(database
        .join_season_world(901, closed, 0, "NoEntry", &details)
        .await
        .is_err());
    assert!(database
        .join_season_world(901, 1, 0, "Home", &details)
        .await
        .is_err());
    assert!(join(901, 1, &details).await.is_err());
    assert_eq!(
        join(901, 0, &details).await,
        Err(AccountCreateError::RegistrationRefused(
            RegistrationUniverseError::InvalidInvitation
        ))
    );
    sql.execute(
        "INSERT INTO universe_invitations(universe_id,token_hash,expires_at,max_uses)
        VALUES($1,$2,now()+interval '1 day',1)",
        &[&world, &vec![12_u8; 32]],
    )
    .await
    .unwrap();
    let invite = RegistrationDetails {
        invitation_hash: Some(vec![12; 32]),
        ..details.clone()
    };
    let unsigned = RegistrationDetails {
        accepted_terms: None,
        ..invite.clone()
    };
    assert!(join(901, 0, &unsigned).await.is_err());
    assert!(join(903, 0, &invite).await.is_err());
    join(901, 0, &invite).await.unwrap();
    assert_eq!(
        join(901, 0, &invite).await,
        Err(AccountCreateError::Duplicate)
    );
    let pending = database.lobby_worlds(901, 901).await.unwrap();
    assert_eq!(row_for(&pending, world)["review"], "pending");
    assert_eq!(row_for(&pending, world)["canEnter"], false);
    assert!(database
        .season_character(901, world)
        .await
        .unwrap()
        .is_none());
    sql.execute(
        "UPDATE users SET registration_review='approved' WHERE season_owner_id=901",
        &[],
    )
    .await
    .unwrap();
    sql.execute(
        "UPDATE universes SET registration_open=false WHERE id=$1",
        &[&world],
    )
    .await
    .unwrap();
    let child = database
        .season_character(901, world)
        .await
        .unwrap()
        .unwrap()
        .id
        .parse::<i32>()
        .unwrap();
    let lobby = database.lobby_worlds(901, child).await.unwrap();
    assert_eq!(lobby["isSeasonPlayer"], true);
    assert!(row_for(&before, world)["progress"].is_null());
    assert!(row_for(&pending, world)["progress"].is_null());
    assert_eq!(row_for(&lobby, world)["progress"]["planets"], 1);
    assert_eq!(row_for(&lobby, world)["progress"]["moons"], 0);
    assert!(row_for(&lobby, world)["progress"]["points"].is_number());
    assert_eq!(row_for(&lobby, world)["current"], true);
    assert_eq!(row_for(&lobby, 1)["canEnter"], true);
    assert_eq!(row_for(&lobby, 1)["home"], true);
    assert_eq!(row_for(&lobby, 1)["current"], false);
    assert!(database.season_character(901, 1).await.unwrap().is_none());
    assert!(database.lobby_worlds(902, child).await.is_err());
    assert!(database
        .season_character(902, world)
        .await
        .unwrap()
        .is_none());
    assert!(!database
        .lobby_worlds(902, 902)
        .await
        .unwrap()
        .to_string()
        .contains("AuroraPilot"));
    assert_eq!(
        database.season_worlds(901).await.unwrap()["worlds"],
        json!([])
    );
    sql.execute("UPDATE universes SET play_hours=jsonb_build_object('timeZone','UTC','windows',
       jsonb_build_array(jsonb_build_object('days',jsonb_build_array(EXTRACT(ISODOW FROM now() AT TIME ZONE 'UTC')::int%7+1),
                'start','08:00','end','10:00'))) WHERE id=$1",&[&world]).await.unwrap();
    let outside = database.lobby_worlds(901, 901).await.unwrap();
    assert_eq!(row_for(&outside, world)["canEnter"], false);
    assert!(row_for(&outside, world)["nextOpenAt"].is_number());
    assert!(database
        .season_character(901, world)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn merge_blocks_both_home_and_sibling_character_conflicts() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let database = db.database();
    sql.batch_execute(
        "INSERT INTO universes(id,name,speed,state,registration_open)
         VALUES (951,'North',1,'online',false),(952,'South',1,'online',false);
         INSERT INTO users(id,universe_id,username,email,password_hash,email_verified,season_owner_id)
         VALUES(901,1,'Alpha','alpha@example.test','!test!',true,NULL),
               (902,951,'Beta','beta@example.test','!season!',true,901),
               (903,952,'Gamma','gamma@example.test','!season!',true,901)",
    ).await.unwrap();
    for (from, into) in [(1, 951), (952, 1), (951, 952)] {
        let plan = database.plan_universe_merge(from, into).await.unwrap();
        assert!(plan
            .blockers
            .iter()
            .any(|b| b.code == "linked_characters_collide" && b.count == 1));
    }
}
