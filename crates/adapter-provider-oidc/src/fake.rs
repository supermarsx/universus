//! A sign-in provider on this machine whose answers a test can spoil.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::{Form, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

use crate::token::now;
use crate::{OauthEndpoints, ProviderConfig, ProviderKind};

pub const CLIENT_ID: &str = "universus-test";
pub const CLIENT_SECRET: &str = "fake client secret/+%";

type Change = Box<dyn Fn(&mut Value) + Send>;

/// What the provider says. A test changes it between two sign-ins.
pub struct FakeAnswers {
    pub subject: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub groups: Vec<String>,
    /// Changes the claims of the ID token before it is signed.
    pub spoil_claims: Option<Change>,
    pub spoil_discovery: Option<Change>,
    /// Changes the finished ID token.
    pub spoil_token: Option<Box<dyn Fn(String) -> String + Send>>,
    /// Signs with a key that is not published.
    pub foreign_key: bool,
    pub claims_only_in_userinfo: bool,
    pub userinfo_subject: Option<String>,
    pub down: bool,
    pub redirect_token: bool,
    pub key_requests: usize,
    key: (String, Arc<EcdsaKeyPair>),
    codes: HashMap<String, Authorization>,
    issued: usize,
}

#[derive(Clone)]
struct Authorization {
    challenge: String,
    nonce: Option<String>,
    return_address: String,
}

#[derive(Clone)]
pub struct FakeProvider {
    pub base: String,
    answers: Arc<Mutex<FakeAnswers>>,
}

/// What the provider adds to the return address.
#[derive(Debug, Clone)]
pub struct FakeReturn {
    pub code: String,
    pub state: String,
    pub sender: String,
}

fn new_key(name: &str) -> (String, Arc<EcdsaKeyPair>) {
    let random = SystemRandom::new();
    let document = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
    let pair =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, document.as_ref(), &random)
            .unwrap();
    (name.to_string(), Arc::new(pair))
}

impl FakeProvider {
    /// Runs until the test ends.
    pub async fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fake = Self {
            base,
            answers: Arc::new(Mutex::new(FakeAnswers {
                subject: "subject-1".to_string(),
                email: Some("nova@example.test".to_string()),
                email_verified: true,
                groups: Vec::new(),
                spoil_claims: None,
                spoil_discovery: None,
                spoil_token: None,
                foreign_key: false,
                claims_only_in_userinfo: false,
                userinfo_subject: None,
                down: false,
                redirect_token: false,
                key_requests: 0,
                key: new_key("key-1"),
                codes: HashMap::new(),
                issued: 0,
            })),
        };
        let app = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/keys", get(keys))
            .route("/token", post(token))
            .route("/userinfo", get(userinfo))
            .route("/user", get(user))
            .route("/emails", get(emails))
            .with_state(fake.clone());
        listener.set_nonblocking(true).unwrap();
        tokio::spawn(
            axum::Server::from_tcp(listener)
                .unwrap()
                .serve(app.into_make_service()),
        );
        fake
    }

    pub fn answers(&self) -> MutexGuard<'_, FakeAnswers> {
        self.answers.lock().unwrap()
    }

    pub fn change_key(&self, name: &str) {
        self.answers().key = new_key(name);
    }

    pub fn config(&self) -> ProviderConfig {
        ProviderConfig {
            id: "authentik",
            kind: ProviderKind::Oidc,
            label: "Fake".to_string(),
            client_id: CLIENT_ID.to_string(),
            client_secret: Zeroizing::new(CLIENT_SECRET.to_string()),
            issuer: self.base.clone(),
            issuer_aliases: &[],
            scopes: "openid profile email".to_string(),
            hosts: Vec::new(),
            allow_private_addresses: true,
            endpoints: None,
            groups_claim: "groups".to_string(),
            roles: BTreeMap::new(),
        }
    }

    /// As Discord, or as GitHub, whose addresses are a separate list.
    pub fn oauth_config(&self, kind: ProviderKind) -> ProviderConfig {
        let id = if kind == ProviderKind::Github {
            "github"
        } else {
            "discord"
        };
        ProviderConfig {
            id,
            // The same subject elsewhere is somebody else.
            issuer: format!("{}/{id}", self.base),
            kind,
            endpoints: Some(OauthEndpoints {
                authorization: format!("{}/{id}/authorize", self.base),
                token: format!("{}/token", self.base),
                user: format!("{}/user", self.base),
                emails: (kind == ProviderKind::Github).then(|| format!("{}/emails", self.base)),
            }),
            ..self.config()
        }
    }

    /// The person signs in and agrees at the address the browser was sent to.
    pub fn sign_in(&self, authorization_url: &str) -> FakeReturn {
        let url = Url::parse(authorization_url).unwrap();
        let (sender, _) = authorization_url.split_once("/authorize?").unwrap();
        assert!(sender.starts_with(&self.base));
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["client_id"], CLIENT_ID);
        assert_eq!(query["code_challenge_method"], "S256");
        assert!(query["state"].len() >= 32);
        let mut answers = self.answers();
        answers.issued += 1;
        let code = format!("code-{}", answers.issued);
        answers.codes.insert(
            code.clone(),
            Authorization {
                challenge: query["code_challenge"].clone(),
                nonce: query.get("nonce").cloned(),
                return_address: query["redirect_uri"].clone(),
            },
        );
        FakeReturn {
            code,
            state: query["state"].clone(),
            sender: sender.to_string(),
        }
    }
}

async fn discovery(State(fake): State<FakeProvider>) -> Response {
    let answers = fake.answers();
    if answers.down {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let base = &fake.base;
    let mut document = json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "jwks_uri": format!("{base}/keys"),
        "userinfo_endpoint": format!("{base}/userinfo"),
        "code_challenge_methods_supported": ["plain", "S256"],
        "authorization_response_iss_parameter_supported": true
    });
    if let Some(spoil) = &answers.spoil_discovery {
        spoil(&mut document);
    }
    Json(document).into_response()
}

async fn keys(State(fake): State<FakeProvider>) -> Response {
    let mut answers = fake.answers();
    answers.key_requests += 1;
    let (name, key) = &answers.key;
    let point = key.public_key().as_ref();
    Json(json!({ "keys": [{
        "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": name,
        "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
        "y": URL_SAFE_NO_PAD.encode(&point[33..65])
    }] }))
    .into_response()
}

async fn token(
    State(fake): State<FakeProvider>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let refuse =
        |error: &str| (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response();
    let encoded: String = url::form_urlencoded::byte_serialize(CLIENT_SECRET.as_bytes()).collect();
    let basic = format!(
        "Basic {}",
        STANDARD.encode(format!("{CLIENT_ID}:{encoded}"))
    );
    let in_header = headers
        .get(header::AUTHORIZATION)
        .is_some_and(|value| value == basic.as_str());
    let in_body = form.get("client_secret").map(String::as_str) == Some(CLIENT_SECRET)
        && form.get("client_id").map(String::as_str) == Some(CLIENT_ID);
    if !in_header && !in_body {
        return refuse("invalid_client");
    }
    let mut answers = fake.answers();
    if answers.redirect_token {
        return (
            StatusCode::TEMPORARY_REDIRECT,
            [(header::LOCATION, "http://127.0.0.1:1/token")],
        )
            .into_response();
    }
    // Every code works once.
    let Some(authorization) = form.get("code").and_then(|code| answers.codes.remove(code)) else {
        return refuse("invalid_grant");
    };
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)) != authorization.challenge
        || form.get("redirect_uri") != Some(&authorization.return_address)
        || form.get("grant_type").map(String::as_str) != Some("authorization_code")
    {
        return refuse("invalid_grant");
    }
    let mut claims = json!({
        "iss": fake.base, "aud": CLIENT_ID, "sub": answers.subject,
        "iat": now(), "exp": now() + 300, "auth_time": now(),
        "nonce": authorization.nonce
    });
    if !answers.claims_only_in_userinfo {
        add_person(&mut claims, &answers);
    }
    if let Some(spoil) = &answers.spoil_claims {
        spoil(&mut claims);
    }
    let (name, mut key) = answers.key.clone();
    if answers.foreign_key {
        key = new_key(&name).1;
    }
    let encode = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let signed = format!(
        "{}.{}",
        encode(&json!({ "alg": "ES256", "typ": "JWT", "kid": name })),
        encode(&claims)
    );
    let signature = key.sign(&SystemRandom::new(), signed.as_bytes()).unwrap();
    let mut token = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature));
    if let Some(spoil) = &answers.spoil_token {
        token = spoil(token);
    }
    Json(json!({ "access_token": "fake-access", "token_type": "Bearer", "id_token": token }))
        .into_response()
}

fn add_person(claims: &mut Value, answers: &FakeAnswers) {
    if let Some(email) = &answers.email {
        claims["email"] = json!(email);
        claims["email_verified"] = json!(answers.email_verified);
    }
    claims["groups"] = json!(answers.groups);
    claims["preferred_username"] = json!("Nova Prime");
}

fn has_access(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .is_some_and(|value| value == "Bearer fake-access")
}

async fn userinfo(State(fake): State<FakeProvider>, headers: HeaderMap) -> Response {
    if !has_access(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let answers = fake.answers();
    let subject = answers
        .userinfo_subject
        .as_ref()
        .unwrap_or(&answers.subject);
    let mut claims = json!({ "sub": subject });
    add_person(&mut claims, &answers);
    Json(claims).into_response()
}

async fn user(State(fake): State<FakeProvider>, headers: HeaderMap) -> Response {
    if !has_access(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let answers = fake.answers();
    let id = answers
        .subject
        .parse::<u64>()
        .map_or_else(|_| json!(answers.subject), |id| json!(id));
    Json(json!({
        "id": id, "login": "nova", "username": "nova",
        "email": answers.email, "verified": answers.email_verified
    }))
    .into_response()
}

async fn emails(State(fake): State<FakeProvider>, headers: HeaderMap) -> Response {
    if !has_access(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let answers = fake.answers();
    Json(json!([
        { "email": "other@example.test", "primary": false, "verified": true, "visibility": null },
        { "email": answers.email, "primary": true, "verified": answers.email_verified, "visibility": "private" }
    ]))
    .into_response()
}
