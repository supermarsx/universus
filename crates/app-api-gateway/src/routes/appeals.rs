//! What a player can say to staff about a ban, and about the people they live
//! with (ANT-008, ANT-010, ANT-011).
//!
//! A banned player has no session. Whoever has just proved at sign-in that a
//! banned account is theirs gets a token with the refusal. It opens nothing but
//! the appeal against that one ban, for half an hour.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use platform_db::{BanAppeal, BanNotice, Database, StaffError};
use serde::Deserialize;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

use crate::accounts::{AccountRepository, SessionSecurityConfig};
use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, service_unavailable, success, Rejection};

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("POST", "/api/appeals", ActorPolicy::Public),
    rule!("POST", "/api/appeals/status", ActorPolicy::Public),
    rule!("GET", "/api/account/household", ActorPolicy::Player),
    rule!("POST", "/api/account/household", ActorPolicy::Player),
    rule!("DELETE", "/api/account/household", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/appeals", post(file_handler))
        .route("/api/appeals/status", post(status_handler))
        .route("/api/account/household", get(household_handler))
        .route("/api/account/household", post(declare_handler))
        .route("/api/account/household", delete(withdraw_handler))
}

type Handled = Result<Response, Rejection>;

const TOKEN_SECONDS: i64 = 30 * 60;
const UNAVAILABLE: &str = "Appeals are unavailable";

/// Which ban of which account, and until when the token works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Subject {
    universe_id: i64,
    user_id: i32,
    ban_id: i32,
    expires_at: i64,
}

impl Subject {
    fn facts(self) -> String {
        format!(
            "{}.{}.{}.{}",
            self.universe_id, self.user_id, self.ban_id, self.expires_at
        )
    }

    fn token(self, security: &SessionSecurityConfig) -> String {
        let facts = self.facts();
        let seal = URL_SAFE_NO_PAD.encode(security.digest_labelled("ban-appeal", &facts));
        format!("{facts}.{seal}")
    }

    fn read(token: &str, security: &SessionSecurityConfig, now: i64) -> Option<Self> {
        let (facts, seal) = token.rsplit_once('.')?;
        let expected = security.digest_labelled("ban-appeal", facts);
        let seal = URL_SAFE_NO_PAD.decode(seal).ok()?;
        if !bool::from(expected.ct_eq(&seal)) {
            return None;
        }
        let mut parts = facts.split('.');
        let subject = Self {
            universe_id: parts.next()?.parse().ok()?,
            user_id: parts.next()?.parse().ok()?,
            ban_id: parts.next()?.parse().ok()?,
            expires_at: parts.next()?.parse().ok()?,
        };
        (parts.next().is_none() && now < subject.expires_at).then_some(subject)
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(i64::MAX, |time| time.as_secs() as i64)
}

fn failed(error: StaffError) -> Rejection {
    match error {
        StaffError::Invalid(code) => refusal(
            StatusCode::BAD_REQUEST,
            code,
            "Something in the request is not acceptable",
        ),
        StaffError::Conflict(code) => {
            refusal(StatusCode::CONFLICT, code, "This is not possible any more")
        }
        StaffError::NotFound => not_found("Not found"),
        error => {
            tracing::error!(%error, "an appeal request failed");
            service_unavailable(UNAVAILABLE)
        }
    }
    .into()
}

fn security() -> Result<SessionSecurityConfig, Rejection> {
    SessionSecurityConfig::from_environment().map_err(|error| {
        tracing::error!(%error, "appeals need the key of the sessions");
        service_unavailable(UNAVAILABLE).into()
    })
}

fn describe(appeal: Option<&BanAppeal>) -> Value {
    json!(appeal.map(|appeal| json!({
        "status": appeal.status,
        "filedAtUnix": appeal.filed_at_unix,
        "decidedAtUnix": appeal.decided_at_unix,
        "decisionReason": appeal.decision_reason,
    })))
}

/// For the answer to a banned player who has just proved who they are: the
/// token, and the appeal if there is one.
pub(super) async fn offer(
    database: &Database,
    account_id: &str,
    ban: &BanNotice,
) -> Result<(String, Value), Rejection> {
    let user_id = account_id
        .parse()
        .map_err(|_| Rejection::from(not_found("Not found")))?;
    let appeal = database
        .ban_appeal(user_id, ban.ban_id)
        .await
        .map_err(failed)?;
    let universe_id = database
        .account_by_id(account_id)
        .await
        .map_err(|error| failed(StaffError::Database(error)))?
        .and_then(|account| account.universe_id)
        .ok_or_else(|| Rejection::from(not_found("Not found")))?;
    let subject = Subject {
        universe_id,
        user_id,
        ban_id: ban.ban_id,
        expires_at: now() + TOKEN_SECONDS,
    };
    Ok((subject.token(&security()?), describe(appeal.as_ref())))
}

/// The ban a token is about, and the database that holds it.
async fn open(accounts: &AccountRepository, token: &str) -> Result<(Subject, Database), Rejection> {
    let Some(subject) = Subject::read(token, &security()?, now()) else {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "appeal_token_invalid",
            "Sign in again to appeal",
        )
        .into());
    };
    let unavailable = |error| {
        tracing::error!(?error, "the shard of an appeal could not be reached");
        Rejection::from(service_unavailable(UNAVAILABLE))
    };
    let accounts = accounts
        .for_universe(subject.universe_id)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| Rejection::from(not_found("Not found")))?;
    let database = accounts.durable().map_err(unavailable)?.clone();
    Ok((subject, database))
}

fn body<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, Rejection> {
    payload
        .map(|Json(body)| body)
        .map_err(|_| bad_request("Invalid payload").into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRequest {
    token: String,
    text: String,
}

async fn file_handler(
    Extension(accounts): Extension<AccountRepository>,
    payload: Result<Json<FileRequest>, JsonRejection>,
) -> Handled {
    let request = body(payload)?;
    let (subject, database) = open(&accounts, &request.token).await?;
    let appeal = database
        .file_ban_appeal(subject.user_id, subject.ban_id, &request.text)
        .await
        .map_err(failed)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"success": true, "data": {"appeal": describe(Some(&appeal))}})),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusRequest {
    token: String,
}

async fn status_handler(
    Extension(accounts): Extension<AccountRepository>,
    payload: Result<Json<StatusRequest>, JsonRejection>,
) -> Handled {
    let request = body(payload)?;
    let (subject, database) = open(&accounts, &request.token).await?;
    let appeal = database
        .ban_appeal(subject.user_id, subject.ban_id)
        .await
        .map_err(failed)?;
    Ok(success(json!({"appeal": describe(appeal.as_ref())})))
}

fn player(
    user: &platform_auth::AuthUser,
    database: Option<Database>,
) -> Result<(i32, Database), Rejection> {
    let user_id = user
        .user_id
        .parse()
        .map_err(|_| Rejection::from(not_found("Not found")))?;
    let database = database.ok_or_else(|| Rejection::from(service_unavailable(UNAVAILABLE)))?;
    Ok((user_id, database))
}

async fn household_answer(database: &Database, user_id: i32) -> Handled {
    let household = database.household(user_id).await.map_err(failed)?;
    Ok(success(json!({
        "household": household.iter().map(|person| json!({
            "name": person.name, "declaredAtUnix": person.declared_at_unix,
        })).collect::<Vec<_>>(),
    })))
}

async fn household_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let (user_id, database) = player(&user, database)?;
    household_answer(&database, user_id).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NameRequest {
    name: String,
}

/// The same answer whether or not somebody has this name, or has said the same.
async fn declare_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<NameRequest>, JsonRejection>,
) -> Handled {
    let request = body(payload)?;
    let (user_id, database) = player(&user, database)?;
    database
        .declare_household(user_id, &request.name)
        .await
        .map_err(failed)?;
    household_answer(&database, user_id).await
}

async fn withdraw_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<NameRequest>, JsonRejection>,
) -> Handled {
    let request = body(payload)?;
    let (user_id, database) = player(&user, database)?;
    database
        .withdraw_household(user_id, &request.name)
        .await
        .map_err(failed)?;
    household_answer(&database, user_id).await
}
