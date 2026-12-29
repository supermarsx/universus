use std::net::SocketAddr;
use std::sync::OnceLock;

use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, Path};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use platform_auth::{LiveSession, ACCESS_TOKEN_HEADER, REFRESH_TOKEN_HEADER, STAFF_SITE_HEADER};
use platform_db::{
    normalize_account_email, password_is_usable, AccountCreateInput, AccountRow, AuthActionPurpose,
    AuthAttemptScope, AuthPrincipal, AuthRefreshRotateInput, AuthRegistrationThrottlePolicy,
    AuthSessionCreateInput, AuthSessionError, AuthSessionProof, ProviderRegistration,
    RegistrationDetails, SecondFactorAttempt, SecondFactorOutcome, NO_PASSWORD,
};
use serde::{Deserialize, Serialize};

use super::appeals::offer as offer_appeal;
use super::oauth::AlreadyRegistered;
use super::passkeys::StaffBinding;
use crate::accounts::{
    AccountRepository, IdentityKeys, RegistrationError, RepositoryError, SessionSecurityConfig,
};
use crate::auth_guard::SharedStaffSite;
use crate::auth_guard::{
    refusal, universe_is_moving, AuthUser as AuthenticatedUser, AuthenticatedClaims, BearerToken,
};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::challenge::{ChallengeAnswer, ChallengeForm, ChallengeGate};
pub(super) use crate::password_queue::Asker;
use crate::password_queue::{PasswordQueue, Turn};
use crate::providers::SignInProviders;
use crate::response::{
    bad_request, conflict, internal_error, service_unavailable, success, unauthorized, Rejection,
};

use crate::terms::{TermsAnswer, TermsSettings};

const INVALID_CREDENTIALS: &str = "Invalid email or password";

/// Five wrong codes, or five wrong passwords while signed in, block further
/// tries for 15 minutes.
pub(super) const CONFIRMATION_LIMIT: AuthRegistrationThrottlePolicy =
    AuthRegistrationThrottlePolicy {
        window_seconds: 900,
        attempt_limit: 5,
        block_seconds: 900,
    };

#[derive(Deserialize)]
struct LoginRequest {
    email: String,
    password: String,
    #[serde(default, rename = "staffLink")]
    staff_link: Option<String>,
    /// One-time or recovery code, for accounts with a second factor.
    #[serde(default)]
    code: Option<String>,
    #[serde(default, alias = "deviceLabel")]
    device_label: Option<String>,
    #[serde(default)]
    challenge: Option<ChallengeAnswer>,
}

#[derive(Deserialize)]
struct RegisterRequest {
    username: String,
    email: String,
    password: String,
    #[serde(default, alias = "deviceLabel")]
    device_label: Option<String>,
    /// The first open universe if absent.
    #[serde(default, alias = "universeId")]
    universe_id: Option<i64>,
    #[serde(default, alias = "invitationToken")]
    invitation_token: Option<String>,
    /// The language of the page, for the first emails.
    #[serde(default)]
    language: Option<String>,
    #[serde(flatten)]
    terms: TermsAnswer,
    #[serde(default)]
    challenge: Option<ChallengeAnswer>,
}

#[derive(Deserialize)]
struct StepUpRequest {
    password: String,
    #[serde(default)]
    code: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefreshRequest {
    refresh_token: String,
}

#[derive(Debug, Serialize)]
struct AuthUser {
    id: String,
    username: String,
    email: String,
}

impl From<&AccountRow> for AuthUser {
    fn from(account: &AccountRow) -> Self {
        Self {
            id: account.id.clone(),
            username: account.username.clone(),
            email: account.email.clone(),
        }
    }
}

impl From<&AuthPrincipal> for AuthUser {
    fn from(principal: &AuthPrincipal) -> Self {
        Self {
            id: principal.user_id.clone(),
            username: principal.username.clone(),
            email: principal.email.clone(),
        }
    }
}

/// The tokens travel in response headers, never in the body, so that page
/// scripts cannot read them. The site's proxy turns them into cookies.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthPayload {
    user: AuthUser,
    expires_in_seconds: i64,
    refresh_expires_in_seconds: i64,
    session_id: String,
    /// Set on registration: whether the verification mail could be queued.
    #[serde(skip_serializing_if = "Option::is_none")]
    verification_queued: Option<bool>,
    /// Where to go on, after signing in at a provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StepUpPayload {
    valid_for_seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LogoutPayload {
    revoked: bool,
    session_revocation_supported: bool,
    reason: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionPayload {
    session_id: String,
    device_label: Option<String>,
    /// Only the network, such as "203.0.113.0/24".
    address: Option<String>,
    created_at_unix: i64,
    last_used_at_unix: i64,
    expires_at_unix: i64,
    revoked_at_unix: Option<i64>,
    current: bool,
    /// Opened at the admin site.
    staff_site: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionRevocationPayload {
    revoked: bool,
}

#[derive(Debug, Serialize)]
struct ErrorPayload {
    success: bool,
    error: &'static str,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("POST", "/api/auth/login", ActorPolicy::Public),
    rule!("POST", "/api/auth/register", ActorPolicy::Public),
    rule!("GET", "/api/auth/options", ActorPolicy::Public),
    rule!("GET", "/api/auth/legal", ActorPolicy::Public),
    rule!("GET", "/api/auth/conditions", ActorPolicy::Player),
    rule!("POST", "/api/auth/terms", ActorPolicy::Player),
    rule!("POST", "/api/auth/refresh", ActorPolicy::Public),
    rule!("POST", "/api/auth/logout", ActorPolicy::Player),
    rule!("GET", "/api/auth/me", ActorPolicy::Player),
    rule!("GET", "/api/auth/session", ActorPolicy::Player),
    rule!("POST", "/api/auth/step-up", ActorPolicy::Player),
    rule!("GET", "/api/auth/sessions", ActorPolicy::Player),
    rule!("DELETE", "/api/auth/sessions", ActorPolicy::Player),
    rule!(
        "DELETE",
        "/api/auth/sessions/:session_id",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/auth/login", post(login_handler))
        .route("/api/auth/register", post(register_handler))
        .route("/api/auth/options", get(options_handler))
        .route("/api/auth/legal", get(legal_handler))
        .route("/api/auth/conditions", get(conditions_handler))
        .route("/api/auth/terms", post(accept_terms_handler))
        .route("/api/auth/logout", post(logout_handler))
        .route("/api/auth/me", get(me_handler))
        .route("/api/auth/session", get(session_handler))
        .route("/api/auth/step-up", post(step_up_handler))
        .route("/api/auth/refresh", post(refresh_handler))
        .route("/api/auth/sessions", get(list_sessions_handler))
        .route("/api/auth/sessions", delete(revoke_all_sessions_handler))
        .route(
            "/api/auth/sessions/:session_id",
            delete(revoke_session_handler),
        )
}

/// Only the public disclosures below may leave the legal settings category.
/// Use the same first shard as the global settings editor, even before sign-in.
async fn legal_handler(
    Extension(database): Extension<Option<platform_db::Database>>,
    Extension(accounts): Extension<AccountRepository>,
) -> Result<Response, Rejection> {
    let terms = terms_settings()?;
    let database = accounts
        .several_shards()
        .map(|router| router.first_shard().database())
        .or(database.as_ref());
    let settings = match database {
        Some(database) => database
            .settings(Some("legal"))
            .await
            .map_err(|_| service_unavailable("Legal information is unavailable"))?,
        None => Vec::new(),
    };
    let value = |key: &str| {
        settings
            .iter()
            .find(|row| row.key == key && !row.is_secret && row.data_type == "string")
            .and_then(|row| row.value.as_deref())
            .map(str::trim)
            .unwrap_or_default()
    };
    let mut details = serde_json::Map::new();
    for field in [
        "operator",
        "address",
        "email",
        "phone",
        "representative",
        "register",
        "vat",
        "authority",
        "dpo",
        "adr",
        "accessibility",
        "notice",
        "withdrawal",
        "report",
        "regulated",
    ] {
        details.insert(field.into(), value(&format!("legal.{field}")).into());
    }
    for (field, key, fallback, document, local) in [
        (
            "termsUrl",
            "legal.terms_url",
            terms.terms_url,
            "terms",
            "/terms",
        ),
        (
            "privacyUrl",
            "legal.privacy_url",
            terms.privacy_url,
            "privacy",
            "/privacy-policy",
        ),
        (
            "returnsUrl",
            "legal.returns_url",
            String::new(),
            "returns",
            "/returns",
        ),
    ] {
        let text = value(&format!("legal.{document}_text"));
        details.insert(format!("{document}Text"), text.into());
        let address = value(key);
        let url = if !text.is_empty() {
            local
        } else if platform_db::https_host(address).is_some() {
            address
        } else if crate::terms::is_local_path(&fallback)
            || platform_db::https_host(&fallback).is_some()
        {
            &fallback
        } else {
            ""
        };
        details.insert(field.into(), url.into());
    }
    for (field, key) in [
        ("complaintsUrl", "legal.complaints_url"),
        ("complaintsLabel", "legal.complaints_label"),
        ("footerLinks", "legal.footer_links"),
    ] {
        details.insert(field.into(), value(key).into());
    }
    Ok(success(details))
}

/// What the pages for signing in and signing up have to offer.
async fn options_handler(Extension(providers): Extension<SignInProviders>) -> Response {
    match terms_settings() {
        Ok(terms) => success(serde_json::json!({
            "terms": terms,
            "providers": provider_buttons(&providers),
        })),
        Err(rejection) => rejection.into_response(),
    }
}

pub(super) fn provider_buttons(providers: &SignInProviders) -> Vec<serde_json::Value> {
    providers
        .all()
        .iter()
        .map(|provider| {
            let config = provider.config();
            serde_json::json!({ "id": config.id, "label": config.label })
        })
        .collect()
}

pub(super) fn terms_settings() -> Result<TermsSettings, Rejection> {
    TermsSettings::from_environment().map_err(|error| {
        tracing::error!(%error, "invalid terms settings");
        service_unavailable("Account service is unavailable").into()
    })
}

/// What the account has to do before it can go on playing.
async fn conditions_handler(session: Option<Extension<LiveSession>>) -> Response {
    let conditions = session
        .map(|Extension(session)| session.conditions)
        .unwrap_or_default();
    match terms_settings() {
        Ok(terms) => success(serde_json::json!({
            "termsRequired": terms.outstanding(conditions.accepted_terms.as_ref()),
            "verificationRequired": conditions.verification_overdue,
            // `null` once the address is verified.
            "verificationDueAtUnix": conditions.verification_due_at_unix,
            "terms": terms,
        })),
        Err(rejection) => rejection.into_response(),
    }
}

async fn accept_terms_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    payload: Result<Json<TermsAnswer>, JsonRejection>,
) -> Response {
    let Ok(Json(answer)) = payload else {
        return bad_request("Invalid answer");
    };
    let result = async {
        let accepted = terms_settings()?.confirm(&answer)?;
        let user_id = claims
            .sub
            .parse()
            .map_err(|_| unauthorized("Unauthorized"))?;
        accounts
            .durable()
            .map_err(session_repository_error)?
            .accept_terms(user_id, &accepted)
            .await
            .map_err(session_repository_error)?;
        Ok::<_, Rejection>(success(serde_json::json!({ "accepted": accepted })))
    };
    result.await.unwrap_or_else(IntoResponse::into_response)
}

async fn login_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    shared: Option<Extension<SharedStaffSite>>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<LoginRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid login payload"),
    };
    let email = normalize_account_email(&input.email);
    let staff = headers.contains_key(STAFF_SITE_HEADER);
    let link = input.staff_link.as_deref();
    if !valid_email(&email)
        || input.password.len() > 1024
        || input.password.is_empty() != link.is_some()
        || link.is_some_and(|proof| !staff || proof.is_empty() || proof.len() > 43)
    {
        return bad_request("A valid email and password are required");
    }
    let device_label = match normalize_device_label(input.device_label) {
        Ok(label) => label,
        Err(message) => return bad_request(message),
    };
    let security = match SessionSecurityConfig::from_environment() {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "invalid session security configuration");
            return service_unavailable("Account service is unavailable");
        }
    };
    let account_digest = security.digest_account(&email);
    let binding = staff.then(|| {
        headers
            .get("x-staff-login-binding")
            .and_then(|v| v.to_str().ok())
            .filter(|value| {
                value.len() == 43
                    && value
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            })
            .map(|value| {
                let context = if shared.is_some() {
                    "shared-staff-login"
                } else {
                    "staff-login"
                };
                security.digest_account_id(&format!("{context}:{value}"))
            })
            .unwrap_or_default()
    });
    if link.is_some() && binding.as_ref().is_none_or(|v| v.is_empty()) {
        return unauthorized(INVALID_CREDENTIALS);
    }
    let client = client_block(connect_info.as_ref());
    let ip_digest = security.digest_ip(client.as_deref());
    let user_agent_digest = security.digest_user_agent(
        headers
            .get(header::USER_AGENT)
            .and_then(|value| value.to_str().ok()),
    );
    match accounts
        .auth_login_throttle_status(&account_digest, ip_digest.as_deref())
        .await
    {
        Ok(status) if status.blocked => return rate_limited(status.retry_after_seconds),
        Ok(_) => {}
        Err(error) => return session_repository_error(error),
    }
    let challenge = async {
        let window = security.throttle_policy.window_seconds;
        let count = |scope, digest: Vec<u8>| {
            let accounts = &accounts;
            async move {
                accounts
                    .auth_attempt_count(scope, &digest, window)
                    .await
                    .map(|count| count.failures)
                    .map_err(session_repository_error)
            }
        };
        // Counted for unknown addresses too, so this tells nobody anything.
        let mut failures = count(AuthAttemptScope::Account, account_digest.clone()).await?;
        if let Some(digest) = &ip_digest {
            failures = failures.max(count(AuthAttemptScope::Ip, digest.clone()).await?);
        }
        ChallengeGate {
            accounts: &accounts,
            security: &security,
            providers: &providers,
            client: client.as_deref(),
        }
        .pass(ChallengeForm::Login, failures, input.challenge.as_ref())
        .await
    };
    if let Err(rejection) = challenge.await {
        return rejection.into_response();
    }

    // From here on, for an unknown address as well, on one shard.
    let on_shard = match accounts.for_email(&email).await {
        Ok(on_shard) => on_shard,
        Err(error) => return session_repository_error(error),
    };
    let account = match on_shard.find_by_email(&email).await {
        Ok(account) => account,
        Err(error) => return repository_error(error),
    };
    // Whether the account exists makes no difference to the wait.
    let turn = match kdf_turn(Asker {
        address: client.clone(),
        account: Some(email.clone()),
    })
    .await
    {
        Ok(turn) => turn,
        Err(error) => return kdf_error(error),
    };
    if turn.waited {
        // Guesses that waited together must not all pass the limit.
        match accounts
            .auth_login_throttle_status(&account_digest, ip_digest.as_deref())
            .await
        {
            Ok(status) if status.blocked => return rate_limited(status.retry_after_seconds),
            Ok(_) => {}
            Err(error) => return session_repository_error(error),
        }
    }
    let password_matches =
        match verify_with_non_enumerating_fallback(turn, account.as_ref(), &input.password).await {
            Ok(matches) => matches,
            Err(KdfError::Saturated) => return kdf_busy(),
            Err(KdfError::Failed) => return internal_error("Unable to verify account credentials"),
        };
    let authenticated = if let Some(proof) = link {
        match staff_link_first_factor(
            &on_shard,
            &security,
            &email,
            client.as_deref(),
            account.as_ref(),
            proof,
            binding.as_deref().unwrap_or_default(),
        )
        .await
        {
            Ok(valid) => valid,
            Err(error) => return error.into_response(),
        }
    } else {
        password_matches
    };
    let Some(account) = account.filter(|_| authenticated) else {
        // A failure that cannot be counted must not become a free guess.
        return match accounts
            .record_auth_login_failure(
                &account_digest,
                ip_digest.as_deref(),
                security.throttle_policy,
            )
            .await
        {
            Ok(_) => unauthorized(INVALID_CREDENTIALS),
            Err(error) => session_repository_error(error),
        };
    };
    let audience = binding.as_ref().map(|bytes| {
        if bytes.is_empty() {
            return String::new();
        }
        format!(
            "{}:{}",
            if link.is_some() { "link" } else { "password" },
            URL_SAFE_NO_PAD.encode(bytes)
        )
    });
    let audience = audience.as_deref().map(|proof| StaffBinding {
        proof,
        shared: shared.is_some(),
    });
    let factor = if let Some(proof) = link {
        complete_staff_link(
            &on_shard,
            &security,
            &account.id,
            input.code.as_deref(),
            proof,
            binding.as_deref().unwrap_or_default(),
            audience,
        )
        .await
    } else if staff {
        confirm_bound_factor(
            &on_shard,
            &security,
            &account.id,
            input.code.as_deref(),
            audience,
        )
        .await
    } else {
        password_login_factor(&on_shard, &security, &account, input.code.as_deref()).await
    };
    let second_factor = match factor {
        Ok(used) => used,
        Err(rejection) => return rejection.into_response(),
    };
    if account.is_banned {
        return banned(&on_shard, &account.id).await;
    }
    let staff_site_seconds = if headers.contains_key(STAFF_SITE_HEADER) {
        match staff_site_seconds(&on_shard, &account.id).await {
            Ok(seconds) => Some(seconds),
            Err(rejection) => return rejection.into_response(),
        }
    } else {
        None
    };

    // Rehash legacy credentials only after all required factors have passed.
    // Reuse the bounded worker pool and retry on the next login if it is busy.
    if link.is_none() && platform_auth::needs_password_pepper(&account.password_hash) {
        if let Ok(db) = on_shard.durable() {
            if let Ok(hash) =
                hash_password_off_thread(Asker::account(&account.id), input.password).await
            {
                if db.upgrade_password_hash(&account, &hash).await.is_err() {
                    tracing::warn!("Password hash upgrade deferred");
                }
            }
        }
    }

    create_session_payload(
        &on_shard,
        &account,
        &security,
        SessionOrigin {
            staff_site_seconds,
            device_label: device_label.or_else(|| device_of(&headers)),
            client_network: network_of(client.as_deref()),
            account_digest,
            ip_digest,
            user_agent_digest,
            second_factor,
            ..SessionOrigin::default()
        },
    )
    .await
}

/// How long a session of the admin site lasts. Refuses everybody without a
/// staff role, but only after they proved that the account is theirs.
async fn staff_site_seconds(
    accounts: &AccountRepository,
    account_id: &str,
) -> Result<i64, Rejection> {
    let unavailable = |error: platform_db::StaffError| {
        tracing::error!(%error, "a staff sign-in could not be checked");
        service_unavailable("Account service is unavailable")
    };
    let database = accounts.durable().map_err(session_repository_error)?;
    if !database
        .account_is_staff(account_id)
        .await
        .map_err(unavailable)?
    {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "not_staff",
            "This account has no staff role.",
        )
        .into());
    }
    let settings = database
        .staff_security_settings()
        .await
        .map_err(unavailable)?;
    Ok(i64::from(settings.absolute_minutes) * 60)
}

/// ACT-002: why, and until when. Only for somebody who has just proved that the
/// account is theirs; everybody else hears what a wrong password is told.
pub(super) async fn banned(accounts: &AccountRepository, account_id: &str) -> Response {
    // The memory store of local runs keeps no reasons.
    let ban = match accounts.durable() {
        Ok(database) => match database.active_ban(account_id).await {
            Ok(ban) => ban,
            Err(error) => {
                tracing::error!(%error, "the ban of an account could not be read");
                return service_unavailable("Account service is unavailable");
            }
        },
        Err(error) => return session_repository_error(error),
    };
    let (appeal_token, appeal) = match (accounts.durable(), &ban) {
        (Ok(database), Some(ban)) => match offer_appeal(database, account_id, ban).await {
            Ok((token, appeal)) => (Some(token), appeal),
            Err(failure) => return failure.into_response(),
        },
        _ => (None, serde_json::Value::Null),
    };
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({
            "success": false,
            "appealToken": appeal_token,
            "appeal": appeal,
            "code": "account_banned",
            "error": "This account is banned.",
            "reason": ban.as_ref().map(|ban| &ban.reason),
            "startsAtUnix": ban.as_ref().map(|ban| ban.started_at_unix),
            "endsAtUnix": ban.as_ref().and_then(|ban| ban.ends_at_unix),
        })),
    )
        .into_response()
}

async fn register_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<RegisterRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid register payload"),
    };
    let sign_up = SignUp {
        username: input.username,
        email: input.email,
        password: Some(input.password),
        device_label: input.device_label,
        universe_id: input.universe_id,
        invitation_token: input.invitation_token,
        language: input.language,
        terms: input.terms,
        challenge: input.challenge,
        provider: None,
    };
    register(
        &accounts,
        &providers,
        client_block(connect_info.as_ref()),
        &headers,
        sign_up,
    )
    .await
    .map_or_else(IntoResponse::into_response, |(_, response)| response)
}

/// A new account, with a password or through a provider.
pub(super) struct SignUp {
    pub(super) username: String,
    pub(super) email: String,
    pub(super) password: Option<String>,
    pub(super) device_label: Option<String>,
    pub(super) universe_id: Option<i64>,
    pub(super) invitation_token: Option<String>,
    pub(super) language: Option<String>,
    pub(super) terms: TermsAnswer,
    pub(super) challenge: Option<ChallengeAnswer>,
    pub(super) provider: Option<ProviderRegistration>,
}

/// The one way to create a player account. Returns it with the answer that signs
/// it in.
pub(super) async fn register(
    accounts: &AccountRepository,
    providers: &SignInProviders,
    client: Option<String>,
    headers: &HeaderMap,
    input: SignUp,
) -> Result<(AccountRow, Response), Rejection> {
    let username = input.username.trim();
    let email = normalize_account_email(&input.email);
    if !valid_username(username) {
        return Err(bad_request(
            "Username must be 3-32 characters using letters, numbers, '_' or '-'",
        )
        .into());
    }
    if platform_db::reserved_player_name(username) {
        return Err(bad_request("Staff names are reserved").into());
    }
    if !valid_email(&email) {
        return Err(bad_request("A valid email address is required").into());
    }
    if let Some(password) = &input.password {
        if password.len() > 1024 {
            return Err(bad_request("Password is too long").into());
        }
        platform_auth::validate_password_strength(password)
            .map_err(|error| bad_request(&error.to_string()))?;
    }
    let device_label = normalize_device_label(input.device_label).map_err(bad_request)?;
    let accepted_terms = terms_settings()?.confirm(&input.terms)?;
    let security = session_security()?;
    let registration_ip_digest = security.digest_registration_ip(client.as_deref());
    let policy = security.registration_throttle_policy;
    let attempts = accounts
        .auth_attempt_count(
            AuthAttemptScope::RegistrationIp,
            &registration_ip_digest,
            policy.window_seconds,
        )
        .await
        .map_err(session_repository_error)?;
    if attempts.blocked_seconds > 0 {
        return Err(registration_rate_limited(attempts.blocked_seconds).into());
    }
    ChallengeGate {
        accounts,
        security: &security,
        providers,
        client: client.as_deref(),
    }
    .pass(
        ChallengeForm::Register,
        attempts.failures,
        input.challenge.as_ref(),
    )
    .await?;
    let status = accounts
        .admit_auth_registration(&registration_ip_digest, policy)
        .await
        .map_err(session_repository_error)?;
    if status.blocked {
        return Err(registration_rate_limited(status.retry_after_seconds).into());
    }

    let password_hash = match input.password {
        None => NO_PASSWORD.to_string(),
        Some(password) => match hash_password_off_thread(
            Asker {
                address: client.clone(),
                account: None,
            },
            password,
        )
        .await
        {
            Ok(hash) => hash,
            // Nothing was hashed, and the answer asks the player to try again. An
            // attempt that did get a slot stays counted, whatever comes of it.
            Err(KdfError::Saturated) => {
                accounts
                    .refund_auth_registration(&registration_ip_digest)
                    .await
                    .map_err(session_repository_error)?;
                return Err(kdf_busy().into());
            }
            Err(KdfError::Failed) => {
                return Err(internal_error("Unable to secure account credentials").into())
            }
        },
    };
    let account = AccountCreateInput {
        username: username.to_string(),
        email,
        password_hash,
    };
    let details = RegistrationDetails {
        invitation_hash: input
            .invitation_token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(|token| platform_auth::refresh_token_digest(token).to_vec()),
        accepted_terms: Some(accepted_terms),
        provider: input.provider,
    };
    let (accounts, account) = accounts
        .register_with(account, input.universe_id, details)
        .await
        .map_err(|error| match error {
            RegistrationError::Refused(refused) => {
                refusal(StatusCode::CONFLICT, refused.code, &refused.message)
            }
            RegistrationError::Repository(RepositoryError::Duplicate) => {
                let mut response = refusal(
                    StatusCode::CONFLICT,
                    "account_exists",
                    "Username or email is already registered",
                );
                response.extensions_mut().insert(AlreadyRegistered);
                response
            }
            RegistrationError::Repository(error) => repository_error(error),
        })?;
    save_language(&accounts, &account.id, input.language.as_deref()).await;
    // Queues nothing if the provider has verified the address.
    let verification_queued = queue_first_verification(&accounts, &account.id).await;
    let mut origin = SessionOrigin::new(&security, client.as_deref(), headers, &account);
    origin.device_label = device_label.or(origin.device_label);
    origin.verification_queued = verification_queued;
    origin.registering = true;
    let response = create_session_payload(&accounts, &account, &security, origin).await;
    Ok((account, response))
}

/// The language of the first emails. Without it, or if saving it fails, they are
/// in English, and the site saves it again when the player comes in.
async fn save_language(accounts: &AccountRepository, account_id: &str, language: Option<&str>) {
    let offered = platform_messages::LANGUAGES
        .into_iter()
        .find(|offered| Some(*offered) == language);
    let (Some(language), Ok(database), Ok(user_id)) =
        (offered, accounts.durable(), account_id.parse())
    else {
        return;
    };
    if let Err(error) = database.set_account_language(user_id, language).await {
        tracing::error!(%error, "the language of a new account could not be saved");
    }
}

/// The account exists by now, so a failure here must not look like a failed
/// registration. The player can ask for another link.
async fn queue_first_verification(accounts: &AccountRepository, account_id: &str) -> Option<bool> {
    let database = accounts.durable().ok()?;
    let queued = match IdentityKeys::from_environment() {
        Ok(keys) => {
            let seed = keys
                .action_tokens
                .generate(AuthActionPurpose::EmailVerification.as_str());
            database
                .request_email_verification(account_id, &seed, &keys.evidence)
                .await
                .map_err(|error| format!("{error:?}"))
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &queued {
        tracing::error!(%error, "verification message could not be queued");
    }
    Some(queued.unwrap_or(false))
}

/// The state of the caller's session, for services that have no database.
async fn session_handler(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
) -> Response {
    success(session.map_or_else(
        || LiveSession {
            role: claims.role,
            restricted: false,
            proof_age_seconds: None,
            second_factor_verified: false,
            second_factor_enrolled: false,
            conditions: Default::default(),
            staff_site: false,
            seasonal: false,
        },
        |Extension(session)| session,
    ))
}

/// Confirms again who is using a session, for sensitive actions.
async fn step_up_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    shared: Option<Extension<SharedStaffSite>>,
    session: Option<Extension<LiveSession>>,
    payload: Result<Json<StepUpRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The password is required");
    };
    let result = async {
        let security = session_security()?;
        let database = accounts.durable().map_err(session_repository_error)?;
        let session_id = claims
            .sid
            .as_deref()
            .ok_or_else(|| unauthorized("Unauthorized"))?;
        confirm_password(&accounts, &security, &claims.sub, &input.password).await?;
        let binding = session
            .as_deref()
            .filter(|s| s.staff_site)
            .map(|_| format!("step:{session_id}"));
        let second_factor = confirm_bound_factor(
            &accounts,
            &security,
            &claims.sub,
            input.code.as_deref(),
            binding.as_deref().map(|proof| StaffBinding {
                proof,
                shared: shared.is_some(),
            }),
        )
        .await?;
        let renewed = database
            .renew_auth_session_proof(&claims.sub, session_id, second_factor)
            .await
            .map_err(session_repository_error)?;
        if !renewed {
            return Err(unauthorized("Unauthorized").into());
        }
        Ok::<_, Rejection>(success(StepUpPayload {
            valid_for_seconds: platform_auth::SessionRequirement::RECENT_PROOF
                .recent_proof_seconds
                .unwrap_or_default(),
        }))
    };
    result.await.unwrap_or_else(IntoResponse::into_response)
}

pub(super) fn session_security() -> Result<SessionSecurityConfig, Rejection> {
    SessionSecurityConfig::from_environment().map_err(|error| {
        tracing::error!(%error, "invalid session security configuration");
        service_unavailable("Account service is unavailable").into()
    })
}

pub(super) fn identity_keys() -> Result<IdentityKeys, Rejection> {
    IdentityKeys::from_environment().map_err(|error| {
        tracing::error!(%error, "invalid identity key configuration");
        service_unavailable("Account service is unavailable").into()
    })
}

/// What limits per address count for this client.
pub(super) fn client_block(connect_info: Option<&ConnectInfo<SocketAddr>>) -> Option<String> {
    connect_info.map(|ConnectInfo(address)| platform_auth::address_block(address.ip()))
}

/// Counts an attempt and refuses it when there were too many.
pub(super) async fn admit(
    accounts: &AccountRepository,
    scope: AuthAttemptScope,
    digest: &[u8],
    policy: AuthRegistrationThrottlePolicy,
) -> Result<(), Rejection> {
    let status = accounts
        .admit_auth_attempt(scope, digest, policy)
        .await
        .map_err(session_repository_error)?;
    if status.blocked {
        return Err(rate_limited_with_message(
            status.retry_after_seconds,
            "Too many attempts. Try again later.",
        )
        .into());
    }
    Ok(())
}

/// Checks the password of a signed-in player. A wrong one is a 403: a 401
/// would mean that the session is over.
pub(super) async fn confirm_password(
    accounts: &AccountRepository,
    security: &SessionSecurityConfig,
    account_id: &str,
    password: &str,
) -> Result<AccountRow, Rejection> {
    if password.is_empty() || password.len() > 1024 {
        return Err(bad_request("The password is required").into());
    }
    let digest = security.digest_account_id(account_id);
    admit(
        accounts,
        AuthAttemptScope::PasswordConfirmation,
        &digest,
        CONFIRMATION_LIMIT,
    )
    .await?;
    let account = accounts
        .find_by_id(account_id)
        .await
        .map_err(repository_error)?
        .ok_or_else(|| unauthorized("Unauthorized"))?;
    if !password_is_usable(&account.password_hash) {
        clear_attempts(accounts, AuthAttemptScope::PasswordConfirmation, &digest).await?;
        return Err(refusal(
            StatusCode::CONFLICT,
            "password_not_set",
            "This account has no password yet. Set one with \"Forgot password\" first.",
        )
        .into());
    }
    let checked = async {
        let turn = kdf_turn(Asker::account(account_id)).await?;
        verify_with_non_enumerating_fallback(turn, Some(&account), password).await
    };
    let matches = match checked.await {
        Ok(matches) => matches,
        Err(error) => {
            // Nothing was checked, and the answer asks the player to try again.
            if error == KdfError::Saturated {
                accounts
                    .refund_auth_attempt(AuthAttemptScope::PasswordConfirmation, &digest)
                    .await
                    .map_err(session_repository_error)?;
            }
            return Err(kdf_error(error).into());
        }
    };
    if !matches {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "password_incorrect",
            "The password is not correct.",
        )
        .into());
    }
    clear_attempts(accounts, AuthAttemptScope::PasswordConfirmation, &digest).await?;
    Ok(account)
}

// Staff links replace a password only at login. Unknown, unapproved and
// throttled destinations receive the same acknowledgement as eligible ones.
async fn staff_link_first_factor(
    accounts: &AccountRepository,
    security: &SessionSecurityConfig,
    email: &str,
    ip: Option<&str>,
    account: Option<&AccountRow>,
    proof: &str,
    binding: &[u8],
) -> Result<bool, Rejection> {
    let db = accounts.durable().map_err(session_repository_error)?;
    let keys = identity_keys()?;
    let failure = |cause| session_repository_error(platform_db::AuthSessionError::Database(cause));
    if proof == "send" {
        for (scope, value) in [
            (
                AuthAttemptScope::RecoveryAccount,
                format!("staff-email:{email}"),
            ),
            (
                AuthAttemptScope::RecoveryIp,
                format!("staff-address:{}", ip.unwrap_or_default()),
            ),
        ] {
            admit(
                accounts,
                scope,
                &security.digest_account_id(&value),
                CONFIRMATION_LIMIT,
            )
            .await?;
        }
        if let Some(account) = account {
            let seed = keys
                .action_tokens
                .generate(AuthActionPurpose::EmailLogin.as_str());
            db.issue_staff_login_link(&account.id, &seed, &keys.evidence, binding)
                .await
                .map_err(failure)?;
        }
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "email_login_sent",
            "Check your email to finish signing in.",
        )
        .into());
    }
    let Some(account) = account else {
        return Ok(false);
    };
    Ok(db
        .verify_staff_login_link(&account.id, proof, &keys.action_tokens, binding, false)
        .await
        .map_err(failure)?)
}

async fn complete_staff_link(
    accounts: &AccountRepository,
    security: &SessionSecurityConfig,
    owner: &str,
    code: Option<&str>,
    proof: &str,
    binding: &[u8],
    audience: Option<StaffBinding<'_>>,
) -> Result<bool, Rejection> {
    let code = code.map(str::trim).filter(|v| !v.is_empty());
    // A recovery code cannot be combined with a passwordless link.
    if code.is_some_and(|v| {
        !(v.starts_with("webauthn:") || v.len() == 6 && v.bytes().all(|c| c.is_ascii_digit()))
    }) || !confirm_bound_factor(accounts, security, owner, code, audience).await?
    {
        return Err(invalid_code().into());
    }
    let db = accounts.durable().map_err(session_repository_error)?;
    if !db
        .verify_staff_login_link(owner, proof, &identity_keys()?.action_tokens, binding, true)
        .await
        .map_err(|cause| session_repository_error(platform_db::AuthSessionError::Database(cause)))?
    {
        return Err(invalid_code().into());
    }
    Ok(true)
}

// Player email as a second factor never confers strong proof.
async fn password_login_factor(
    accounts: &AccountRepository,
    security: &SessionSecurityConfig,
    account: &AccountRow,
    input: Option<&str>,
) -> Result<bool, Rejection> {
    let owner = &account.id;
    if !accounts.is_durable() {
        return confirm_second_factor(accounts, security, owner, input).await;
    }
    let db = accounts.durable().map_err(session_repository_error)?;
    let enabled = db.email_login_enabled(owner).await.map_err(|cause| {
        session_repository_error(platform_db::AuthSessionError::Database(cause))
    })?;
    let code = input.unwrap_or_default().trim();
    if !enabled {
        if code.starts_with("email:") {
            return Err(invalid_code().into());
        }
        return confirm_second_factor(accounts, security, owner, input).await;
    }
    let app = db
        .second_factor_status(owner)
        .await
        .map_err(session_repository_error)?
        .enrolled;
    let eligible = !account.is_banned
        && account.role == "player"
        && db.email_login_allowed(owner).await.map_err(|cause| {
            session_repository_error(platform_db::AuthSessionError::Database(cause))
        })?;
    if code.is_empty() && eligible {
        return Err(
            super::passkeys::second_factor_required(db, owner, true, app, None)
                .await
                .into(),
        );
    }
    if let Some(proof) = code.strip_prefix("email:").filter(|_| eligible) {
        let keys = identity_keys()?;
        if proof == "send" {
            let seed = keys
                .action_tokens
                .generate(AuthActionPurpose::EmailLogin.as_str());
            if !db
                .issue_email_login(owner, &seed, &keys.evidence)
                .await
                .map_err(|cause| {
                    session_repository_error(platform_db::AuthSessionError::Database(cause))
                })?
            {
                return Err(
                    rate_limited_with_message(60, "Wait before requesting another email.").into(),
                );
            }
            return Err(refusal(
                StatusCode::FORBIDDEN,
                "email_login_sent",
                "Check your email to finish signing in.",
            )
            .into());
        }
        let digest = security.digest_account_id(owner);
        admit(
            accounts,
            AuthAttemptScope::SecondFactor,
            &digest,
            CONFIRMATION_LIMIT,
        )
        .await?;
        if !db
            .consume_email_login(owner, proof, &keys.action_tokens)
            .await
            .map_err(|cause| {
                session_repository_error(platform_db::AuthSessionError::Database(cause))
            })?
        {
            return Err(invalid_code().into());
        }
        clear_attempts(accounts, AuthAttemptScope::SecondFactor, &digest).await?;
        return Ok(false);
    }
    if !app || !confirm_second_factor(accounts, security, owner, input).await? {
        return Err(invalid_code().into());
    }
    Ok(true)
}

/// Demands and uses up a code if the account has a second factor. Returns
/// whether it has one.
pub(super) async fn confirm_second_factor(
    accounts: &AccountRepository,
    security: &SessionSecurityConfig,
    account_id: &str,
    code: Option<&str>,
) -> Result<bool, Rejection> {
    confirm_bound_factor(accounts, security, account_id, code, None).await
}

async fn confirm_bound_factor(
    accounts: &AccountRepository,
    security: &SessionSecurityConfig,
    account_id: &str,
    code: Option<&str>,
    binding: Option<StaffBinding<'_>>,
) -> Result<bool, Rejection> {
    // The in-memory repository of development has no second factors.
    if !accounts.is_durable() {
        return Ok(false);
    }
    let database = accounts.durable().map_err(session_repository_error)?;
    let status = database
        .second_factor_status(account_id)
        .await
        .map_err(session_repository_error)?;
    if !status.enrolled {
        return Ok(false);
    }
    let Some(code) = code.map(str::trim).filter(|code| !code.is_empty()) else {
        return Err(super::passkeys::second_factor_required(
            database, account_id, false, true, binding,
        )
        .await
        .into());
    };
    let keys = identity_keys()?;
    let digest = security.digest_account_id(account_id);
    admit(
        accounts,
        AuthAttemptScope::SecondFactor,
        &digest,
        CONFIRMATION_LIMIT,
    )
    .await?;
    if let Some(assertion) = code.strip_prefix("webauthn:") {
        super::passkeys::verify(database, account_id, assertion, binding).await?;
        clear_attempts(accounts, AuthAttemptScope::SecondFactor, &digest).await?;
        return Ok(true);
    }
    let outcome = database
        .verify_second_factor(
            account_id,
            &second_factor_attempt(security, account_id, code),
            &keys.second_factors,
        )
        .await
        .map_err(session_repository_error)?;
    match outcome {
        SecondFactorOutcome::Accepted => {
            clear_attempts(accounts, AuthAttemptScope::SecondFactor, &digest).await?;
            Ok(true)
        }
        SecondFactorOutcome::NotEnrolled => Ok(false),
        SecondFactorOutcome::Rejected => Err(invalid_code().into()),
    }
}

pub(super) fn second_factor_attempt(
    security: &SessionSecurityConfig,
    account_id: &str,
    code: &str,
) -> SecondFactorAttempt {
    SecondFactorAttempt {
        code: code.to_string(),
        recovery_digest: platform_auth::normalize_recovery_code(code)
            .map(|code| security.digest_recovery_code(account_id, &code)),
    }
}

pub(super) fn invalid_code() -> Response {
    refusal(
        StatusCode::FORBIDDEN,
        "second_factor_invalid",
        "The code is not correct or was already used.",
    )
}

pub(super) async fn clear_attempts(
    accounts: &AccountRepository,
    scope: AuthAttemptScope,
    digest: &[u8],
) -> Result<(), Rejection> {
    accounts
        .clear_auth_attempts(scope, digest)
        .await
        .map_err(|error| session_repository_error(error).into())
}

pub(super) fn kdf_error(error: KdfError) -> Response {
    match error {
        KdfError::Saturated => kdf_busy(),
        KdfError::Failed => internal_error("Unable to process account credentials"),
    }
}

async fn logout_handler(
    Extension(accounts): Extension<AccountRepository>,
    BearerToken(_): BearerToken,
    AuthenticatedClaims(claims): AuthenticatedClaims,
) -> Response {
    let Some(session_id) = claims.sid.as_deref() else {
        return success(LogoutPayload {
            revoked: false,
            session_revocation_supported: false,
            reason: "legacy_access_token_discard_required",
        });
    };
    match accounts.revoke_auth_session(&claims.sub, session_id).await {
        Ok(revoked) => success(LogoutPayload {
            revoked,
            session_revocation_supported: true,
            reason: if revoked {
                "session_revoked"
            } else {
                "session_already_inactive"
            },
        }),
        Err(error) => session_repository_error(error),
    }
}

async fn me_handler(
    Extension(accounts): Extension<AccountRepository>,
    BearerToken(_): BearerToken,
    AuthenticatedUser(user): AuthenticatedUser,
) -> Response {
    match accounts.find_by_id(&user.user_id).await {
        Ok(Some(account)) if !account.is_banned => success(AuthUser::from(&account)),
        Ok(_) => unauthorized("Authenticated account is unavailable"),
        Err(error) => repository_error(error),
    }
}

async fn refresh_handler(
    Extension(accounts): Extension<AccountRepository>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<RefreshRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid refresh payload"),
    };
    if !(32..=256).contains(&input.refresh_token.len())
        || input.refresh_token.trim() != input.refresh_token
    {
        return unauthorized("Invalid refresh token");
    }
    let security = match SessionSecurityConfig::from_environment() {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "invalid session security configuration");
            return service_unavailable("Account service is unavailable");
        }
    };
    let consumed_token_digest = platform_auth::refresh_token_digest(&input.refresh_token).to_vec();
    let accounts = match accounts.for_refresh_token(&consumed_token_digest).await {
        Ok(accounts) => accounts,
        Err(error) => return session_repository_error(error),
    };
    let replacement_token = platform_auth::generate_opaque_refresh_token();
    let client = client_block(connect_info.as_ref());
    let issue = accounts
        .rotate_auth_refresh_token(AuthRefreshRotateInput {
            consumed_token_digest,
            replacement_token_digest: platform_auth::refresh_token_digest(&replacement_token)
                .to_vec(),
            ip_digest: security.digest_ip(client.as_deref()),
            client_network: network_of(client.as_deref()),
            device_label: device_of(&headers),
            user_agent_digest: security.digest_user_agent(
                headers
                    .get(header::USER_AGENT)
                    .and_then(|value| value.to_str().ok()),
            ),
        })
        .await;
    match issue {
        Ok(issue) => issue_auth_payload(issue, replacement_token, &security, None),
        Err(AuthSessionError::InvalidToken | AuthSessionError::ReplayDetected) => {
            unauthorized("Invalid refresh token")
        }
        Err(error) => session_repository_error(error),
    }
}

async fn list_sessions_handler(
    Extension(accounts): Extension<AccountRepository>,
    BearerToken(_): BearerToken,
    AuthenticatedClaims(claims): AuthenticatedClaims,
) -> Response {
    match accounts.list_auth_sessions(&claims.sub).await {
        Ok(sessions) => success(
            sessions
                .into_iter()
                .map(|session| SessionPayload {
                    current: claims.sid.as_deref() == Some(session.session_id.as_str()),
                    session_id: session.session_id,
                    device_label: session.device_label,
                    address: session.client_network,
                    created_at_unix: session.created_at_unix,
                    last_used_at_unix: session.last_used_at_unix,
                    expires_at_unix: session.expires_at_unix,
                    revoked_at_unix: session.revoked_at_unix,
                    staff_site: session.staff_site,
                })
                .collect::<Vec<_>>(),
        ),
        Err(error) => session_repository_error(error),
    }
}

async fn revoke_session_handler(
    Extension(accounts): Extension<AccountRepository>,
    Path(session_id): Path<String>,
    BearerToken(_): BearerToken,
    AuthenticatedClaims(claims): AuthenticatedClaims,
) -> Response {
    if !(32..=128).contains(&session_id.len()) || session_id.trim() != session_id {
        return bad_request("Invalid session id");
    }
    match accounts.revoke_auth_session(&claims.sub, &session_id).await {
        Ok(revoked) => success(SessionRevocationPayload { revoked }),
        Err(error) => session_repository_error(error),
    }
}

async fn revoke_all_sessions_handler(
    Extension(accounts): Extension<AccountRepository>,
    BearerToken(_): BearerToken,
    AuthenticatedClaims(claims): AuthenticatedClaims,
) -> Response {
    match accounts.revoke_all_auth_sessions(&claims.sub).await {
        Ok(revoked) => success(SessionRevocationPayload {
            revoked: revoked > 0,
        }),
        Err(error) => session_repository_error(error),
    }
}

#[derive(Default)]
pub(super) struct SessionOrigin {
    pub(super) season_owner: Option<(i32, i64)>,
    pub(super) season_session_id: Option<String>,
    pub(super) linked_switch: bool,
    registering: bool,
    pub(super) device_label: Option<String>,
    account_digest: Vec<u8>,
    client_network: Option<String>,
    ip_digest: Option<Vec<u8>>,
    user_agent_digest: Option<Vec<u8>>,
    pub(super) second_factor: bool,
    pub(super) needs_step_up: bool,
    verification_queued: Option<bool>,
    pub(super) next: Option<String>,
    /// Set for a sign-in at the admin site.
    staff_site_seconds: Option<i64>,
}

impl SessionOrigin {
    pub(super) fn new(
        security: &SessionSecurityConfig,
        client: Option<&str>,
        headers: &HeaderMap,
        account: &AccountRow,
    ) -> Self {
        Self {
            account_digest: security.digest_account(&normalize_account_email(&account.email)),
            device_label: device_of(headers),
            client_network: network_of(client),
            ip_digest: security.digest_ip(client),
            user_agent_digest: security.digest_user_agent(
                headers
                    .get(header::USER_AGENT)
                    .and_then(|value| value.to_str().ok()),
            ),
            ..Self::default()
        }
    }
}

pub(super) async fn create_session_payload(
    accounts: &AccountRepository,
    account: &AccountRow,
    security: &SessionSecurityConfig,
    mut origin: SessionOrigin,
) -> Response {
    // A login starts from the primary identity. A switch, registration or
    // staff login already has an explicit destination and must not loop.
    let mut multiple = false;
    if !origin.registering && origin.staff_site_seconds.is_none() && origin.season_owner.is_none() {
        if let Ok(db) = accounts.durable() {
            let preference = match db.lobby_destination(&account.id).await {
                Ok(value) => value,
                Err(error) => return session_repository_error(AuthSessionError::Database(error)),
            };
            if let Some(preferred) = preference {
                multiple = true;
                if matches!(origin.next.as_deref(), None | Some("/" | "/overview")) {
                    if preferred.is_none() {
                        origin.next = Some("/lobby".into());
                    } else if preferred != account.universe_id {
                        origin.next = Some("/lobby?auto=1".into());
                    } else if let Some(id) = account.universe_id {
                        if !matches!(
                            db.universe_play_access(id).await,
                            Ok(platform_db::UniversePlayAccess::Open)
                        ) {
                            origin.next = Some("/lobby".into());
                        }
                    }
                }
            }
        }
    }
    if let Some(id) = account.universe_id.filter(|_| account.role == "player") {
        let (launch, review, next_open) = match accounts.pending_launch(id, &account.id).await {
            Ok(state) => state,
            Err(error) => return session_repository_error(error),
        };
        match review.as_deref() {
            Some("pending") if origin.registering => {
                return success(serde_json::json!({
                    "approvalPending":true,"preregistered":launch.is_some(),"universeId":id,"launchAt":launch,
                    "verificationQueued":origin.verification_queued
                }))
            }
            Some("pending") => {
                return refusal(
                    StatusCode::FORBIDDEN,
                    "registration_pending",
                    "Your registration is awaiting staff approval.",
                )
            }
            Some("rejected") => {
                return refusal(
                    StatusCode::FORBIDDEN,
                    "registration_rejected",
                    "Your registration was declined.",
                )
            }
            _ => {}
        }
        match launch {
            Some(launch) if origin.registering => {
                return success(serde_json::json!({
                    "preregistered":true, "universeId":id, "launchAt":launch, "verificationQueued":origin.verification_queued
                }))
            }
            Some(_) => {
                return super::universe::not_playable(platform_db::UniversePlayAccess::NotOpenYet)
            }
            None => {}
        }
        if multiple && next_open.is_some() && origin.next.as_deref() != Some("/lobby?auto=1") {
            origin.next = Some("/lobby".into());
        }
        if let Some(next_open_at) = next_open.filter(|_| !multiple) {
            if origin.registering {
                return success(serde_json::json!({
                    "registered":true, "universeId":id, "nextOpenAt":next_open_at,
                    "verificationQueued":origin.verification_queued
                }));
            }
            return super::universe::not_playable(platform_db::UniversePlayAccess::OutsideHours {
                next_open_at,
            });
        }
    }
    let config = platform_auth::AuthConfig::from_env();
    let staff_config = match origin.staff_site_seconds {
        None => None,
        Some(seconds) => match config.for_staff_site(seconds) {
            Some(config) => Some(config),
            None => {
                tracing::error!(
                    "{} is not set, so nobody can sign in at the admin site",
                    platform_auth::STAFF_TOKEN_AUDIENCES_ENV
                );
                return service_unavailable("Account service is unavailable");
            }
        },
    };
    let session_id = platform_auth::generate_secure_id();
    let family_id = platform_auth::generate_secure_id();
    let refresh_token = platform_auth::generate_opaque_refresh_token();
    let issue = accounts
        .create_auth_session_with_proof(
            AuthSessionCreateInput {
                account_id: account.id.clone(),
                session_id,
                family_id,
                refresh_token_digest: platform_auth::refresh_token_digest(&refresh_token).to_vec(),
                refresh_expiry_seconds: origin
                    .staff_site_seconds
                    .unwrap_or(security.refresh_expiry_seconds),
                max_active_sessions: security.max_sessions_per_user,
                device_label: origin.device_label,
                ip_digest: origin.ip_digest,
                user_agent_digest: origin.user_agent_digest,
                account_throttle_digest: origin.account_digest,
            },
            AuthSessionProof {
                season_owner: origin.season_owner,
                season_session_id: origin.season_session_id,
                linked_switch: origin.linked_switch,
                password_hash: Some(account.password_hash.clone()),
                second_factor: origin.second_factor,
                needs_step_up: origin.needs_step_up,
                staff_site: staff_config.is_some(),
                client_network: origin.client_network,
            },
        )
        .await;
    match issue {
        Ok(issue) if staff_config.is_some() => signed_in_payload(
            staff_config.unwrap_or(config),
            issue,
            // The admin site has nothing to renew: its token lasts as long as
            // the session, which is asked for at every request.
            None,
            security,
            None,
            None,
        ),
        Ok(issue) => signed_in_payload(
            config,
            issue,
            Some(refresh_token),
            security,
            origin.verification_queued,
            origin.next,
        ),
        Err(AuthSessionError::AccountDisabled) => unauthorized(INVALID_CREDENTIALS),
        Err(error) => session_repository_error(error),
    }
}

pub(super) fn issue_auth_payload(
    issue: platform_db::AuthSessionIssue,
    refresh_token: String,
    security: &SessionSecurityConfig,
    verification_queued: Option<bool>,
) -> Response {
    signed_in_payload(
        platform_auth::AuthConfig::from_env(),
        issue,
        Some(refresh_token),
        security,
        verification_queued,
        None,
    )
}

fn signed_in_payload(
    config: platform_auth::AuthConfig,
    issue: platform_db::AuthSessionIssue,
    refresh_token: Option<String>,
    security: &SessionSecurityConfig,
    verification_queued: Option<bool>,
    next: Option<String>,
) -> Response {
    let refresh_expires_in_seconds = issue
        .expires_at_unix
        .saturating_sub(current_unix_timestamp())
        .clamp(0, security.refresh_expiry_seconds);
    let token = match platform_auth::generate_session_token_with_email(
        &config,
        &issue.principal.user_id,
        &issue.principal.username,
        Some(&issue.principal.email),
        &issue.principal.role,
        Some(issue.principal.universe_id),
        &issue.session_id,
        issue.principal.auth_epoch,
    ) {
        Ok(token) => token,
        Err(_) => return internal_error("Unable to issue authentication token"),
    };

    let mut response = success(AuthPayload {
        user: AuthUser::from(&issue.principal),
        expires_in_seconds: config.jwt_expiry_seconds,
        refresh_expires_in_seconds,
        session_id: issue.session_id,
        verification_queued,
        next,
    });
    let tokens = [
        (ACCESS_TOKEN_HEADER, Some(token)),
        (REFRESH_TOKEN_HEADER, refresh_token),
    ];
    for (name, value) in tokens
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
    {
        let Ok(mut value) = HeaderValue::from_str(&value) else {
            return internal_error("Unable to issue authentication token");
        };
        value.set_sensitive(true);
        response.headers_mut().insert(name, value);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn current_unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// For the player's own list of sessions (IDN-015).
fn device_of(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::describe_device)
}

/// The same, from what [`client_block`] says.
fn network_of(client: Option<&str>) -> Option<String> {
    let address = client?.split('/').next()?.parse().ok()?;
    Some(platform_auth::coarse_address(address))
}

fn normalize_device_label(label: Option<String>) -> Result<Option<String>, &'static str> {
    let Some(label) = label else {
        return Ok(None);
    };
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 128 {
        return Err("Device label must be 1-128 characters");
    }
    Ok(Some(label.to_string()))
}

fn rate_limited(retry_after_seconds: i64) -> Response {
    rate_limited_with_message(
        retry_after_seconds,
        "Too many login attempts. Try again later.",
    )
}

pub(super) fn registration_rate_limited(retry_after_seconds: i64) -> Response {
    rate_limited_with_message(
        retry_after_seconds,
        "Too many registration attempts. Try again later.",
    )
}

fn rate_limited_with_message(retry_after_seconds: i64, message: &'static str) -> Response {
    let retry_after = retry_after_seconds.max(1).to_string();
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(ErrorPayload {
            success: false,
            error: message,
        }),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&retry_after) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

fn kdf_busy() -> Response {
    let mut response = service_unavailable("Authentication service is busy; retry shortly");
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    response
}

pub(super) fn repository_error(error: RepositoryError) -> Response {
    tracing::error!(?error, "account repository operation failed");
    match error {
        RepositoryError::Duplicate => conflict("Username or email is already registered"),
        RepositoryError::Unavailable(_) | RepositoryError::Storage(_) => {
            service_unavailable("Account service is unavailable")
        }
    }
}

pub(crate) fn session_repository_error(error: AuthSessionError) -> Response {
    tracing::error!(?error, "authentication session repository operation failed");
    match error {
        AuthSessionError::InvalidToken | AuthSessionError::ReplayDetected => {
            unauthorized("Invalid refresh token")
        }
        AuthSessionError::PasswordChangeRequired => refusal(
            StatusCode::FORBIDDEN,
            "password_change_required",
            "Please reset your password before signing in.",
        ),
        AuthSessionError::AccountDisabled => unauthorized(INVALID_CREDENTIALS),
        AuthSessionError::InvalidInput => bad_request("Invalid authentication session request"),
        AuthSessionError::Database(cause) => universe_is_moving(&cause)
            .unwrap_or_else(|| service_unavailable("Account service is unavailable")),
    }
}

async fn verify_with_non_enumerating_fallback(
    turn: Turn,
    account: Option<&AccountRow>,
    password: &str,
) -> Result<bool, KdfError> {
    static DUMMY_HASH: OnceLock<String> = OnceLock::new();
    // An account without a password takes as long as one that does not exist.
    let account = account.filter(|account| password_is_usable(&account.password_hash));
    let account_exists = account.is_some();
    let stored_hash = account.map(|account| account.password_hash.clone());
    let password = password.to_string();

    run_kdf(turn, move || {
        let dummy = DUMMY_HASH.get_or_init(|| {
            platform_auth::hash_password("NotARealAccountPassword1").unwrap_or_default()
        });
        let verified = platform_auth::verify_password(
            &password,
            stored_hash.as_deref().unwrap_or(dummy.as_str()),
        );
        account_exists && verified
    })
    .await
}

pub(super) async fn hash_password_off_thread(
    asker: Asker,
    password: String,
) -> Result<String, KdfError> {
    run_kdf(kdf_turn(asker).await?, move || {
        platform_auth::hash_password(&password)
    })
    .await?
    .map_err(|_| KdfError::Failed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KdfError {
    Saturated,
    Failed,
}

/// Waits in the queue of those who need a password hashed.
async fn kdf_turn(asker: Asker) -> Result<Turn, KdfError> {
    PasswordQueue::shared()
        .turn(asker)
        .await
        .ok_or(KdfError::Saturated)
}

async fn run_kdf<T, F>(turn: Turn, work: F) -> Result<T, KdfError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    PasswordQueue::work(turn, work)
        .await
        .ok_or(KdfError::Failed)
}

pub(super) fn valid_username(username: &str) -> bool {
    (3..=32).contains(&username.len())
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub(super) fn valid_email(email: &str) -> bool {
    if email.is_empty() || email.len() > 254 || email.bytes().any(|byte| byte.is_ascii_whitespace())
    {
        return false;
    }
    let mut address_parts = email.split('@');
    let Some(local) = address_parts.next() else {
        return false;
    };
    let Some(domain) = address_parts.next() else {
        return false;
    };
    if address_parts.next().is_some() {
        return false;
    }

    !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-' | b'\'')
        })
        && !domain.is_empty()
        && domain.len() <= 253
        && domain.split('.').count() >= 2
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn validates_username_and_email_boundaries() {
        assert!(valid_username("Commander_1"));
        assert!(!valid_username("ab"));
        assert!(!valid_username("bad name"));
        assert!(valid_email("commander@example.com"));
        assert!(!valid_email("commander@example"));
        assert!(!valid_email("@example.com"));
        assert!(!valid_email("a@b@c.com"));
        assert!(!valid_email("commander()@example.com"));
        assert!(!valid_email("commander@example..com"));
        assert!(!valid_email("commander@-example.com"));
    }

    /// Holds every hashing slot until it is dropped. One test at a time.
    struct BusyHasher {
        release: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
        tasks: Vec<tokio::task::JoinHandle<Result<(), KdfError>>>,
        _alone: tokio::sync::MutexGuard<'static, ()>,
    }

    impl BusyHasher {
        async fn start() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};

            static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
            let alone = ALONE.lock().await;
            let started = Arc::new(AtomicUsize::new(0));
            let release = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
            let slots = PasswordQueue::shared().at_once();
            let tasks = (0..slots)
                .map(|number| {
                    let started = Arc::clone(&started);
                    let release = Arc::clone(&release);
                    tokio::spawn(async move {
                        let asker = Asker::account(&format!("busy {number}"));
                        // Another test may still have a slot.
                        let turn = loop {
                            if let Ok(turn) = kdf_turn(asker.clone()).await {
                                break turn;
                            }
                        };
                        run_kdf(turn, move || {
                            started.fetch_add(1, Ordering::SeqCst);
                            let (lock, wake) = &*release;
                            let mut released = lock.lock().unwrap();
                            while !*released {
                                released = wake.wait(released).unwrap();
                            }
                        })
                        .await
                    })
                })
                .collect();
            while started.load(Ordering::SeqCst) < slots {
                tokio::task::yield_now().await;
            }
            Self {
                release,
                tasks,
                _alone: alone,
            }
        }

        fn free_slots(&self) {
            *self.release.0.lock().unwrap() = true;
            self.release.1.notify_all();
        }

        /// Frees the slots. The guard returned keeps other tests from taking them.
        async fn stop(mut self) -> Self {
            self.free_slots();
            for task in self.tasks.drain(..) {
                task.await.unwrap().unwrap();
            }
            self
        }
    }

    impl Drop for BusyHasher {
        fn drop(&mut self) {
            self.free_slots();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn kdf_boundary_caps_work_and_rejects_who_waits_too_long() {
        let hash = || async {
            let turn = kdf_turn(Asker::account("player")).await?;
            run_kdf(turn, || ()).await
        };
        let busy = BusyHasher::start().await;
        assert_eq!(hash().await, Err(KdfError::Saturated));
        // Whoever waits gets the first slot that is free.
        let (waited, _alone) = tokio::join!(hash(), busy.stop());
        assert_eq!(waited, Ok(()));
        assert_eq!(hash().await, Ok(()));
    }

    fn sign_up(app: &Router, name: &str) -> impl std::future::Future<Output = StatusCode> {
        let body = platform_testkit::sign_up_body(
            name,
            &format!("{name}@example.test"),
            "Str0ng-Commander-Password",
        );
        let app = app.clone();
        async move {
            let send = move |body: serde_json::Value| {
                let request = axum::http::Request::post("/api/auth/register")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap();
                let app = app.clone();
                async move {
                    let answer = tower::ServiceExt::oneshot(app, request).await.unwrap();
                    let status = answer.status();
                    let body = hyper::body::to_bytes(answer.into_body()).await.unwrap();
                    let body = serde_json::from_slice(&body).unwrap_or_default();
                    (status, body)
                }
            };
            platform_testkit::solving_challenges(body, send).await.0
        }
    }

    async fn sign_up_together(app: &Router, prefix: &str, count: usize) -> Vec<StatusCode> {
        let tasks: Vec<_> = (0..count)
            .map(|number| {
                let app = app.clone();
                let name = format!("{prefix}{number}");
                tokio::spawn(sign_up(&app, &name))
            })
            .collect();
        let mut answers = Vec::new();
        for task in tasks {
            answers.push(task.await.unwrap());
        }
        answers
    }

    /// The limit is the default, five from one address.
    async fn busy_answers_are_given_back(accounts: AccountRepository) {
        let app = router()
            .layer(Extension(accounts))
            .layer(Extension(SignInProviders::none()));
        let busy = BusyHasher::start().await;
        for attempt in 0..12 {
            assert_eq!(
                sign_up(&app, "Patient").await,
                StatusCode::SERVICE_UNAVAILABLE,
                "attempt {attempt}"
            );
        }
        // While five are under way a sixth has to wait, which costs nothing.
        for answer in sign_up_together(&app, "Busy", 20).await {
            assert!(
                answer == StatusCode::SERVICE_UNAVAILABLE
                    || answer == StatusCode::TOO_MANY_REQUESTS,
                "{answer}"
            );
        }
        assert_eq!(
            sign_up(&app, "Patient").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        let _alone = busy.stop().await;

        // With slots free, exactly five get one, together or one by one, and a
        // refused name is one of them.
        assert_eq!(sign_up(&app, "Patient").await, StatusCode::OK);
        assert_eq!(sign_up(&app, "Patient").await, StatusCode::CONFLICT);
        let mut hashed = 2;
        for round in 0..20 {
            let answers = sign_up_together(&app, &format!("Crowd{round}n"), 12).await;
            hashed += answers
                .iter()
                .filter(|answer| **answer == StatusCode::OK)
                .count();
            assert!(hashed <= 5, "{hashed} passed the limit of 5");
            if answers
                .iter()
                .all(|answer| *answer == StatusCode::TOO_MANY_REQUESTS)
            {
                break;
            }
        }
        assert_eq!(hashed, 5);
        assert_eq!(sign_up(&app, "Late").await, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_registration_refused_as_busy_does_not_count_in_the_database() {
        let db = platform_testkit::TestDatabase::create().await;
        busy_answers_are_given_back(AccountRepository::from_environment(Some(db.database()))).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_password_not_checked_because_of_load_does_not_count() {
        async fn confirm(accounts: &AccountRepository, id: &str, password: &str) -> StatusCode {
            let security = SessionSecurityConfig::from_environment().unwrap();
            match confirm_password(accounts, &security, id, password).await {
                Ok(_) => StatusCode::OK,
                Err(rejection) => rejection.into_response().status(),
            }
        }
        const RIGHT: &str = "Str0ng-Commander-Password";
        let db = platform_testkit::TestDatabase::create().await;
        let accounts = AccountRepository::from_environment(Some(db.database()));
        let quiet = BusyHasher::start().await.stop().await;
        let account = db
            .database()
            .register_account_with_starting_state(AccountCreateInput {
                username: "Patient".to_string(),
                email: "patient@example.test".to_string(),
                password_hash: hash_password_off_thread(
                    Asker::account("patient"),
                    RIGHT.to_string(),
                )
                .await
                .unwrap(),
            })
            .await
            .unwrap();
        drop(quiet);
        let limit = CONFIRMATION_LIMIT.attempt_limit;

        let busy = BusyHasher::start().await;
        for _ in 0..limit * 2 {
            assert_eq!(
                confirm(&accounts, &account.id, RIGHT).await,
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        let _alone = busy.stop().await;
        for _ in 0..limit {
            assert_eq!(
                confirm(&accounts, &account.id, "Wrong-Password-1").await,
                StatusCode::FORBIDDEN
            );
        }
        assert_eq!(
            confirm(&accounts, &account.id, RIGHT).await,
            StatusCode::TOO_MANY_REQUESTS
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_registration_refused_as_busy_does_not_count_in_memory() {
        busy_answers_are_given_back(AccountRepository::in_memory()).await;
    }
}
