//! The second daily claim follows normal bot turn limits and unlocks.
mod bot_support;
use bot_support::Yard;

#[tokio::test]
async fn daily_matrix_turns_require_permission_and_only_claim_once() {
    let yard = Yard::create().await;
    let user = yard.bots(1, None, 6).await[0];
    let db = &yard.database;
    assert!(db.visit_matrix(user).await.is_err());
    yard.run(
        "UPDATE bots SET capabilities=capabilities || '{\"daily\":true}'::jsonb;
              UPDATE matrix_sources SET points=10 WHERE source='visit'",
    )
    .await;
    for kind in ["matrix_visit", "matrix_claim"] {
        yard.run("UPDATE bots SET next_turn_at=now()-INTERVAL '1 second'")
            .await;
        let turn = db.claim_bot_turn().await.unwrap().unwrap();
        let plan = db.bot_matrix_plan(&turn).await.unwrap().unwrap();
        assert_eq!(plan.kind, kind);
        assert!(db.plan_bot_turn(&turn, &plan).await.unwrap());
        if kind == "matrix_visit" {
            assert!(db.visit_matrix(user).await.unwrap().visited_today);
            assert!(db.visit_matrix(user).await.is_err());
        } else {
            assert!(db.claim_matrix_level(user, 2).await.is_err());
            let receipt = db.claim_matrix_level(user, 1).await.unwrap();
            assert_eq!(receipt, db.claim_matrix_level(user, 1).await.unwrap());
        }
        db.close_bot_turn(&turn, None).await.unwrap();
        turn.finish(None).await.unwrap();
    }
    assert_eq!(db.matrix_progress(user).await.unwrap().claimed, vec![1]);
    assert_eq!(yard.number("SELECT count(*) FROM matrix_claims").await, 1);
}
