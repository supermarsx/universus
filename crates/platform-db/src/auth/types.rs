//! Session and throttle types, input validation and error mapping.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthPrincipal {
    pub user_id: String,
    pub username: String,
    pub email: String,
    pub role: String,
    pub universe_id: i64,
    pub auth_epoch: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSessionIssue {
    pub principal: AuthPrincipal,
    pub session_id: String,
    pub family_id: String,
    pub expires_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSessionCreateInput {
    pub account_id: String,
    pub session_id: String,
    pub family_id: String,
    pub refresh_token_digest: Vec<u8>,
    pub refresh_expiry_seconds: i64,
    pub max_active_sessions: usize,
    pub device_label: Option<String>,
    pub ip_digest: Option<Vec<u8>>,
    pub user_agent_digest: Option<Vec<u8>>,
    pub account_throttle_digest: Vec<u8>,
}

/// How the person behind a new session proved who they are, and from where.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct AuthSessionProof {
    /// The verified primary account and the exact source session on this shard.
    pub season_owner: Option<(i32, i64)>,
    pub season_session_id: Option<String>,
    /// Switching existing players preserves proof age. Legacy season entry
    /// still requires a recently confirmed primary account.
    pub linked_switch: bool,
    /// The hash the password was checked against. The session is refused if it
    /// was replaced in the meantime, so a login that races a password change
    /// cannot outlive it.
    pub password_hash: Option<String>,
    pub second_factor: bool,
    /// Signed in at a provider although the account has a password. Sensitive
    /// actions then ask for that password first.
    pub needs_step_up: bool,
    /// Signed in at the admin site.
    pub staff_site: bool,
    /// Coarse, from `platform_auth::coarse_address`. Never a whole address.
    pub client_network: Option<String>,
}

/// What an attempt limit counts. Stored in `auth_login_throttles.scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthAttemptScope {
    Account,
    RegistrationIp,
    RecoveryIp,
    RecoveryAccount,
    VerificationAccount,
    SecondFactor,
    PasswordConfirmation,
    /// Failed logins per client address.
    Ip,
    /// Sign-ins started at a provider, per client address.
    OauthIp,
}

impl AuthAttemptScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::RegistrationIp => "registration_ip",
            Self::RecoveryIp => "recovery_ip",
            Self::RecoveryAccount => "recovery_account",
            Self::VerificationAccount => "verification_account",
            Self::SecondFactor => "second_factor",
            Self::PasswordConfirmation => "password_confirmation",
            Self::Ip => "ip",
            Self::OauthIp => "oauth_ip",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthRefreshRotateInput {
    pub consumed_token_digest: Vec<u8>,
    pub replacement_token_digest: Vec<u8>,
    pub ip_digest: Option<Vec<u8>>,
    pub user_agent_digest: Option<Vec<u8>>,
    /// Coarse, from `platform_auth::coarse_address`. Never a whole address.
    pub client_network: Option<String>,
    /// For a session that has no label yet.
    pub device_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSessionView {
    /// Opened at the admin site.
    pub staff_site: bool,
    pub session_id: String,
    pub device_label: Option<String>,
    /// The network of the last sign-in or renewal.
    pub client_network: Option<String>,
    pub created_at_unix: i64,
    pub last_used_at_unix: i64,
    pub expires_at_unix: i64,
    pub revoked_at_unix: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthThrottlePolicy {
    pub window_seconds: i64,
    pub account_failure_limit: i32,
    pub ip_failure_limit: i32,
    pub block_seconds: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthRegistrationThrottlePolicy {
    pub window_seconds: i64,
    pub attempt_limit: i32,
    pub block_seconds: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AuthThrottleStatus {
    pub blocked: bool,
    pub retry_after_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSessionError {
    InvalidToken,
    ReplayDetected,
    AccountDisabled,
    PasswordChangeRequired,
    InvalidInput,
    Database(String),
}

pub(crate) fn parse_account_id(account_id: &str) -> Result<i32, AuthSessionError> {
    account_id
        .parse::<i32>()
        .map_err(|_| AuthSessionError::InvalidInput)
}

pub(crate) fn validate_create_input(
    input: &AuthSessionCreateInput,
) -> Result<(), AuthSessionError> {
    if !(32..=128).contains(&input.session_id.len())
        || input.session_id.trim() != input.session_id
        || !(32..=128).contains(&input.family_id.len())
        || input.family_id.trim() != input.family_id
        || !(60..=7_776_000).contains(&input.refresh_expiry_seconds)
        || !(1..=100).contains(&input.max_active_sessions)
        || input
            .device_label
            .as_ref()
            .is_some_and(|label| !(1..=128).contains(&label.len()) || label.trim() != label)
    {
        return Err(AuthSessionError::InvalidInput);
    }
    validate_digest(&input.refresh_token_digest)?;
    validate_digest(&input.account_throttle_digest)?;
    validate_optional_digest(input.ip_digest.as_deref())?;
    validate_optional_digest(input.user_agent_digest.as_deref())
}

pub(crate) fn validate_digest(digest: &[u8]) -> Result<(), AuthSessionError> {
    if digest.len() == 32 {
        Ok(())
    } else {
        Err(AuthSessionError::InvalidInput)
    }
}

pub(crate) fn validate_optional_digest(digest: Option<&[u8]>) -> Result<(), AuthSessionError> {
    digest.map_or(Ok(()), validate_digest)
}

pub(crate) fn validate_throttle_policy(policy: AuthThrottlePolicy) -> Result<(), AuthSessionError> {
    if (60..=86_400).contains(&policy.window_seconds)
        && (1..=1_000).contains(&policy.account_failure_limit)
        && (1..=1_000).contains(&policy.ip_failure_limit)
        && (60..=86_400).contains(&policy.block_seconds)
    {
        Ok(())
    } else {
        Err(AuthSessionError::InvalidInput)
    }
}

pub(crate) fn validate_registration_throttle_policy(
    policy: AuthRegistrationThrottlePolicy,
) -> Result<(), AuthSessionError> {
    if (60..=86_400).contains(&policy.window_seconds)
        && (1..=1_000).contains(&policy.attempt_limit)
        && (60..=86_400).contains(&policy.block_seconds)
    {
        Ok(())
    } else {
        Err(AuthSessionError::InvalidInput)
    }
}

impl From<tokio_postgres::Error> for AuthSessionError {
    fn from(error: tokio_postgres::Error) -> Self {
        database_error(error)
    }
}

pub(crate) fn database_error(error: tokio_postgres::Error) -> AuthSessionError {
    AuthSessionError::Database(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unbounded_session_and_throttle_inputs() {
        let mut input = AuthSessionCreateInput {
            account_id: "1".to_string(),
            session_id: "s".repeat(32),
            family_id: "f".repeat(32),
            refresh_token_digest: vec![1; 32],
            refresh_expiry_seconds: 604_800,
            max_active_sessions: 5,
            device_label: Some("Firefox on Linux".to_string()),
            ip_digest: Some(vec![2; 32]),
            user_agent_digest: Some(vec![3; 32]),
            account_throttle_digest: vec![4; 32],
        };
        assert_eq!(validate_create_input(&input), Ok(()));
        input.max_active_sessions = 0;
        assert_eq!(
            validate_create_input(&input),
            Err(AuthSessionError::InvalidInput)
        );
        assert_eq!(
            validate_throttle_policy(AuthThrottlePolicy {
                window_seconds: 10,
                account_failure_limit: 5,
                ip_failure_limit: 20,
                block_seconds: 900,
            }),
            Err(AuthSessionError::InvalidInput)
        );
    }
}
