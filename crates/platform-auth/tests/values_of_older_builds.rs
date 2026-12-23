//! What the build of 2026-12-22 stored or handed out, made with ed25519-dalek 2,
//! argon2 0.5, aes-gcm 0.10 and serde_json 1.0.145. An update of a dependency
//! must not lock out players, services or stored secrets.
//!
//! The keys are the bytes 41, 42 and 43 repeated; they protect nothing. The
//! tokens are valid until 2126.

use std::collections::HashMap;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use platform_auth::{
    generate_service_token, refresh_token_digest, validate_token, verify_password, ActionTokenKey,
    AuthConfig, SealedSecret, SecretKeyring,
};

const PUBLIC_KEY: &str = "-kg0FH9uaQw2k-_2EzYEZAPNiuKhTzGzxAc1hWkjlWU";
const ACCESS: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6IkpXVCIsImtpZCI6ImJlZm9yZSJ9.eyJpc3MiOiJodHRwczovL2F1dGgudW5pdmVyc3VzLnRlc3QiLCJhdWQiOlsiYXBwLWFwaS1nYXRld2F5Il0sInN1YiI6IjciLCJ1c2VybmFtZSI6InBpbG90IiwiZW1haWwiOiJwaWxvdEBleGFtcGxlLnRlc3QiLCJyb2xlIjoidXNlciIsInVuaXZlcnNlX2lkIjoxLCJleHAiOjQ5NTE1Nzk3NTEsImlhdCI6MTc5Nzk3OTc1MSwianRpIjoibzBTYjVVRUtPWTJLSTFYY0U3WjBxSEpBUXZWeXltMzJxV2c1Q3ZiOWo5USIsInB1cnBvc2UiOiJhY2Nlc3MiLCJzY29wZXMiOltdLCJzaWQiOiIwMTIzNDU2Nzg5YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZiIsImF1dGhfZXBvY2giOjN9.9-UFFUTj_bKOHXaGgEDTjHfJnW62N793rVra5U4YEUPkW-7-OQEZYy2-NI--II7jXvrYqRW9aKHlVJeFElweCg";
const SERVICE: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6IkpXVCIsImtpZCI6ImJlZm9yZSJ9.eyJpc3MiOiJodHRwczovL2F1dGgudW5pdmVyc3VzLnRlc3QiLCJhdWQiOlsiYXBwLWFwaS1nYXRld2F5Il0sInN1YiI6InNlcnZpY2U6Ym90LXdvcmtlciIsInVzZXJuYW1lIjoiYm90LXdvcmtlciIsInJvbGUiOiJzZXJ2aWNlIiwidW5pdmVyc2VfaWQiOm51bGwsImV4cCI6NDk1MTU3OTc1MSwiaWF0IjoxNzk3OTc5NzUxLCJqdGkiOiJ6OHRtX1hLVkFxbEpjOEVHelN0bzdJVUFSSHlXSFNSV1JDeGsyWnh2R0ZNIiwicHVycG9zZSI6InNlcnZpY2UiLCJzY29wZXMiOlsiYm90LnByb2Nlc3MiXSwiYXV0aF9lcG9jaCI6MH0.W_pIj4rCv2MCmyPS1kVUNAosQie--A1oZUW9IgvYiZIckHmGi4WxRICTx_XkYcc_4Sgh4Cv6xaO5dHyIN3tYAw";
const LEGACY: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJ1bml2ZXJzdXMtZGV2IiwiYXVkIjpbInVuaXZlcnN1cyJdLCJzdWIiOiI3IiwidXNlcm5hbWUiOiJwaWxvdCIsInJvbGUiOiJ1c2VyIiwidW5pdmVyc2VfaWQiOjEsImV4cCI6NDk1MTU3OTc1MSwiaWF0IjoxNzk3OTc5NzUxLCJqdGkiOiJLUkFXNDMxYWRNRDMyQmJiMjMzMkNnbG14X2hfakFRYl9uLWlfdk1zMmlFIiwicHVycG9zZSI6ImFjY2VzcyIsInNjb3BlcyI6W10sImF1dGhfZXBvY2giOjB9.PRTsdlzWqYD5YWWQPsaPNUsKZlYHsx66dodMikX7s3s";

fn verifier() -> AuthConfig {
    AuthConfig {
        jwt_secret: String::new(),
        legacy_hmac_enabled: false,
        issuer: "https://auth.universus.test".to_string(),
        expected_audience: "app-api-gateway".to_string(),
        verification_keys: HashMap::from([("before".to_string(), PUBLIC_KEY.to_string())]),
        ..AuthConfig::default()
    }
}

#[test]
fn passwords_still_open_their_accounts() {
    let stored = "$argon2id$v=19$m=19456,t=2,p=1$inPaVdeI1HJz6BF3fWcs3g$tmXLqd+62qVp2Xc3ftdwsjzUIqVn6M1ge1SpPoTew/E";
    assert!(verify_password("Correct-Horse-42-Bättery", stored));
    assert!(!verify_password("Correct-Horse-42-Battery", stored));
}

#[test]
fn signed_tokens_stay_valid() {
    let config = verifier();
    let access = validate_token(&config, ACCESS).unwrap();
    assert_eq!((access.sub.as_str(), access.auth_epoch), ("7", 3));
    let service = validate_token(&config, SERVICE).unwrap();
    assert_eq!(service.sub, "service:bot-worker");
    assert!(service.has_scope("bot.process"));

    // The signature of one does not fit the other.
    let (signed, _) = ACCESS.rsplit_once('.').unwrap();
    let (_, signature) = SERVICE.rsplit_once('.').unwrap();
    assert!(validate_token(&config, &format!("{signed}.{signature}")).is_err());

    let legacy = AuthConfig {
        jwt_secret: "legacy-secret-of-a-development-machine".to_string(),
        ..AuthConfig::default()
    };
    assert_eq!(validate_token(&legacy, LEGACY).unwrap().sub, "7");
}

/// Services are updated one after the other, so the old build must accept what
/// this one signs: Ed25519 is deterministic, so equal bytes prove it.
#[test]
fn the_same_key_signs_the_same_bytes() {
    let signer = AuthConfig {
        token_issuer: true,
        token_audiences: vec!["app-api-gateway".to_string()],
        signing_key_id: Some("before".to_string()),
        signing_private_key_base64: Some(URL_SAFE_NO_PAD.encode([41; 32])),
        ..verifier()
    };
    signer.validate_for_environment("production").unwrap();
    let token = generate_service_token(
        &signer,
        "bot-worker",
        "app-api-gateway",
        &["bot.process"],
        60,
    )
    .unwrap();
    validate_token(&verifier(), &token).unwrap();
    let old_header = SERVICE.split('.').next().unwrap();
    assert!(token.starts_with(&format!("{old_header}.")));

    use ed25519_dalek::{Signer, SigningKey};
    for old in [ACCESS, SERVICE] {
        let (signed, signature) = old.rsplit_once('.').unwrap();
        let again = SigningKey::from_bytes(&[41; 32]).sign(signed.as_bytes());
        assert_eq!(URL_SAFE_NO_PAD.encode(again.to_bytes()), signature);
    }
}

#[test]
fn stored_secrets_and_sent_links_still_work() {
    let ring = SecretKeyring::parse(&format!("before:{}", STANDARD.encode([42; 32]))).unwrap();
    let sealed = SealedSecret {
        key_id: "before".to_string(),
        nonce: STANDARD.decode("Dbyh03/M+3Mpb8IO").unwrap(),
        ciphertext: STANDARD
            .decode("+naFoYHTBzfv8Bfo7rC6gjbBv4A5VqT/c9fM")
            .unwrap(),
    };
    assert_eq!(*ring.open("account:7", &sealed).unwrap(), b"totp secret");
    assert!(ring.open("account:8", &sealed).is_err());

    let key = ActionTokenKey::new(vec![43; 32]).unwrap();
    assert_eq!(
        *key.token("password_reset", &"ab".repeat(32)),
        "pfQN0yfLqYETdkvKIeEuxan2afHVN1r05CMvKhmoDXU"
    );
    assert_eq!(
        STANDARD.encode(refresh_token_digest("refresh")),
        "1swKCIwHaDxlzSZoYMq42Us6GTexdCDZ2jDKKZwJ+3c="
    );
}
