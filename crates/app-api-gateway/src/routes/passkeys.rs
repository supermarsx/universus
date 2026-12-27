//! Additional second factors. WebAuthn ceremony state never leaves the server.
//! Password/provider verification and the normal second-factor attempt limit
//! precede assertion checks. TOTP and recovery codes remain independent.
use axum::{
    extract::DefaultBodyLimit,
    http::{header, HeaderValue, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use platform_auth::{Claims, LiveSession};
use platform_db::Database;
use serde::Deserialize;
use serde_json::{json, Value};
use webauthn_rs::prelude::*;

use super::auth::{invalid_code, session_repository_error, session_security};
use crate::accounts::AccountRepository;
use crate::auth_guard::{refusal, require_recent_proof, AuthenticatedClaims, RefusalCode};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{
    bad_request, conflict, service_unavailable, success, unauthorized, Rejection,
};

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/auth/passkeys", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/auth/passkeys/register/options",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/auth/passkeys/register/finish",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/auth/passkeys/remove", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/auth/passkeys", get(list))
        .route("/api/auth/passkeys/register/options", post(options))
        .route("/api/auth/passkeys/register/finish", post(register))
        .route("/api/auth/passkeys/remove", post(remove))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::map_response(no_store))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn origin(staff: bool) -> Option<String> {
    if !staff {
        return platform_auth::public_site_url().ok();
    }
    let url = std::env::var("ADMIN_SITE_URL").ok()?;
    if url.trim().is_empty() {
        return None;
    }
    // Same origin policy as admin-web: plain HTTP only on loopback.
    platform_auth::parse_public_site_url(&url, true).ok()
}

fn relying_party(staff: bool) -> Option<Webauthn> {
    // No origin, domain or port from request headers.
    let origin = Url::parse(&origin(staff)?).ok()?;
    WebauthnBuilder::new(origin.domain()?, &origin)
        .ok()?
        .rp_name(if staff {
            "Universus Admin"
        } else {
            "Universus"
        })
        .allow_subdomains(false)
        .allow_any_port(false)
        .build()
        .ok()
}

fn unavailable() -> Rejection {
    service_unavailable("Passkeys are unavailable").into()
}

async fn management<'a>(
    db: &Database,
    session: Option<&LiveSession>,
    claims: &'a Claims,
) -> Result<(&'a str, bool), Rejection> {
    require_recent_proof(session)?;
    if !session.is_some_and(|s| s.second_factor_enrolled && s.second_factor_verified) {
        return Err(conflict("There is no second factor").into());
    }
    let sid = claims
        .sid
        .as_deref()
        .ok_or_else(|| unauthorized("Unauthorized"))?;
    let staff = session.is_some_and(|s| s.staff_site);
    if staff
        && !db
            .staff_passkey_management(&claims.sub, sid)
            .await
            .map_err(session_repository_error)?
    {
        return Err(unauthorized("Unauthorized").into());
    }
    Ok((sid, staff))
}

async fn list(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
) -> Result<Response, Rejection> {
    if !accounts.is_durable() {
        return Ok(success(json!({"available": false, "keys": []})));
    }
    let db = accounts.durable().map_err(session_repository_error)?;
    let staff = session.as_deref().is_some_and(|s| s.staff_site);
    if staff {
        management(db, session.as_deref(), &claims).await?;
    }
    let rows = db
        .passkeys(&claims.sub)
        .await
        .map_err(session_repository_error)?;
    let keys: Vec<_> = rows
        .into_iter()
        .filter(|row| row.credential.get("staffPasskey").is_some() == staff)
        .map(|row| json!({"id": row.id,"name": row.name}))
        .collect();
    Ok(success(
        json!({"available": relying_party(staff).is_some(), "keys": keys}),
    ))
}

fn stored_key(key: &Passkey, staff: bool) -> Value {
    if staff {
        json!({"staffPasskey": key, "origin": origin(true)})
    } else {
        json!(key)
    }
}

async fn keys(db: &Database, owner: &str, staff: bool) -> Result<Vec<Passkey>, Rejection> {
    let site = origin(staff).ok_or_else(unavailable)?;
    db.passkeys(owner)
        .await
        .map_err(session_repository_error)?
        .into_iter()
        .filter_map(|mut row| {
            if staff {
                (row.credential["origin"].as_str() == Some(site.as_str()))
                    .then(|| row.credential["staffPasskey"].take())
            } else {
                row.credential
                    .get("staffPasskey")
                    .is_none()
                    .then_some(row.credential)
            }
        })
        .map(|key| serde_json::from_value(key).map_err(|_| unavailable()))
        .collect()
}

async fn options(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
    Json(_): Json<serde_json::Map<String, Value>>,
) -> Result<Response, Rejection> {
    let db = accounts.durable().map_err(session_repository_error)?;
    let (sid, staff) = management(db, session.as_deref(), &claims).await?;
    let rp = relying_party(staff).ok_or_else(unavailable)?;
    let existing = keys(db, &claims.sub, staff).await?;
    if existing.len() >= 10 {
        return Err(conflict("Passkey limit reached").into());
    }
    let excluded = existing.iter().map(|key| key.cred_id().clone()).collect();
    // Keep distinct handles when both sites share a domain on different ports.
    let audience = if staff { "staff-passkey" } else { "passkey" };
    let handle = session_security()?.digest_account_id(&format!(
        "{audience}:{:?}:{}",
        claims.universe_id, claims.sub
    ));
    let user = Uuid::from_slice(&handle[..16]).map_err(|_| unavailable())?;
    let (options, state) = rp
        .start_passkey_registration(user, &claims.username, &claims.username, Some(excluded))
        .map_err(|_| unavailable())?;
    let id = platform_auth::generate_secure_id();
    if !db
        .save_passkey_challenge(
            &claims.sub,
            &id,
            "register",
            &json!({"state": state, "session": sid}),
        )
        .await
        .map_err(session_repository_error)?
    {
        return Err(conflict("Start the enrolment again").into());
    }
    Ok(success(
        json!({"challengeId":id, "publicKey":options.public_key}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    challenge_id: String,
    name: String,
    credential: Value,
}

async fn register(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
    Json(input): Json<Registration>,
) -> Result<Response, Rejection> {
    let db = accounts.durable().map_err(session_repository_error)?;
    let (sid, staff) = management(db, session.as_deref(), &claims).await?;
    let rp = relying_party(staff).ok_or_else(unavailable)?;
    let name = input.name.trim();
    if !(1..=64).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(bad_request("Invalid passkey name").into());
    }
    let (mut challenge, enrollment_id) = db
        .take_passkey_challenge(&claims.sub, &input.challenge_id, "register")
        .await
        .map_err(session_repository_error)?
        .ok_or_else(invalid_code)?;
    if challenge["session"].as_str() != Some(sid) {
        return Err(invalid_code().into());
    }
    let state = serde_json::from_value(challenge["state"].take()).map_err(|_| unavailable())?;
    let credential: RegisterPublicKeyCredential =
        serde_json::from_value(input.credential).map_err(|_| invalid_code())?;
    let key = rp
        .finish_passkey_registration(&credential, &state)
        .map_err(|_| invalid_code())?;
    let id = URL_SAFE_NO_PAD.encode(key.cred_id());
    if !db
        .save_passkey(
            &claims.sub,
            &id,
            name,
            &stored_key(&key, staff),
            &enrollment_id,
        )
        .await
        .map_err(session_repository_error)?
    {
        return Err(conflict("Start the enrolment again").into());
    }
    Ok(success(json!({})))
}

#[derive(Deserialize)]
struct Removal {
    id: String,
}

async fn remove(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
    Json(input): Json<Removal>,
) -> Result<Response, Rejection> {
    let db = accounts.durable().map_err(session_repository_error)?;
    let (_, staff) = management(db, session.as_deref(), &claims).await?;
    if !db
        .remove_site_passkey(&claims.sub, &input.id, staff)
        .await
        .map_err(session_repository_error)?
    {
        return Err(conflict("Passkey not found").into());
    }
    Ok(success(json!({})))
}

async fn begin_login(db: &Database, owner: &str, binding: Option<&str>) -> Option<Value> {
    if binding == Some("") {
        return None;
    }
    let rp = relying_party(binding.is_some())?;
    let existing = keys(db, owner, binding.is_some()).await.ok()?;
    if existing.is_empty() {
        return None;
    }
    let (options, state) = rp.start_passkey_authentication(&existing).ok()?;
    let id = platform_auth::generate_secure_id();
    // Snapshot the keys for a compare-and-swap on completion. A concurrent
    // change or removal must invalidate the outstanding assertion.
    let stored = json!({"state":state, "keys":existing, "binding":binding});
    db.save_passkey_challenge(owner, &id, "login", &stored)
        .await
        .ok()?
        .then(|| json!({"challengeId":id,"publicKey":options.public_key}))
}

pub(super) async fn second_factor_required(
    db: &Database,
    owner: &str,
    email: bool,
    app: bool,
    binding: Option<&str>,
) -> Response {
    let code = "second_factor_required";
    let message = "Enter the code from your authenticator app or a recovery code.";
    let options = begin_login(db, owner, binding).await;
    if options.is_none() && !email {
        return refusal(StatusCode::FORBIDDEN, code, message);
    }
    let mut response = (
        StatusCode::FORBIDDEN,
        Json(json!({
            "success":false,"code":code,"error":message,"data":{"passkey":options,"emailLogin":email,"enrolledApp":app}
        })),
    )
        .into_response();
    response.extensions_mut().insert(RefusalCode(code));
    no_store(response).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assertion {
    challenge_id: String,
    credential: Value,
}

pub(super) async fn verify(
    db: &Database,
    owner: &str,
    assertion: &str,
    binding: Option<&str>,
) -> Result<(), Rejection> {
    if assertion.len() > 32 * 1024 {
        return Err(invalid_code().into());
    }
    let input: Assertion = serde_json::from_str(assertion).map_err(|_| invalid_code())?;
    let (mut challenge, _) = db
        .take_passkey_challenge(owner, &input.challenge_id, "login")
        .await
        .map_err(session_repository_error)?
        .ok_or_else(invalid_code)?;
    if binding == Some("") || challenge["binding"].as_str() != binding {
        return Err(invalid_code().into());
    }
    let staff = binding.is_some();
    let rp = relying_party(staff).ok_or_else(unavailable)?;
    let state = serde_json::from_value(challenge["state"].take()).map_err(|_| unavailable())?;
    let credential: PublicKeyCredential =
        serde_json::from_value(input.credential).map_err(|_| invalid_code())?;
    let result = rp
        .finish_passkey_authentication(&credential, &state)
        .map_err(|_| invalid_code())?;
    if !result.user_verified() {
        return Err(invalid_code().into());
    }
    let existing: Vec<Passkey> =
        serde_json::from_value(challenge["keys"].take()).map_err(|_| unavailable())?;
    let mut key = existing
        .into_iter()
        .find(|k| k.cred_id() == result.cred_id())
        .ok_or_else(invalid_code)?;
    let id = URL_SAFE_NO_PAD.encode(key.cred_id());
    let previous = stored_key(&key, staff);
    key.update_credential(&result).ok_or_else(invalid_code)?;
    if !db
        .update_passkey(owner, &id, &previous, &stored_key(&key, staff))
        .await
        .map_err(session_repository_error)?
    {
        return Err(invalid_code().into());
    }
    Ok(())
}
