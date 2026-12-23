//! Which codes of an authenticator app are accepted at which moment.

use platform_auth::{totp_code, SecretKeyring};
use platform_db::{
    second_factor_owner, AccountCreateInput, SecondFactorAttempt, SecondFactorOutcome,
};
use platform_testkit::TestDatabase;

const SECRET: &[u8] = b"12345678901234567890";

/// The time is counted in whole seconds that have passed. Rounded, the last
/// half second of a step already belonged to the next one, and the code of the
/// step before was refused too early.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_is_accepted_until_the_very_end_of_the_step_after_its_own() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    sql.batch_execute(&format!(
        "CREATE SCHEMA clock;
         CREATE TABLE clock.hands (stands_at TIMESTAMPTZ);
         INSERT INTO clock.hands VALUES (pg_catalog.now());
         CREATE FUNCTION clock.now() RETURNS TIMESTAMPTZ LANGUAGE sql STABLE AS
             'SELECT stands_at FROM clock.hands';
         CREATE FUNCTION clock.clock_timestamp() RETURNS TIMESTAMPTZ LANGUAGE sql STABLE AS
             'SELECT stands_at FROM clock.hands';
         GRANT USAGE ON SCHEMA clock TO PUBLIC;
         GRANT SELECT ON clock.hands TO PUBLIC;
         ALTER DATABASE \"{}\" SET search_path = clock, pg_catalog, public",
        db.name()
    ))
    .await
    .unwrap();
    let database = db.database();
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: "Clock".to_string(),
            email: "clock@example.test".to_string(),
            password_hash: "!test!".to_string(),
        })
        .await
        .unwrap();
    let keyring =
        SecretKeyring::parse("test:MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTIzNDU2Nzg5MDE=").unwrap();
    let sealed = keyring
        .seal(&second_factor_owner(&account.id), SECRET)
        .unwrap();
    assert!(database
        .begin_second_factor(&account.id, &sealed)
        .await
        .unwrap());
    sql.batch_execute("UPDATE auth_second_factors SET confirmed_at = pg_catalog.now()")
        .await
        .unwrap();

    let step = 60_000_000_i64;
    for (second, oldest, newest) in [
        ("0", step - 1, step + 1),
        ("29.499999", step - 1, step + 1),
        ("29.5", step - 1, step + 1),
        ("29.999999", step - 1, step + 1),
        ("30", step, step + 2),
    ] {
        sql.batch_execute(&format!(
            "UPDATE clock.hands SET stands_at =
                 to_timestamp({}) + INTERVAL '{second} seconds'",
            step * 30
        ))
        .await
        .unwrap();
        for asked in step - 2..=step + 3 {
            sql.batch_execute("UPDATE auth_second_factors SET last_used_step = 0")
                .await
                .unwrap();
            let attempt = SecondFactorAttempt {
                code: totp_code(SECRET, asked),
                recovery_digest: None,
            };
            let expected = if (oldest..=newest).contains(&asked) {
                SecondFactorOutcome::Accepted
            } else {
                SecondFactorOutcome::Rejected
            };
            assert_eq!(
                database
                    .verify_second_factor(&account.id, &attempt, &keyring)
                    .await
                    .unwrap(),
                expected,
                "code of step {} at second {second}",
                asked - step
            );
        }
    }
}
