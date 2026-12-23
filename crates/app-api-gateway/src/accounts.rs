//! Account repository boundary for authentication routes.
//!
//! PostgreSQL is the durable backend whenever `DATABASE_URL` is configured.
//! The in-memory backend is intentionally limited to non-production local
//! development and deterministic tests.
//!
//! With several shards, a repository starts without one: it can only find the
//! shard of an address, a token or a universe. Everything about an account then
//! goes through the repository of that shard, and fails without it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adapter_provider_oidc::ProviderKind;
use game_universe::UniverseState;
use platform_auth::{
    development_environment, production_like_environment, runtime_environment, ActionTokenKey,
    Claims, LiveSession, SecretKeyring, SessionLookup,
};
use platform_db::{
    AccountCreateError, AccountCreateInput, AccountRow, AuthActionPurpose, AuthAttemptCount,
    AuthAttemptScope, AuthPrincipal, AuthRefreshRotateInput, AuthRegistrationThrottlePolicy,
    AuthSessionCreateInput, AuthSessionError, AuthSessionIssue, AuthSessionProof, AuthSessionView,
    AuthThrottlePolicy, AuthThrottleStatus, CommunicationEvidenceKey, Database, DirectoryError,
    RegistrationDetails, RegistrationUniverseError, ReservationError, Shard, ShardConnection,
    ShardRouter, SignInProvider, REGISTRATION_TIMEOUT,
};

/// How long a shard may take to look up a session.
pub(crate) const SESSION_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct AccountRepository {
    backend: AccountBackend,
}

#[derive(Clone)]
enum AccountBackend {
    Postgres(Sharded),
    Memory(Arc<Mutex<MemoryAccounts>>),
    Unavailable(String),
}

#[derive(Clone)]
struct Sharded {
    router: ShardRouter,
    /// Always set if there is only one.
    shard: Option<Arc<Shard>>,
    /// Told which shard is chosen, to watch whether it answers.
    chosen: Option<ChosenShard>,
}

pub type ChosenShard = Arc<OnceLock<Arc<Shard>>>;

/// The databases of the shards, from the environment.
struct ShardSettings {
    first: String,
    others: Vec<ShardConnection>,
    directory_url: Option<String>,
}

impl ShardSettings {
    fn from_environment() -> Result<Self, String> {
        Self::read(|name| std::env::var(name).ok())
    }

    fn read(variable: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let text = |name: &str| {
            variable(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let mut others = Vec::new();
        for entry in text("SHARD_DATABASES")
            .unwrap_or_default()
            .split(';')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            // Not quoted in the error: it holds a password.
            let (shard_id, database_url) = entry
                .split_once('=')
                .ok_or("SHARD_DATABASES must be a list like shard-2=postgres://...;shard-3=...")?;
            others.push(ShardConnection {
                shard_id: shard_id.trim().to_string(),
                database_url: database_url.trim().to_string(),
            });
        }
        let directory_url = text("DIRECTORY_DATABASE_URL");
        if !others.is_empty() {
            if text("SHARDS_EXPERIMENTAL").as_deref() != Some("true") {
                return Err(
                    "SHARD_DATABASES names further shards, but only this gateway supports them so \
                     far: background workers, the admin API and the realtime gateway serve the \
                     first shard only, so fleets on other shards never arrive and players there \
                     get no messages, mails or data exports. Remove SHARD_DATABASES, or set \
                     SHARDS_EXPERIMENTAL=true to try it without real players"
                        .to_string(),
                );
            }
            if directory_url.is_none() {
                return Err(
                    "DIRECTORY_DATABASE_URL is required with SHARD_DATABASES; it may be the same \
                     as DATABASE_URL"
                        .to_string(),
                );
            }
        }
        Ok(Self {
            first: text("SHARD_ID").unwrap_or_else(|| "shard-1".to_string()),
            others,
            directory_url,
        })
    }

    /// With one shard only the upkeep of the directory needs the key; without
    /// it that waits, and signing in says what is missing.
    fn router(self, first: Database) -> Result<ShardRouter, String> {
        let email_key = SessionSecurityConfig::from_environment()
            .map(|security| security.digest_labelled("directory", ""));
        if self.others.is_empty() && self.directory_url.is_none() {
            let maintained = email_key.is_ok();
            let router = ShardRouter::single(&self.first, first, email_key.unwrap_or_default());
            if maintained {
                router.spawn_maintenance();
            }
            return Ok(router);
        }
        let email_key = email_key?;
        let database_url = std::env::var("DATABASE_URL")
            .map_err(|_| "DATABASE_URL is required for the first shard".to_string())?;
        let mut shards = vec![ShardConnection {
            shard_id: self.first,
            database_url: database_url.trim().to_string(),
        }];
        shards.extend(self.others);
        let router = ShardRouter::connect(self.directory_url.as_deref(), &shards, email_key)?;
        router.spawn_maintenance();
        Ok(router)
    }
}

#[derive(Default)]
struct MemoryAccounts {
    next_id: u64,
    by_email: HashMap<String, AccountRow>,
    usernames: HashSet<String>,
    sessions: HashMap<String, MemorySession>,
    refresh_tokens: HashMap<Vec<u8>, MemoryRefreshToken>,
    throttles: HashMap<(String, Vec<u8>), MemoryThrottle>,
}

#[derive(Clone)]
struct MemorySession {
    session_id: String,
    family_id: String,
    user_id: String,
    device_label: Option<String>,
    created_at_unix: i64,
    last_used_at_unix: i64,
    expires_at_unix: i64,
    revoked_at_unix: Option<i64>,
    auth_epoch: i64,
    generation: i64,
    authenticated_at_unix: i64,
}

#[derive(Clone)]
struct MemoryRefreshToken {
    session_id: String,
    consumed: bool,
    revoked: bool,
}

#[derive(Clone, Copy)]
struct MemoryThrottle {
    window_started_at_unix: i64,
    failure_count: i32,
    blocked_until_unix: Option<i64>,
}

/// Bounded runtime policy for durable sessions and normalized login throttles.
#[derive(Clone)]
pub struct SessionSecurityConfig {
    pub refresh_expiry_seconds: i64,
    pub max_sessions_per_user: usize,
    pub throttle_policy: AuthThrottlePolicy,
    pub registration_throttle_policy: AuthRegistrationThrottlePolicy,
    digest_key: Vec<u8>,
}

impl std::fmt::Debug for SessionSecurityConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SessionSecurityConfig")
            .field("refresh_expiry_seconds", &self.refresh_expiry_seconds)
            .field("max_sessions_per_user", &self.max_sessions_per_user)
            .field("throttle_policy", &self.throttle_policy)
            .field(
                "registration_throttle_policy",
                &self.registration_throttle_policy,
            )
            .field("digest_key", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepositoryError {
    Duplicate,
    Unavailable(String),
    Storage(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationError {
    /// The universe takes no new players.
    Refused(RegistrationRefusal),
    Repository(RepositoryError),
}

/// The code is for pages and must stay as it is; the message is for the player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationRefusal {
    pub code: &'static str,
    pub message: String,
}

impl From<RegistrationUniverseError> for RegistrationError {
    fn from(error: RegistrationUniverseError) -> Self {
        let code = match &error {
            RegistrationUniverseError::Unknown => "universe_unknown",
            RegistrationUniverseError::Closed {
                state: UniverseState::Maintenance,
                ..
            } => "universe_maintenance",
            RegistrationUniverseError::Closed { .. } => "registration_closed",
            RegistrationUniverseError::NoneOpen => "no_universe_open",
            RegistrationUniverseError::Database(message) => {
                return RepositoryError::Storage(message.clone()).into()
            }
        };
        Self::Refused(RegistrationRefusal {
            code,
            message: error.to_string(),
        })
    }
}

impl From<RepositoryError> for RegistrationError {
    fn from(error: RepositoryError) -> Self {
        Self::Repository(error)
    }
}

impl SessionSecurityConfig {
    pub fn from_environment() -> Result<Self, String> {
        let jwt_expiry_seconds = bounded_env_i64(
            "JWT_EXPIRY_SECONDS",
            platform_auth::DEFAULT_ACCESS_EXPIRY_SECONDS,
            60,
            86_400,
        )?;
        let refresh_expiry_seconds = bounded_env_i64(
            "REFRESH_EXPIRY_SECONDS",
            platform_auth::DEFAULT_REFRESH_EXPIRY_SECONDS,
            300,
            7_776_000,
        )?;
        if refresh_expiry_seconds <= jwt_expiry_seconds {
            return Err(
                "REFRESH_EXPIRY_SECONDS must be between 300 and 7776000 and exceed JWT_EXPIRY_SECONDS"
                    .to_string(),
            );
        }
        let max_sessions_per_user = bounded_env_i64("MAX_SESSIONS_PER_USER", 5, 1, 100)? as usize;

        let environment = runtime_environment();
        let digest_key = std::env::var("AUTH_SESSION_DIGEST_KEY")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .map(String::into_bytes)
            .unwrap_or_else(|| {
                if development_environment(&environment) {
                    b"universus-local-session-digest-key-v1".to_vec()
                } else {
                    Vec::new()
                }
            });
        if digest_key.len() < 32 {
            return Err(
                "AUTH_SESSION_DIGEST_KEY must contain at least 32 bytes outside local development"
                    .to_string(),
            );
        }

        let throttle_policy = AuthThrottlePolicy {
            window_seconds: bounded_env_i64("AUTH_LOGIN_WINDOW_SECONDS", 900, 60, 86_400)?,
            account_failure_limit: bounded_env_i32(
                "AUTH_LOGIN_ACCOUNT_FAILURE_LIMIT",
                5,
                1,
                1_000,
            )?,
            ip_failure_limit: bounded_env_i32("AUTH_LOGIN_IP_FAILURE_LIMIT", 20, 1, 1_000)?,
            block_seconds: bounded_env_i64("AUTH_LOGIN_BLOCK_SECONDS", 900, 60, 86_400)?,
        };
        let registration_throttle_policy = AuthRegistrationThrottlePolicy {
            window_seconds: bounded_env_i64(
                "AUTH_REGISTRATION_IP_WINDOW_SECONDS",
                3_600,
                60,
                86_400,
            )?,
            attempt_limit: bounded_env_i32("AUTH_REGISTRATION_IP_ATTEMPT_LIMIT", 5, 1, 1_000)?,
            block_seconds: bounded_env_i64(
                "AUTH_REGISTRATION_IP_BLOCK_SECONDS",
                3_600,
                60,
                86_400,
            )?,
        };

        Ok(Self {
            refresh_expiry_seconds,
            max_sessions_per_user,
            throttle_policy,
            registration_throttle_policy,
            digest_key,
        })
    }

    pub fn digest_account(&self, normalized_email: &str) -> Vec<u8> {
        platform_auth::keyed_metadata_digest(&self.digest_key, normalized_email.as_bytes()).to_vec()
    }

    pub fn digest_ip(&self, ip: Option<&str>) -> Option<Vec<u8>> {
        ip.filter(|value| !value.trim().is_empty()).map(|value| {
            platform_auth::keyed_metadata_digest(&self.digest_key, value.trim().as_bytes()).to_vec()
        })
    }

    pub fn digest_user_agent(&self, user_agent: Option<&str>) -> Option<Vec<u8>> {
        user_agent
            .filter(|value| !value.trim().is_empty())
            .map(|value| {
                platform_auth::keyed_metadata_digest(&self.digest_key, value.trim().as_bytes())
                    .to_vec()
            })
    }

    pub fn digest_registration_ip(&self, ip: Option<&str>) -> Vec<u8> {
        let normalized = ip
            .filter(|value| !value.trim().is_empty())
            .map(str::trim)
            .unwrap_or("unavailable-peer");
        platform_auth::keyed_metadata_digest(&self.digest_key, normalized.as_bytes()).to_vec()
    }

    /// Key of the limits on second factor codes and password confirmations.
    pub fn digest_account_id(&self, account_id: &str) -> Vec<u8> {
        self.digest_labelled("account-id", account_id)
    }

    pub fn digest_recovery_code(&self, account_id: &str, normalized_code: &str) -> Vec<u8> {
        self.digest_labelled("recovery-code", &format!("{account_id}:{normalized_code}"))
    }

    pub(crate) fn digest_labelled(&self, label: &str, value: &str) -> Vec<u8> {
        platform_auth::keyed_metadata_digest(
            &self.digest_key,
            format!("{label}:{value}").as_bytes(),
        )
        .to_vec()
    }
}

/// Keys for emailed links, stored second factor secrets and outbox evidence.
/// Debug output of all three is redacted.
#[derive(Debug, Clone)]
pub struct IdentityKeys {
    pub action_tokens: ActionTokenKey,
    pub second_factors: SecretKeyring,
    pub evidence: CommunicationEvidenceKey,
}

impl IdentityKeys {
    /// Outside local development every key must be configured.
    pub fn from_environment() -> Result<Self, String> {
        let development = development_environment(&runtime_environment());
        let read = |name: &str, local: &str| -> Result<String, String> {
            match std::env::var(name) {
                Ok(value) if !value.trim().is_empty() => Ok(value),
                _ if development => Ok(local.to_string()),
                _ => Err(format!("{name} is required outside local development")),
            }
        };
        let action_tokens = read(
            platform_auth::ACTION_TOKEN_KEY_ENV,
            "universus-local-action-token-key-v1",
        )?;
        let second_factors = read(
            "AUTH_SECOND_FACTOR_KEYS",
            "local:dW5pdmVyc3VzLWxvY2FsLXNlY29uZC1mYWN0b3ItMDE=",
        )?;
        let evidence = read(
            "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
            "dW5pdmVyc3VzLWxvY2FsLWV2aWRlbmNlLWtleS12MDE=",
        )?;
        Ok(Self {
            action_tokens: ActionTokenKey::new(action_tokens.into_bytes())?,
            second_factors: SecretKeyring::parse(&second_factors)
                .map_err(|error| format!("AUTH_SECOND_FACTOR_KEYS: {error}"))?,
            evidence: CommunicationEvidenceKey::from_base64(&evidence)
                .map_err(|error| format!("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64: {error}"))?,
        })
    }
}

impl AccountRepository {
    pub fn from_environment(database: Option<Database>) -> Self {
        match database {
            Some(database) => {
                match ShardSettings::from_environment().and_then(|settings| settings.router(database))
                {
                    Ok(router) => Self::sharded(router),
                    Err(error) => {
                        tracing::error!(%error, "invalid shard configuration");
                        Self::unavailable(error)
                    }
                }
            }
            None if development_environment(&runtime_environment()) => Self::in_memory(),
            None if production_like_environment(&runtime_environment()) => Self {
                backend: AccountBackend::Unavailable(
                    "DATABASE_URL is required for account persistence in production-like environments"
                        .to_string(),
                ),
            },
            None => Self {
                backend: AccountBackend::Unavailable(
                    "DATABASE_URL is required outside explicit development/test environments"
                        .to_string(),
                ),
            },
        }
    }

    pub fn sharded(router: ShardRouter) -> Self {
        Self {
            backend: AccountBackend::Postgres(Sharded {
                shard: router.only_shard().cloned(),
                router,
                chosen: None,
            }),
        }
    }

    /// The shards, if there are several.
    pub fn several_shards(&self) -> Option<&ShardRouter> {
        match &self.backend {
            AccountBackend::Postgres(sharded) if sharded.router.only_shard().is_none() => {
                Some(&sharded.router)
            }
            _ => None,
        }
    }

    /// The shard this repository works on, once it is known.
    pub fn shard(&self) -> Option<&Arc<Shard>> {
        match &self.backend {
            AccountBackend::Postgres(sharded) => sharded.shard.as_ref(),
            _ => None,
        }
    }

    /// Whether this is the shard that the realtime gateway and the workers serve.
    pub fn is_first_shard(&self) -> bool {
        match &self.backend {
            AccountBackend::Postgres(sharded) => sharded
                .shard
                .as_ref()
                .is_some_and(|shard| sharded.router.is_first(shard)),
            _ => true,
        }
    }

    /// Tells `chosen` which shard this repository, or one made from it, is for.
    pub fn watched_by(&self, chosen: ChosenShard) -> Self {
        let mut watched = self.clone();
        if let AccountBackend::Postgres(sharded) = &mut watched.backend {
            sharded.chosen = Some(chosen);
        }
        watched
    }

    pub fn on_shard(&self, shard: Arc<Shard>) -> Self {
        let mut scoped = self.clone();
        if let AccountBackend::Postgres(sharded) = &mut scoped.backend {
            if let Some(chosen) = &sharded.chosen {
                let _ = chosen.set(shard.clone());
            }
            sharded.shard = Some(shard);
        }
        scoped
    }

    /// The repository of the shard a universe is on. `None` if there is no such
    /// universe. The id must come from a verified token, except for data that
    /// everybody may see.
    pub async fn for_universe(&self, universe_id: i64) -> Result<Option<Self>, AuthSessionError> {
        let Some(router) = self.several_shards() else {
            return Ok(Some(self.clone()));
        };
        Ok(router
            .shard_of_universe(universe_id)
            .await
            .map_err(directory_error)?
            .map(|shard| self.on_shard(shard)))
    }

    /// The repository to look for an address in, whether or not it is known.
    pub async fn for_email(&self, email: &str) -> Result<Self, AuthSessionError> {
        let Some(router) = self.several_shards() else {
            return Ok(self.clone());
        };
        router
            .shard_of_email(email)
            .await
            .map(|shard| self.on_shard(shard))
            .map_err(directory_error)
    }

    /// The repository that issued a refresh token.
    pub async fn for_refresh_token(&self, digest: &[u8]) -> Result<Self, AuthSessionError> {
        let digest = digest.to_vec();
        self.for_secret(move |database| {
            let digest = digest.clone();
            async move {
                database
                    .auth_refresh_token_exists(&digest)
                    .await
                    .map_err(|error| format!("{error:?}"))
            }
        })
        .await
    }

    /// The repository that sent an emailed link.
    pub async fn for_link(
        &self,
        purpose: AuthActionPurpose,
        digest: &[u8],
    ) -> Result<Self, AuthSessionError> {
        let digest = digest.to_vec();
        self.for_secret(move |database| {
            let digest = digest.clone();
            async move {
                database
                    .auth_action_token_subject(purpose, &digest)
                    .await
                    .map(|subject| subject.is_some())
                    .map_err(|error| format!("{error:?}"))
            }
        })
        .await
    }

    /// If every shard says it does not know the secret, any of them can refuse it.
    async fn for_secret<F, Fut>(&self, knows: F) -> Result<Self, AuthSessionError>
    where
        F: Fn(Database) -> Fut,
        Fut: std::future::Future<Output = Result<bool, String>> + Send + 'static,
    {
        let Some(router) = self.several_shards() else {
            return Ok(self.clone());
        };
        let shard = router.shard_that(knows).await.map_err(directory_error)?;
        Ok(self.on_shard(shard.unwrap_or_else(|| router.first_shard().clone())))
    }

    pub fn in_memory() -> Self {
        Self {
            backend: AccountBackend::Memory(Arc::new(Mutex::new(MemoryAccounts {
                next_id: 1,
                ..MemoryAccounts::default()
            }))),
        }
    }

    /// Construct an explicitly unavailable repository for readiness checks and
    /// deterministic failure-path tests.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            backend: AccountBackend::Unavailable(reason.into()),
        }
    }

    /// The database behind durable accounts. Password, email and second factor
    /// changes exist only there; callers answer 503 without it.
    pub fn durable(&self) -> Result<&Database, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(sharded) => sharded
                .shard
                .as_ref()
                .map(|shard| shard.database())
                .ok_or_else(|| {
                    AuthSessionError::Database("the shard of the account is not known".to_string())
                }),
            AccountBackend::Memory(_) => Err(AuthSessionError::Database(
                "this function needs PostgreSQL".to_string(),
            )),
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    /// The database that all shards share. Sign-ins under way at a provider and
    /// used challenges are there.
    pub fn directory(&self) -> Result<&Database, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(sharded) => Ok(sharded.router.directory()),
            _ => self.durable(),
        }
    }

    /// The account an identity of a provider signs in to, with its repository.
    pub async fn for_provider_identity(
        &self,
        issuer: &str,
        subject: &str,
    ) -> Result<Option<(Self, String)>, AuthSessionError> {
        let person = (issuer.to_string(), subject.to_string());
        let on_shard = self
            .for_secret(move |database| {
                let (issuer, subject) = person.clone();
                async move {
                    database
                        .provider_identity_account(&issuer, &subject)
                        .await
                        .map(|account| account.is_some())
                }
            })
            .await?;
        let account = on_shard
            .durable()?
            .provider_identity_account(issuer, subject)
            .await
            .map_err(AuthSessionError::Database)?;
        Ok(account.map(|account| (on_shard, account)))
    }

    pub async fn use_challenge(
        &self,
        digest: &[u8],
        keep_seconds: i64,
    ) -> Result<bool, AuthSessionError> {
        self.directory()?.use_challenge(digest, keep_seconds).await
    }

    /// How far attempts have come. The in-memory repository does not say.
    pub async fn auth_attempt_count(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
        window_seconds: i64,
    ) -> Result<AuthAttemptCount, AuthSessionError> {
        if !self.is_durable() {
            return Ok(AuthAttemptCount::default());
        }
        self.attempts_database(scope)?
            .auth_attempt_count(scope, digest, window_seconds)
            .await
    }

    /// Limits per client address or email address hold for all shards together.
    /// Limits per account number must not: every shard has its own number 5.
    fn attempts_database(&self, scope: AuthAttemptScope) -> Result<&Database, AuthSessionError> {
        match (&self.backend, scope) {
            (
                AccountBackend::Postgres(sharded),
                AuthAttemptScope::Account
                | AuthAttemptScope::RegistrationIp
                | AuthAttemptScope::RecoveryIp
                | AuthAttemptScope::RecoveryAccount
                | AuthAttemptScope::Ip
                | AuthAttemptScope::OauthIp,
            ) => Ok(sharded.router.directory()),
            _ => self.durable(),
        }
    }

    /// Before signing in, login failures are counted for all shards together.
    /// Signed-in callers count under a key made from their account number.
    fn login_attempts_database(&self) -> Result<&Database, AuthSessionError> {
        if self.several_shards().is_some() && self.shard().is_some() {
            return self.durable();
        }
        self.attempts_database(AuthAttemptScope::Account)
    }

    fn storage(&self) -> Result<&Database, RepositoryError> {
        self.durable()
            .map_err(|error| RepositoryError::Storage(format!("{error:?}")))
    }

    pub async fn create(&self, input: AccountCreateInput) -> Result<AccountRow, RepositoryError> {
        match self.register(input, None).await {
            Ok((_, account)) => Ok(account),
            Err(RegistrationError::Refused(refusal)) => {
                Err(RepositoryError::Unavailable(refusal.message))
            }
            Err(RegistrationError::Repository(error)) => Err(error),
        }
    }

    /// Creates an account in the given or the first open universe. Returns it
    /// with the repository of its shard.
    pub async fn register(
        &self,
        input: AccountCreateInput,
        universe_id: Option<i64>,
    ) -> Result<(Self, AccountRow), RegistrationError> {
        self.register_with(input, universe_id, RegistrationDetails::default())
            .await
    }

    /// [`Self::register`] with what the person confirmed and the provider they
    /// came from.
    pub async fn register_with(
        &self,
        input: AccountCreateInput,
        universe_id: Option<i64>,
        details: RegistrationDetails,
    ) -> Result<(Self, AccountRow), RegistrationError> {
        let Some(router) = self.several_shards() else {
            return self
                .create_here(input, universe_id, &details)
                .await
                .map(|account| (self.clone(), account));
        };
        let (shard, universe_id) = match universe_id {
            Some(universe_id) => router
                .shard_of_universe(universe_id)
                .await
                .map_err(|error| RepositoryError::Unavailable(error.to_string()))?
                .map(|shard| (shard, universe_id))
                .ok_or(RegistrationUniverseError::Unknown)?,
            None => first_open_universe(router)
                .await?
                .ok_or(RegistrationUniverseError::NoneOpen)?,
        };
        let accounts = self.on_shard(shard);
        let router = router.clone();
        // Goes on if the client hangs up, so that the name is not left reserved.
        tokio::spawn(async move {
            let reservation = router
                .reserve_account(&input.username, &input.email, universe_id)
                .await
                .map_err(|error| match error {
                    ReservationError::Taken => RepositoryError::Duplicate,
                    ReservationError::Unavailable(error) => RepositoryError::Unavailable(error),
                })?;
            let created = tokio::time::timeout(
                REGISTRATION_TIMEOUT,
                accounts.create_here(input, Some(universe_id), &details),
            )
            .await
            .unwrap_or_else(|_| Err(RepositoryError::Storage("shard too slow".to_string()).into()));
            let settled = match &created {
                Ok(account) => match account.id.parse() {
                    Ok(user_id) => router.confirm_account(&reservation, user_id).await,
                    Err(_) => return Err(RepositoryError::Storage("invalid id".to_string()).into()),
                },
                Err(
                    RegistrationError::Refused(_)
                    | RegistrationError::Repository(RepositoryError::Duplicate),
                ) => router.release_account(&reservation).await,
                // The account may exist. Maintenance finds out.
                Err(_) => Ok(()),
            };
            if let Err(error) = settled {
                tracing::warn!(%error, "reservation left for maintenance to settle");
            }
            created.map(|account| (accounts, account))
        })
        .await
        .map_err(|error| RepositoryError::Storage(error.to_string()))?
    }

    async fn create_here(
        &self,
        input: AccountCreateInput,
        universe_id: Option<i64>,
        details: &RegistrationDetails,
    ) -> Result<AccountRow, RegistrationError> {
        match &self.backend {
            AccountBackend::Postgres(_) => {
                let database = self.storage()?;
                if database
                    .account_email_is_reserved(&input.email)
                    .await
                    .map_err(|error| RepositoryError::Storage(format!("{error:?}")))?
                {
                    return Err(RepositoryError::Duplicate.into());
                }
                database
                    .register_account_with(input, universe_id, details)
                    .await
                    .map_err(|error| match error {
                        AccountCreateError::Duplicate => RepositoryError::Duplicate.into(),
                        AccountCreateError::RegistrationRefused(error) => error.into(),
                        AccountCreateError::UniverseFull => {
                            RegistrationError::Refused(RegistrationRefusal {
                                code: "universe_full",
                                message: "This universe is full, choose another one".to_string(),
                            })
                        }
                        AccountCreateError::Database(message) => {
                            RepositoryError::Storage(message).into()
                        }
                    })
            }
            AccountBackend::Memory(_) if details.provider.is_some() => Err(
                RepositoryError::Unavailable("this function needs PostgreSQL".to_string()).into(),
            ),
            AccountBackend::Memory(memory) => {
                let input = input.normalized();
                let normalized_username = input.username.to_ascii_lowercase();
                let mut state = memory
                    .lock()
                    .map_err(|_| RepositoryError::Storage("account store poisoned".to_string()))?;
                if state.by_email.contains_key(&input.email)
                    || state.usernames.contains(&normalized_username)
                {
                    return Err(RepositoryError::Duplicate.into());
                }

                let account = AccountRow {
                    id: format!("dev-{}", state.next_id),
                    username: input.username,
                    email: input.email.clone(),
                    password_hash: input.password_hash,
                    role: "player".to_string(),
                    universe_id: Some(1),
                    is_banned: false,
                };
                state.next_id = state.next_id.saturating_add(1);
                state.usernames.insert(normalized_username);
                state.by_email.insert(input.email, account.clone());
                Ok(account)
            }
            AccountBackend::Unavailable(message) => {
                Err(RepositoryError::Unavailable(message.clone()).into())
            }
        }
    }

    pub async fn find_by_email(
        &self,
        normalized_email: &str,
    ) -> Result<Option<AccountRow>, RepositoryError> {
        match &self.backend {
            AccountBackend::Postgres(_) => self
                .storage()?
                .account_by_normalized_email(normalized_email)
                .await
                .map_err(RepositoryError::Storage),
            AccountBackend::Memory(memory) => memory
                .lock()
                .map_err(|_| RepositoryError::Storage("account store poisoned".to_string()))
                .map(|state| state.by_email.get(normalized_email).cloned()),
            AccountBackend::Unavailable(message) => {
                Err(RepositoryError::Unavailable(message.clone()))
            }
        }
    }

    pub async fn find_by_id(
        &self,
        account_id: &str,
    ) -> Result<Option<AccountRow>, RepositoryError> {
        match &self.backend {
            AccountBackend::Postgres(_) => self
                .storage()?
                .account_by_id(account_id)
                .await
                .map_err(RepositoryError::Storage),
            AccountBackend::Memory(memory) => memory
                .lock()
                .map_err(|_| RepositoryError::Storage("account store poisoned".to_string()))
                .map(|state| {
                    state
                        .by_email
                        .values()
                        .find(|account| account.id == account_id)
                        .cloned()
                }),
            AccountBackend::Unavailable(message) => {
                Err(RepositoryError::Unavailable(message.clone()))
            }
        }
    }

    pub async fn record_login(&self, account_id: &str) -> Result<(), RepositoryError> {
        match &self.backend {
            AccountBackend::Postgres(_) => self
                .storage()?
                .update_account_last_login(account_id)
                .await
                .map_err(RepositoryError::Storage),
            AccountBackend::Memory(_) => Ok(()),
            AccountBackend::Unavailable(message) => {
                Err(RepositoryError::Unavailable(message.clone()))
            }
        }
    }

    pub async fn create_auth_session(
        &self,
        input: AuthSessionCreateInput,
    ) -> Result<AuthSessionIssue, AuthSessionError> {
        self.create_auth_session_with_proof(input, AuthSessionProof::default())
            .await
    }

    pub async fn create_auth_session_with_proof(
        &self,
        input: AuthSessionCreateInput,
        proof: AuthSessionProof,
    ) -> Result<AuthSessionIssue, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(sharded) => {
                let digest = input.account_throttle_digest.clone();
                let issue = self
                    .durable()?
                    .create_auth_session_with_proof(input, proof)
                    .await?;
                // One shard with an embedded directory did this just now.
                if !(sharded.router.directory_is_embedded() && self.is_first_shard()) {
                    if let Err(error) = self
                        .clear_auth_attempts(AuthAttemptScope::Account, &digest)
                        .await
                    {
                        tracing::warn!(?error, "login failures could not be cleared");
                    }
                }
                Ok(issue)
            }
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                memory_create_session(&mut state, input)
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn rotate_auth_refresh_token(
        &self,
        input: AuthRefreshRotateInput,
    ) -> Result<AuthSessionIssue, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(_) => self.durable()?.rotate_auth_refresh_token(input).await,
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                memory_rotate_refresh(&mut state, input)
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn live_auth_session(
        &self,
        account_id: &str,
        session_id: &str,
        auth_epoch: i64,
        universe_id: Option<i64>,
    ) -> Result<Option<LiveSession>, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(_) => {
                let database = self.durable()?;
                database
                    .live_auth_session(account_id, session_id, auth_epoch, universe_id)
                    .await
            }
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                let now = unix_timestamp();
                let Some(role) = state
                    .by_email
                    .values()
                    .find(|account| account.id == account_id)
                    .filter(|account| !account.is_banned && account.universe_id == universe_id)
                    .map(|account| account.role.clone())
                else {
                    return Ok(None);
                };
                let Some(session) = state.sessions.get_mut(session_id).filter(|session| {
                    session.user_id == account_id
                        && session.auth_epoch == auth_epoch
                        && session.revoked_at_unix.is_none()
                        && session.expires_at_unix > now
                }) else {
                    return Ok(None);
                };
                if session.last_used_at_unix <= now.saturating_sub(60) {
                    session.last_used_at_unix = now;
                }
                Ok(Some(LiveSession {
                    role,
                    restricted: false,
                    proof_age_seconds: Some(now.saturating_sub(session.authenticated_at_unix)),
                    second_factor_verified: false,
                    second_factor_enrolled: false,
                    conditions: Default::default(),
                    staff_site: false,
                }))
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    /// Counts an attempt before it is made; see
    /// [`Database::admit_auth_attempt`].
    pub async fn admit_auth_attempt(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
        policy: AuthRegistrationThrottlePolicy,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        self.attempts_database(scope)?
            .admit_auth_attempt(scope, digest, policy)
            .await
    }

    /// Takes back an attempt counted by [`Self::admit_auth_attempt`] that this
    /// service was too busy to make.
    pub async fn refund_auth_attempt(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
    ) -> Result<(), AuthSessionError> {
        self.attempts_database(scope)?
            .refund_auth_attempt(scope, digest)
            .await
    }

    pub async fn clear_auth_attempts(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
    ) -> Result<(), AuthSessionError> {
        self.attempts_database(scope)?
            .clear_auth_attempts(scope, digest)
            .await
    }

    pub async fn list_auth_sessions(
        &self,
        account_id: &str,
    ) -> Result<Vec<AuthSessionView>, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(_) => self.durable()?.list_auth_sessions(account_id).await,
            AccountBackend::Memory(memory) => {
                let state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                let mut sessions: Vec<_> = state
                    .sessions
                    .values()
                    .filter(|session| session.user_id == account_id)
                    .map(|session| AuthSessionView {
                        staff_site: false,
                        session_id: session.session_id.clone(),
                        device_label: session.device_label.clone(),
                        client_network: None,
                        created_at_unix: session.created_at_unix,
                        last_used_at_unix: session.last_used_at_unix,
                        expires_at_unix: session.expires_at_unix,
                        revoked_at_unix: session.revoked_at_unix,
                    })
                    .collect();
                sessions.sort_by(|left, right| {
                    right
                        .created_at_unix
                        .cmp(&left.created_at_unix)
                        .then_with(|| right.session_id.cmp(&left.session_id))
                });
                sessions.truncate(100);
                Ok(sessions)
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn revoke_auth_session(
        &self,
        account_id: &str,
        session_id: &str,
    ) -> Result<bool, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(_) => {
                let database = self.durable()?;
                database.revoke_auth_session(account_id, session_id).await
            }
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                Ok(memory_revoke_session(
                    &mut state,
                    account_id,
                    session_id,
                    unix_timestamp(),
                ))
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn revoke_all_auth_sessions(
        &self,
        account_id: &str,
    ) -> Result<u64, AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(_) => {
                let database = self.durable()?;
                database.revoke_all_auth_sessions(account_id).await
            }
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                let session_ids: Vec<_> = state
                    .sessions
                    .values()
                    .filter(|session| {
                        session.user_id == account_id && session.revoked_at_unix.is_none()
                    })
                    .map(|session| session.session_id.clone())
                    .collect();
                let now = unix_timestamp();
                for session_id in &session_ids {
                    memory_revoke_session(&mut state, account_id, session_id, now);
                }
                Ok(session_ids.len() as u64)
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn auth_login_throttle_status(
        &self,
        account_digest: &[u8],
        ip_digest: Option<&[u8]>,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        if account_digest.len() != 32 || ip_digest.is_some_and(|digest| digest.len() != 32) {
            return Err(AuthSessionError::InvalidInput);
        }
        match &self.backend {
            AccountBackend::Postgres(_) => {
                let database = self.login_attempts_database()?;
                database
                    .auth_login_throttle_status(account_digest, ip_digest)
                    .await
            }
            AccountBackend::Memory(memory) => {
                let state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                Ok(memory_throttle_status(&state, account_digest, ip_digest))
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn record_auth_login_failure(
        &self,
        account_digest: &[u8],
        ip_digest: Option<&[u8]>,
        policy: AuthThrottlePolicy,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        if account_digest.len() != 32
            || ip_digest.is_some_and(|digest| digest.len() != 32)
            || !(60..=86_400).contains(&policy.window_seconds)
            || !(1..=1_000).contains(&policy.account_failure_limit)
            || !(1..=1_000).contains(&policy.ip_failure_limit)
            || !(60..=86_400).contains(&policy.block_seconds)
        {
            return Err(AuthSessionError::InvalidInput);
        }
        match &self.backend {
            AccountBackend::Postgres(_) => {
                let database = self.login_attempts_database()?;
                database
                    .record_auth_login_failure(account_digest, ip_digest, policy)
                    .await
            }
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                memory_record_failure(&mut state, account_digest, ip_digest, policy);
                Ok(memory_throttle_status(&state, account_digest, ip_digest))
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn admit_auth_registration(
        &self,
        ip_digest: &[u8],
        policy: AuthRegistrationThrottlePolicy,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        if ip_digest.len() != 32
            || !(60..=86_400).contains(&policy.window_seconds)
            || !(1..=1_000).contains(&policy.attempt_limit)
            || !(60..=86_400).contains(&policy.block_seconds)
        {
            return Err(AuthSessionError::InvalidInput);
        }
        match &self.backend {
            AccountBackend::Postgres(_) => {
                let database = self.attempts_database(AuthAttemptScope::RegistrationIp)?;
                database.admit_auth_registration(ip_digest, policy).await
            }
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                let existing = memory_scope_throttle_status(&state, "registration_ip", ip_digest);
                if existing.blocked {
                    return Ok(existing);
                }
                memory_increment_throttle(
                    &mut state,
                    "registration_ip",
                    ip_digest,
                    policy.attempt_limit,
                    AuthThrottlePolicy {
                        window_seconds: policy.window_seconds,
                        account_failure_limit: policy.attempt_limit,
                        ip_failure_limit: policy.attempt_limit,
                        block_seconds: policy.block_seconds,
                    },
                );
                Ok(AuthThrottleStatus::default())
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    /// Takes back a registration counted by [`Self::admit_auth_registration`]
    /// that this service was too busy to try.
    pub async fn refund_auth_registration(&self, ip_digest: &[u8]) -> Result<(), AuthSessionError> {
        match &self.backend {
            AccountBackend::Postgres(_) => {
                self.attempts_database(AuthAttemptScope::RegistrationIp)?
                    .refund_auth_attempt(AuthAttemptScope::RegistrationIp, ip_digest)
                    .await
            }
            AccountBackend::Memory(memory) => {
                let mut state = memory.lock().map_err(|_| {
                    AuthSessionError::Database("account store poisoned".to_string())
                })?;
                let key = ("registration_ip".to_string(), ip_digest.to_vec());
                if let Some(throttle) = state.throttles.get_mut(&key) {
                    if throttle.failure_count > 0 {
                        throttle.failure_count -= 1;
                        throttle.blocked_until_unix = None;
                    }
                }
                Ok(())
            }
            AccountBackend::Unavailable(message) => {
                Err(AuthSessionError::Database(message.clone()))
            }
        }
    }

    pub async fn ready(&self) -> Result<(), RepositoryError> {
        match &self.backend {
            AccountBackend::Postgres(sharded) => match sharded.router.only_shard() {
                Some(shard) => database_ready(shard.database())
                    .await
                    .map_err(RepositoryError::Storage),
                None => shards_ready(&sharded.router)
                    .await
                    .map_err(RepositoryError::Storage),
            },
            AccountBackend::Memory(_) => Ok(()),
            AccountBackend::Unavailable(message) => {
                Err(RepositoryError::Unavailable(message.clone()))
            }
        }
    }

    pub fn is_durable(&self) -> bool {
        matches!(&self.backend, AccountBackend::Postgres(_))
    }
}

/// The schema that the gateway needs is there.
async fn database_ready(database: &Database) -> Result<(), String> {
    database.auth_repository_ready().await?;
    database.gameplay_repository_ready().await
}

/// Tells the admin site which sign-in providers there are. Signing in works
/// without it, so an outage is only logged.
async fn report_providers(router: &ShardRouter) {
    let offered: Vec<SignInProvider> = crate::providers::SignInProviders::shared()
        .all()
        .iter()
        .map(|provider| {
            let config = provider.config();
            SignInProvider {
                id: config.id.to_string(),
                label: config.label.clone(),
                has_groups: config.kind == ProviderKind::Oidc,
                configured: config.roles.clone(),
            }
        })
        .collect();
    for shard in router.shards() {
        let report = shard.database().report_sign_in_providers(&offered);
        match tokio::time::timeout(SESSION_LOOKUP_TIMEOUT, report).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::error!(%error, "the sign-in providers were not reported"),
            Err(_) => tracing::error!("the sign-in providers were not reported in time"),
        }
    }
}

/// The directory and at least one shard work. A single stopped shard must not
/// take the gateway away from the players of the others.
async fn shards_ready(router: &ShardRouter) -> Result<(), String> {
    let in_time = |work| async move {
        tokio::time::timeout(SESSION_LOOKUP_TIMEOUT, work)
            .await
            .unwrap_or_else(|_| Err("a database did not answer in time".to_string()))
    };
    in_time(router.directory().auth_repository_ready()).await?;
    let mut failure = String::new();
    for shard in router.shards() {
        if let Err(error) = shard.admit().await {
            failure = error.to_string();
            continue;
        }
        match tokio::time::timeout(SESSION_LOOKUP_TIMEOUT, database_ready(shard.database())).await {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(error)) => failure = error,
            Err(_) => failure = "a shard did not answer in time".to_string(),
        }
        shard.suspect().await;
    }
    Err(failure)
}

async fn first_open_universe(
    router: &ShardRouter,
) -> Result<Option<(Arc<Shard>, i64)>, RepositoryError> {
    let mut failure = None;
    for shard in router.shards() {
        let open = async {
            shard.admit().await.map_err(|error| error.to_string())?;
            tokio::time::timeout(
                SESSION_LOOKUP_TIMEOUT,
                shard.database().first_open_universe(),
            )
            .await
            .unwrap_or_else(|_| Err("a shard did not answer in time".to_string()))
        }
        .await;
        match open {
            Ok(Some(universe_id)) => {
                // Confirms that the shard is set up and the universe placed.
                match router.shard_of_universe(universe_id).await {
                    Ok(Some(place)) if place.shard_id() == shard.shard_id() => {
                        return Ok(Some((place, universe_id)))
                    }
                    Ok(_) => failure = Some("a universe is not placed yet".to_string()),
                    Err(error) => failure = Some(error.to_string()),
                }
            }
            Ok(None) => {}
            Err(error) => {
                failure = Some(error);
                shard.suspect().await;
            }
        }
    }
    failure.map_or(Ok(None), |error| Err(RepositoryError::Unavailable(error)))
}

fn directory_error(error: DirectoryError) -> AuthSessionError {
    AuthSessionError::Database(error.to_string())
}

impl SessionLookup for AccountRepository {
    async fn live_session(
        &self,
        _token: &str,
        claims: &Claims,
    ) -> Result<Option<LiveSession>, String> {
        let Some(session_id) = claims.sid.as_deref() else {
            return Ok(None);
        };
        match self
            .live_auth_session(
                &claims.sub,
                session_id,
                claims.auth_epoch,
                claims.universe_id,
            )
            .await
        {
            Ok(session) => Ok(session),
            // A subject that is no account id cannot have a session.
            Err(AuthSessionError::InvalidInput) => Ok(None),
            Err(error) => Err(format!("{error:?}")),
        }
    }

    /// Only the in-memory repository of development and tests.
    fn accepts_sessionless_tokens(&self) -> bool {
        matches!(&self.backend, AccountBackend::Memory(_))
    }
}

fn memory_create_session(
    state: &mut MemoryAccounts,
    input: AuthSessionCreateInput,
) -> Result<AuthSessionIssue, AuthSessionError> {
    if input.refresh_token_digest.len() != 32
        || input.account_throttle_digest.len() != 32
        || !(32..=128).contains(&input.session_id.len())
        || input.session_id.trim() != input.session_id
        || !(32..=128).contains(&input.family_id.len())
        || input.family_id.trim() != input.family_id
        || !(300..=7_776_000).contains(&input.refresh_expiry_seconds)
        || !(1..=100).contains(&input.max_active_sessions)
        || input.device_label.as_ref().is_some_and(|label| {
            label.trim() != label || !(1..=128).contains(&label.chars().count())
        })
        || input
            .ip_digest
            .as_ref()
            .is_some_and(|digest| digest.len() != 32)
        || input
            .user_agent_digest
            .as_ref()
            .is_some_and(|digest| digest.len() != 32)
        || state.sessions.contains_key(&input.session_id)
        || state
            .refresh_tokens
            .contains_key(&input.refresh_token_digest)
    {
        return Err(AuthSessionError::InvalidInput);
    }
    let account = state
        .by_email
        .values()
        .find(|account| account.id == input.account_id)
        .cloned()
        .ok_or(AuthSessionError::AccountDisabled)?;
    if account.is_banned || account.universe_id.is_none() {
        return Err(AuthSessionError::AccountDisabled);
    }

    let now = unix_timestamp();
    let mut active: Vec<_> = state
        .sessions
        .values()
        .filter(|session| {
            session.user_id == input.account_id
                && session.revoked_at_unix.is_none()
                && session.expires_at_unix > now
        })
        .map(|session| {
            (
                session.session_id.clone(),
                session.last_used_at_unix,
                session.created_at_unix,
            )
        })
        .collect();
    active.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| right.2.cmp(&left.2))
            .then_with(|| right.0.cmp(&left.0))
    });
    for (session_id, _, _) in active
        .into_iter()
        .skip(input.max_active_sessions.saturating_sub(1))
    {
        memory_revoke_session(state, &input.account_id, &session_id, now);
    }

    let expires_at_unix = now.saturating_add(input.refresh_expiry_seconds);
    state.sessions.insert(
        input.session_id.clone(),
        MemorySession {
            session_id: input.session_id.clone(),
            family_id: input.family_id.clone(),
            user_id: input.account_id.clone(),
            device_label: input.device_label,
            created_at_unix: now,
            last_used_at_unix: now,
            expires_at_unix,
            revoked_at_unix: None,
            auth_epoch: 0,
            generation: 0,
            authenticated_at_unix: now,
        },
    );
    state.refresh_tokens.insert(
        input.refresh_token_digest,
        MemoryRefreshToken {
            session_id: input.session_id.clone(),
            consumed: false,
            revoked: false,
        },
    );
    state
        .throttles
        .remove(&("account".to_string(), input.account_throttle_digest));

    Ok(AuthSessionIssue {
        principal: memory_principal(&account),
        session_id: input.session_id,
        family_id: input.family_id,
        expires_at_unix,
    })
}

fn memory_rotate_refresh(
    state: &mut MemoryAccounts,
    input: AuthRefreshRotateInput,
) -> Result<AuthSessionIssue, AuthSessionError> {
    if input.consumed_token_digest.len() != 32
        || input.replacement_token_digest.len() != 32
        || input
            .ip_digest
            .as_ref()
            .is_some_and(|digest| digest.len() != 32)
        || input
            .user_agent_digest
            .as_ref()
            .is_some_and(|digest| digest.len() != 32)
        || input.consumed_token_digest == input.replacement_token_digest
        || state
            .refresh_tokens
            .contains_key(&input.replacement_token_digest)
    {
        return Err(AuthSessionError::InvalidInput);
    }
    let token = state
        .refresh_tokens
        .get(&input.consumed_token_digest)
        .cloned()
        .ok_or(AuthSessionError::InvalidToken)?;
    let session = state
        .sessions
        .get(&token.session_id)
        .cloned()
        .ok_or(AuthSessionError::InvalidToken)?;
    if token.consumed {
        memory_revoke_family(state, &session.family_id, unix_timestamp());
        return Err(AuthSessionError::ReplayDetected);
    }
    let account = state
        .by_email
        .values()
        .find(|account| account.id == session.user_id)
        .cloned()
        .ok_or(AuthSessionError::InvalidToken)?;
    let now = unix_timestamp();
    if token.revoked
        || session.revoked_at_unix.is_some()
        || session.expires_at_unix <= now
        || account.is_banned
    {
        memory_revoke_family(state, &session.family_id, now);
        return Err(AuthSessionError::InvalidToken);
    }

    if let Some(old) = state.refresh_tokens.get_mut(&input.consumed_token_digest) {
        old.consumed = true;
    }
    state.refresh_tokens.insert(
        input.replacement_token_digest,
        MemoryRefreshToken {
            session_id: session.session_id.clone(),
            consumed: false,
            revoked: false,
        },
    );
    if let Some(current) = state.sessions.get_mut(&session.session_id) {
        current.generation = current.generation.saturating_add(1);
        current.last_used_at_unix = now;
    }

    Ok(AuthSessionIssue {
        principal: memory_principal(&account),
        session_id: session.session_id,
        family_id: session.family_id,
        expires_at_unix: session.expires_at_unix,
    })
}

fn memory_revoke_session(
    state: &mut MemoryAccounts,
    account_id: &str,
    session_id: &str,
    now: i64,
) -> bool {
    let matches_actor = state
        .sessions
        .get(session_id)
        .is_some_and(|session| session.user_id == account_id);
    if !matches_actor {
        return false;
    }
    let newly_revoked = state.sessions.get_mut(session_id).is_some_and(|session| {
        if session.revoked_at_unix.is_none() {
            session.revoked_at_unix = Some(now);
            true
        } else {
            false
        }
    });
    for token in state
        .refresh_tokens
        .values_mut()
        .filter(|token| token.session_id == session_id)
    {
        token.revoked = true;
    }
    newly_revoked
}

fn memory_revoke_family(state: &mut MemoryAccounts, family_id: &str, now: i64) {
    let sessions: Vec<(String, String)> = state
        .sessions
        .values()
        .filter(|session| session.family_id == family_id)
        .map(|session| (session.user_id.clone(), session.session_id.clone()))
        .collect();
    for (account_id, session_id) in sessions {
        memory_revoke_session(state, &account_id, &session_id, now);
    }
}

fn memory_principal(account: &AccountRow) -> AuthPrincipal {
    AuthPrincipal {
        user_id: account.id.clone(),
        username: account.username.clone(),
        email: account.email.clone(),
        role: account.role.clone(),
        universe_id: account.universe_id.unwrap_or(1),
        auth_epoch: 0,
    }
}

fn memory_throttle_status(
    state: &MemoryAccounts,
    account_digest: &[u8],
    ip_digest: Option<&[u8]>,
) -> AuthThrottleStatus {
    let now = unix_timestamp();
    let account_key = ("account".to_string(), account_digest.to_vec());
    let account_retry = state
        .throttles
        .get(&account_key)
        .and_then(|throttle| throttle.blocked_until_unix)
        .map(|until| until.saturating_sub(now))
        .unwrap_or(0);
    let ip_retry = ip_digest
        .and_then(|digest| state.throttles.get(&("ip".to_string(), digest.to_vec())))
        .and_then(|throttle| throttle.blocked_until_unix)
        .map(|until| until.saturating_sub(now))
        .unwrap_or(0);
    let retry_after_seconds = account_retry.max(ip_retry).max(0);
    AuthThrottleStatus {
        blocked: retry_after_seconds > 0,
        retry_after_seconds,
    }
}

fn memory_scope_throttle_status(
    state: &MemoryAccounts,
    scope: &str,
    digest: &[u8],
) -> AuthThrottleStatus {
    let now = unix_timestamp();
    let retry_after_seconds = state
        .throttles
        .get(&(scope.to_string(), digest.to_vec()))
        .and_then(|throttle| throttle.blocked_until_unix)
        .map(|until| until.saturating_sub(now))
        .unwrap_or(0)
        .max(0);
    AuthThrottleStatus {
        blocked: retry_after_seconds > 0,
        retry_after_seconds,
    }
}

fn memory_record_failure(
    state: &mut MemoryAccounts,
    account_digest: &[u8],
    ip_digest: Option<&[u8]>,
    policy: AuthThrottlePolicy,
) {
    memory_increment_throttle(
        state,
        "account",
        account_digest,
        policy.account_failure_limit,
        policy,
    );
    if let Some(ip_digest) = ip_digest {
        memory_increment_throttle(state, "ip", ip_digest, policy.ip_failure_limit, policy);
    }
}

fn memory_increment_throttle(
    state: &mut MemoryAccounts,
    scope: &str,
    digest: &[u8],
    limit: i32,
    policy: AuthThrottlePolicy,
) {
    let now = unix_timestamp();
    let throttle = state
        .throttles
        .entry((scope.to_string(), digest.to_vec()))
        .or_insert(MemoryThrottle {
            window_started_at_unix: now,
            failure_count: 0,
            blocked_until_unix: None,
        });
    if throttle.window_started_at_unix <= now.saturating_sub(policy.window_seconds) {
        throttle.window_started_at_unix = now;
        throttle.failure_count = 0;
        throttle.blocked_until_unix = None;
    }
    throttle.failure_count = throttle.failure_count.saturating_add(1).min(limit);
    if throttle.failure_count >= limit && throttle.blocked_until_unix.unwrap_or(0) <= now {
        throttle.blocked_until_unix = Some(now.saturating_add(policy.block_seconds));
    }
}

fn unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub async fn validate_runtime_configuration() -> Result<(), String> {
    let auth = platform_auth::AuthConfig::from_env();
    auth.validate_runtime().map_err(|error| error.to_string())?;
    let environment = runtime_environment();
    validate_gateway_issuer_role(&auth, &environment)?;
    SessionSecurityConfig::from_environment()?;
    IdentityKeys::from_environment()?;
    platform_auth::TrustedProxies::from_env()?;
    crate::providers::SignInProviders::from_environment()?;
    crate::terms::TermsSettings::from_environment()?.warn_operator();
    let shards = ShardSettings::from_environment()?;
    match Database::try_from_env()? {
        Some(database) => {
            let router = shards.router(database)?;
            if let Some(shard) = router.only_shard() {
                database_ready(shard.database()).await?;
            }
            router.start().await.map_err(|error| error.to_string())?;
            if router.only_shard().is_none() {
                shards_ready(&router).await?;
            }
            report_providers(&router).await;
        }
        None if development_environment(&environment) => {}
        None => {
            return Err(format!(
                "DATABASE_URL is required for account persistence in {environment}"
            ))
        }
    }
    Ok(())
}

fn validate_gateway_issuer_role(
    auth: &platform_auth::AuthConfig,
    environment: &str,
) -> Result<(), String> {
    if production_like_environment(environment) && !auth.token_issuer {
        Err("AUTH_TOKEN_ISSUER=true is required for the production API gateway".to_string())
    } else {
        Ok(())
    }
}

fn bounded_env_i64(name: &str, default: i64, minimum: i64, maximum: i64) -> Result<i64, String> {
    let value = match std::env::var(name) {
        Ok(raw) => raw
            .parse::<i64>()
            .map_err(|_| format!("{name} must be an integer"))?,
        Err(_) => default,
    };
    if (minimum..=maximum).contains(&value) {
        Ok(value)
    } else {
        Err(format!("{name} must be between {minimum} and {maximum}"))
    }
}

fn bounded_env_i32(name: &str, default: i32, minimum: i32, maximum: i32) -> Result<i32, String> {
    let value = match std::env::var(name) {
        Ok(raw) => raw
            .parse::<i32>()
            .map_err(|_| format!("{name} must be an integer"))?,
        Err(_) => default,
    };
    if (minimum..=maximum).contains(&value) {
        Ok(value)
    } else {
        Err(format!("{name} must be between {minimum} and {maximum}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(username: &str, email: &str) -> AccountCreateInput {
        AccountCreateInput {
            username: username.to_string(),
            email: email.to_string(),
            password_hash: "hash".to_string(),
        }
    }

    #[tokio::test]
    async fn memory_repository_enforces_case_insensitive_uniqueness() {
        let repository = AccountRepository::in_memory();
        repository
            .create(input("Commander", "Commander@Example.com"))
            .await
            .unwrap();

        assert_eq!(
            repository
                .create(input("Other", " commander@example.COM "))
                .await,
            Err(RepositoryError::Duplicate)
        );
        assert_eq!(
            repository
                .create(input("COMMANDER", "other@example.com"))
                .await,
            Err(RepositoryError::Duplicate)
        );
    }

    #[test]
    fn a_second_shard_needs_the_experimental_setting_and_a_directory() {
        let read = |settings: &[(&str, &str)]| {
            ShardSettings::read(|name| {
                settings
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_string())
            })
        };
        let single = read(&[]).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(single.first, "shard-1");
        assert!(single.others.is_empty() && single.directory_url.is_none());

        let second = ("SHARD_DATABASES", " shard-2 = postgres://u:p=w@b/two ; ");
        let directory = ("DIRECTORY_DATABASE_URL", "postgres://u@a/one");
        for flag in ["", "false", "1"] {
            let refused = read(&[second, directory, ("SHARDS_EXPERIMENTAL", flag)]);
            let message = refused.err().expect("refused");
            assert!(message.contains("SHARDS_EXPERIMENTAL"), "{message}");
            assert!(!message.contains("p=w"), "{message}");
        }
        let flag = ("SHARDS_EXPERIMENTAL", "true");
        assert!(read(&[second, flag])
            .err()
            .is_some_and(|message| message.contains("DIRECTORY_DATABASE_URL")));
        let several = read(&[second, directory, flag]).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(several.others.len(), 1);
        assert_eq!(several.others[0].shard_id, "shard-2");
        assert_eq!(several.others[0].database_url, "postgres://u:p=w@b/two");
        assert!(read(&[("SHARD_DATABASES", "secret")])
            .err()
            .is_some_and(|message| !message.contains("secret")));
    }

    #[tokio::test]
    async fn memory_repository_round_trips_identity() {
        let repository = AccountRepository::in_memory();
        let created = repository
            .create(input("Explorer", "EXPLORER@example.com"))
            .await
            .unwrap();

        assert_eq!(created.id, "dev-1");
        assert_eq!(created.email, "explorer@example.com");
        assert_eq!(
            repository.find_by_id(&created.id).await.unwrap(),
            Some(created.clone())
        );
        assert_eq!(
            repository
                .find_by_email("explorer@example.com")
                .await
                .unwrap(),
            Some(created)
        );
    }

    #[tokio::test]
    async fn successful_session_resets_account_throttle_but_not_shared_ip_bucket() {
        let repository = AccountRepository::in_memory();
        let account = repository
            .create(input("ThrottleUser", "throttle@example.test"))
            .await
            .unwrap();
        let account_digest = vec![1; 32];
        let ip_digest = vec![2; 32];
        let other_ip_digest = vec![3; 32];
        let policy = AuthThrottlePolicy {
            window_seconds: 900,
            account_failure_limit: 1,
            ip_failure_limit: 1,
            block_seconds: 900,
        };
        repository
            .record_auth_login_failure(&account_digest, Some(&ip_digest), policy)
            .await
            .unwrap();
        repository
            .create_auth_session(AuthSessionCreateInput {
                account_id: account.id,
                session_id: "s".repeat(32),
                family_id: "f".repeat(32),
                refresh_token_digest: vec![4; 32],
                refresh_expiry_seconds: 604_800,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: Some(ip_digest.clone()),
                user_agent_digest: None,
                account_throttle_digest: account_digest.clone(),
            })
            .await
            .unwrap();

        assert!(
            repository
                .auth_login_throttle_status(&account_digest, Some(&ip_digest))
                .await
                .unwrap()
                .blocked
        );
        assert!(
            !repository
                .auth_login_throttle_status(&account_digest, Some(&other_ip_digest))
                .await
                .unwrap()
                .blocked
        );
    }

    #[tokio::test]
    async fn registration_and_login_ip_throttles_are_independent() {
        let repository = AccountRepository::in_memory();
        let account_digest = vec![10; 32];
        let registration_ip = vec![11; 32];
        let login_ip = vec![12; 32];
        let registration_policy = AuthRegistrationThrottlePolicy {
            window_seconds: 3_600,
            attempt_limit: 1,
            block_seconds: 3_600,
        };
        assert!(
            !repository
                .admit_auth_registration(&registration_ip, registration_policy)
                .await
                .unwrap()
                .blocked
        );
        assert!(
            repository
                .admit_auth_registration(&registration_ip, registration_policy)
                .await
                .unwrap()
                .blocked
        );
        assert!(
            !repository
                .auth_login_throttle_status(&account_digest, Some(&registration_ip))
                .await
                .unwrap()
                .blocked
        );

        repository
            .record_auth_login_failure(
                &account_digest,
                Some(&login_ip),
                AuthThrottlePolicy {
                    window_seconds: 900,
                    account_failure_limit: 1,
                    ip_failure_limit: 1,
                    block_seconds: 900,
                },
            )
            .await
            .unwrap();
        assert!(
            !repository
                .admit_auth_registration(&login_ip, registration_policy)
                .await
                .unwrap()
                .blocked
        );
    }

    #[tokio::test]
    async fn session_cap_revokes_the_oldest_live_session() {
        let repository = AccountRepository::in_memory();
        let account = repository
            .create(input("SessionCapUser", "session-cap@example.test"))
            .await
            .unwrap();
        let mut session_ids = Vec::new();
        for suffix in 1_u8..=3 {
            let session_id = format!("{suffix:032}");
            repository
                .create_auth_session(AuthSessionCreateInput {
                    account_id: account.id.clone(),
                    session_id: session_id.clone(),
                    family_id: format!("family-{suffix:025}"),
                    refresh_token_digest: vec![suffix; 32],
                    refresh_expiry_seconds: 604_800,
                    max_active_sessions: 2,
                    device_label: None,
                    ip_digest: None,
                    user_agent_digest: None,
                    account_throttle_digest: vec![99; 32],
                })
                .await
                .unwrap();
            session_ids.push(session_id);
        }

        assert!(repository
            .live_auth_session(&account.id, &session_ids[0], 0, Some(1))
            .await
            .unwrap()
            .is_none());
        assert!(repository
            .live_auth_session(&account.id, &session_ids[1], 0, Some(1))
            .await
            .unwrap()
            .is_some());
        assert!(repository
            .live_auth_session(&account.id, &session_ids[2], 0, Some(1))
            .await
            .unwrap()
            .is_some());
    }

    #[test]
    fn session_security_debug_redacts_digest_key() {
        let config = SessionSecurityConfig {
            refresh_expiry_seconds: 604_800,
            max_sessions_per_user: 5,
            throttle_policy: AuthThrottlePolicy {
                window_seconds: 900,
                account_failure_limit: 5,
                ip_failure_limit: 20,
                block_seconds: 900,
            },
            registration_throttle_policy: AuthRegistrationThrottlePolicy {
                window_seconds: 3_600,
                attempt_limit: 5,
                block_seconds: 3_600,
            },
            digest_key: b"never-print-this-session-secret".to_vec(),
        };
        let debug = format!("{config:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("never-print-this-session-secret"));
    }

    #[test]
    fn every_environment_that_is_not_local_needs_the_issuer_role() {
        let auth = platform_auth::AuthConfig::default();
        for environment in ["production", "STAGING", "qa"] {
            assert!(validate_gateway_issuer_role(&auth, environment).is_err());
        }
        assert!(validate_gateway_issuer_role(&auth, "development").is_ok());
    }
}
