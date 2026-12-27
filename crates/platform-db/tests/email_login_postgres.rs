//! One password challenge gives a player a choice between code and link.
use platform_auth::ActionTokenKey;
use platform_db::{
    email_login_code, CommunicationActor, CommunicationChannel, CommunicationEvidenceKey,
    DeliveryContent, DeliveryDecision, COMMUNICATION_SCOPE_DISPATCH,
};
use platform_testkit::TestDatabase;

async fn setup() -> (TestDatabase, i32, ActionTokenKey, CommunicationEvidenceKey) {
    let db = TestDatabase::create().await;
    let user = db
        .client()
        .await
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id)
         VALUES ('LoginTest','login@example.test','hashed-test-password',1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    (
        db,
        user,
        ActionTokenKey::new(vec![21; 32]).unwrap(),
        CommunicationEvidenceKey::new(vec![23; 32]).unwrap(),
    )
}

#[tokio::test]
async fn staff_link_is_private_single_use_and_bound_to_browser_and_approval() {
    let (db, user, key, evidence) = setup().await;
    let api = db.database();
    let who = user.to_string();
    let client = db.client().await;
    platform_testkit::verify_address(&client, user).await;
    db.grant_staff_role(user, "superadmin").await;
    let seed = key.generate("email_login");
    let browser = [16; 32];
    assert!(!api
        .issue_staff_login_link(&who, &seed, &evidence, &browser)
        .await
        .unwrap());
    client.batch_execute(&format!(
        "INSERT INTO auth_second_factors(user_id,secret_key_id,secret_nonce,secret_ciphertext,confirmed_at)
         VALUES ({user},'test',decode(repeat('00',12),'hex'),decode(repeat('00',36),'hex'),now());
         INSERT INTO staff_factor_approvals(user_id, factor_confirmed_at)
         SELECT user_id,confirmed_at FROM auth_second_factors WHERE user_id = {user};"
    )).await.unwrap();
    assert!(!api.email_login_enabled(&who).await.unwrap());
    assert!(api
        .issue_staff_login_link(&who, &seed, &evidence, &browser)
        .await
        .unwrap());
    assert!(!api
        .issue_staff_login_link(&who, &key.generate("email_login"), &evidence, &browser)
        .await
        .unwrap());
    let actor = CommunicationActor::authenticated_service(
        "service:email-test",
        1,
        [COMMUNICATION_SCOPE_DISPATCH],
    )
    .unwrap();
    let jobs = api
        .claim_communications(
            1,
            CommunicationChannel::Email,
            "email-test",
            2,
            60,
            &actor,
            &evidence,
        )
        .await
        .unwrap();
    assert!(matches!(
        api.prepare_delivery(&jobs[0], &actor, &evidence)
            .await
            .unwrap(),
        DeliveryDecision::Send(_)
    ));
    let link = key.token("email_login", &seed.event_id);
    let code = email_login_code(&key, &seed.event_id);
    assert!(!api.consume_email_login(&who, &link, &key).await.unwrap());
    assert!(!api
        .verify_staff_login_link(&who, &link, &key, &[37; 32], true)
        .await
        .unwrap());
    assert!(api
        .verify_staff_login_link(&who, &link, &key, &browser, false)
        .await
        .unwrap());
    let (a, b) = tokio::join!(
        api.verify_staff_login_link(&who, &link, &key, &browser, true),
        api.verify_staff_login_link(&who, &code, &key, &browser, true)
    );
    assert_ne!(a.unwrap(), b.unwrap());
    assert!(!api
        .verify_staff_login_link(&who, &link, &key, &browser, false)
        .await
        .unwrap());
}

#[tokio::test]
async fn code_and_link_share_one_consumption_lease_and_no_outbox_secret() {
    let (db, user, key, evidence) = setup().await;
    let api = db.database();
    let who = user.to_string();
    let client = db.client().await;
    let seed = key.generate("email_login");
    assert!(!api.email_login_enabled(&who).await.unwrap());
    assert!(!api.set_email_login_enabled(&who, true).await.unwrap());
    platform_testkit::verify_address(&client, user).await;
    assert!(!api.issue_email_login(&who, &seed, &evidence).await.unwrap());
    assert!(api.set_email_login_enabled(&who, true).await.unwrap());
    let other = key.generate("email_login");
    let (first, second) = tokio::join!(
        api.issue_email_login(&who, &seed, &evidence),
        api.issue_email_login(&who, &other, &evidence)
    );
    let winner = match (first.unwrap(), second.unwrap()) {
        (true, false) => seed,
        (false, true) => other,
        _ => panic!("only one issue"),
    };
    let code = email_login_code(&key, &winner.event_id);
    assert_eq!(code.len(), 8);
    assert!(code.bytes().all(|b| b.is_ascii_digit()));
    let link = key.token("email_login", &winner.event_id);
    let actor = CommunicationActor::authenticated_service(
        "service:email-test",
        1,
        [COMMUNICATION_SCOPE_DISPATCH],
    )
    .unwrap();
    let jobs = api
        .claim_communications(
            1,
            CommunicationChannel::Email,
            "email-test",
            2,
            60,
            &actor,
            &evidence,
        )
        .await
        .unwrap();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(job.template_key, "email_login");
    assert_eq!(
        job.payload_identity,
        format!("security_event:{}", winner.event_id)
    );
    let DeliveryDecision::Send(mail) = api.prepare_delivery(job, &actor, &evidence).await.unwrap()
    else {
        panic!("no delivery");
    };
    assert!(matches!(mail.content,DeliveryContent::Link{ref purpose,..} if purpose=="email_login"));
    assert_eq!(mail.destination.as_str(), "login@example.test");
    let duration: f64 = client.query_one("SELECT EXTRACT(epoch FROM expires_at-created_at)::FLOAT8 FROM auth_action_tokens WHERE event_id=$1", &[&winner.event_id]).await.unwrap().get(0);
    assert_eq!(duration, 600.);
    let (by_code, by_link) = tokio::join!(
        api.consume_email_login(&who, &code, &key),
        api.consume_email_login(&who, &link, &key)
    );
    assert_ne!(by_code.unwrap(), by_link.unwrap());
    assert!(!api.consume_email_login(&who, &code, &key).await.unwrap());
    assert!(!api.consume_email_login(&who, &link, &key).await.unwrap());
    assert!(matches!(
        api.prepare_delivery(job, &actor, &evidence).await.unwrap(),
        DeliveryDecision::Suppress("link_not_usable")
    ));
}

#[tokio::test]
async fn delivery_and_redemption_require_current_enrollment_and_address() {
    let (db, user, key, evidence) = setup().await;
    let api = db.database();
    let client = db.client().await;
    platform_testkit::verify_address(&client, user).await;
    let who = user.to_string();
    assert!(api.email_login_allowed(&who).await.unwrap());
    assert!(api.set_email_login_enabled(&who, true).await.unwrap());
    for operation in [
        "code",
        "link",
        "attempts",
        "expiry",
        "disable",
        "email",
        "unverified",
        "staff",
    ] {
        client.execute("UPDATE auth_action_tokens SET created_at=now()-interval '1 hour' WHERE user_id = $1", &[&user]).await.unwrap();
        let seed = key.generate("email_login");
        assert!(api.issue_email_login(&who, &seed, &evidence).await.unwrap());
        let code = email_login_code(&key, &seed.event_id);
        let link = key.token("email_login", &seed.event_id);
        match operation {
            "code" => assert!(api.consume_email_login(&who, &code, &key).await.unwrap()),
            "link" => assert!(api.consume_email_login(&who, &link, &key).await.unwrap()),
            "attempts" => {
                for _ in 0..5 {
                    assert!(!api
                        .consume_email_login(&who, "bad-code", &key)
                        .await
                        .unwrap());
                }
            }
            "expiry" => {
                client.execute("UPDATE auth_action_tokens SET expires_at=now()-interval '1 minute', created_at=now()-interval '20 minutes' WHERE event_id=$1",&[&seed.event_id]).await.unwrap();
            }
            "disable" => {
                assert!(api.set_email_login_enabled(&who, false).await.unwrap());
                assert!(api.set_email_login_enabled(&who, true).await.unwrap());
            }
            "email" => {
                let change = key.generate("email_change");
                let undo = key.generate("email_change_undo");
                api.request_email_change(&who, "other@example.test", &change, &evidence)
                    .await
                    .unwrap();
                api.confirm_email_change(&change.token_digest, &undo, &evidence)
                    .await
                    .unwrap();
                assert!(api.email_login_enabled(&who).await.unwrap());
                assert!(!api.consume_email_login(&who, &code, &key).await.unwrap());
                api.undo_email_change(&undo.token_digest, &evidence)
                    .await
                    .unwrap();
            }
            "unverified" => {
                client
                    .execute(
                        "UPDATE users SET email_verified=false WHERE id=$1",
                        &[&user],
                    )
                    .await
                    .unwrap();
                assert!(api.email_login_enabled(&who).await.unwrap());
                assert!(!api.email_login_allowed(&who).await.unwrap());
                assert!(!api.consume_email_login(&who, &link, &key).await.unwrap());
                platform_testkit::verify_address(&client, user).await;
            }
            _ => {
                db.grant_staff_role(user, "mod").await;
                assert!(!api.email_login_allowed(&who).await.unwrap());
                assert!(!api.set_email_login_enabled(&who, true).await.unwrap());
            }
        }
        assert!(
            !api.consume_email_login(&who, &link, &key).await.unwrap(),
            "{operation}"
        );
        assert!(
            !api.consume_email_login(&who, &code, &key).await.unwrap(),
            "{operation}"
        );
    }
}

#[tokio::test]
async fn passwordless_accounts_cannot_enable_email_as_a_password_factor() {
    let (db, user, key, evidence) = setup().await;
    let client = db.client().await;
    let api = db.database();
    let who = user.to_string();
    platform_testkit::verify_address(&client, user).await;
    client
        .execute(
            "UPDATE users SET password_hash=$2 WHERE id=$1",
            &[&user, &platform_db::NO_PASSWORD],
        )
        .await
        .unwrap();
    assert!(!api.email_login_allowed(&who).await.unwrap());
    assert!(!api.set_email_login_enabled(&who, true).await.unwrap());
    assert!(!api
        .issue_email_login(&who, &key.generate("email_login"), &evidence)
        .await
        .unwrap());
}
