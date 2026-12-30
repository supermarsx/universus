use std::net::SocketAddr;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::ConnectInfo;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use platform_auth::LiveSession;
use platform_db::{
    normalize_account_email, AuthActionPurpose, AuthAttemptScope, AuthPasswordChange,
    AuthRegistrationThrottlePolicy, AuthSessionError, Database, GameplayVacationError,
    GameplayVacationRow,
};
use serde::{Deserialize, Serialize};

use super::auth::{
    admit, clear_attempts, client_block, confirm_password, hash_password_off_thread, identity_keys,
    issue_auth_payload, kdf_error, session_repository_error, session_security, valid_email, Asker,
};
use crate::accounts::{AccountRepository, RepositoryError};
use crate::auth_guard::{refusal, require_second_factor, AuthUser, AuthenticatedClaims};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::challenge::{ChallengeAnswer, ChallengeForm, ChallengeGate};
use crate::providers::SignInProviders;
use crate::response::{
    bad_request, conflict, internal_error, service_unavailable, success, unauthorized, Rejection,
};

/// Reset requests from one address, whatever accounts they name.
const RECOVERY_IP_LIMIT: AuthRegistrationThrottlePolicy = hourly(10);
/// Reset messages to one address, whether or not it has an account.
const RECOVERY_ACCOUNT_LIMIT: AuthRegistrationThrottlePolicy = hourly(3);
/// Verification and address change messages asked for by one account.
const VERIFICATION_LIMIT: AuthRegistrationThrottlePolicy = hourly(5);

/// A reset request is answered no sooner than this, which hides whether a
/// message had to be written.
const RECOVERY_ANSWER_TIME: Duration = Duration::from_millis(400);

const fn hourly(attempt_limit: i32) -> AuthRegistrationThrottlePolicy {
    AuthRegistrationThrottlePolicy {
        window_seconds: 3_600,
        attempt_limit,
        block_seconds: 3_600,
    }
}

// None of these derive `Debug`: they hold passwords and tokens.

#[derive(Deserialize)]
struct ForgotPasswordRequest {
    email: String,
    #[serde(default)]
    challenge: Option<ChallengeAnswer>,
}

#[derive(Deserialize)]
struct ResetPasswordRequest {
    token: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
struct ChangeEmailRequest {
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct LinkRequest {
    token: String,
}

#[derive(Debug, Serialize)]
struct Notice {
    message: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountProfile {
    id: String,
    username: String,
    email: String,
    /// Among the players of the same universe; `null` for who is not ranked.
    rank: Option<i64>,
    alliance_tag: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountResources {
    metal: i64,
    crystal: i64,
    deuterium: i64,
    dark_matter: i64,
}

/// Times are Unix seconds.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VacationPayload {
    enabled: bool,
    active: bool,
    started_at: Option<i64>,
    earliest_end_at: Option<i64>,
    scheduled_start_at: Option<i64>,
    scheduled_end_at: Option<i64>,
    schedule_blocked: bool,
    incoming_attack: bool,
    attack_window_minutes: i32,
    max_pending_minutes: i32,
    pending_until: Option<i64>,
    pending_reason: Option<&'static str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VacationSchedule {
    start_at: Option<i64>,
    end_at: Option<i64>,
}

impl VacationSchedule {
    fn parse(body: serde_json::Value, immediate: bool) -> Option<Self> {
        let fields = body.as_object()?;
        if immediate && fields.contains_key("startAt") {
            return None;
        }
        let both = fields.contains_key("startAt") && fields.contains_key("endAt");
        let schedule: Self = serde_json::from_value(body).ok()?;
        // Only two explicit nulls clear a saved plan. A missing date is
        // otherwise fine when the player supplies the other date.
        if !immediate && !both && schedule.start_at.is_none() && schedule.end_at.is_none() {
            return None;
        }
        Some(schedule)
    }
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/account/sitting", ActorPolicy::Player),
    rule!("POST", "/api/account/sitting", ActorPolicy::Player),
    rule!("GET", "/api/account/profile", ActorPolicy::Player),
    rule!("GET", "/api/account/resources", ActorPolicy::Player),
    rule!("GET", "/api/account/vacation", ActorPolicy::Player),
    rule!("PUT", "/api/account/vacation/schedule", ActorPolicy::Player),
    rule!("POST", "/api/account/vacation/start", ActorPolicy::Player),
    rule!("POST", "/api/account/vacation/end", ActorPolicy::Player),
    rule!("POST", "/api/auth/password/forgot", ActorPolicy::Public),
    rule!("POST", "/api/auth/password/reset", ActorPolicy::Public),
    rule!("POST", "/api/auth/password/change", ActorPolicy::Player),
    rule!("POST", "/api/auth/email/verification", ActorPolicy::Player),
    rule!("POST", "/api/auth/email/verify", ActorPolicy::Public),
    rule!("POST", "/api/auth/email/change", ActorPolicy::Player),
    rule!("POST", "/api/auth/email/confirm", ActorPolicy::Public),
    rule!("POST", "/api/auth/email/undo", ActorPolicy::Public),
];

pub fn router() -> Router {
    Router::new()
        .route(
            "/api/account/sitting",
            get(sitting_status).post(sitting_action),
        )
        .route("/api/account/profile", get(account_profile_handler))
        .route("/api/account/resources", get(account_resources_handler))
        .route("/api/account/vacation", get(vacation_handler))
        .route(
            "/api/account/vacation/schedule",
            put(schedule_vacation_handler),
        )
        .route("/api/account/vacation/start", post(start_vacation_handler))
        .route("/api/account/vacation/end", post(end_vacation_handler))
        .route("/api/auth/password/forgot", post(forgot_password_handler))
        .route("/api/auth/password/reset", post(reset_password_handler))
        .route("/api/auth/password/change", post(change_password_handler))
        .route(
            "/api/auth/email/verification",
            post(resend_verification_handler),
        )
        .route("/api/auth/email/verify", post(verify_email_handler))
        .route("/api/auth/email/change", post(change_email_handler))
        .route("/api/auth/email/confirm", post(confirm_email_handler))
        .route("/api/auth/email/undo", post(undo_email_handler))
}

fn finish(result: Result<Response, Rejection>) -> Response {
    result.unwrap_or_else(IntoResponse::into_response)
}

/// The same answer, after the same time, for every address.
async fn forgot_password_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    payload: Result<Json<ForgotPasswordRequest>, JsonRejection>,
) -> Response {
    let started = Instant::now();
    let Ok(Json(input)) = payload else {
        return bad_request("A valid email address is required");
    };
    let email = normalize_account_email(&input.email);
    if !valid_email(&email) {
        return bad_request("A valid email address is required");
    }
    let result = async {
        let security = session_security()?;
        let keys = identity_keys()?;
        let client = client_block(connect_info.as_ref());
        let client_digest = security.digest_registration_ip(client.as_deref());
        let attempts = accounts
            .auth_attempt_count(
                AuthAttemptScope::RecoveryIp,
                &client_digest,
                RECOVERY_IP_LIMIT.window_seconds,
            )
            .await
            .map_err(session_repository_error)?;
        // A client that is blocked is told so below.
        if attempts.blocked_seconds == 0 {
            ChallengeGate {
                accounts: &accounts,
                security: &security,
                providers: &providers,
                client: client.as_deref(),
            }
            .pass(
                ChallengeForm::Reset,
                attempts.failures,
                input.challenge.as_ref(),
            )
            .await?;
        }
        admit(
            &accounts,
            AuthAttemptScope::RecoveryIp,
            &client_digest,
            RECOVERY_IP_LIMIT,
        )
        .await?;
        admit(
            &accounts,
            AuthAttemptScope::RecoveryAccount,
            &security.digest_account(&email),
            RECOVERY_ACCOUNT_LIMIT,
        )
        .await?;
        let seed = keys
            .action_tokens
            .generate(AuthActionPurpose::PasswordReset.as_str());
        accounts
            .durable()
            .map_err(session_repository_error)?
            .request_password_reset(&email, &seed, &keys.evidence)
            .await
            .map_err(session_repository_error)?;
        Ok(notice(
            StatusCode::ACCEPTED,
            "If this address has an account, a link to set a new password is on its way.",
        ))
    }
    .await;
    tokio::time::sleep(RECOVERY_ANSWER_TIME.saturating_sub(started.elapsed())).await;
    finish(result)
}

async fn reset_password_handler(
    Extension(accounts): Extension<AccountRepository>,
    payload: Result<Json<ResetPasswordRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The link and a new password are required");
    };
    finish(
        async {
            check_new_password(&input.password)?;
            let security = session_security()?;
            let keys = identity_keys()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            let digest = link_digest(&input.token)?;
            // Hashing is slow; do not spend it on links that cannot work.
            if !database
                .auth_action_token_is_open(AuthActionPurpose::PasswordReset, &digest)
                .await
                .map_err(link_error)?
            {
                return Err(link_error(AuthSessionError::InvalidToken).into());
            }
            let asker = Asker::account(&format!("link {digest:?}"));
            let hash = hash_password_off_thread(asker, input.password)
                .await
                .map_err(kdf_error)?;
            let email = database
                .complete_password_reset(&digest, &hash, &keys.evidence)
                .await
                .map_err(link_error)?;
            // Failed logins are often why somebody resets a password.
            clear_attempts(
                &accounts,
                AuthAttemptScope::Account,
                &security.digest_account(&normalize_account_email(&email)),
            )
            .await?;
            Ok(notice(
                StatusCode::OK,
                "Your password was changed and every session has ended. Sign in again.",
            ))
        }
        .await,
    )
}

async fn change_password_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
    payload: Result<Json<ChangePasswordRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The current and the new password are required");
    };
    finish(
        async {
            check_new_password(&input.new_password)?;
            require_second_factor(session.as_deref())?;
            let security = session_security()?;
            let keys = identity_keys()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            let session_id = claims
                .sid
                .clone()
                .ok_or_else(|| unauthorized("Unauthorized"))?;
            let account =
                confirm_password(&accounts, &security, &claims.sub, &input.current_password)
                    .await?;
            let new_password_hash =
                hash_password_off_thread(Asker::account(&claims.sub), input.new_password)
                    .await
                    .map_err(kdf_error)?;
            let refresh_token = platform_auth::generate_opaque_refresh_token();
            let issue = database
                .change_account_password(
                    AuthPasswordChange {
                        account_id: claims.sub,
                        session_id,
                        checked_password_hash: account.password_hash,
                        new_password_hash,
                        replacement_session_id: platform_auth::generate_secure_id(),
                        replacement_family_id: platform_auth::generate_secure_id(),
                        replacement_refresh_digest: platform_auth::refresh_token_digest(
                            &refresh_token,
                        )
                        .to_vec(),
                    },
                    &keys.evidence,
                )
                .await
                .map_err(|error| match error {
                    // Another change won, which ended this session.
                    AuthSessionError::InvalidToken => unauthorized("Unauthorized"),
                    error => session_repository_error(error),
                })?;
            Ok(issue_auth_payload(issue, refresh_token, &security, None))
        }
        .await,
    )
}

async fn resend_verification_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
) -> Response {
    finish(
        async {
            let security = session_security()?;
            let keys = identity_keys()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            admit_message(&accounts, &security.digest_account_id(&user.user_id)).await?;
            let seed = keys
                .action_tokens
                .generate(AuthActionPurpose::EmailVerification.as_str());
            let queued = database
                .request_email_verification(&user.user_id, &seed, &keys.evidence)
                .await
                .map_err(session_repository_error)?;
            Ok(if queued {
                notice(StatusCode::ACCEPTED, "A verification link is on its way.")
            } else {
                notice(StatusCode::OK, "Your address is already verified.")
            })
        }
        .await,
    )
}

async fn verify_email_handler(
    Extension(accounts): Extension<AccountRepository>,
    payload: Result<Json<LinkRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The link is incomplete");
    };
    finish(
        async {
            let keys = identity_keys()?;
            accounts
                .durable()
                .map_err(session_repository_error)?
                .confirm_email_verification(&link_digest(&input.token)?, &keys.evidence)
                .await
                .map_err(link_error)?;
            Ok(notice(StatusCode::OK, "Your address is verified."))
        }
        .await,
    )
}

async fn change_email_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    session: Option<Extension<LiveSession>>,
    payload: Result<Json<ChangeEmailRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The new address and your password are required");
    };
    finish(
        async {
            let email = normalize_account_email(&input.email);
            if !valid_email(&email) {
                return Err(bad_request("A valid email address is required").into());
            }
            require_second_factor(session.as_deref())?;
            let security = session_security()?;
            let keys = identity_keys()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            let account =
                confirm_password(&accounts, &security, &user.user_id, &input.password).await?;
            if normalize_account_email(&account.email) == email {
                return Err(bad_request("This is already your address").into());
            }
            admit_message(&accounts, &security.digest_account_id(&user.user_id)).await?;
            let seed = keys
                .action_tokens
                .generate(AuthActionPurpose::EmailChange.as_str());
            database
                .request_email_change(&user.user_id, &email, &seed, &keys.evidence)
                .await
                .map_err(session_repository_error)?;
            Ok(notice(
                StatusCode::ACCEPTED,
                "If the address can be used, a confirmation link is on its way to it.",
            ))
        }
        .await,
    )
}

async fn confirm_email_handler(
    Extension(accounts): Extension<AccountRepository>,
    payload: Result<Json<LinkRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The link is incomplete");
    };
    finish(
        async {
            let keys = identity_keys()?;
            let undo = keys
                .action_tokens
                .generate(AuthActionPurpose::EmailChangeUndo.as_str());
            accounts
                .durable()
                .map_err(session_repository_error)?
                .confirm_email_change(&link_digest(&input.token)?, &undo, &keys.evidence)
                .await
                .map_err(link_error)?;
            Ok(notice(
                StatusCode::OK,
                "Your address was changed and every session has ended. Sign in again.",
            ))
        }
        .await,
    )
}

async fn undo_email_handler(
    Extension(accounts): Extension<AccountRepository>,
    payload: Result<Json<LinkRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The link is incomplete");
    };
    finish(
        async {
            let keys = identity_keys()?;
            accounts
                .durable()
                .map_err(session_repository_error)?
                .undo_email_change(&link_digest(&input.token)?, &keys.evidence)
                .await
                .map_err(link_error)?;
            Ok(notice(
                StatusCode::OK,
                "Your previous address is back and every session has ended. Set a new password if you did not ask for the change.",
            ))
        }
        .await,
    )
}

async fn admit_message(accounts: &AccountRepository, digest: &[u8]) -> Result<(), Rejection> {
    admit(
        accounts,
        AuthAttemptScope::VerificationAccount,
        digest,
        VERIFICATION_LIMIT,
    )
    .await
}

fn check_new_password(password: &str) -> Result<(), Rejection> {
    if password.len() > 1024 {
        return Err(bad_request("Password is too long").into());
    }
    platform_auth::validate_password_strength(password)
        .map_err(|error| bad_request(&error.to_string()).into())
}

fn link_digest(token: &str) -> Result<Vec<u8>, Rejection> {
    if token.len() > 256 {
        return Err(link_error(AuthSessionError::InvalidToken).into());
    }
    Ok(platform_auth::refresh_token_digest(token).to_vec())
}

/// One answer for links that are wrong, used, replaced or expired.
fn link_error(error: AuthSessionError) -> Response {
    match error {
        AuthSessionError::InvalidToken => refusal(
            StatusCode::BAD_REQUEST,
            "link_invalid",
            "This link is not valid any more. Ask for a new one.",
        ),
        error => session_repository_error(error),
    }
}

fn notice(status: StatusCode, message: &'static str) -> Response {
    let mut response = success(Notice { message });
    *response.status_mut() = status;
    response
}

async fn account_profile_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    match accounts.find_by_id(&user.user_id).await {
        Ok(Some(account)) if !account.is_banned => {
            let (rank, alliance_tag) = match database {
                Some(database) => {
                    match database.gameplay_profile_meta_for_user(&user.user_id).await {
                        Ok(Some(meta)) => (meta.rank, meta.alliance_tag.unwrap_or_default()),
                        Ok(None) => return unauthorized("Authenticated account is unavailable"),
                        Err(_) => return repository_unavailable(),
                    }
                }
                None => (None, String::new()),
            };
            success(AccountProfile {
                id: account.id,
                username: account.username,
                email: account.email,
                rank,
                alliance_tag,
            })
        }
        Ok(_) => unauthorized("Authenticated account is unavailable"),
        Err(RepositoryError::Unavailable(_) | RepositoryError::Storage(_)) => {
            internal_error("Account service is unavailable")
        }
        Err(RepositoryError::Duplicate) => internal_error("Account service is unavailable"),
    }
}

async fn account_resources_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database.gameplay_account_resources(&user.user_id).await {
        Ok(Some(resources)) => success(AccountResources {
            metal: resources.metal,
            crystal: resources.crystal,
            deuterium: resources.deuterium,
            dark_matter: resources.dark_matter,
        }),
        Ok(None) => unauthorized("Authenticated account is unavailable"),
        Err(_) => repository_unavailable(),
    }
}

#[derive(Deserialize)]
struct SittingRequest {
    password: Option<String>,
    task: platform_db::SittingAction,
}

async fn sitting_status(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    sitting_result(database, &user.user_id, None).await
}

async fn sitting_action(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    session: Option<Extension<LiveSession>>,
    payload: Result<Json<SittingRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid sitting request");
    };
    if matches!(input.task, platform_db::SittingAction::Invite { .. }) {
        let check: Result<(), Rejection> = async {
            require_second_factor(session.as_deref())?;
            let security = session_security()?;
            confirm_password(
                &accounts,
                &security,
                &user.user_id,
                input.password.as_deref().unwrap_or_default(),
            )
            .await?;
            Ok(())
        }
        .await;
        if let Err(failure) = check {
            return failure.into_response();
        }
    }
    sitting_result(database, &user.user_id, Some(input.task)).await
}

async fn sitting_result(
    database: Option<Database>,
    id: &str,
    task: Option<platform_db::SittingAction>,
) -> Response {
    let (Some(db), Ok(user)) = (database, id.parse()) else {
        return repository_unavailable();
    };
    match db.sitting(user, task).await {
        Ok(value) => success(value),
        Err(platform_db::PremiumShopError::Conflict(reason)) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"success":false,"error":reason,"code":reason})),
        )
            .into_response(),
        Err(_) => repository_unavailable(),
    }
}

async fn vacation_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    vacation_response(database.gameplay_vacation(&user.user_id).await)
}

fn invalid_schedule() -> Response {
    bad_request("Invalid vacation schedule")
}

async fn schedule_vacation_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Ok(Json(body)) = payload else {
        return invalid_schedule();
    };
    let Some(schedule) = VacationSchedule::parse(body, false) else {
        return invalid_schedule();
    };
    vacation_response(
        database
            .gameplay_schedule_vacation(&user.user_id, schedule.start_at, schedule.end_at)
            .await,
    )
}

async fn start_vacation_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Bytes,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    // Legacy callers send no body. A malformed date must never silently
    // turn a timed vacation into one with no end.
    let end_at = if body.is_empty() {
        None
    } else {
        let Some(payload) = serde_json::from_slice(&body)
            .ok()
            .and_then(|json| VacationSchedule::parse(json, true))
        else {
            return invalid_schedule();
        };
        payload.end_at
    };
    vacation_response(
        database
            .gameplay_start_vacation_until(&user.user_id, end_at)
            .await,
    )
}

async fn end_vacation_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    vacation_response(database.gameplay_end_vacation(&user.user_id).await)
}

fn vacation_response(result: Result<GameplayVacationRow, GameplayVacationError>) -> Response {
    match result {
        Ok(vacation) => success(VacationPayload {
            enabled: vacation.enabled,
            active: vacation.active,
            started_at: vacation.started_at,
            earliest_end_at: vacation.earliest_end_at,
            scheduled_start_at: vacation.scheduled_start_at,
            scheduled_end_at: vacation.scheduled_end_at,
            schedule_blocked: vacation.schedule_blocked,
            incoming_attack: vacation.incoming_attack,
            attack_window_minutes: vacation.attack_window_minutes,
            max_pending_minutes: vacation.max_pending_minutes,
            pending_until: vacation.pending_until,
            pending_reason: vacation.pending_reason,
        }),
        Err(GameplayVacationError::NotFound) => {
            unauthorized("Authenticated account is unavailable")
        }
        Err(GameplayVacationError::Disabled) => conflict("Vacation mode is disabled"),
        Err(GameplayVacationError::InvalidSchedule) => invalid_schedule(),
        Err(GameplayVacationError::AlreadyActive) => conflict("Vacation mode is already on"),
        Err(GameplayVacationError::NotActive) => conflict("Vacation mode is not on"),
        Err(GameplayVacationError::FleetsInFlight(fleets)) => {
            let fleets = fleets
                .iter()
                .map(|fleet| {
                    let (galaxy, system, position) = fleet.target;
                    format!(
                        "fleet {} ({}, {}, {galaxy}:{system}:{position})",
                        fleet.fleet_id, fleet.mission, fleet.status
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            conflict(&format!(
                "Vacation cannot start while fleets are in flight: {fleets}"
            ))
        }
        Err(GameplayVacationError::TooEarly { earliest_end_at }) => {
            // The exact time is `earliestEndAt` of GET /api/account/vacation.
            conflict(&format!(
                "Vacation lasts at least 48 hours. It can end from {}",
                utc_time(earliest_end_at)
            ))
        }
        Err(GameplayVacationError::Retryable(_) | GameplayVacationError::Database(_)) => {
            repository_unavailable()
        }
    }
}

/// `YYYY-MM-DD HH:MM UTC`, rounded up to the minute.
fn utc_time(unix_seconds: i64) -> String {
    let minutes = unix_seconds.saturating_add(59).div_euclid(60);
    let (days, minute) = (minutes.div_euclid(1_440), minutes.rem_euclid(1_440));
    // Gregorian date from the number of days, counted in years from March.
    let shifted = days + 719_468;
    let (era, day) = (shifted.div_euclid(146_097), shifted.rem_euclid(146_097));
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let shifted_month = (5 * day + 2) / 153;
    let day = day - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        minute / 60,
        minute % 60
    )
}

fn repository_unavailable() -> Response {
    service_unavailable("Gameplay repository is unavailable")
}

#[cfg(test)]
mod tests {
    use super::utc_time;

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(utc_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_time(951_782_401), "2000-02-29 00:01 UTC");
        assert_eq!(utc_time(1_798_761_599), "2027-01-01 00:00 UTC");
    }
}
