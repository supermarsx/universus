//! What comes back about emails and SMS: unsubscribing, bounces, complaints and
//! STOP. Also the phone number and the language of an account.
//!
//! The public routes here use no login. Each checks its own token or signature,
//! and the site lets them through without an `Origin`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Form, Query};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use platform_auth::ActionTokenKey;
use platform_db::{
    CommunicationChannel, CommunicationError, Database, DeliveryReport, PhoneCodeCheck,
    PhoneRequest, ReportedReceiver,
};
use platform_messages::{UnsubscribePage, LANGUAGES};
use serde::Deserialize;

use super::auth::{client_block, identity_keys};
use crate::accounts::AccountRepository;
use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{numeric_subject, rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, service_unavailable, success, Rejection};

const UNAVAILABLE: &str = "Messages are unavailable";
const SMS_WEBHOOK_PATH: &str = "/game-api/api/webhooks/sms";
const MAX_REPORT_BYTES: usize = 16 * 1024;
/// Refused requests per client and minute. Genuine senders are never refused.
const REFUSALS_PER_MINUTE: u32 = 30;
const REMEMBERED_CLIENTS: usize = 10_000;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!(
        "GET",
        "/api/communications/unsubscribe",
        ActorPolicy::Public
    ),
    rule!(
        "POST",
        "/api/communications/unsubscribe",
        ActorPolicy::Public
    ),
    rule!("POST", "/api/webhooks/email", ActorPolicy::Public),
    rule!("POST", "/api/webhooks/sms", ActorPolicy::Public),
    rule!("GET", "/api/account/phone", ActorPolicy::Player),
    rule!("POST", "/api/account/phone", ActorPolicy::Player),
    rule!("DELETE", "/api/account/phone", ActorPolicy::Player),
    rule!("POST", "/api/account/phone/verify", ActorPolicy::Player),
    rule!("GET", "/api/account/language", ActorPolicy::Player),
    rule!("PUT", "/api/account/language", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route(
            "/api/communications/unsubscribe",
            get(show_unsubscribe_handler),
        )
        .route("/api/communications/unsubscribe", post(unsubscribe_handler))
        .route("/api/webhooks/email", post(email_report_handler))
        .route("/api/webhooks/sms", post(sms_report_handler))
        .route("/api/account/phone", get(phone_handler))
        .route("/api/account/phone", post(request_code_handler))
        .route("/api/account/phone", delete(remove_phone_handler))
        .route("/api/account/phone/verify", post(verify_code_handler))
        .route("/api/account/language", get(saved_language_handler))
        .route("/api/account/language", put(language_handler))
        .layer(DefaultBodyLimit::max(MAX_REPORT_BYTES))
}

type Handled = Result<Response, Rejection>;
type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

fn connected(database: Option<Database>) -> Result<Database, Rejection> {
    database.ok_or_else(|| service_unavailable(UNAVAILABLE).into())
}

fn failed(error: CommunicationError) -> Rejection {
    match error {
        CommunicationError::NotFound => not_found("Account not found"),
        CommunicationError::InvalidInput(reason) => bad_request(reason),
        error => {
            tracing::error!(%error, "communication request failed");
            service_unavailable(UNAVAILABLE)
        }
    }
    .into()
}

/// Slows down guessing. Counts in memory, because the only thing at stake is
/// the time to compute a signature.
#[derive(Default)]
struct Refusals(HashMap<String, (Instant, u32)>);

static REFUSALS: Mutex<Option<Refusals>> = Mutex::new(None);

impl Refusals {
    fn is_blocked(&self, client: &str) -> bool {
        self.0.get(client).is_some_and(|(since, count)| {
            since.elapsed() < Duration::from_secs(60) && *count >= REFUSALS_PER_MINUTE
        })
    }

    fn add(&mut self, client: String) {
        let minute = Duration::from_secs(60);
        if self.0.len() >= REMEMBERED_CLIENTS {
            self.0.retain(|_, (since, _)| since.elapsed() < minute);
            if self.0.len() >= REMEMBERED_CLIENTS {
                self.0.clear();
            }
        }
        let entry = self.0.entry(client).or_insert((Instant::now(), 0));
        if entry.0.elapsed() >= minute {
            *entry = (Instant::now(), 0);
        }
        entry.1 += 1;
    }
}

fn refusals<T>(work: impl FnOnce(&mut Refusals) -> T) -> T {
    let mut refusals = REFUSALS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    work(refusals.get_or_insert_with(Refusals::default))
}

/// Runs a check of a token or signature, at most so often per client.
fn check<T>(peer: &Peer, check: impl FnOnce() -> Option<T>) -> Result<Option<T>, Rejection> {
    let client = client_block(peer.as_ref().map(|Extension(peer)| peer)).unwrap_or_default();
    if refusals(|refusals| refusals.is_blocked(&client)) {
        return Err(refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_requests",
            "Too many requests",
        )
        .into());
    }
    let checked = check();
    if checked.is_none() {
        refusals(|refusals| refusals.add(client));
    }
    Ok(checked)
}

fn signature_refused() -> Rejection {
    refusal(
        StatusCode::FORBIDDEN,
        "signature_invalid",
        "The signature is not valid",
    )
    .into()
}

// ---------------------------------------------------------------------------
// Unsubscribing
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct UnsubscribeQuery {
    #[serde(default)]
    token: String,
}

/// The language that the browser asks for first and that we have.
fn browser_language(headers: &HeaderMap) -> Option<&'static str> {
    let wanted = headers.get(header::ACCEPT_LANGUAGE)?.to_str().ok()?;
    wanted.split(',').find_map(|entry| {
        let tag = entry.split(';').next()?.trim();
        let language = tag.split('-').next().filter(|name| !name.is_empty())?;
        LANGUAGES.into_iter().find(|offered| {
            offered
                .split('-')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(language))
        })
    })
}

fn unsubscribe_page(
    headers: &HeaderMap,
    status: StatusCode,
    page: UnsubscribePage<'_>,
) -> Response {
    let html = platform_messages::write_unsubscribe_page(browser_language(headers), page);
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        Html(html),
    )
        .into_response()
}

fn message_of<'a>(peer: &Peer, token: &'a str) -> Result<Option<(&'a str, i64)>, Rejection> {
    let key = identity_keys()?.action_tokens;
    check(peer, || platform_messages::unsubscribe_message(&key, token))
}

/// Only asks. Mail scanners open every link of a message.
async fn show_unsubscribe_handler(
    peer: Peer,
    headers: HeaderMap,
    Query(query): Query<UnsubscribeQuery>,
) -> Handled {
    Ok(match message_of(&peer, &query.token)? {
        Some(_) => unsubscribe_page(
            &headers,
            StatusCode::OK,
            UnsubscribePage::Question(&query.token),
        ),
        None => unsubscribe_page(&headers, StatusCode::BAD_REQUEST, UnsubscribePage::Invalid),
    })
}

/// For the button on the page and for mail programs (RFC 8058). The body says
/// nothing that the token does not.
async fn unsubscribe_handler(
    peer: Peer,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
    headers: HeaderMap,
    Query(query): Query<UnsubscribeQuery>,
) -> Handled {
    let Some((shard_id, message)) = message_of(&peer, &query.token)? else {
        return Ok(unsubscribe_page(
            &headers,
            StatusCode::BAD_REQUEST,
            UnsubscribePage::Invalid,
        ));
    };
    let database = match accounts.several_shards() {
        None => connected(database)?,
        Some(router) => router
            .shards()
            .iter()
            .find(|shard| shard.shard_id() == shard_id)
            .map(|shard| shard.database().clone())
            .ok_or_else(|| service_unavailable(UNAVAILABLE))?,
    };
    let mut done = database
        .unsubscribe_from_message(message)
        .await
        .map_err(failed)?;
    if let (false, Some(router)) = (done, accounts.several_shards()) {
        // The universe of the message may have moved since.
        let moved_to = router
            .shards_reached_from(shard_id)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "a link of a moved universe cannot be followed");
                service_unavailable(UNAVAILABLE)
            })?;
        for shard in moved_to {
            done = shard
                .database()
                .unsubscribe_from_message(message)
                .await
                .map_err(failed)?;
            if done {
                break;
            }
        }
    }
    Ok(if done {
        unsubscribe_page(&headers, StatusCode::OK, UnsubscribePage::Done)
    } else {
        // The message is deleted, or never was one that can be switched off.
        unsubscribe_page(&headers, StatusCode::GONE, UnsubscribePage::Invalid)
    })
}

// ---------------------------------------------------------------------------
// Reports of the providers
// ---------------------------------------------------------------------------

/// Every database, because reports name an address, and that can have an account
/// on each shard. Recording a report twice changes nothing, so if one shard
/// fails, the provider simply sends the report again.
fn databases(
    accounts: &AccountRepository,
    database: Option<Database>,
) -> Result<Vec<Database>, Rejection> {
    match accounts.several_shards() {
        None => Ok(vec![connected(database)?]),
        Some(router) => Ok(router
            .shards()
            .iter()
            .map(|shard| shard.database().clone())
            .collect()),
    }
}

/// The secret of a webhook. Without one the route does not exist.
fn webhook_secret(name: &str) -> Result<String, Rejection> {
    match platform_messages::setting(name) {
        Some(secret) if secret.len() >= 16 => Ok(secret),
        Some(_) => {
            tracing::error!(name, "webhook secret is shorter than 16 characters");
            Err(service_unavailable(UNAVAILABLE).into())
        }
        None => Err(not_found("Not found").into()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum EmailReportKind {
    /// For good. Temporary failures are not reported.
    Bounce,
    Complaint,
}

#[derive(Deserialize)]
struct EmailReport {
    kind: EmailReportKind,
    email: String,
}

async fn email_report_handler(
    peer: Peer,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
    headers: HeaderMap,
    body: Bytes,
) -> Handled {
    let secret = webhook_secret("EMAIL_WEBHOOK_SECRET")?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let signature = headers
        .get("x-universus-signature")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    check(&peer, || {
        platform_messages::report_signature_is_valid(&secret, signature, &body, now).then_some(())
    })?
    .ok_or_else(signature_refused)?;
    let report: EmailReport = serde_json::from_slice(&body)
        .map_err(|_| bad_request("The report needs a kind and an email"))?;
    let kind = match report.kind {
        EmailReportKind::Bounce => DeliveryReport::Bounce,
        EmailReportKind::Complaint => DeliveryReport::Complaint,
    };
    let key = identity_keys()?.evidence;
    for database in databases(&accounts, database)? {
        database
            .record_delivery_report(
                CommunicationChannel::Email,
                kind,
                ReportedReceiver::Address(&report.email),
                &key,
            )
            .await
            .map_err(failed)?;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Answers of receivers, in the form that Twilio sends.
async fn sms_report_handler(
    peer: Peer,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
    headers: HeaderMap,
    Form(form): Form<Vec<(String, String)>>,
) -> Handled {
    let secret = webhook_secret("SMS_WEBHOOK_SECRET")?;
    let site = platform_auth::public_site_url().map_err(|error| {
        tracing::error!(%error, "SMS reports cannot be checked");
        service_unavailable(UNAVAILABLE)
    })?;
    let signature = headers
        .get("x-twilio-signature")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    check(&peer, || {
        platform_messages::form_signature_is_valid(
            &secret,
            signature,
            &format!("{site}{SMS_WEBHOOK_PATH}"),
            &form,
        )
        .then_some(())
    })?
    .ok_or_else(signature_refused)?;

    let field = |name: &str| {
        form.iter()
            .find_map(|(key, value)| (key == name).then_some(value.trim()))
            .unwrap_or_default()
    };
    let from = field("From");
    let word = field("Body").to_ascii_uppercase();
    let key = identity_keys()?.evidence;
    for database in databases(&accounts, database)? {
        match word.as_str() {
            "STOP" | "STOPALL" | "UNSUBSCRIBE" | "CANCEL" | "END" | "QUIT" => {
                database
                    .record_delivery_report(
                        CommunicationChannel::Sms,
                        DeliveryReport::Stop,
                        ReportedReceiver::Address(from),
                        &key,
                    )
                    .await
                    .map_err(failed)?;
            }
            "START" | "UNSTOP" => database.lift_sms_stop(from, &key).await.map_err(failed)?,
            _ => break,
        }
    }
    // An empty answer: the provider sends nothing back to the receiver.
    Ok((
        [(header::CONTENT_TYPE, "text/xml")],
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Response></Response>",
    )
        .into_response())
}

// ---------------------------------------------------------------------------
// The account's phone number and language
// ---------------------------------------------------------------------------

fn account_id(user: &platform_auth::AuthUser) -> Result<i32, Rejection> {
    i32::try_from(numeric_subject(&user.user_id))
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| bad_request("Invalid user id").into())
}

/// The same key as in the SMS service. It is not the key of the emailed links.
fn phone_code_key() -> Result<ActionTokenKey, Rejection> {
    platform_messages::secret(
        platform_messages::PHONE_CODE_KEY_ENV,
        platform_messages::LOCAL_PHONE_CODE_KEY,
    )
    .and_then(|key| ActionTokenKey::new(key.as_bytes().to_vec()).ok())
    .ok_or_else(sms_off)
}

fn sms_off() -> Rejection {
    refusal(
        StatusCode::CONFLICT,
        "sms_off",
        "Text messages are not available",
    )
    .into()
}

async fn phone_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let state = connected(database)?
        .phone_state(account_id(&user)?)
        .await
        .map_err(failed)?;
    Ok(success(serde_json::json!({
        "number": state.verified_number,
        "codeRequested": state.code_requested,
        "consent": state.consent,
        "available": state.sms_available,
    })))
}

#[derive(Deserialize)]
struct PhoneNumberRequest {
    number: String,
}

async fn request_code_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<PhoneNumberRequest>, JsonRejection>,
) -> Handled {
    let Json(request) = payload.map_err(|_| bad_request("The number is required"))?;
    phone_code_key()?;
    // Spaces and the like are how people write numbers.
    let number: String = request
        .number
        .chars()
        .filter(|letter| !matches!(letter, ' ' | '-' | '(' | ')' | '.' | '/'))
        .collect();
    let answer = connected(database)?
        .request_phone_verification(account_id(&user)?, &number, &identity_keys()?.evidence)
        .await
        .map_err(failed)?;
    match answer {
        PhoneRequest::Queued => Ok((
            StatusCode::ACCEPTED,
            Json(serde_json::json!({"success": true, "data": {
                "validSeconds": platform_db::PHONE_CODE_SECONDS,
                "tries": platform_db::PHONE_CODE_TRIES,
            }})),
        )
            .into_response()),
        PhoneRequest::SmsOff => Err(sms_off()),
        PhoneRequest::NumberNotAccepted => Err(refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "phone_not_accepted",
            "We cannot send text messages to this number",
        )
        .into()),
        PhoneRequest::TooManyRequests => Err(refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_codes",
            "Too many codes were requested. Try again later",
        )
        .into()),
    }
}

#[derive(Deserialize)]
struct PhoneCodeRequest {
    code: String,
}

async fn verify_code_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<PhoneCodeRequest>, JsonRejection>,
) -> Handled {
    let Json(request) = payload.map_err(|_| bad_request("The code is required"))?;
    let key = phone_code_key()?;
    let checked = connected(database)?
        .verify_phone_code(
            account_id(&user)?,
            request.code.trim(),
            |event_id| platform_messages::phone_code(&key, event_id),
            &identity_keys()?.evidence,
        )
        .await
        .map_err(failed)?;
    match checked {
        PhoneCodeCheck::Verified => Ok(success(serde_json::json!({"verified": true}))),
        PhoneCodeCheck::Wrong => Err(refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "code_wrong",
            "The code is wrong",
        )
        .into()),
        PhoneCodeCheck::NoRequest => {
            Err(refusal(StatusCode::CONFLICT, "code_expired", "Request a new code").into())
        }
    }
}

async fn remove_phone_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    connected(database)?
        .remove_phone_number(account_id(&user)?, &identity_keys()?.evidence)
        .await
        .map_err(failed)?;
    Ok(success(serde_json::json!({"removed": true})))
}

#[derive(Deserialize)]
struct LanguageRequest {
    language: String,
}

/// `null` until one is saved: the site then saves the one it shows.
async fn saved_language_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let language = connected(database)?
        .account_language(account_id(&user)?)
        .await
        .map_err(failed)?;
    Ok(success(serde_json::json!({"language": language})))
}

/// The language of emails and SMS. The pages use a cookie of the site, which
/// follows this one on other devices.
async fn language_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<LanguageRequest>, JsonRejection>,
) -> Handled {
    let Json(request) = payload.map_err(|_| bad_request("The language is required"))?;
    let language = LANGUAGES
        .into_iter()
        .find(|offered| *offered == request.language)
        .ok_or_else(|| bad_request("This language is not offered"))?;
    connected(database)?
        .set_account_language(account_id(&user)?, language)
        .await
        .map_err(failed)?;
    Ok(success(serde_json::json!({"language": language})))
}
