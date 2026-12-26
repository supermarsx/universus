//! Sign-in through other sites (IDN-023 to IDN-030).
//!
//! The browser goes to the provider and comes back to the site, which hands the
//! answer to `callback`. A cookie ties all of it to one browser: the site keeps
//! its secret in a header in both directions. An account is found by the
//! provider's own number of the person, never by an address. Everything after
//! that is the same as signing in with a password: bans, second factor, limits.

use std::net::SocketAddr;

use adapter_provider_oidc::{Provider, ProviderError, SignInSecrets};
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, Path};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use platform_auth::{Claims, LiveSession, SIGN_IN_BROWSER_HEADER};
use platform_db::{
    password_is_usable, AccountRow, AuthAttemptScope, AuthRegistrationThrottlePolicy, Database,
    ProviderFlow, ProviderFlowAccount, ProviderFlowIntent, ProviderLinkOutcome, ProviderPerson,
    ProviderRegistration, ProviderUnlinkOutcome,
};
use serde::Deserialize;
use serde_json::json;

use super::auth::{
    admit, banned, client_block, confirm_second_factor, create_session_payload, identity_keys,
    provider_buttons, register, repository_error, session_repository_error, session_security,
    SessionOrigin, SignUp,
};
use crate::accounts::{AccountRepository, SessionSecurityConfig};
use crate::auth_guard::{refusal, require_recent_proof, AuthenticatedClaims};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::challenge::ChallengeAnswer;
use crate::providers::SignInProviders;
use crate::response::{
    bad_request, conflict, not_found, service_unavailable, success, unauthorized, Rejection,
};
use crate::terms::{is_local_path, TermsAnswer};

/// Sign-ins started from one address block.
const START_LIMIT: AuthRegistrationThrottlePolicy = AuthRegistrationThrottlePolicy {
    window_seconds: 900,
    attempt_limit: 30,
    block_seconds: 900,
};

#[derive(Deserialize)]
struct StartRequest {
    provider: String,
    /// A path on the site to go on to.
    #[serde(default)]
    next: Option<String>,
}

// The next two hold codes, so they do not derive `Debug`.

#[derive(Deserialize)]
struct CallbackRequest {
    provider: String,
    state: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    iss: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct CodeRequest {
    code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterRequest {
    username: String,
    email: String,
    #[serde(default)]
    universe_id: Option<i64>,
    #[serde(default)]
    invitation_token: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    device_label: Option<String>,
    #[serde(flatten)]
    terms: TermsAnswer,
    #[serde(default)]
    challenge: Option<ChallengeAnswer>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("POST", "/api/auth/oauth/start", ActorPolicy::Public),
    rule!("POST", "/api/auth/oauth/callback", ActorPolicy::Public),
    rule!("GET", "/api/auth/oauth/pending", ActorPolicy::Public),
    rule!("POST", "/api/auth/oauth/second-factor", ActorPolicy::Public),
    rule!("POST", "/api/auth/oauth/register", ActorPolicy::Public),
    rule!("POST", "/api/auth/oauth/link", ActorPolicy::Player),
    rule!("POST", "/api/auth/oauth/confirm", ActorPolicy::Player),
    rule!("GET", "/api/auth/oauth/links", ActorPolicy::Player),
    rule!(
        "DELETE",
        "/api/auth/oauth/links/:provider",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/auth/oauth/start", post(start_handler))
        .route("/api/auth/oauth/callback", post(callback_handler))
        .route("/api/auth/oauth/pending", get(pending_handler))
        .route("/api/auth/oauth/second-factor", post(second_factor_handler))
        .route("/api/auth/oauth/register", post(register_handler))
        .route("/api/auth/oauth/link", post(link_handler))
        .route("/api/auth/oauth/confirm", post(confirm_handler))
        .route("/api/auth/oauth/links", get(links_handler))
        .route("/api/auth/oauth/links/:provider", delete(unlink_handler))
}

fn finish(result: Result<Response, Rejection>) -> Response {
    result.unwrap_or_else(IntoResponse::into_response)
}

/// What every step of a sign-in needs.
struct SignIn<'a> {
    accounts: &'a AccountRepository,
    providers: &'a SignInProviders,
    security: SessionSecurityConfig,
    client: Option<String>,
    headers: &'a HeaderMap,
}

impl<'a> SignIn<'a> {
    fn new(
        accounts: &'a AccountRepository,
        providers: &'a SignInProviders,
        connect_info: Option<&ConnectInfo<SocketAddr>>,
        headers: &'a HeaderMap,
    ) -> Result<Self, Rejection> {
        Ok(Self {
            accounts,
            providers,
            security: session_security()?,
            client: client_block(connect_info),
            headers,
        })
    }

    fn directory(&self) -> Result<&Database, Rejection> {
        self.accounts
            .directory()
            .map_err(|error| session_repository_error(error).into())
    }

    fn provider(&self, id: &str) -> Result<&'a Provider, Rejection> {
        self.providers
            .get(id)
            .ok_or_else(|| not_found("This provider is not offered here").into())
    }

    /// The secret in this browser's cookie, as its digest.
    fn browser(&self) -> Result<(String, Vec<u8>), Rejection> {
        let secret = self
            .headers
            .get(SIGN_IN_BROWSER_HEADER)
            .and_then(|value| value.to_str().ok())
            .filter(|value| (32..=128).contains(&value.len()))
            .ok_or_else(sign_in_expired)?;
        let digest = self.security.digest_labelled("oauth-browser", secret);
        Ok((secret.to_string(), digest))
    }

    /// Nonce and verifier follow from state and cookie, so no table holds them.
    fn secrets(&self, state: &str, browser: &str) -> SignInSecrets {
        let derived = |label: &str| {
            URL_SAFE_NO_PAD
                .encode(
                    self.security
                        .digest_labelled(label, &format!("{state}:{browser}")),
                )
                .into()
        };
        SignInSecrets {
            state: state.to_string().into(),
            nonce: derived("oauth-nonce"),
            verifier: derived("oauth-verifier"),
        }
    }

    async fn start(
        &self,
        input: StartRequest,
        intent: ProviderFlowIntent,
    ) -> Result<Response, Rejection> {
        let provider = self.provider(&input.provider)?;
        let id = provider.config().id;
        admit(
            self.accounts,
            AuthAttemptScope::OauthIp,
            &self.security.digest_registration_ip(self.client.as_deref()),
            START_LIMIT,
        )
        .await?;
        let (state, browser) = (
            platform_auth::generate_secure_id(),
            platform_auth::generate_secure_id(),
        );
        let url = provider
            .authorization_url(
                &self.secrets(&state, &browser),
                &self.providers.return_address(id),
                matches!(intent, ProviderFlowIntent::Confirm(_)),
            )
            .await
            .map_err(|error| provider_failed(id, &error))?;
        self.directory()?
            .start_provider_flow(
                &self.security.digest_labelled("oauth-state", &state),
                &self.security.digest_labelled("oauth-browser", &browser),
                &ProviderFlow {
                    provider: id.to_string(),
                    intent,
                    return_path: input
                        .next
                        .filter(|path| is_local_path(path))
                        .unwrap_or_else(|| "/".to_string()),
                    person: None,
                },
            )
            .await
            .map_err(storage_failed)?;
        let mut response = success(json!({ "url": url }));
        let mut value = HeaderValue::from_str(&browser).map_err(|_| sign_in_expired())?;
        value.set_sensitive(true);
        response.headers_mut().insert(SIGN_IN_BROWSER_HEADER, value);
        Ok(response)
    }

    async fn callback(&self, input: CallbackRequest) -> Result<Response, Rejection> {
        let provider = self.provider(&input.provider)?;
        let id = provider.config().id;
        let (browser, browser_digest) = self.browser()?;
        if input.state.len() > 128 {
            return Err(sign_in_expired().into());
        }
        let directory = self.directory()?;
        let flow = directory
            .claim_provider_flow(
                &self.security.digest_labelled("oauth-state", &input.state),
                &browser_digest,
                id,
            )
            .await
            .map_err(storage_failed)?
            .ok_or_else(sign_in_expired)?;
        let person = async {
            if let Some(error) = &input.error {
                return Err(if error == "access_denied" {
                    refusal(
                        StatusCode::BAD_REQUEST,
                        "provider_declined",
                        "You did not finish signing in at the provider.",
                    )
                } else {
                    provider_failed(id, &ProviderError::Refused(known_error(error)))
                });
            }
            provider
                .identity(
                    input.code.as_deref().unwrap_or_default(),
                    input.iss.as_deref(),
                    &self.secrets(&input.state, &browser),
                    &self.providers.return_address(id),
                    matches!(flow.intent, ProviderFlowIntent::Confirm(_)),
                )
                .await
                .map_err(|error| provider_failed(id, &error))
        }
        .await;
        let person = match person {
            Ok(person) => ProviderPerson {
                issuer: person.issuer,
                subject: person.subject,
                email: person.email,
                email_verified: person.email_verified,
                suggested_name: person.name,
                groups: person.groups,
            },
            Err(refused) => {
                self.end(&browser_digest).await?;
                return Err(refused.into());
            }
        };
        self.go_on(&browser_digest, &flow, &person, None).await
    }

    /// The next step after the provider, or after a code: signed in, linked or
    /// confirmed, or what is still missing.
    async fn go_on(
        &self,
        browser: &[u8],
        flow: &ProviderFlow,
        person: &ProviderPerson,
        code: Option<&str>,
    ) -> Result<Response, Rejection> {
        let wait = |step: &'static str| async move {
            self.directory()?
                .identify_provider_flow(browser, person)
                .await
                .map_err(storage_failed)?;
            Ok(success(json!({ "step": step, "next": flow.return_path })))
        };
        let missing_code = |accounts: &AccountRepository, user_id: &str| {
            let (accounts, user_id) = (accounts.clone(), user_id.to_string());
            async move {
                if code.is_some() {
                    return Ok::<_, Rejection>(false);
                }
                accounts
                    .durable()
                    .map_err(session_repository_error)?
                    .second_factor_status(&user_id)
                    .await
                    .map(|status| status.enrolled)
                    .map_err(|error| session_repository_error(error).into())
            }
        };
        match &flow.intent {
            ProviderFlowIntent::SignIn => {
                let Some((accounts, user_id)) = self
                    .accounts
                    .for_provider_identity(&person.issuer, &person.subject)
                    .await
                    .map_err(session_repository_error)?
                else {
                    return wait("register").await;
                };
                let account = accounts
                    .find_by_id(&user_id)
                    .await
                    .map_err(repository_error)?
                    .ok_or_else(sign_in_expired)?;
                if missing_code(&accounts, &user_id).await? {
                    return wait("second_factor").await;
                }
                let second_factor =
                    confirm_second_factor(&accounts, &self.security, &user_id, code).await?;
                self.end_once(browser).await?;
                if account.is_banned {
                    return Err(banned(&accounts, &account.id).await.into());
                }
                self.sign_in(&accounts, &account, flow, person, second_factor)
                    .await
            }
            ProviderFlowIntent::Link(account) => {
                self.end_once(browser).await?;
                self.link(account, flow, person).await
            }
            ProviderFlowIntent::Confirm(account) => {
                let accounts = self.of_account(account).await?;
                let database = accounts.durable().map_err(session_repository_error)?;
                let user_id = account.user_id.to_string();
                let owner = database
                    .provider_identity_account(&person.issuer, &person.subject)
                    .await
                    .map_err(storage_failed)?;
                if owner.as_deref() != Some(user_id.as_str()) {
                    self.end(browser).await?;
                    return Err(refusal(
                        StatusCode::FORBIDDEN,
                        "provider_other_person",
                        "You signed in there as somebody else.",
                    )
                    .into());
                }
                if missing_code(&accounts, &user_id).await? {
                    return wait("second_factor").await;
                }
                let second_factor =
                    confirm_second_factor(&accounts, &self.security, &user_id, code).await?;
                self.end_once(browser).await?;
                let renewed = database
                    .renew_auth_session_proof(&user_id, &account.session_id, second_factor)
                    .await
                    .map_err(session_repository_error)?;
                if !renewed {
                    return Err(unauthorized("Unauthorized").into());
                }
                Ok(done(
                    json!({ "step": "confirmed", "next": flow.return_path }),
                ))
            }
        }
    }

    /// The person is known and has given their code. From here on nothing
    /// differs from a password login.
    async fn sign_in(
        &self,
        accounts: &AccountRepository,
        account: &AccountRow,
        flow: &ProviderFlow,
        person: &ProviderPerson,
        second_factor: bool,
    ) -> Result<Response, Rejection> {
        self.sync_roles(accounts, account, flow, person).await?;
        let mut origin = SessionOrigin::new(
            &self.security,
            self.client.as_deref(),
            self.headers,
            account,
        );
        origin.second_factor = second_factor;
        // Whoever holds only the provider account cannot change the password or
        // the second factor of an account that has a password.
        origin.needs_step_up = !second_factor && password_is_usable(&account.password_hash);
        origin.next = Some(flow.return_path.clone());
        let response = create_session_payload(accounts, account, &self.security, origin).await;
        if response.status().is_success() {
            accounts
                .durable()
                .map_err(session_repository_error)?
                .record_provider_sign_in(&person.issuer, &person.subject)
                .await
                .map_err(storage_failed)?;
        }
        Ok(without_cookie(response))
    }

    async fn sync_roles(
        &self,
        accounts: &AccountRepository,
        account: &AccountRow,
        flow: &ProviderFlow,
        person: &ProviderPerson,
    ) -> Result<(), Rejection> {
        let provider = self.provider(&flow.provider)?;
        let user_id = account
            .id
            .parse()
            .map_err(|_| service_unavailable("Account service is unavailable"))?;
        let durable = accounts.durable().map_err(session_repository_error)?;
        // What staff set on the admin site counts instead of the settings.
        let chosen = durable
            .chosen_provider_roles(provider.config().id)
            .await
            .map_err(|error| storage_failed(error.to_string()))?;
        let mut wanted: Vec<String> = chosen
            .as_ref()
            .unwrap_or(&provider.config().roles)
            .iter()
            .filter(|(group, _)| person.groups.contains(group))
            .map(|(_, role)| role.clone())
            .collect();
        wanted.sort();
        wanted.dedup();
        let roles = durable
            .sync_provider_roles(user_id, provider.config().id, &wanted)
            .await;
        match roles {
            Ok(roles) => {
                if !roles.unknown.is_empty() {
                    tracing::warn!(roles = ?roles.unknown, "the role map names unknown roles");
                }
                Ok(())
            }
            // On record; the account is restricted, for example, and may still
            // sign in as a player.
            Err(error) if error.status() < 500 => {
                tracing::warn!(code = error.code(), "no roles from the provider");
                Ok(())
            }
            Err(error) => Err(storage_failed(error.to_string()).into()),
        }
    }

    async fn of_account(
        &self,
        account: &ProviderFlowAccount,
    ) -> Result<AccountRepository, Rejection> {
        self.accounts
            .for_universe(account.universe_id)
            .await
            .map_err(session_repository_error)?
            .ok_or_else(|| unauthorized("Unauthorized").into())
    }

    async fn link(
        &self,
        account: &ProviderFlowAccount,
        flow: &ProviderFlow,
        person: &ProviderPerson,
    ) -> Result<Response, Rejection> {
        let keys = identity_keys()?;
        let accounts = self.of_account(account).await?;
        let claim = self.claim(person).await?;
        let outcome = async {
            let elsewhere = self
                .accounts
                .for_provider_identity(&person.issuer, &person.subject)
                .await?
                .is_some_and(|(found, user_id)| {
                    let same_shard = match (found.shard(), accounts.shard()) {
                        (Some(found), Some(own)) => found.shard_id() == own.shard_id(),
                        _ => false,
                    };
                    !same_shard || user_id != account.user_id.to_string()
                });
            if elsewhere {
                return Ok(ProviderLinkOutcome::OtherAccount);
            }
            accounts
                .durable()?
                .link_provider(account, &flow.provider, person, &keys.evidence)
                .await
        }
        .await;
        self.release(claim).await;
        match outcome.map_err(session_repository_error)? {
            ProviderLinkOutcome::Linked | ProviderLinkOutcome::Already => {
                Ok(done(json!({ "step": "linked", "next": flow.return_path })))
            }
            ProviderLinkOutcome::OtherAccount => Err(refusal(
                StatusCode::CONFLICT,
                "provider_linked_elsewhere",
                "This sign-in already belongs to another account.",
            )
            .into()),
            ProviderLinkOutcome::ProviderInUse => Err(refusal(
                StatusCode::CONFLICT,
                "provider_in_use",
                "Your account is linked to another person at this provider. Unlink it first.",
            )
            .into()),
        }
    }

    async fn register(&self, input: RegisterRequest) -> Result<Response, Rejection> {
        let (_, browser) = self.browser()?;
        let flow = self.waiting(&browser).await?;
        let (ProviderFlowIntent::SignIn, Some(person)) = (&flow.intent, &flow.person) else {
            return Err(sign_in_expired().into());
        };
        let keys = identity_keys()?;
        let claim = self.claim(person).await?;
        let known = self
            .accounts
            .for_provider_identity(&person.issuer, &person.subject)
            .await;
        let known = match known {
            Ok(known) => known.is_some(),
            Err(error) => {
                self.release(claim).await;
                return Err(session_repository_error(error).into());
            }
        };
        if known {
            self.release(claim).await;
            return Err(conflict("You already have an account. Sign in again.").into());
        }
        let result = register(
            self.accounts,
            self.providers,
            self.client.clone(),
            self.headers,
            SignUp {
                username: input.username,
                email: input.email,
                password: None,
                device_label: input.device_label,
                universe_id: input.universe_id,
                invitation_token: input.invitation_token,
                language: input.language,
                terms: input.terms,
                challenge: input.challenge,
                provider: Some(ProviderRegistration {
                    provider: flow.provider.clone(),
                    person: person.clone(),
                    evidence: keys.evidence,
                }),
            },
        )
        .await
        .map_err(IntoResponse::into_response);
        // After an outage the account may exist all the same. The claim then
        // ends by itself.
        if !matches!(&result, Err(response) if response.status().is_server_error()) {
            self.release(claim).await;
        }
        let (account, response) = result.map_err(|response| {
            if response.status() == StatusCode::CONFLICT && already_registered(&response) {
                refusal(
                    StatusCode::CONFLICT,
                    "account_exists",
                    "This name or address already has an account. If it is yours, sign in to it \
                     and link this provider under account security.",
                )
            } else {
                response
            }
        })?;
        self.end(&browser).await?;
        if let Some((accounts, _)) = self
            .accounts
            .for_provider_identity(&person.issuer, &person.subject)
            .await
            .map_err(session_repository_error)?
        {
            self.sync_roles(&accounts, &account, &flow, person).await?;
        }
        Ok(without_cookie(response))
    }

    async fn waiting(&self, browser: &[u8]) -> Result<ProviderFlow, Rejection> {
        self.directory()?
            .identified_provider_flow(browser)
            .await
            .map_err(storage_failed)?
            .ok_or_else(|| sign_in_expired().into())
    }

    async fn end(&self, browser: &[u8]) -> Result<bool, Rejection> {
        self.directory()?
            .end_provider_flow(browser)
            .await
            .map_err(|error| storage_failed(error).into())
    }

    /// Lets only one of several simultaneous requests finish the sign-in.
    async fn end_once(&self, browser: &[u8]) -> Result<(), Rejection> {
        if self.end(browser).await? {
            Ok(())
        } else {
            Err(sign_in_expired().into())
        }
    }

    /// Keeps other requests, on whatever shard, from tying the same identity to
    /// an account.
    async fn claim(&self, person: &ProviderPerson) -> Result<(Vec<u8>, String), Rejection> {
        let digest = self.security.digest_labelled(
            "oauth-identity",
            &format!("{}\n{}", person.issuer, person.subject),
        );
        let token = platform_auth::generate_secure_id();
        let claimed = self
            .directory()?
            .claim_provider_identity(&digest, &token)
            .await
            .map_err(storage_failed)?;
        if claimed {
            Ok((digest, token))
        } else {
            Err(refusal(
                StatusCode::CONFLICT,
                "sign_in_in_progress",
                "This sign-in is being used right now. Try again in a minute.",
            )
            .into())
        }
    }

    /// If this fails the claim ends by itself.
    async fn release(&self, (digest, token): (Vec<u8>, String)) {
        let released = match self.accounts.directory() {
            Ok(directory) => directory.release_provider_identity(&digest, &token).await,
            Err(error) => Err(format!("{error:?}")),
        };
        if let Err(error) = released {
            tracing::warn!(%error, "claim of a provider identity left to expire");
        }
    }
}

fn already_registered(response: &Response) -> bool {
    response.extensions().get::<AlreadyRegistered>().is_some()
}

/// Marks the answer of [`register`] for a name or address in use.
#[derive(Clone, Copy)]
pub(super) struct AlreadyRegistered;

fn sign_in_expired() -> Response {
    refusal(
        StatusCode::BAD_REQUEST,
        "sign_in_expired",
        "This sign-in has expired or was started in another browser. Start again.",
    )
}

/// The answer may come from anybody, so only the standard codes (RFC 6749 4.1.2.1,
/// OpenID Connect Core 3.1.2.6) reach the log.
fn known_error(error: &str) -> &'static str {
    [
        "invalid_request",
        "unauthorized_client",
        "unsupported_response_type",
        "invalid_scope",
        "server_error",
        "temporarily_unavailable",
        "interaction_required",
        "login_required",
        "consent_required",
    ]
    .into_iter()
    .find(|known| *known == error)
    .unwrap_or("error_returned")
}

fn provider_failed(provider: &str, error: &ProviderError) -> Response {
    tracing::warn!(provider, %error, "sign-in at a provider failed");
    match error {
        ProviderError::Unavailable(_) => refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider_unavailable",
            "This provider cannot be reached right now. Try again later or sign in with your \
             password.",
        ),
        ProviderError::Refused(_) => refusal(
            StatusCode::FORBIDDEN,
            "provider_refused",
            "The answer of the provider could not be accepted. Start again.",
        ),
    }
}

fn storage_failed(error: String) -> Response {
    tracing::error!(%error, "sign-in storage failed");
    service_unavailable("Account service is unavailable")
}

fn done(data: serde_json::Value) -> Response {
    without_cookie(success(data))
}

/// The sign-in is over, so the site removes its cookie.
fn without_cookie(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(SIGN_IN_BROWSER_HEADER, HeaderValue::from_static(""));
    response
}

async fn start_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<StartRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The provider is required");
    };
    finish(
        async {
            SignIn::new(&accounts, &providers, connect_info.as_ref(), &headers)?
                .start(input, ProviderFlowIntent::SignIn)
                .await
        }
        .await,
    )
}

async fn callback_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<CallbackRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return sign_in_expired();
    };
    finish(
        async {
            SignIn::new(&accounts, &providers, connect_info.as_ref(), &headers)?
                .callback(input)
                .await
        }
        .await,
    )
}

/// What the page for a new account can fill in. Only for the browser that
/// signed in at the provider.
async fn pending_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    headers: HeaderMap,
) -> Response {
    finish(
        async {
            let sign_in = SignIn::new(&accounts, &providers, None, &headers)?;
            let (_, browser) = sign_in.browser()?;
            let flow = sign_in.waiting(&browser).await?;
            let provider = sign_in.provider(&flow.provider)?;
            let person = flow.person.ok_or_else(sign_in_expired)?;
            Ok(success(json!({
                "provider": provider.config().id,
                "label": provider.config().label,
                "suggestedName": person.suggested_name.map(|name| user_name(&name)),
                "email": person.email,
                "emailVerified": person.email_verified,
                "next": flow.return_path,
            })))
        }
        .await,
    )
}

async fn second_factor_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<CodeRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The code is required");
    };
    finish(
        async {
            let sign_in = SignIn::new(&accounts, &providers, connect_info.as_ref(), &headers)?;
            let (_, browser) = sign_in.browser()?;
            let flow = sign_in.waiting(&browser).await?;
            let person = flow.person.as_ref().ok_or_else(sign_in_expired)?;
            sign_in
                .go_on(&browser, &flow, person, Some(&input.code))
                .await
        }
        .await,
    )
}

async fn register_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<RegisterRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid register payload");
    };
    finish(
        async {
            SignIn::new(&accounts, &providers, connect_info.as_ref(), &headers)?
                .register(input)
                .await
        }
        .await,
    )
}

fn flow_account(claims: &Claims) -> Result<ProviderFlowAccount, Rejection> {
    match (claims.universe_id, claims.sub.parse(), &claims.sid) {
        (Some(universe_id), Ok(user_id), Some(session_id)) => Ok(ProviderFlowAccount {
            universe_id,
            user_id,
            session_id: session_id.clone(),
        }),
        _ => Err(unauthorized("Unauthorized").into()),
    }
}

/// Adds a provider to the signed-in account, which has just proved itself.
async fn link_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<StartRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The provider is required");
    };
    finish(
        async {
            require_recent_proof(session.as_deref())?;
            SignIn::new(&accounts, &providers, connect_info.as_ref(), &headers)?
                .start(input, ProviderFlowIntent::Link(flow_account(&claims)?))
                .await
        }
        .await,
    )
}

/// Step-up for an account without a password: sign in at its provider again.
async fn confirm_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    payload: Result<Json<StartRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The provider is required");
    };
    finish(
        async {
            let account = accounts
                .find_by_id(&claims.sub)
                .await
                .map_err(repository_error)?
                .ok_or_else(|| unauthorized("Unauthorized"))?;
            if password_is_usable(&account.password_hash) {
                return Err(refusal(
                    StatusCode::CONFLICT,
                    "password_required",
                    "Confirm your password instead.",
                )
                .into());
            }
            SignIn::new(&accounts, &providers, connect_info.as_ref(), &headers)?
                .start(input, ProviderFlowIntent::Confirm(flow_account(&claims)?))
                .await
        }
        .await,
    )
}

async fn links_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
) -> Response {
    finish(
        async {
            let database = accounts.durable().map_err(session_repository_error)?;
            let account = accounts
                .find_by_id(&claims.sub)
                .await
                .map_err(repository_error)?
                .ok_or_else(|| unauthorized("Unauthorized"))?;
            let linked = database
                .linked_providers(flow_account(&claims)?.user_id)
                .await
                .map_err(session_repository_error)?;
            let linked: Vec<_> = linked
                .iter()
                .map(|link| {
                    let offered = providers.get(&link.provider);
                    json!({
                        "id": link.provider,
                        "label": offered.map_or(link.provider.as_str(), |p| &p.config().label),
                        "available": offered.is_some(),
                        "linkedAtUnix": link.linked_at_unix,
                        "lastUsedAtUnix": link.last_used_at_unix,
                    })
                })
                .collect();
            Ok(success(json!({
                "linked": linked,
                "offered": provider_buttons(&providers),
                "hasPassword": password_is_usable(&account.password_hash),
            })))
        }
        .await,
    )
}

async fn unlink_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(providers): Extension<SignInProviders>,
    AuthenticatedClaims(claims): AuthenticatedClaims,
    session: Option<Extension<LiveSession>>,
    Path(provider): Path<String>,
) -> Response {
    finish(
        async {
            let database = accounts.durable().map_err(session_repository_error)?;
            require_recent_proof(session.as_deref())?;
            let keys = identity_keys()?;
            let usable: Vec<String> = providers
                .all()
                .iter()
                .map(|provider| provider.config().id.to_string())
                .collect();
            let outcome = database
                .unlink_provider(&flow_account(&claims)?, &provider, &usable, &keys.evidence)
                .await
                .map_err(session_repository_error)?;
            match outcome {
                ProviderUnlinkOutcome::Unlinked => Ok(success(json!({ "unlinked": true }))),
                ProviderUnlinkOutcome::NotLinked => {
                    Err(not_found("This provider is not linked").into())
                }
                ProviderUnlinkOutcome::LastWay => Err(refusal(
                    StatusCode::CONFLICT,
                    "last_sign_in_method",
                    "This is your only way to sign in. Set a password or link another provider \
                     first.",
                )
                .into()),
            }
        }
        .await,
    )
}

/// A name from a provider, made to fit the rules for user names.
fn user_name(suggestion: &str) -> String {
    suggestion
        .chars()
        .map(|character| if character == ' ' { '_' } else { character })
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .take(32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggested_names_fit_the_rules() {
        assert_eq!(user_name("Nova Prime"), "Nova_Prime");
        assert_eq!(user_name("<b>Zoë</b>"), "bZob");
        assert_eq!(user_name(&"x".repeat(100)).len(), 32);
    }
}
