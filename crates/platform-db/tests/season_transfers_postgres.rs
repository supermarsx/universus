use platform_testkit::TestDatabase;

#[tokio::test]
async fn season_transfers_require_a_current_source_policy_and_a_fresh_proof() {
    let site = TestDatabase::create().await;
    let db = site.database();
    let sql = site.client().await;
    sql.batch_execute(
        "INSERT INTO universes (id, name, speed, registration_open, state)
         VALUES (91, 'Receiver', 1, TRUE, 'online');
         INSERT INTO users (id, username, email, password_hash, universe_id, email_verified, account_status)
         VALUES (7001, 'Winner', 'winner@example.test', '!test!', 1, true, 'active'),
                (7002, 'Recipient', 'recipient@example.test', '!test!', 91, true, 'active');
         INSERT INTO ladders (id, code, name, description, universe_id, start_time, end_time, closed_at)
         VALUES (99, 's99', 'Season', '', 1, now() - interval '2 days', now() - interval '1 day', now());
         INSERT INTO ladder_entries (ladder_id, user_id, reward_dark_matter, reward_paid_at)
         VALUES (99, 7001, 200, now());
         INSERT INTO dark_matter_ledger (user_id, amount, kind, reason, reference)
         VALUES (7001, 200, 'season', 'Test prize', 's99');"
    ).await.unwrap();
    let key = "gameplay.season_prize_transfers_enabled";
    let secret = "s".repeat(43);
    let prepare = || db.prepare_prize_destination(7002, "Winner", &secret);
    let destination = || db.prize_destination(7001, 7002, &secret);
    let transfer = || db.transfer_season_prize(7001, 7002, &secret, 99);
    let list = || db.transferable_prizes(7001);
    assert!(db
        .universe_settings(1)
        .await
        .unwrap()
        .iter()
        .any(|row| row.key == key && row.value.as_deref() == Some("false")));
    assert!(!db.prize_transfers_enabled(7001).await.unwrap());
    assert!(!db.prize_transfers_enabled(7002).await.unwrap());
    assert!(!prepare().await.unwrap());
    assert!(list().await.unwrap().is_empty());

    // The destination alone cannot opt in for the winner.
    sql.batch_execute(&format!(
        "UPDATE universes SET game_settings=jsonb_build_object('{key}', 'true'),
        game_settings_revision=game_settings_revision+1 WHERE id=91"
    ))
    .await
    .unwrap();
    assert!(!prepare().await.unwrap());
    db.set_setting(key, "true", 7001, None).await.unwrap();
    assert!(prepare().await.unwrap());
    assert!(destination().await.unwrap().is_some());
    db.reset_setting(key, 7001, None).await.unwrap();
    assert!(destination().await.unwrap().is_none());
    assert_eq!(transfer().await.unwrap(), Err("invalid"));
    db.set_setting(key, "true", 7001, None).await.unwrap();
    assert!(destination().await.unwrap().is_none());
    assert!(prepare().await.unwrap());
    sql.batch_execute(&format!(
        "UPDATE universes SET game_settings=jsonb_build_object('{key}', 'false'),
        game_settings_revision=game_settings_revision+1 WHERE id=1"
    ))
    .await
    .unwrap();
    assert!(!prepare().await.unwrap());
    assert!(list().await.unwrap().is_empty());
    assert!(destination().await.unwrap().is_none());
    assert_eq!(transfer().await.unwrap(), Err("invalid"));

    // Only the source opts in. Both eligible accounts see the transfer controls.
    db.reset_setting(key, 7001, None).await.unwrap();
    sql.batch_execute(&format!(
        "UPDATE universes SET game_settings=jsonb_build_object('{key}', (id=1)::text),
        game_settings_revision=game_settings_revision+1 WHERE id IN (1,91)"
    ))
    .await
    .unwrap();
    assert!(db.prize_transfers_enabled(7001).await.unwrap());
    assert!(db.prize_transfers_enabled(7002).await.unwrap());
    assert_eq!(list().await.unwrap().len(), 1);
    assert_eq!(transfer().await.unwrap(), Err("invalid"));
    assert!(prepare().await.unwrap());
    assert_eq!(destination().await.unwrap().unwrap().id, 7002);
    assert_eq!(transfer().await.unwrap(), Ok(()));
    assert_eq!(transfer().await.unwrap(), Err("invalid"));
    assert!(list().await.unwrap().is_empty());
    let balances: Vec<i32> = sql
        .query(
            "SELECT dark_matter FROM users WHERE id IN (7001,7002) ORDER BY id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(balances, [0, 200]);
}
