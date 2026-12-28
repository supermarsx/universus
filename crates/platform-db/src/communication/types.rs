//! Communication types, evidence key and validation shared with the repository.

use std::fmt::{Debug, Display, Formatter};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

pub const COMMUNICATION_SCOPE_ENQUEUE: &str = "communications.enqueue";
pub const COMMUNICATION_SCOPE_DISPATCH: &str = "communications.dispatch";
pub const COMMUNICATION_SCOPE_AUDIT_READ: &str = "communications.audit.read";
pub const COMMUNICATION_SCOPE_POLICY_WRITE: &str = "communications.policy.write";
pub const COMMUNICATION_SCOPE_CONTACT_VERIFY: &str = "communications.contact.verify";
pub const COMMUNICATION_SCOPE_GLOBAL: &str = "communications.global";
pub const COMMUNICATION_SCOPE_RETENTION: &str = "communications.retention";

#[derive(Clone)]
pub struct CommunicationEvidenceKey {
    bytes: Arc<Zeroizing<Vec<u8>>>,
}

impl Debug for CommunicationEvidenceKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommunicationEvidenceKey")
            .field("bytes", &"[REDACTED]")
            .finish()
    }
}

impl CommunicationEvidenceKey {
    pub fn from_base64(encoded: &str) -> Result<Self, CommunicationError> {
        let bytes = STANDARD
            .decode(encoded.trim())
            .map_err(|_| CommunicationError::Configuration("evidence key is not valid base64"))?;
        Self::new(bytes)
    }

    pub fn from_env() -> Result<Self, CommunicationError> {
        let encoded = std::env::var("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64")
            .map_err(|_| CommunicationError::Configuration("evidence HMAC key is required"))?;
        Self::from_base64(&encoded)
    }

    pub fn new(bytes: Vec<u8>) -> Result<Self, CommunicationError> {
        if bytes.len() < 32 {
            return Err(CommunicationError::Configuration(
                "evidence HMAC key must contain at least 32 bytes",
            ));
        }
        Ok(Self {
            bytes: Arc::new(Zeroizing::new(bytes)),
        })
    }

    pub fn evidence_hmac(&self, domain: &str, value: &str) -> [u8; 32] {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.bytes.as_slice())
            .expect("HMAC accepts keys of every length");
        mac.update(domain.as_bytes());
        mac.update(&[0]);
        mac.update(value.as_bytes());
        mac.finalize().into_bytes().into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommunicationError {
    InvalidInput(&'static str),
    Unauthorized,
    NotFound,
    Conflict(&'static str),
    Configuration(&'static str),
    Database,
}

impl Display for CommunicationError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidInput(reason) => write!(f, "invalid communication request: {reason}"),
            Self::Unauthorized => write!(f, "communication service scope is not authorized"),
            Self::NotFound => write!(f, "communication record was not found"),
            Self::Conflict(reason) => write!(f, "communication state conflict: {reason}"),
            Self::Configuration(reason) => write!(f, "communication configuration error: {reason}"),
            Self::Database => write!(f, "communication database operation failed"),
        }
    }
}

impl std::error::Error for CommunicationError {}

pub(crate) fn database_error<T>(_error: T) -> CommunicationError {
    CommunicationError::Database
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationActor {
    subject: String,
    scopes: Vec<String>,
    allowed_universe_id: Option<i64>,
}

impl CommunicationActor {
    pub fn authenticated_service(
        subject: impl Into<String>,
        allowed_universe_id: i64,
        scopes: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, CommunicationError> {
        let subject = subject.into();
        let scopes = scopes.into_iter().map(Into::into).collect::<Vec<_>>();
        if !subject.starts_with("service:")
            || allowed_universe_id <= 0
            || subject.len() > 128
            || !subject
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
            || scopes.is_empty()
        {
            return Err(CommunicationError::Unauthorized);
        }
        Ok(Self {
            subject,
            scopes,
            allowed_universe_id: Some(allowed_universe_id),
        })
    }

    pub fn authenticated_global_service(
        subject: impl Into<String>,
        scopes: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, CommunicationError> {
        let subject = subject.into();
        let scopes = scopes.into_iter().map(Into::into).collect::<Vec<_>>();
        if !subject.starts_with("service:")
            || subject.len() > 128
            || !subject
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
            || !scopes
                .iter()
                .any(|scope| scope == COMMUNICATION_SCOPE_GLOBAL)
        {
            return Err(CommunicationError::Unauthorized);
        }
        Ok(Self {
            subject,
            scopes,
            allowed_universe_id: None,
        })
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    pub fn require_scope(&self, required: &str) -> Result<(), CommunicationError> {
        if self.scopes.iter().any(|scope| scope == required) {
            Ok(())
        } else {
            Err(CommunicationError::Unauthorized)
        }
    }

    pub(crate) fn delivery_universe(&self) -> Option<i64> {
        self.allowed_universe_id
    }

    pub fn require_universe(&self, universe_id: i64) -> Result<(), CommunicationError> {
        if universe_id <= 0 {
            return Err(CommunicationError::Unauthorized);
        }
        match self.allowed_universe_id {
            Some(allowed) if allowed == universe_id => Ok(()),
            None if self
                .scopes
                .iter()
                .any(|scope| scope == COMMUNICATION_SCOPE_GLOBAL) =>
            {
                Ok(())
            }
            _ => Err(CommunicationError::Unauthorized),
        }
    }

    pub(crate) fn require_global(&self) -> Result<(), CommunicationError> {
        if self.allowed_universe_id.is_none()
            && self
                .scopes
                .iter()
                .any(|scope| scope == COMMUNICATION_SCOPE_GLOBAL)
        {
            Ok(())
        } else {
            Err(CommunicationError::Unauthorized)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommunicationChannel {
    Email,
    Sms,
}

impl CommunicationChannel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Sms => "sms",
        }
    }

    pub fn parse(value: &str) -> Result<Self, CommunicationError> {
        match value {
            "email" => Ok(Self::Email),
            "sms" => Ok(Self::Sms),
            _ => Err(CommunicationError::InvalidInput("channel is unsupported")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommunicationCategory {
    Marketing,
    ProductUpdates,
    GameplayDigest,
    Security,
    Transactional,
}

impl CommunicationCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Marketing => "marketing",
            Self::ProductUpdates => "product_updates",
            Self::GameplayDigest => "gameplay_digest",
            Self::Security => "security",
            Self::Transactional => "transactional",
        }
    }

    pub fn parse(value: &str) -> Result<Self, CommunicationError> {
        match value {
            "marketing" => Ok(Self::Marketing),
            "product_updates" => Ok(Self::ProductUpdates),
            "gameplay_digest" => Ok(Self::GameplayDigest),
            "security" => Ok(Self::Security),
            "transactional" => Ok(Self::Transactional),
            _ => Err(CommunicationError::InvalidInput("category is unsupported")),
        }
    }

    pub const fn is_essential(self) -> bool {
        matches!(self, Self::Security | Self::Transactional)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommunicationState {
    Pending,
    Leased,
    Retry,
    Sent,
    Dead,
    Suppressed,
}

impl CommunicationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Leased => "leased",
            Self::Retry => "retry",
            Self::Sent => "sent",
            Self::Dead => "dead",
            Self::Suppressed => "suppressed",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, CommunicationError> {
        match value {
            "pending" => Ok(Self::Pending),
            "leased" => Ok(Self::Leased),
            "retry" => Ok(Self::Retry),
            "sent" => Ok(Self::Sent),
            "dead" => Ok(Self::Dead),
            "suppressed" => Ok(Self::Suppressed),
            _ => Err(CommunicationError::Database),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationEnqueueInput {
    pub universe_id: i64,
    pub user_id: i32,
    pub channel: CommunicationChannel,
    pub category: CommunicationCategory,
    pub template_key: String,
    pub payload_identity: String,
    pub idempotency_key: String,
    pub max_attempts: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationJob {
    pub id: i64,
    pub universe_id: i64,
    pub user_id: i32,
    pub channel: CommunicationChannel,
    pub category: CommunicationCategory,
    pub template_key: String,
    pub payload_identity: String,
    pub idempotency_key: String,
    pub state: CommunicationState,
    pub attempts: i32,
    pub max_attempts: i32,
    pub lease_owner: Option<String>,
    pub lease_until_unix: Option<i64>,
    pub created_at_unix: i64,
}

/// What [`claim_due_communications`](crate::Database::claim_due_communications)
/// leases.
#[derive(Debug, Clone)]
pub struct CommunicationClaim<'a> {
    /// `None` means every universe and needs a global service.
    pub universe_ids: Option<Vec<i64>>,
    pub channel: CommunicationChannel,
    pub worker_id: &'a str,
    pub limit: i64,
    pub lease_seconds: i64,
    pub security_only: bool,
    /// Whether a message that may have been handed over is sent again.
    pub repeat_unknown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationEnqueueResult {
    pub job: CommunicationJob,
    pub idempotent_replay: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationDeliveryPolicy {
    pub provider_key: String,
    pub provider_template_key: String,
}

pub struct ResolvedCommunicationContact {
    pub destination: Zeroizing<String>,
    pub destination_hmac: [u8; 32],
    pub destination_masked: String,
}

impl Debug for ResolvedCommunicationContact {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedCommunicationContact")
            .field("destination", &"[REDACTED]")
            .field("destination_hmac", &"[REDACTED]")
            .field("destination_masked", &self.destination_masked)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationStatusAggregate {
    pub universe_id: i64,
    pub channel: CommunicationChannel,
    pub category: CommunicationCategory,
    pub state: CommunicationState,
    pub job_count: i64,
    pub oldest_created_at_unix: i64,
    pub newest_updated_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationAuditEvent {
    pub id: i64,
    pub outbox_id: i64,
    pub channel: CommunicationChannel,
    pub category: CommunicationCategory,
    pub event_type: String,
    pub state: CommunicationState,
    pub reason_code: Option<String>,
    pub attempt: i32,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationControlAuditEvent {
    pub id: i64,
    pub universe_id: i64,
    pub user_id: Option<i32>,
    pub control_type: String,
    pub channel: CommunicationChannel,
    pub category: Option<CommunicationCategory>,
    pub action: String,
    pub reason_code: String,
    pub control_version: i64,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationPolicyInput {
    pub universe_id: i64,
    pub channel: CommunicationChannel,
    pub category: CommunicationCategory,
    pub provider_key: String,
    pub enabled: bool,
    pub expected_version: Option<i64>,
}

pub(crate) fn validate_tokenish(
    value: &str,
    minimum: usize,
    maximum: usize,
    error: &'static str,
) -> Result<(), CommunicationError> {
    if !(minimum..=maximum).contains(&value.len())
        || value.trim() != value
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
    {
        return Err(CommunicationError::InvalidInput(error));
    }
    Ok(())
}
