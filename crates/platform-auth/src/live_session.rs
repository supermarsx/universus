//! The one check every service uses to decide whether a token still stands for
//! a live session. A valid signature alone is never enough: the session may
//! have been ended by a logout, a ban, a password change or a role change.

use std::future::Future;

use serde::{Deserialize, Serialize};

use crate::{extract_bearer_token, validate_token, AuthConfig, AuthUser, Claims};

/// Browser cookie that carries the access token.
pub const ACCESS_COOKIE: &str = "universus_token";
/// Browser cookie that carries the refresh token. Only the site's own proxy
/// reads it; it is never forwarded with an ordinary request.
pub const REFRESH_COOKIE: &str = "universus_refresh";
/// Response headers in which the API gateway hands new tokens to its caller.
/// Response bodies never contain them.
pub const ACCESS_TOKEN_HEADER: &str = "x-universus-access-token";
pub const REFRESH_TOKEN_HEADER: &str = "x-universus-refresh-token";

/// Browser cookie that ties a sign-in at another site to this browser, and the
/// header in which the site's proxy hands it on, in both directions.
pub const SIGN_IN_COOKIE: &str = "universus_oauth";
pub const SIGN_IN_BROWSER_HEADER: &str = "x-universus-oauth-browser";

/// Which terms and which minimum age a person confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedTerms {
    pub version: String,
    pub minimum_age: i32,
}

/// What may be missing before an account can go on playing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountConditions {
    /// The address was not verified in time.
    pub verification_overdue: bool,
    /// Until when the address has to be verified. `None` once it is.
    #[serde(default)]
    pub verification_due_at_unix: Option<i64>,
    /// The newest acceptance, if there is one.
    pub accepted_terms: Option<AcceptedTerms>,
}

/// What the session store knows about a live session right now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSession {
    /// Current role, which replaces the one written in the token.
    pub role: String,
    /// The player restricted the use of their data: only privacy and sign-in
    /// functions may be used.
    pub restricted: bool,
    /// Seconds since the password was last confirmed in this session.
    pub proof_age_seconds: Option<i64>,
    /// A second factor was confirmed in this session.
    pub second_factor_verified: bool,
    /// The account has a confirmed second factor.
    pub second_factor_enrolled: bool,
    #[serde(default)]
    pub conditions: AccountConditions,
    /// Opened at the admin site. Such a session does not play.
    #[serde(default)]
    pub staff_site: bool,
    /// Linked character, with gameplay but no login identity of its own.
    #[serde(default)]
    pub seasonal: bool,
}

impl LiveSession {
    /// Check a requirement that only one route has, after the session itself
    /// was accepted.
    pub fn satisfies(&self, requirement: &SessionRequirement) -> Result<(), SessionRejection> {
        if self.restricted && !requirement.allow_restricted {
            return Err(SessionRejection::Restricted);
        }
        if requirement.second_factor && !self.second_factor_verified {
            return Err(SessionRejection::SecondFactorRequired);
        }
        if let Some(limit) = requirement.recent_proof_seconds {
            // A session of an account with a second factor proves itself with
            // both, so confirming the password alone cannot renew it.
            let recent = self
                .proof_age_seconds
                .is_some_and(|age| (0..=limit).contains(&age));
            if !recent || (self.second_factor_enrolled && !self.second_factor_verified) {
                return Err(SessionRejection::StepUpRequired);
            }
        }
        Ok(())
    }
}

/// What a caller demands beyond a live session. The default refuses restricted
/// accounts and asks for nothing more.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionRequirement {
    pub allow_restricted: bool,
    /// The session must have confirmed a second factor.
    pub second_factor: bool,
    /// The password must have been confirmed at most this long ago.
    pub recent_proof_seconds: Option<i64>,
}

impl SessionRequirement {
    /// Accepts restricted accounts; the caller limits what they can reach.
    pub const ANY_LIVE: Self = Self {
        allow_restricted: true,
        second_factor: false,
        recent_proof_seconds: None,
    };
    /// For the sensitive actions of players (IDN-022).
    pub const RECENT_PROOF: Self = Self {
        allow_restricted: true,
        second_factor: false,
        recent_proof_seconds: Some(600),
    };
}

/// Where live sessions are looked up.
pub trait SessionLookup: Sync {
    /// `Ok(None)` when the session is over or never existed. `Err` when that
    /// cannot be determined, which callers must treat as a refusal.
    fn live_session(
        &self,
        token: &str,
        claims: &Claims,
    ) -> impl Future<Output = Result<Option<LiveSession>, String>> + Send;

    /// Whether human tokens without a session id are accepted. They exist only
    /// for development and need [`AuthConfig::legacy_hmac_enabled`] as well,
    /// which production refuses.
    fn accepts_sessionless_tokens(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRejection {
    /// No token, a bad one, or a session that is over. Callers must not say which.
    Unauthenticated,
    Restricted,
    SecondFactorRequired,
    StepUpRequired,
    /// The session store did not answer. The text is for logs only.
    Unavailable(String),
}

/// How the cause begins when the gateway did not look, because the player has
/// made too many requests. The seconds to wait follow.
#[cfg(feature = "gateway-lookup")]
const TOO_MANY: &str = "too many requests, again in ";

impl SessionRejection {
    /// The seconds to wait, if the check was refused for too many requests. That
    /// is no outage.
    #[cfg(feature = "gateway-lookup")]
    pub fn retry_after(&self) -> Option<u64> {
        match self {
            Self::Unavailable(cause) => cause.strip_prefix(TOO_MANY)?.parse().ok(),
            _ => None,
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::Unauthenticated => 401,
            Self::Restricted | Self::SecondFactorRequired | Self::StepUpRequired => 403,
            Self::Unavailable(_) => 503,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Unauthenticated => "unauthorized",
            Self::Restricted => "account_restricted",
            Self::SecondFactorRequired => "second_factor_required",
            Self::StepUpRequired => "step_up_required",
            Self::Unavailable(_) => "session_check_unavailable",
        }
    }

    /// Text for the person behind the request. Never contains the cause of an
    /// outage.
    pub fn message(&self) -> &'static str {
        match self {
            Self::Unauthenticated => "Unauthorized",
            Self::Restricted => {
                "This account is restricted. Only privacy and sign-in settings are available."
            }
            Self::SecondFactorRequired => "A second factor is required.",
            Self::StepUpRequired => "Confirm your password to continue.",
            Self::Unavailable(_) => "Sign-in cannot be checked right now. Try again shortly.",
        }
    }
}

/// A caller whose token and session were both accepted.
#[derive(Debug, Clone, PartialEq)]
pub struct AuthenticatedSession {
    /// Claims of the token, with the role replaced by the current one.
    pub claims: Claims,
    /// `None` for service tokens and for development tokens without a session.
    pub session: Option<LiveSession>,
}

impl AuthenticatedSession {
    pub fn user(&self) -> AuthUser {
        AuthUser::from(&self.claims)
    }
}

/// Validate a token and confirm that its session is live.
///
/// Every service calls this for every request, and long-lived connections call
/// it again at intervals. Service tokens have no session; callers must still
/// check their scope.
pub async fn authenticate_session<S: SessionLookup>(
    config: &AuthConfig,
    sessions: &S,
    token: &str,
    requirement: SessionRequirement,
) -> Result<AuthenticatedSession, SessionRejection> {
    let mut claims =
        validate_token(config, token).map_err(|_| SessionRejection::Unauthenticated)?;
    let needs_person = requirement.second_factor || requirement.recent_proof_seconds.is_some();
    if claims.is_service_token() {
        return if needs_person {
            Err(SessionRejection::Unauthenticated)
        } else {
            Ok(AuthenticatedSession {
                claims,
                session: None,
            })
        };
    }
    if !claims.is_access_token() {
        return Err(SessionRejection::Unauthenticated);
    }
    if claims.sid.is_none() {
        return if config.legacy_hmac_enabled
            && sessions.accepts_sessionless_tokens()
            && !needs_person
        {
            Ok(AuthenticatedSession {
                claims,
                session: None,
            })
        } else {
            Err(SessionRejection::Unauthenticated)
        };
    }
    let session = sessions
        .live_session(token, &claims)
        .await
        .map_err(SessionRejection::Unavailable)?
        .ok_or(SessionRejection::Unauthenticated)?;
    session.satisfies(&requirement)?;
    claims.role = session.role.clone();
    Ok(AuthenticatedSession {
        claims,
        session: Some(session),
    })
}

/// The access token of a request: the `Authorization` header first, then the
/// browser cookie.
pub fn request_token<'a>(
    authorization: Option<&'a str>,
    cookies: Option<&'a str>,
) -> Option<&'a str> {
    authorization
        .and_then(extract_bearer_token)
        .or_else(|| cookie_value(cookies?, ACCESS_COOKIE))
}

pub fn cookie_value<'a>(cookies: &'a str, name: &str) -> Option<&'a str> {
    cookies.split(';').find_map(|cookie| {
        let (key, value) = cookie.trim().split_once('=')?;
        (key == name && !value.is_empty()).then_some(value)
    })
}

/// Asks the API gateway, for services that have no database connection.
#[cfg(feature = "gateway-lookup")]
#[derive(Debug, Clone)]
pub struct GatewaySessionLookup {
    client: reqwest::Client,
    url: String,
}

#[cfg(feature = "gateway-lookup")]
impl GatewaySessionLookup {
    pub fn new(client: reqwest::Client, gateway_url: &str) -> Self {
        Self {
            client,
            url: format!("{}/api/auth/session", gateway_url.trim_end_matches('/')),
        }
    }
}

#[cfg(feature = "gateway-lookup")]
impl SessionLookup for GatewaySessionLookup {
    async fn live_session(
        &self,
        token: &str,
        _claims: &Claims,
    ) -> Result<Option<LiveSession>, String> {
        #[derive(Deserialize)]
        struct Answer {
            data: LiveSession,
        }
        use platform_observability::http::{request_id, REQUEST_ID_HEADER};
        let mut request = self
            .client
            .get(&self.url)
            .bearer_auth(token)
            .timeout(std::time::Duration::from_secs(5));
        if let Some(id) = request_id() {
            request = request.header(REQUEST_ID_HEADER, id);
        }
        let response = request
            .send()
            .await
            .map_err(|error| error.without_url().to_string())?;
        match response.status().as_u16() {
            200 => response
                .json::<Answer>()
                .await
                .map(|answer| Some(answer.data))
                .map_err(|error| error.without_url().to_string()),
            401 => Ok(None),
            429 => {
                let wait = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|wait| wait.to_str().ok()?.parse::<u64>().ok())
                    .unwrap_or(5);
                Err(format!("{TOO_MANY}{wait}"))
            }
            status => Err(format!("session check answered {status}")),
        }
    }

    /// Whether such a token is worth anything is decided by the gateway, on the
    /// API calls the page makes.
    fn accepts_sessionless_tokens(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate_service_token, generate_session_token_with_email, generate_token};

    struct Sessions(Result<Option<LiveSession>, String>, bool);

    impl SessionLookup for Sessions {
        async fn live_session(
            &self,
            _token: &str,
            _claims: &Claims,
        ) -> Result<Option<LiveSession>, String> {
            self.0.clone()
        }
        fn accepts_sessionless_tokens(&self) -> bool {
            self.1
        }
    }

    fn live() -> LiveSession {
        LiveSession {
            role: "player".to_string(),
            restricted: false,
            proof_age_seconds: Some(30),
            second_factor_verified: false,
            second_factor_enrolled: false,
            conditions: AccountConditions::default(),
            seasonal: false,
            staff_site: false,
        }
    }

    fn token(config: &AuthConfig) -> String {
        generate_session_token_with_email(
            config,
            "7",
            "Commander",
            None,
            "admin",
            Some(1),
            &"s".repeat(43),
            0,
        )
        .unwrap()
    }

    async fn check(
        lookup: Result<Option<LiveSession>, String>,
        requirement: SessionRequirement,
    ) -> Result<AuthenticatedSession, SessionRejection> {
        let config = AuthConfig::default();
        authenticate_session(
            &config,
            &Sessions(lookup, false),
            &token(&config),
            requirement,
        )
        .await
    }

    #[tokio::test]
    async fn a_valid_signature_without_a_live_session_is_refused() {
        let plain = SessionRequirement::default();
        assert_eq!(
            check(Ok(None), plain).await,
            Err(SessionRejection::Unauthenticated)
        );
        let outage = check(Err("connection refused".to_string()), plain)
            .await
            .unwrap_err();
        assert_eq!(outage.status(), 503);
        assert!(!outage.message().contains("refused"));
    }

    #[tokio::test]
    async fn the_stored_role_replaces_the_one_in_the_token() {
        let accepted = check(Ok(Some(live())), SessionRequirement::default())
            .await
            .unwrap();
        assert_eq!(accepted.claims.role, "player");
        assert_eq!(accepted.user().role, "player");
    }

    #[tokio::test]
    async fn restricted_accounts_need_an_explicit_exception() {
        let restricted = LiveSession {
            restricted: true,
            ..live()
        };
        let refused = check(Ok(Some(restricted.clone())), SessionRequirement::default())
            .await
            .unwrap_err();
        assert_eq!(
            (refused.status(), refused.code()),
            (403, "account_restricted")
        );
        assert!(check(Ok(Some(restricted)), SessionRequirement::ANY_LIVE)
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn step_up_and_second_factor_requirements() {
        let recent = SessionRequirement::RECENT_PROOF;
        let factor = SessionRequirement {
            second_factor: true,
            ..SessionRequirement::default()
        };
        for (session, requirement, expected) in [
            (live(), recent, None),
            (
                LiveSession {
                    proof_age_seconds: Some(601),
                    ..live()
                },
                recent,
                Some(SessionRejection::StepUpRequired),
            ),
            (
                LiveSession {
                    proof_age_seconds: None,
                    ..live()
                },
                recent,
                Some(SessionRejection::StepUpRequired),
            ),
            (
                LiveSession {
                    second_factor_enrolled: true,
                    conditions: AccountConditions::default(),
                    ..live()
                },
                recent,
                Some(SessionRejection::StepUpRequired),
            ),
            (live(), factor, Some(SessionRejection::SecondFactorRequired)),
            (
                LiveSession {
                    second_factor_verified: true,
                    ..live()
                },
                factor,
                None,
            ),
        ] {
            assert_eq!(check(Ok(Some(session)), requirement).await.err(), expected);
        }
    }

    #[tokio::test]
    async fn sessionless_tokens_need_both_the_development_signer_and_the_store() {
        let development = AuthConfig::default();
        let sessionless = generate_token(&development, "7", "Dev", "player", Some(1)).unwrap();
        let any = SessionRequirement::default();
        for (accepts, expected) in [(true, true), (false, false)] {
            let store = Sessions(Ok(None), accepts);
            let result = authenticate_session(&development, &store, &sessionless, any).await;
            assert_eq!(result.is_ok(), expected);
        }
        let store = Sessions(Ok(None), true);
        let demanding = SessionRequirement::RECENT_PROOF;
        assert!(
            authenticate_session(&development, &store, &sessionless, demanding)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn service_tokens_have_no_session_and_cannot_stand_for_a_person() {
        let config = AuthConfig::default();
        let service =
            generate_service_token(&config, "worker", "universus", &["bot.process"], 60).unwrap();
        let store = Sessions(Ok(None), false);
        let accepted =
            authenticate_session(&config, &store, &service, SessionRequirement::default())
                .await
                .unwrap();
        assert!(accepted.claims.is_service_token() && accepted.session.is_none());
        assert_eq!(
            authenticate_session(&config, &store, &service, SessionRequirement::RECENT_PROOF).await,
            Err(SessionRejection::Unauthenticated)
        );
    }

    #[test]
    fn the_header_wins_over_the_cookie() {
        let cookies = Some("a=1; universus_token=cookie; universus_refresh=r");
        assert_eq!(
            request_token(Some("Bearer header"), cookies),
            Some("header")
        );
        assert_eq!(request_token(Some("Basic x"), cookies), Some("cookie"));
        assert_eq!(request_token(None, Some("universus_token=")), None);
        assert_eq!(request_token(None, None), None);
    }
}
