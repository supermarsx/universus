//! Rankings, profiles and achievements over HTTP, with PostgreSQL. With Redis,
//! see `ranking_cache_postgres.rs`. The rules are tested in
//! `leaderboard_postgres.rs` and `achievements_postgres.rs` of platform-db.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use axum::Router;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};

async fn read(app: &Router, uri: &str, actor: &Actor) -> Value {
    let (status, body) = call(app, "GET", uri, actor, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

async fn run(db: &TestDatabase, sql: &str) {
    db.client().await.batch_execute(sql).await.unwrap();
}

async fn give_scores(db: &TestDatabase, scores: &[(i32, i64)]) {
    for (user_id, score) in scores {
        run(
            db,
            &format!(
                "INSERT INTO player_scores (user_id, total_score, economy_score)
                 VALUES ({user_id}, {score}, {score})
                 ON CONFLICT (user_id) DO UPDATE SET total_score = {score}, economy_score = {score}"
            ),
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_own_account_is_the_stored_one() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let boss = sign_in(&db, "Boss", "superadmin").await;
    give_scores(&db, &[(ada.id, 77), (boss.id, 500)]).await;
    run(
        &db,
        &format!(
            "INSERT INTO research (user_id) VALUES ({id}) ON CONFLICT DO NOTHING;
             UPDATE research SET energy_technology = 6 WHERE user_id = {id};
             INSERT INTO player_cosmetics(user_id, cosmetic_code, kind, source, worn)
             VALUES ({id}, 'catpilot-avatar', 'avatar', 'matrix', TRUE);",
            id = ada.id
        ),
    )
    .await;
    let database = db.database();
    let before = database.own_account(ada.id).await.unwrap().unwrap();
    database.grant_achievement(ada.id, 1, "test").await.unwrap();
    let dark_matter = json!(before.dark_matter + 500);
    let me = read(&app, "/api/users/me", &ada).await;
    assert_eq!(me["id"], ada.id);
    assert_eq!(me["user"], me["data"]);
    assert_eq!(me["username"], "Ada");
    assert_eq!(me["avatar"], "catpilot-avatar");
    assert_eq!(
        read(&app, "/api/leaderboard", &boss).await["data"]["entries"][1]["avatar"],
        "catpilot-avatar"
    );
    assert_eq!(
        (&me["darkMatter"], &me["darkMatterBalance"]),
        (&dark_matter, &dark_matter)
    );
    assert_eq!(me["research"]["energy_technology"], 6);
    assert_eq!(me["research"]["user_id"], Value::Null);
    assert_eq!(me["scores"]["total"], 77);
    assert_eq!(me["ranks"]["total"], 2, "playing staff are ranked");
    assert_eq!(me["isAdmin"], false);
    let me = read(&app, "/api/users/me", &boss).await;
    assert_eq!(
        (&me["isAdmin"], &me["ranks"]["total"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(me["role"], "superadmin");

    let list = read(&app, "/api/users/leaderboard", &ada).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(
        (&list[1]["username"], &list[1]["total_score"]),
        (&json!("Ada"), &json!(77))
    );
}

#[tokio::test]
async fn passive_refresh_does_not_count_as_player_input() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let sql = db.client().await;
    sql.execute(
        "UPDATE auth_sessions SET last_used_at=now()-INTERVAL '10 minutes'",
        &[],
    )
    .await
    .unwrap();
    let seen = async |id: i32| {
        sql.query_one(
            "SELECT last_interaction_at IS NOT NULL, last_used_at > now()-INTERVAL '1 minute'
            FROM auth_sessions WHERE user_id=$1",
            &[&id],
        )
        .await
        .unwrap()
    };
    read(&app, "/api/users/me", &ada).await;
    read(&app, "/api/universe-feed/unread", &ada).await;
    let idle = seen(ada.id).await;
    assert!(!idle.get::<_, bool>(0));
    assert!(idle.get::<_, bool>(1));
    let (status, reply) = call(
        &app,
        "POST",
        "/api/users/me/interaction",
        &ada,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert!(seen(ada.id).await.get::<_, bool>(0));
    assert!(!seen(ben.id).await.get::<_, bool>(0));
}

#[tokio::test]
async fn quick_start_is_per_account_and_respects_the_universe_policy() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let initial = read(&app, "/api/users/me", &ada).await;
    assert_eq!(
        initial["data"]["quickStart"],
        json!({"seen":false,"enabled":true,"automatic":true})
    );
    for _ in 0..2 {
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/users/me/quick-start",
                &ada,
                Some(json!({}))
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    run(&db, "UPDATE config_parameters SET current_value='false' WHERE parameter_key='navigation.quick_start_enabled';
        UPDATE universes SET game_settings=game_settings || jsonb_build_object('navigation.quick_start_automatic','false') WHERE id=1").await;
    assert_eq!(
        read(&app, "/api/users/me", &ada).await["quickStart"],
        json!({"seen":true,"enabled":false,"automatic":false})
    );
    assert_eq!(
        read(&app, "/api/users/me", &ben).await["quickStart"]["seen"],
        false
    );
}

#[tokio::test]
async fn profile_art_is_plain_text_and_only_the_owner_can_change_it() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let uri = format!("/api/users/{}/profile", ada.id);
    let put = |body| call(&app, "PUT", "/api/users/me/bio", &ada, Some(body));
    let art = "   /|\\   \r\n\t<=>  \r\n";
    assert_eq!(
        put(json!({"bio":"","flag":"ZZ"})).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(put(json!({"bio":"","flag":"PT"})).await.0, StatusCode::OK);
    let (status, response) = put(json!({"bio":art})).await;
    assert_eq!(read(&app, &uri, &ben).await["data"]["flag"], "PT");
    assert_eq!(put(json!({"bio":art,"flag":"XP"})).await.0, StatusCode::OK);
    assert_eq!(read(&app, &uri, &ben).await["data"]["flag"], "XP");
    assert_eq!(
        put(json!({"bio":"","flag":"XQ"})).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["data"]["bio"], art.replace("\r\n", "\n"));
    let (rejected, _) = call(
        &app,
        "PUT",
        "/api/users/me/bio",
        &ben,
        Some(json!({"userId":ada.id,"bio":"other"})),
    )
    .await;
    assert!(rejected.is_client_error());
    for (input, code) in [
        ("site[dot]xyz".to_string(), "unsafe_player_text"),
        ("send me your password".to_string(), "unsafe_player_text"),
        ("hidden\u{202e}".to_string(), "text_unshowable"),
        (" ".repeat(5001), "text_too_long"),
    ] {
        let (status, result) = put(json!({"bio": input})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
        assert_eq!(result["code"], code, "{result}");
    }
    assert_eq!(
        read(&app, &uri, &ben).await["data"]["bio"],
        response["data"]["bio"]
    );
    assert_eq!(put(json!({"bio":"*".repeat(5000)})).await.0, StatusCode::OK);
    assert_eq!(put(json!({"bio":"","flag":""})).await.0, StatusCode::OK);
    assert!(read(&app, &uri, &ben).await["data"].get("flag").is_none());
    assert_eq!(read(&app, &uri, &ada).await["data"]["bio"], "");
}

#[tokio::test]
async fn badge_migration_preserves_existing_picks_and_new_defaults() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(384).await;
    run(
        &db,
        "INSERT INTO users (id, universe_id, username, email, password_hash) VALUES
                (601,1,'Owner','owner@example.test','!test!'),
                (602,1,'Viewer','viewer@example.test','!test!');
              INSERT INTO user_badges(user_id,badge_id,display_slot)
              VALUES(601,1,2),(601,2,1),(601,3,NULL),(602,3,NULL)",
    )
    .await;
    db.migrate().await;
    let database = db.database();
    for (owner, viewer, mode, visible) in [
        (601, 602, "selected", vec![2, 1]),
        (602, 601, "auto", vec![3]),
    ] {
        assert_eq!(
            database
                .own_account(owner)
                .await
                .unwrap()
                .unwrap()
                .badge_visibility,
            mode
        );
        let profile = database
            .player_profile(1, owner, viewer)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            profile.badges.iter().map(|b| b.id).collect::<Vec<_>>(),
            visible
        );
    }
}

#[tokio::test]
async fn badge_visibility_is_consistent_across_profiles_and_chat() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    run(
        &db,
        &format!(
            "
        INSERT INTO user_badges(user_id,badge_id)
        SELECT {id},id FROM badges WHERE code IN ('cadet','admiral','voyager');
        INSERT INTO user_achievements(user_id,achievement_id,points,unlocked_at)
        SELECT {id},a.id,10,now() FROM achievements a JOIN badges b ON b.id=a.badge_id
        WHERE b.code IN ('cadet','admiral','voyager');",
            id = ada.id
        ),
    )
    .await;
    let profile = format!("/api/users/{}/profile", ada.id);
    let mine = format!("/api/achievements/user/{}/badges", ada.id);
    let shown = "/api/achievements/badges/shown";
    let database = db.database();
    let check = |mode: &'static str, count: usize| {
        let app = &app;
        let ada = &ada;
        let ben = &ben;
        let profile = &profile;
        let database = &database;
        async move {
            assert_eq!(
                read(app, "/api/users/me", ada).await["badgeVisibility"],
                mode
            );
            let player = read(app, profile, ben).await["data"].clone();
            let mentions = database.chat_mentions(ben.id, "ad").await.unwrap();
            for badges in [&player["badges"], &mentions[0]["badges"]] {
                assert_eq!(badges.as_array().unwrap().len(), count);
                assert!(!badges.to_string().contains("voyager"));
                if mode == "selected" {
                    assert_eq!(badges[0]["code"], "admiral");
                }
            }
            assert_eq!(
                player["recentAchievements"].as_array().unwrap().len(),
                count
            );
            assert!(!player["recentAchievements"]
                .to_string()
                .contains("secret_expedition"));
        }
    };
    check("auto", 2).await;
    let badges = read(&app, &mine, &ada).await["data"].clone();
    let badge = |code: &str| {
        badges
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["code"] == code)
            .unwrap()
    };
    assert_eq!(badge("voyager")["public"], false);
    assert_eq!(badge("admiral")["visibility"], "auto");
    let save = |choice: Value| call(&app, "PUT", shown, &ada, Some(choice));
    assert_eq!(
        save(json!({"badgeIds":[badge("admiral")["id"]]})).await.0,
        StatusCode::OK
    );
    check("selected", 1).await;
    for choice in [
        json!({}),
        json!({"visibility":"selected"}),
        json!({"visibility":"unknown"}),
        json!({"visibility":"selected","badgeIds":[badge("voyager")["id"]]}),
        json!({"visibility":"auto","badgeIds":[badge("admiral")["id"]]}),
    ] {
        assert_eq!(save(choice).await.0, StatusCode::BAD_REQUEST);
    }
    check("selected", 1).await;
    assert_eq!(save(json!({"visibility":"none"})).await.0, StatusCode::OK);
    check("none", 0).await;
    assert_eq!(save(json!({"visibility":"auto"})).await.0, StatusCode::OK);
    check("auto", 2).await;
}

#[tokio::test]
async fn profile_intel_is_opt_in_and_only_shows_the_viewers_own_scans() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let cy = sign_in(&db, "Cyrus", "player").await;
    let uri = format!("/api/users/{}/profile", ada.id);
    let detail = format!("{uri}?intel=true");
    run(&db,&format!("
        INSERT INTO espionage_reports(universe_id,spy_id,target_owner_id,target_kind,
            target_galaxy,target_system,target_position,detail_level,probes_sent,counter_espionage_chance,resources,created_at)
        SELECT 1, {ben}, {ada}, 'planet', 2, 55, n, 'resources', 1, 0.02, '{{}}', to_timestamp(1700000000+n)
        FROM generate_series(1,11) AS n;
        INSERT INTO espionage_reports(universe_id,spy_id,target_owner_id,target_kind,
            target_galaxy,target_system,target_position,detail_level,probes_sent,counter_espionage_chance,resources,created_at)
        VALUES (1,{cy},{ada},'planet',3,45,7,'resources',1,0.02,'{{}}',now()),
               (1,{ben},{cy},'moon',1,44,2,'resources',1,0.02,'{{}}',now()),
               (1,{ben},{ada},'moon',2,55,12,'resources',1,0.02,'{{}}',to_timestamp(1700000012));
        WITH added AS (
            INSERT INTO achievements(code,name,description,is_active,is_secret)
            SELECT 'profile_' || n, 'Awards', 'Private text', n <> 8, n=7 FROM generate_series(1,9) n
            RETURNING id,code)
        INSERT INTO user_achievements(user_id,achievement_id,points,unlocked_at)
        SELECT {ada},id,23,CASE WHEN code <> 'profile_9' THEN timestamp '2024-01-01' END FROM added;",
        ada=ada.id,ben=ben.id,cy=cy.id)).await;
    let plain = read(&app, &uri, &ben).await["data"].clone();
    assert!(plain.get("spyReports").is_none());
    let recent = plain["recentAchievements"].as_array().unwrap();
    assert_eq!(recent.len(), 6);
    assert_eq!(
        recent[0],
        json!({"code":"profile_6","name":"Awards","points":23})
    );
    let private = read(&app, &detail, &ben).await["data"].clone();
    assert!(private["recentAchievements"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item.get("unlockedAt").is_none()));
    let scans = private["spyReports"].as_array().unwrap();
    assert_eq!(scans.len(), 10);
    let id = scans[0]["id"].as_i64().unwrap();
    assert_eq!(
        scans[0],
        json!({"id":id,"createdAt":1700000012,"targetKind":"moon","galaxy":2,"system":55,"position":12})
    );
    assert_eq!(scans[9]["position"], 3);
    assert_eq!(
        read(&app, &detail, &ada).await["data"]["spyReports"],
        json!([])
    );
    let other = read(&app, &detail, &cy).await;
    assert_eq!(other["data"]["spyReports"].as_array().unwrap().len(), 1);
    assert_eq!(other["data"]["spyReports"][0]["system"], 45);
    let report = format!("/api/reports/espionage/{id}");
    assert_eq!(
        call(&app, "GET", &report, &cy, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read(&app, &report, &ben).await["data"]["target"]["position"],
        12
    );
    run(
        &db,
        &format!(
            "UPDATE users SET privacy_restriction_active=true WHERE id={}",
            ada.id
        ),
    )
    .await;
    assert_eq!(
        call(&app, "GET", &detail, &ben, None).await.0,
        StatusCode::NOT_FOUND
    );
}

/// RNK-009.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_tells_others_nothing_private() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    give_scores(&db, &[(ada.id, 77)]).await;
    let uri = format!("/api/users/{}/profile", ada.id);
    let profile = read(&app, &uri, &ben).await["data"].clone();
    let mut fields: Vec<_> = profile.as_object().unwrap().keys().cloned().collect();
    fields.sort();
    assert_eq!(
        fields,
        [
            "achievementPoints",
            "achievementsEarned",
            "alliance",
            "avatar",
            "badges",
            "bio",
            "id",
            "onVacation",
            "profileViews",
            "ranks",
            "recentAchievements",
            "scores",
            "username"
        ],
        "a new field here needs a decision that it is not private"
    );
    assert_eq!(profile["username"], "Ada");
    assert_eq!(profile["bio"], "");
    assert!(!profile.to_string().to_lowercase().contains("example.com"));

    for uri in [
        "/api/users/999999/profile".to_string(),
        format!("/api/users/{}/profile", ada.id),
    ] {
        run(
            &db,
            &format!(
                "UPDATE users SET privacy_erasure_pending = TRUE WHERE id = {}",
                ada.id
            ),
        )
        .await;
        let (status, body) = call(&app, "GET", &uri, &ben, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"], "No such player");
    }
    for (uri, status) in [
        ("/api/users/x/profile", StatusCode::BAD_REQUEST),
        ("/api/leaderboard?category=luck", StatusCode::BAD_REQUEST),
        ("/api/leaderboard?page=0", StatusCode::BAD_REQUEST),
        ("/api/leaderboard/history?board=x", StatusCode::BAD_REQUEST),
        ("/api/achievements/ladders/5", StatusCode::NOT_FOUND),
        ("/api/achievements/ladders/x", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(call(&app, "GET", uri, &ben, None).await.0, status, "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn achievements_badges_history_and_seasons_are_read_and_chosen() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let database = db.database();
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    run(
        &db,
        &format!(
            "UPDATE achievements SET art='moonrise',
                translations=jsonb_build_object('de-DE',jsonb_build_object('name','Start','description','Erster Start'))
                WHERE code='first_fleet';
             SELECT note_game_event({}, 'fleets_sent', 'fleet:1')",
            ada.id
        ),
    )
    .await;
    database.process_achievements().await.unwrap();

    let list = read(&app, "/api/achievements", &ben).await["data"].clone();
    assert_eq!(list.as_array().unwrap().len(), 175);
    assert_eq!(list[0]["unlocked"], false);
    assert_eq!(list[0]["art"], "moonrise");
    assert_eq!(list[0]["translations"]["de-DE"]["name"], "Start");
    assert_eq!(
        list[0]["translations"]["de-DE"]["description"],
        "Erster Start"
    );
    let profile = read(&app, &format!("/api/users/{}/profile", ada.id), &ben).await;
    let recent = &profile["data"]["recentAchievements"][0];
    assert_eq!(recent["names"]["de-DE"], "Start");
    assert_eq!(recent["art"], "moonrise");
    assert!(!list.to_string().contains("48 hours"));
    let hidden: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["isSecret"] == true)
        .collect();
    assert_eq!(hidden.len(), 16);
    for entry in hidden {
        assert!(entry["code"].is_null() && entry["threshold"].is_null());
        assert!(entry.get("translations").is_none() && entry.get("art").is_none());
    }
    assert_eq!(
        list[0]["reward"],
        json!({"type": "dark_matter", "amount": 500})
    );
    let mine = format!("/api/achievements/user/{}/achievements", ada.id);
    let first = read(&app, &mine, &ada).await["data"][0].clone();
    assert_eq!(first["code"], "first_fleet");
    assert_eq!(
        (&first["unlocked"], &first["progress"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(
        call(&app, "GET", &mine, &ben, None).await.0,
        StatusCode::FORBIDDEN
    );
    let rewards = format!("/api/achievements/user/{}/rewards", ada.id);
    assert_eq!(read(&app, &rewards, &ada).await["data"][0]["amount"], 500);

    let badges = format!("/api/achievements/user/{}/badges", ada.id);
    let badge = read(&app, &badges, &ada).await["data"][0]["id"].clone();
    let shown = "/api/achievements/badges/shown";
    let choose = |ids: Value| Some(json!({"badgeIds": ids}));
    let (status, body) = call(&app, "PUT", shown, &ada, choose(json!([badge]))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = call(&app, "PUT", shown, &ben, choose(json!([badge]))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let profile = read(&app, &format!("/api/users/{}/profile", ada.id), &ben).await;
    assert_eq!(profile["data"]["badges"][0]["code"], "cadet");
    assert!(profile["data"]["badges"][0].get("earnedAt").is_none());
    assert_eq!(profile["data"]["achievementPoints"], 10);

    // Players cannot report progress, and staff cannot grant twice.
    let grant = format!("/api/achievements/user/{}/achievements/2", ben.id);
    assert_eq!(
        call(&app, "POST", &grant, &ben, Some(json!({}))).await.0,
        StatusCode::FORBIDDEN
    );
    let answers = [
        database
            .grant_achievement(ben.id, 2, "staff:9")
            .await
            .unwrap(),
        database
            .grant_achievement(ben.id, 2, "staff:9")
            .await
            .unwrap(),
    ];
    assert_eq!(answers, [Some(true), Some(false)]);

    database.take_ranking_snapshot().await.unwrap();
    let history = read(&app, "/api/leaderboard/history", &ada).await;
    assert_eq!(history["data"]["days"].as_array().unwrap().len(), 1);
    let none = read(&app, "/api/leaderboard/history?board=alliances", &ada).await;
    assert_eq!(none["data"]["days"], json!([]));

    run(
        &db,
        &format!(
            "INSERT INTO ladders (code, name, description, universe_id, start_time, end_time)
             VALUES ('s', 'Spring', '', 1, now() AT TIME ZONE 'UTC' - INTERVAL '1 day',
                     now() AT TIME ZONE 'UTC' + INTERVAL '1 day');
             UPDATE users SET created_at = now() WHERE id = {}",
            ada.id
        ),
    )
    .await;
    database.advance_seasons().await.unwrap();
    give_scores(&db, &[(ada.id, 12)]).await;
    let seasons = read(&app, "/api/achievements/ladders", &ben).await["data"].clone();
    assert_eq!(seasons[0]["isRunning"], true);
    let uri = format!("/api/achievements/ladders/{}", seasons[0]["id"]);
    let season = read(&app, &uri, &ada).await["data"].clone();
    assert_eq!(
        (&season["own"]["rank"], &season["own"]["score"]),
        (&json!(1), &json!(12))
    );
    assert_eq!(
        read(&app, "/api/achievements/hall-of-fame", &ben).await["data"],
        json!([])
    );
    run(
        &db,
        "UPDATE ladders SET end_time = now() AT TIME ZONE 'UTC' - INTERVAL '1 second'",
    )
    .await;
    database.advance_seasons().await.unwrap();
    let seasons = read(&app, "/api/achievements/ladders", &ben).await["data"].clone();
    assert_eq!(
        (&seasons[0]["state"], &seasons[0]["isRunning"]),
        (&json!("closed"), &json!(false))
    );
    let fame = read(&app, "/api/achievements/hall-of-fame", &ben).await["data"].clone();
    assert_eq!(fame[0]["winners"][0]["name"], "Ada");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn positions_ignore_higher_scores_in_other_universes() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let boss = sign_in(&db, "Boss", "superadmin").await;
    give_scores(&db, &[(ada.id, 5), (boss.id, 999)]).await;
    run(&db,
        "INSERT INTO universes (name, speed, state) VALUES ('Cygnus', 1, 'online'), ('Old', 1, 'closed');
         INSERT INTO users (username, email, password_hash, universe_id)
         SELECT 'pilot_' || n, n || '@example.test', 'x', world.id FROM generate_series(1,54) n
         JOIN universes world ON world.name = CASE WHEN n = 54 THEN 'Old' ELSE 'Cygnus' END;
         INSERT INTO player_scores (user_id, total_score)
         SELECT id, 100 + substr(username, 7)::BIGINT FROM users WHERE username LIKE 'pilot_%'
         ON CONFLICT (user_id) DO UPDATE SET total_score = EXCLUDED.total_score;
         INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
         SELECT id, universe_id, 'Other home', 1, 1, 1 FROM users WHERE username = 'pilot_1';
         UPDATE users SET privacy_erasure_pending = true WHERE username = 'pilot_53';
         UPDATE users SET privacy_restriction_active = true WHERE username = 'pilot_52';
         INSERT INTO account_suspensions (user_id, reason) SELECT id, 'permanent' FROM users WHERE username = 'pilot_51';"
    ).await;
    let uri = "/api/leaderboard/global";
    let result = read(&app, uri, &ada).await;
    let board = &result["data"];
    assert_eq!(board["scope"], "universe");
    assert_eq!(board["total"], 2);
    assert_eq!(board["ownRank"], 2);
    assert_eq!(board["personalPosition"], json!({"rank":2,"total":2}));
    assert_eq!(board["pages"], 1);
    assert_eq!(board["entries"].as_array().unwrap().len(), 2);
    assert_eq!(
        board["entries"][1],
        json!({"name":"Ada","rank":2,"points":5,"avatar":null})
    );
    let own = read(&app, &format!("{uri}?page=own"), &ada).await;
    assert_eq!(own["data"]["page"], 1);
    assert_eq!(own["data"]["entries"][1]["name"], "Ada");
    let economy = read(&app, &format!("{uri}?category=economy"), &ada).await;
    assert_eq!(economy["data"]["ownRank"], 2);
    let local = read(&app, "/api/leaderboard", &ada).await;
    assert_eq!(local["data"]["total"], 2);
    assert_eq!(local["data"]["personalPosition"], board["personalPosition"]);
    // Neither a forged viewer nor a universe parameter can change the comparison.
    let uri_own = format!(
        "/api/leaderboard/players?page=own&userId={}&universeId=2",
        ada.id
    );
    let personal = read(&app, &uri_own, &boss).await;
    assert_eq!(
        personal["data"]["personalPosition"],
        json!({"rank":1,"total":2})
    );
    assert_eq!(personal["data"]["ownRank"], 1);
    assert_eq!(personal["data"]["total"], 2);
    assert_eq!(personal["data"]["entries"], local["data"]["entries"]);
    assert_eq!(local["data"]["entries"][0]["name"], "Boss");
    let alliances = read(&app, "/api/leaderboard/alliances", &boss).await;
    assert!(alliances["data"].get("personalPosition").is_none());
    run(
        &db,
        &format!(
            "UPDATE player_scores SET research_score = 4 WHERE user_id = {}",
            ada.id
        ),
    )
    .await;
    let research = read(&app, "/api/leaderboard?category=research", &boss).await;
    assert_eq!(
        research["data"]["personalPosition"],
        json!({"rank":2,"total":2})
    );
    for invalid in ["category=bad", "page=0"] {
        let (status, _) = call(&app, "GET", &format!("{uri}?{invalid}"), &ada, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn staff_badges_follow_the_public_profile_and_leaderboard_choices_independently() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let viewer = sign_in(&db, "Ada", "player").await;
    let staff = sign_in(&db, "Raven", "superadmin").await;
    give_scores(&db, &[(viewer.id, 12), (staff.id, 100)]).await;
    let profile = format!("/api/users/{}/profile", staff.id);
    assert!(read(&app, &profile, &viewer).await["data"]
        .get("staffBadge")
        .is_none());
    for place in ["profile", "leaderboard"] {
        run(&db, &format!(
            "INSERT INTO theme_preferences (user_id,show_staff_badge,staff_badge_places)
             VALUES ({},TRUE,ARRAY['{place}']::text[])
             ON CONFLICT (user_id) DO UPDATE SET show_staff_badge=TRUE, staff_badge_places=EXCLUDED.staff_badge_places",
            staff.id
        )).await;
        let badge = json!("superadmin");
        let on_profile = (place == "profile").then_some(&badge);
        let on_board = (place == "leaderboard").then_some(&badge);
        assert_eq!(
            read(&app, &profile, &viewer).await["data"].get("staffBadge"),
            on_profile
        );
        assert_eq!(
            read(&app, "/api/chat/mentions?prefix=Ra", &viewer).await["data"][0].get("staffBadge"),
            on_profile
        );
        for endpoint in [
            "/api/leaderboard/players",
            "/api/leaderboard/global",
            "/api/users/leaderboard",
        ] {
            let payload = read(&app, endpoint, &viewer).await;
            let entries = if payload.is_array() {
                &payload
            } else {
                &payload["data"]["entries"]
            };
            assert_eq!(entries[0]["rank"], 1);
            assert_eq!(entries[0].get("staffBadge"), on_board);
            assert!(entries[1].get("staffBadge").is_none());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bot_visibility_follows_staff_settings_and_invalidates_cached_orders() {
    use game_leaderboard::{Board, ScoreCategory};
    use platform_db::{CachedRanking, RankingQuery, StaffActor, StaffChange, StaffRequest};

    let db = TestDatabase::create().await;
    let app = router(&db);
    let database = db.database();
    let sql = db.client().await;
    let boss = sign_in(&db, "Observer", "superadmin").await;
    let session: String = sql
        .query_one(
            "SELECT session_id::TEXT FROM auth_sessions WHERE user_id = $1",
            &[&boss.id],
        )
        .await
        .unwrap()
        .get(0);
    let staff = StaffActor::session(boss.id, &session, None);
    // A hidden name badge does not make a bot a human.
    let bot: i32 = sql
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id, is_bot, show_bot_badge)
             VALUES ('Relay', 'relay@example.test', '!bot!', 1, TRUE, FALSE) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    sql.execute(
        "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
         VALUES ($1, 1, 'Relay home', 1, 21, 8)",
        &[&bot],
    )
    .await
    .unwrap();
    sql.execute(
        "INSERT INTO bots (user_id, personality, difficulty, seed, active_from_hour,
                           active_hours, actions_per_hour)
         VALUES ($1, 'balanced', 5, 23, 0, 24, 1)",
        &[&bot],
    )
    .await
    .unwrap();
    give_scores(&db, &[(boss.id, 100), (bot, 500)]).await;
    let key = "bots.in_leaderboard";
    let defaults = sql
        .query_one(
            "SELECT default_value, current_value FROM config_parameters WHERE parameter_key = $1",
            &[&key],
        )
        .await
        .unwrap();
    assert_eq!(defaults.get::<_, String>(0), "false");
    assert_eq!(defaults.get::<_, String>(1), "false");
    let query = RankingQuery {
        universe_id: 1,
        board: Board::Players,
        category: ScoreCategory::Total,
        page: Some(1),
        page_size: 50,
        viewer: Some(boss.id),
    };
    let global = |value: &str| StaffChange::SetSetting {
        key: key.into(),
        value: value.into(),
    };
    let local = |value: &str| StaffChange::SetUniverseSetting {
        universe_id: 1,
        key: key.into(),
        value: value.into(),
    };
    let reset = || StaffChange::ResetUniverseSetting {
        universe_id: 1,
        key: key.into(),
    };
    let mut previous = None;
    for (step, (change, visible)) in [
        (None, false),
        (Some(global("true")), true),
        (Some(local("false")), false),
        (Some(reset()), true),
        (Some(global("false")), false),
        (Some(local("true")), true),
        (Some(reset()), false),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(change) = change {
            database
                .staff_change(
                    &staff,
                    &StaffRequest {
                        command_id: format!("bot-ranking-{step}"),
                        reason: Some("Test the visible leaderboard population".into()),
                        change,
                    },
                )
                .await
                .unwrap();
            assert!(
                database
                    .ranking_page_from_cache(&query, previous.as_ref().unwrap())
                    .await
                    .unwrap()
                    .is_none(),
                "stale order accepted at step {step}"
            );
        }
        let rank = if visible { 2 } else { 1 };
        for uri in [
            "/api/leaderboard/players?page=own",
            "/api/leaderboard/global",
        ] {
            let response = read(&app, uri, &boss).await;
            let data = &response["data"];
            assert_eq!(data["total"], rank, "{step}: {uri}");
            assert_eq!(data["ownRank"], rank);
            assert_eq!(data["personalPosition"], json!({"rank":rank,"total":rank}));
            assert_eq!(
                data["entries"][0]["name"],
                if visible { "Relay" } else { "Observer" }
            );
        }
        // Exercise the same snapshot gate used by Redis without needing a cache server.
        let order = database
            .ranking_order(1, query.board, query.category)
            .await
            .unwrap();
        let cached = CachedRanking {
            snapshot: order.snapshot,
            total: rank,
            own_rank: Some(rank),
            page: 1,
            ids: order.ids,
        };
        assert!(database
            .ranking_page_from_cache(&query, &cached)
            .await
            .unwrap()
            .is_some());
        previous = Some(cached);
        assert!(
            sql.query_opt("SELECT 1 FROM ranked_accounts WHERE user_id = $1", &[&bot])
                .await
                .unwrap()
                .is_none(),
            "competitive eligibility changed at step {step}"
        );
    }
}

#[tokio::test]
async fn player_relationships_need_consent_and_respect_blocks() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let cy = sign_in(&db, "Cyrus", "player").await;
    let a = format!("/api/users/{}/relationships", ada.id);
    let b = format!("/api/users/{}/relationships", ben.id);
    let from_ada = |body| call(&app, "PUT", &b, &ada, Some(body));
    let from_ben = |body| call(&app, "PUT", &a, &ben, Some(body));
    let request = json!({"action":"request"});
    assert_eq!(
        call(&app, "PUT", &a, &ada, Some(request.clone())).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(from_ada(request.clone()).await.0, StatusCode::OK);
    let entries = read(&app, &b, &ben).await["data"]["entries"].clone();
    assert_eq!(entries[0]["state"], "request");
    assert_eq!(entries[0]["incoming"], true);
    let revision = &entries[0]["revision"];
    let command = |action: &str| json!({"action":action,"revision":revision});
    assert_eq!(from_ada(command("accept")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(from_ben(command("share")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(from_ben(command("accept")).await.0, StatusCode::OK);
    assert_eq!(from_ada(command("share")).await.0, StatusCode::OK);
    assert_eq!(read(&app, &b, &cy).await["data"]["entries"], json!([]));
    assert_eq!(from_ben(command("share")).await.0, StatusCode::OK);
    // Per-connection consent never overrides either player's private profile setting.
    assert_eq!(read(&app, &a, &cy).await["data"]["entries"], json!([]));
    let settings = "/api/users/me/profile-visibility";
    let show = |yes| Some(json!({"viewVisibility":"public","showRelationships":yes}));
    assert_eq!(
        call(&app, "PUT", settings, &ada, show(true)).await.0,
        StatusCode::OK
    );
    assert_eq!(read(&app, &b, &cy).await["data"]["entries"], json!([]));
    assert_eq!(
        call(&app, "PUT", settings, &ben, show(true)).await.0,
        StatusCode::OK
    );
    let public = read(&app, &b, &cy).await["data"]["entries"].clone();
    assert_eq!(public[0]["state"], "friends");
    assert!(public[0].get("revision").is_none());
    assert_eq!(
        call(&app, "PUT", settings, &ada, show(false)).await.0,
        StatusCode::OK
    );
    assert_eq!(read(&app, &b, &cy).await["data"]["entries"], json!([]));
    assert_eq!(
        read(&app, &a, &ben).await["data"]["entries"][0]["state"],
        "friends"
    );
    assert_eq!(
        call(&app, "PUT", settings, &ada, show(true)).await.0,
        StatusCode::OK
    );
    assert_eq!(from_ben(command("hide")).await.0, StatusCode::OK);
    assert_eq!(read(&app, &b, &cy).await["data"]["entries"], json!([]));
    assert_eq!(from_ben(command("cancel")).await.0, StatusCode::OK);
    assert_eq!(from_ada(request.clone()).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(from_ben(json!({"action":"war"})).await.0, StatusCode::OK);
    assert_eq!(
        read(&app, &a, &ada).await["data"]["entries"][0]["state"],
        "war"
    );
    assert_eq!(from_ben(command("cancel")).await.0, StatusCode::BAD_REQUEST);
    run(
        &db,
        &format!(
            "INSERT INTO player_blocks(user_id,blocked_user_id,block_scope) VALUES ({},{},'chat')",
            ada.id, ben.id
        ),
    )
    .await;
    assert_eq!(read(&app, &a, &ada).await["data"]["entries"], json!([]));
    assert_eq!(from_ben(request.clone()).await.0, StatusCode::BAD_REQUEST);
    run(
        &db,
        &format!(
            "DELETE FROM player_blocks WHERE user_id={0};
      INSERT INTO theme_preferences (user_id,dm_privacy) VALUES ({0},'nobody')
      ON CONFLICT (user_id) DO UPDATE SET dm_privacy='nobody'",
            ada.id
        ),
    )
    .await;
    assert_eq!(from_ben(request).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn profile_views_are_daily_private_when_chosen_and_pausable() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let cy = sign_in(&db, "Cyrus", "player").await;
    let url = format!("/api/users/{}/profile", ada.id);
    let path = format!("{url}-view");
    let prefs = "/api/users/me/profile-visibility";
    let set = |mode: &str| {
        call(
            &app,
            "PUT",
            prefs,
            &ada,
            Some(json!({"viewVisibility":mode,"showRelationships":false})),
        )
    };
    let mine = read(&app, &url, &ada).await;
    assert_eq!(mine["data"]["viewVisibility"], "public");
    assert_eq!(mine["data"]["showRelationships"], false);
    assert_eq!(
        call(&app, "POST", &path, &ada, None).await.0,
        StatusCode::OK
    );
    assert_eq!(read(&app, &url, &ben).await["data"]["profileViews"], 0);
    assert_eq!(read(&app, &url, &ben).await["data"]["profileViews"], 0);
    let (a, b) = tokio::join!(
        call(&app, "POST", &path, &ben, None),
        call(&app, "POST", &path, &ben, None)
    );
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!(read(&app, &url, &ben).await["data"]["profileViews"], 1);
    assert_eq!(set("invalid").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(set("private").await.0, StatusCode::OK);
    assert_eq!(call(&app, "POST", &path, &cy, None).await.0, StatusCode::OK);
    let other = read(&app, &url, &cy).await;
    for key in ["profileViews", "viewVisibility", "showRelationships"] {
        assert!(other["data"].get(key).is_none());
    }
    assert_eq!(read(&app, &url, &ada).await["data"]["profileViews"], 2);
    run(
        &db,
        "UPDATE profile_daily_visits SET visited_on=visited_on-1",
    )
    .await;
    assert_eq!(set("off").await.0, StatusCode::OK);
    assert_eq!(
        call(&app, "POST", &path, &ben, None).await.0,
        StatusCode::OK
    );
    assert!(read(&app, &url, &ada).await["data"]
        .get("profileViews")
        .is_none());
    assert_eq!(set("public").await.0, StatusCode::OK);
    assert_eq!(read(&app, &url, &ada).await["data"]["profileViews"], 2);
    assert_eq!(
        call(&app, "POST", &path, &ben, None).await.0,
        StatusCode::OK
    );
    assert_eq!(read(&app, &url, &ada).await["data"]["profileViews"], 3);
    run(
        &db,
        &format!(
            "INSERT INTO player_blocks(user_id,blocked_user_id,block_scope) VALUES ({},{},'all')",
            ada.id, cy.id
        ),
    )
    .await;
    assert_eq!(call(&app, "POST", &path, &cy, None).await.0, StatusCode::OK);
    assert_eq!(read(&app, &url, &ada).await["data"]["profileViews"], 3);
}
