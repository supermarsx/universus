//! Sign-ins against a provider that lies.

use adapter_provider_oidc::fake::{FakeAnswers, FakeProvider};
use adapter_provider_oidc::{
    Captcha, Provider, ProviderError, ProviderIdentity, ProviderKind, SignInSecrets,
};
use serde_json::{json, Value};

const RETURN: &str = "https://play.example.test/oauth/callback/authentik";

fn secrets() -> SignInSecrets {
    SignInSecrets {
        state: "s".repeat(43).into(),
        nonce: "n".repeat(43).into(),
        verifier: "v".repeat(43).into(),
    }
}

async fn sign_in(
    fake: &FakeProvider,
    provider: &Provider,
) -> Result<ProviderIdentity, ProviderError> {
    let secrets = secrets();
    let url = provider.authorization_url(&secrets, RETURN, false).await?;
    let back = fake.sign_in(&url);
    provider
        .identity(&back.code, Some(&back.sender), &secrets, RETURN, false)
        .await
}

async fn refused(spoil: impl FnOnce(&mut FakeAnswers)) -> &'static str {
    let fake = FakeProvider::start().await;
    spoil(&mut fake.answers());
    let provider = Provider::new(fake.config()).unwrap();
    match sign_in(&fake, &provider).await {
        Err(ProviderError::Refused(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

async fn refused_claim(name: &'static str, value: Value) -> &'static str {
    refused(|answers| {
        answers.spoil_claims = Some(Box::new(move |claims| {
            if value.is_null() {
                claims.as_object_mut().unwrap().remove(name);
            } else {
                claims[name] = value.clone();
            }
        }));
    })
    .await
}

#[tokio::test]
async fn an_honest_provider_says_who_it_is() {
    let fake = FakeProvider::start().await;
    fake.answers().groups = vec!["mods".to_string()];
    let provider = Provider::new(fake.config()).unwrap();
    for only_userinfo in [false, true] {
        fake.answers().claims_only_in_userinfo = only_userinfo;
        let person = sign_in(&fake, &provider).await.unwrap();
        assert_eq!(
            (person.issuer, person.subject.as_str()),
            (fake.base.clone(), "subject-1")
        );
        assert_eq!(person.email.as_deref(), Some("nova@example.test"));
        assert!(person.email_verified);
        assert_eq!(person.name.as_deref(), Some("Nova Prime"));
        assert_eq!(person.groups, ["mods"]);
    }
    fake.answers().email_verified = false;
    assert!(!sign_in(&fake, &provider).await.unwrap().email_verified);
}

#[tokio::test]
async fn wrong_claims_are_refused() {
    let past = |seconds: i64| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        json!(now - seconds)
    };
    for (name, value, reason) in [
        ("iss", json!("https://evil.example"), "wrong_issuer"),
        ("iss", Value::Null, "wrong_issuer"),
        ("aud", json!("another-client"), "wrong_audience"),
        ("aud", json!(["another-client"]), "wrong_audience"),
        (
            "aud",
            json!(["universus-test", "another-client"]),
            "wrong_audience",
        ),
        ("aud", Value::Null, "wrong_audience"),
        ("azp", json!("another-client"), "wrong_audience"),
        ("azp", json!(5), "wrong_audience"),
        ("nonce", json!("n".repeat(42)), "wrong_nonce"),
        ("nonce", Value::Null, "wrong_nonce"),
        ("exp", past(120), "token_expired"),
        ("exp", Value::Null, "token_expired"),
        ("iat", past(3600), "token_expired"),
        ("iat", past(-600), "token_expired"),
        ("nbf", past(-600), "token_expired"),
        ("sub", json!(""), "no_subject"),
        ("sub", Value::Null, "no_subject"),
    ] {
        assert_eq!(
            refused_claim(name, value.clone()).await,
            reason,
            "{name} {value}"
        );
    }
}

#[tokio::test]
async fn wrong_signatures_are_refused() {
    assert_eq!(
        refused(|answers| answers.foreign_key = true).await,
        "signature_invalid"
    );
    // The claims of one token under the signature of another.
    let changed = refused(|answers| {
        answers.spoil_token = Some(Box::new(|token| {
            let mut parts: Vec<String> = token.split('.').map(str::to_string).collect();
            let middle = parts[1].len() / 2;
            let other = if parts[1].as_bytes()[middle] == b'A' {
                "B"
            } else {
                "A"
            };
            parts[1].replace_range(middle..=middle, other);
            parts.join(".")
        }));
    });
    assert_eq!(changed.await, "signature_invalid");
}

#[tokio::test]
async fn weak_algorithms_are_refused() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    for (header, reason) in [
        (json!({"alg": "none"}), "algorithm_not_allowed"),
        (
            json!({"alg": "HS256", "kid": "key-1"}),
            "algorithm_not_allowed",
        ),
        (json!({"alg": "RS256", "kid": "key-1"}), "signature_invalid"),
        (
            json!({"alg": "ES256", "crit": ["b64"]}),
            "algorithm_not_allowed",
        ),
    ] {
        let head = URL_SAFE_NO_PAD.encode(header.to_string());
        let answer = refused(move |answers| {
            answers.spoil_token = Some(Box::new(move |token| {
                let rest = token.split_once('.').unwrap().1;
                format!("{head}.{rest}")
            }));
        });
        assert_eq!(answer.await, reason, "{header}");
    }
}

#[tokio::test]
async fn new_keys_are_fetched_once_they_are_used() {
    let fake = FakeProvider::start().await;
    let provider = Provider::new(fake.config()).unwrap();
    sign_in(&fake, &provider).await.unwrap();
    sign_in(&fake, &provider).await.unwrap();
    assert_eq!(fake.answers().key_requests, 1);
    fake.change_key("key-2");
    sign_in(&fake, &provider).await.unwrap();
    assert_eq!(fake.answers().key_requests, 2);
    // Unknown names cannot be used to flood the provider.
    fake.answers().spoil_token = Some(Box::new(|token| {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine;
        let head = URL_SAFE_NO_PAD.encode(r#"{"alg":"ES256","kid":"unknown"}"#);
        format!("{head}.{}", token.split_once('.').unwrap().1)
    }));
    for _ in 0..3 {
        assert!(sign_in(&fake, &provider).await.is_err());
    }
    assert_eq!(fake.answers().key_requests, 2);
}

#[tokio::test]
async fn code_state_and_sender_belong_to_one_sign_in() {
    let fake = FakeProvider::start().await;
    let provider = Provider::new(fake.config()).unwrap();
    let own = secrets();
    let url = provider
        .authorization_url(&own, RETURN, false)
        .await
        .unwrap();
    let identity =
        |code: String, sender: Option<String>, secrets: SignInSecrets, address: &'static str| {
            let provider = &provider;
            async move {
                provider
                    .identity(&code, sender.as_deref(), &secrets, address, false)
                    .await
            }
        };
    let sender = || Some(fake.base.clone());
    let other = SignInSecrets {
        verifier: "x".repeat(43).into(),
        ..secrets()
    };
    let code = || fake.sign_in(&url).code;
    let refusal = |reason| Err(ProviderError::Refused(reason));
    assert_eq!(
        identity(code(), sender(), other, RETURN).await,
        refusal("code_not_accepted")
    );
    assert_eq!(
        identity(
            code(),
            sender(),
            secrets(),
            "https://play.example.test/other"
        )
        .await,
        refusal("code_not_accepted")
    );
    assert_eq!(
        identity(
            code(),
            Some("https://evil.example".into()),
            secrets(),
            RETURN
        )
        .await,
        refusal("wrong_issuer")
    );
    assert_eq!(
        identity(code(), None, secrets(), RETURN).await,
        refusal("wrong_issuer")
    );
    let once = code();
    assert!(identity(once.clone(), sender(), secrets(), RETURN)
        .await
        .is_ok());
    assert_eq!(
        identity(once, sender(), secrets(), RETURN).await,
        refusal("code_not_accepted")
    );
}

#[tokio::test]
async fn discovery_cannot_lead_elsewhere() {
    let elsewhere = |name: &'static str, value: Value| async move {
        let fake = FakeProvider::start().await;
        fake.answers().spoil_discovery =
            Some(Box::new(move |document| document[name] = value.clone()));
        let provider = Provider::new(fake.config()).unwrap();
        sign_in(&fake, &provider).await
    };
    for (name, value, reason) in [
        ("issuer", json!("https://evil.example"), "wrong_issuer"),
        (
            "token_endpoint",
            json!("https://evil.example/token"),
            "host_not_allowed",
        ),
        (
            "jwks_uri",
            json!("https://evil.example/keys"),
            "host_not_allowed",
        ),
        (
            "authorization_endpoint",
            json!("https://evil.example/a"),
            "host_not_allowed",
        ),
        (
            "userinfo_endpoint",
            json!("http://169.254.169.254/"),
            "host_not_allowed",
        ),
        (
            "code_challenge_methods_supported",
            json!(["plain"]),
            "no_pkce",
        ),
    ] {
        assert_eq!(
            elsewhere(name, value).await,
            Err(ProviderError::Refused(reason)),
            "{name}"
        );
    }
    assert_eq!(
        refused(|answers| answers.redirect_token = true).await,
        "redirected"
    );
    let other_person = refused(|answers| {
        answers.claims_only_in_userinfo = true;
        answers.userinfo_subject = Some("somebody-else".to_string());
    });
    assert_eq!(other_person.await, "wrong_subject");
}

#[tokio::test]
async fn a_stopped_provider_is_unavailable_and_recovers() {
    let fake = FakeProvider::start().await;
    let provider = Provider::new(fake.config()).unwrap();
    fake.answers().down = true;
    assert!(matches!(
        sign_in(&fake, &provider).await,
        Err(ProviderError::Unavailable(_))
    ));
    fake.answers().down = false;
    assert!(sign_in(&fake, &provider).await.is_ok());
}

#[tokio::test]
async fn signing_in_again_must_be_recent() {
    let fake = FakeProvider::start().await;
    let provider = Provider::new(fake.config()).unwrap();
    let again = || async {
        let secrets = secrets();
        let url = provider
            .authorization_url(&secrets, RETURN, true)
            .await
            .unwrap();
        assert!(url.contains("prompt=login") && url.contains("max_age=0"));
        let back = fake.sign_in(&url);
        provider
            .identity(&back.code, Some(&back.sender), &secrets, RETURN, true)
            .await
    };
    assert!(again().await.is_ok());
    fake.answers().spoil_claims = Some(Box::new(|claims| claims["auth_time"] = json!(1)));
    assert_eq!(
        again().await,
        Err(ProviderError::Refused("not_signed_in_again"))
    );
}

#[tokio::test]
async fn discord_and_github_are_known_by_number() {
    let fake = FakeProvider::start().await;
    fake.answers().subject = "80351110224678912".to_string();
    for kind in [ProviderKind::Discord, ProviderKind::Github] {
        let provider = Provider::new(fake.oauth_config(kind)).unwrap();
        for verified in [true, false] {
            fake.answers().email_verified = verified;
            let person = sign_in(&fake, &provider).await.unwrap();
            assert_eq!(person.subject, "80351110224678912");
            assert_eq!(person.email.as_deref(), Some("nova@example.test"));
            assert_eq!(person.email_verified, verified);
            assert_eq!(person.name.as_deref(), Some("nova"));
        }
    }
}

#[tokio::test]
async fn a_captcha_counts_for_its_page_and_form_only() {
    use axum::{routing::post, Json, Router};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/verify", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/verify",
        post(|body: String| async move {
            assert!(body.contains("secret=hush") && !body.contains("remoteip"));
            let good = body.contains("response=good");
            Json(json!({"success": good, "hostname": "play.example.test", "action": "login"}))
        }),
    );
    tokio::spawn(
        axum::Server::from_tcp(listener)
            .unwrap()
            .serve(app.into_make_service()),
    );
    let captcha = Captcha::at("turnstile", "site".into(), "hush".into(), &address, true).unwrap();
    let ask = |answer, action, host| captcha.accepts(answer, action, host);
    assert_eq!(ask("good", "login", "play.example.test").await, Ok(true));
    assert_eq!(ask("bad", "login", "play.example.test").await, Ok(false));
    assert_eq!(
        ask("good", "register", "play.example.test").await,
        Ok(false)
    );
    assert_eq!(ask("good", "login", "evil.example").await, Ok(false));
    assert_eq!(ask("", "login", "play.example.test").await, Ok(false));
    assert!(!format!("{captcha:?}").contains("hush"));
    assert!(Captcha::from_settings(|_| None).unwrap().is_none());
}
