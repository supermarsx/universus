//! Second factor: enrolment, recovery codes and removal. Login and step-up,
//! which ask for a code, are in `auth.rs`.

use axum::extract::rejection::JsonRejection;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::{LiveSession, RECOVERY_CODE_COUNT};
use platform_db::{second_factor_owner, AuthAttemptScope, SecondFactorOutcome};
use serde::{Deserialize, Serialize};

use super::auth::{
    admit, clear_attempts, confirm_password, identity_keys, invalid_code, second_factor_attempt,
    session_repository_error, session_security, CONFIRMATION_LIMIT,
};
use crate::accounts::{AccountRepository, SessionSecurityConfig};
use crate::auth_guard::{require_recent_proof, AuthUser, AuthenticatedClaims};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{
    bad_request, conflict, service_unavailable, success, unauthorized, Rejection,
};

const ISSUER: &str = "Universus";

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/auth/second-factor", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/auth/second-factor/email-login",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/auth/second-factor/enrolment",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/auth/second-factor/confirmation",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/auth/second-factor/recovery-codes",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/auth/second-factor/removal",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/auth/second-factor", get(status_handler))
        .route(
            "/api/auth/second-factor/email-login",
            post(email_login_handler),
        )
        .route("/api/auth/second-factor/enrolment", post(enrol_handler))
        .route(
            "/api/auth/second-factor/confirmation",
            post(confirm_handler),
        )
        .route(
            "/api/auth/second-factor/recovery-codes",
            post(renew_codes_handler),
        )
        .route("/api/auth/second-factor/removal", post(remove_handler))
}

// Neither of these derives `Debug`: they hold credentials.

#[derive(Deserialize)]
struct EnrolRequest {
    password: String,
}

#[derive(Deserialize)]
struct ConfirmRequest {
    code: String,
}

#[derive(Deserialize)]
struct RemoveRequest {
    password: String,
    code: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusPayload {
    email_login: bool,
    email_login_allowed: bool,
    enrolled: bool,
    recovery_codes_left: i64,
}

/// Shown once, so that the player can add the account to an app.
#[derive(Serialize)]
struct EnrolmentPayload {
    secret: String,
    uri: String,
    /// The same as a picture, made here: the secret goes to no other service.
    qr: platform_auth::QrPicture,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecoveryCodesPayload {
    recovery_codes: Vec<String>,
}

fn finish(result: Result<Response, Rejection>) -> Response {
    let mut response = result.unwrap_or_else(IntoResponse::into_response);
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

async fn status_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
) -> Response {
    finish(
        async {
            let database = accounts.durable().map_err(session_repository_error)?;
            let status = database
                .second_factor_status(&user.user_id)
                .await
                .map_err(session_repository_error)?;
            Ok(success(StatusPayload {
                email_login: database.email_login_enabled(&user.user_id).await.map_err(
                    |cause| {
                        session_repository_error(platform_db::AuthSessionError::Database(cause))
                    },
                )?,
                email_login_allowed: database.email_login_allowed(&user.user_id).await.map_err(
                    |cause| {
                        session_repository_error(platform_db::AuthSessionError::Database(cause))
                    },
                )?,
                enrolled: status.enrolled,
                recovery_codes_left: status.recovery_codes_left,
            }))
        }
        .await,
    )
}

#[derive(Deserialize)]
struct EmailLoginRequest {
    enabled: bool,
    password: String,
    code: Option<String>,
}

async fn email_login_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    session: Option<Extension<LiveSession>>,
    payload: Result<Json<EmailLoginRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Password and email login choice required");
    };
    finish(
        async {
            let security = session_security()?;
            let db = accounts.durable().map_err(session_repository_error)?;
            confirm_password(&accounts, &security, &user.user_id, &input.password).await?;
            if !super::auth::confirm_second_factor(
                &accounts,
                &security,
                &user.user_id,
                input.code.as_deref(),
            )
            .await?
            {
                require_recent_proof(session.as_deref())?;
            }
            if !db
                .set_email_login_enabled(&user.user_id, input.enabled)
                .await
                .map_err(|cause| {
                    session_repository_error(platform_db::AuthSessionError::Database(cause))
                })?
            {
                return Err(
                    conflict("Email login requires a verified player email address.").into(),
                );
            }
            Ok(success(serde_json::json!({ "emailLogin":input.enabled })))
        }
        .await,
    )
}

async fn enrol_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    payload: Result<Json<EnrolRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The password is required");
    };
    finish(
        async {
            let security = session_security()?;
            let keys = identity_keys()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            let account =
                confirm_password(&accounts, &security, &user.user_id, &input.password).await?;
            let secret = platform_auth::generate_totp_secret();
            let sealed = keys
                .second_factors
                .seal(&second_factor_owner(&user.user_id), &secret)
                .map_err(|error| {
                    tracing::error!(%error, "second factor secret could not be encrypted");
                    service_unavailable("Account service is unavailable")
                })?;
            if !database
                .begin_second_factor(&user.user_id, &sealed)
                .await
                .map_err(session_repository_error)?
            {
                return Err(conflict("Remove the current second factor first").into());
            }
            let uri = platform_auth::totp_uri(ISSUER, &account.email, &secret).to_string();
            Ok(success(EnrolmentPayload {
                secret: platform_auth::totp_secret_text(&secret).to_string(),
                qr: platform_auth::qr_picture(&uri).map_err(|error| {
                    tracing::error!(%error, "the QR picture could not be made");
                    service_unavailable("Account service is unavailable")
                })?,
                uri,
            }))
        }
        .await,
    )
}

async fn confirm_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    payload: Result<Json<ConfirmRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The code is required");
    };
    finish(
        async {
            let security = session_security()?;
            let keys = identity_keys()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            let session_id = claims
                .sid
                .as_deref()
                .ok_or_else(|| unauthorized("Unauthorized"))?;
            let digest = security.digest_account_id(&claims.sub);
            admit(
                &accounts,
                AuthAttemptScope::SecondFactor,
                &digest,
                CONFIRMATION_LIMIT,
            )
            .await?;
            let (payload, digests) = new_recovery_codes(&security, &claims.sub);
            match database
                .confirm_second_factor(
                    &claims.sub,
                    session_id,
                    input.code.trim(),
                    &digests,
                    &keys.second_factors,
                    &keys.evidence,
                )
                .await
                .map_err(session_repository_error)?
            {
                SecondFactorOutcome::Accepted => {
                    clear_attempts(&accounts, AuthAttemptScope::SecondFactor, &digest).await?;
                    Ok(success(payload))
                }
                SecondFactorOutcome::Rejected => Err(invalid_code().into()),
                SecondFactorOutcome::NotEnrolled => {
                    Err(conflict("Start the enrolment again").into())
                }
            }
        }
        .await,
    )
}

async fn renew_codes_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    session: Option<Extension<LiveSession>>,
) -> Response {
    finish(
        async {
            let security = session_security()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            require_recent_proof(session.as_deref())?;
            let (payload, digests) = new_recovery_codes(&security, &user.user_id);
            if !database
                .renew_recovery_codes(&user.user_id, &digests)
                .await
                .map_err(session_repository_error)?
            {
                return Err(conflict("There is no second factor").into());
            }
            Ok(success(payload))
        }
        .await,
    )
}

async fn remove_handler(
    Extension(accounts): Extension<AccountRepository>,
    AuthUser(user): AuthUser,
    payload: Result<Json<RemoveRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The password and a code are required");
    };
    finish(
        async {
            let security = session_security()?;
            let keys = identity_keys()?;
            let database = accounts.durable().map_err(session_repository_error)?;
            confirm_password(&accounts, &security, &user.user_id, &input.password).await?;
            let digest = security.digest_account_id(&user.user_id);
            admit(
                &accounts,
                AuthAttemptScope::SecondFactor,
                &digest,
                CONFIRMATION_LIMIT,
            )
            .await?;
            match database
                .remove_second_factor(
                    &user.user_id,
                    &second_factor_attempt(&security, &user.user_id, input.code.trim()),
                    &keys.second_factors,
                    &keys.evidence,
                )
                .await
                .map_err(session_repository_error)?
            {
                SecondFactorOutcome::Accepted => {
                    clear_attempts(&accounts, AuthAttemptScope::SecondFactor, &digest).await?;
                    Ok(success(StatusPayload {
                        email_login: database.email_login_enabled(&user.user_id).await.map_err(
                            |cause| {
                                session_repository_error(platform_db::AuthSessionError::Database(
                                    cause,
                                ))
                            },
                        )?,
                        email_login_allowed: database
                            .email_login_allowed(&user.user_id)
                            .await
                            .map_err(|cause| {
                                session_repository_error(platform_db::AuthSessionError::Database(
                                    cause,
                                ))
                            })?,
                        enrolled: false,
                        recovery_codes_left: 0,
                    }))
                }
                SecondFactorOutcome::Rejected => Err(invalid_code().into()),
                SecondFactorOutcome::NotEnrolled => {
                    Err(conflict("There is no second factor").into())
                }
            }
        }
        .await,
    )
}

fn new_recovery_codes(
    security: &SessionSecurityConfig,
    account_id: &str,
) -> (RecoveryCodesPayload, Vec<Vec<u8>>) {
    let mut shown = Vec::with_capacity(RECOVERY_CODE_COUNT);
    let mut digests = Vec::with_capacity(RECOVERY_CODE_COUNT);
    for code in platform_auth::generate_recovery_codes() {
        if let Some(normalized) = platform_auth::normalize_recovery_code(&code) {
            digests.push(security.digest_recovery_code(account_id, &normalized));
            shown.push(code.to_string());
        }
    }
    (
        RecoveryCodesPayload {
            recovery_codes: shown,
        },
        digests,
    )
}
