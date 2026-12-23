//! Privacy types, evidence digest and error mapping.

use std::fmt;

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyRequestType {
    Export,
    Correction,
    Restriction,
    Erasure,
}

impl PrivacyRequestType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Correction => "correction",
            Self::Restriction => "restriction",
            Self::Erasure => "erasure",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, PrivacyError> {
        match value {
            "export" => Ok(Self::Export),
            "correction" => Ok(Self::Correction),
            "restriction" => Ok(Self::Restriction),
            "erasure" => Ok(Self::Erasure),
            _ => Err(PrivacyError::Database(format!(
                "database returned unsupported privacy request type {value}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyRequestStatus {
    Pending,
    CoolingOff,
    InReview,
    Approved,
    Queued,
    Processing,
    Completed,
    Cancelled,
    Rejected,
    Failed,
    BlockedLegalHold,
}

impl PrivacyRequestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::CoolingOff => "cooling_off",
            Self::InReview => "in_review",
            Self::Approved => "approved",
            Self::Queued => "queued",
            Self::Processing => "processing",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Rejected => "rejected",
            Self::Failed => "failed",
            Self::BlockedLegalHold => "blocked_legal_hold",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, PrivacyError> {
        match value {
            "pending" => Ok(Self::Pending),
            "cooling_off" => Ok(Self::CoolingOff),
            "in_review" => Ok(Self::InReview),
            "approved" => Ok(Self::Approved),
            "queued" => Ok(Self::Queued),
            "processing" => Ok(Self::Processing),
            "completed" => Ok(Self::Completed),
            "cancelled" => Ok(Self::Cancelled),
            "rejected" => Ok(Self::Rejected),
            "failed" => Ok(Self::Failed),
            "blocked_legal_hold" => Ok(Self::BlockedLegalHold),
            _ => Err(PrivacyError::Database(format!(
                "database returned unsupported privacy request status {value}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedPrivacyPayload {
    pub ciphertext: Vec<u8>,
    pub key_id: String,
    pub nonce: [u8; 12],
    pub plaintext_sha256: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyRequestCreateInput {
    pub universe_id: i64,
    pub user_id: i32,
    pub request_type: PrivacyRequestType,
    pub idempotency_key: String,
    pub request_source: String,
    pub requester_ip_digest: Option<[u8; 32]>,
    pub encrypted_payload: Option<EncryptedPrivacyPayload>,
    /// Erasure cooling-off period. Production callers should normally use the
    /// policy default; tests and policy adapters may supply another value.
    pub erasure_cooling_off_seconds: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyRequestRow {
    pub id: i32,
    pub universe_id: i64,
    pub user_id: i32,
    pub request_type: PrivacyRequestType,
    pub status: PrivacyRequestStatus,
    pub idempotency_key: String,
    pub requested_at_unix: i64,
    pub cooling_off_until_unix: Option<i64>,
    pub completed_at_unix: Option<i64>,
    pub cancelled_at_unix: Option<i64>,
    pub legal_hold_active: bool,
    pub retention_until_unix: i64,
    pub version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentStatus {
    Granted,
    Denied,
    Withdrawn,
}

impl ConsentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Denied => "denied",
            Self::Withdrawn => "withdrawn",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, PrivacyError> {
        match value {
            "granted" => Ok(Self::Granted),
            "denied" => Ok(Self::Denied),
            "withdrawn" => Ok(Self::Withdrawn),
            _ => Err(PrivacyError::Database(format!(
                "database returned unsupported consent status {value}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentUpdate {
    pub universe_id: i64,
    pub user_id: i32,
    pub purpose: String,
    pub channel: String,
    pub status: ConsentStatus,
    pub lawful_basis: String,
    pub policy_version: String,
    pub proof_digest: Option<[u8; 32]>,
    pub expires_at_unix: Option<i64>,
    pub changed_by_user_id: i32,
    pub actor_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationPreferenceUpdate {
    pub universe_id: i64,
    pub user_id: i32,
    pub channel: String,
    pub category: String,
    pub enabled: bool,
    pub changed_by_user_id: i32,
    pub actor_type: String,
}

pub const PRIVACY_COMMUNICATION_CHANNELS: &[&str] = &["email", "in_app", "push", "sms"];
pub const PRIVACY_COMMUNICATION_CATEGORIES: &[&str] = &[
    "marketing",
    "product_updates",
    "gameplay_digest",
    "security",
    "transactional",
];

/// Security and transactional messages are required to operate and protect an
/// account. Self-service controls may describe them, but may never suppress
/// them, including when an older row was persisted with `enabled = FALSE`.
pub fn privacy_communication_category_is_essential(category: &str) -> bool {
    matches!(category, "security" | "transactional")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyExportAvailability {
    pub ready: bool,
    pub expired: bool,
    pub expires_at_unix: i64,
    pub plaintext_size: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyRequestSummary {
    pub request: PrivacyRequestRow,
    pub export: Option<PrivacyExportAvailability>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyRequestEventRow {
    pub id: i64,
    pub event_type: String,
    pub from_status: Option<PrivacyRequestStatus>,
    pub to_status: PrivacyRequestStatus,
    pub actor_type: String,
    pub reason_code: Option<String>,
    pub request_version: i64,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyRequestDetail {
    pub request: PrivacyRequestRow,
    pub timeline: Vec<PrivacyRequestEventRow>,
    pub export: Option<PrivacyExportAvailability>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyConsentRow {
    pub purpose: String,
    pub channel: String,
    pub status: ConsentStatus,
    pub lawful_basis: String,
    pub policy_version: String,
    pub collected_at_unix: i64,
    pub expires_at_unix: Option<i64>,
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationPreferenceRow {
    pub channel: String,
    pub category: String,
    pub enabled: bool,
    pub explicitly_configured: bool,
    pub effective_allowed: bool,
    pub essential: bool,
    pub marketing_consent_current: bool,
    pub suppressed_by_restriction: bool,
    pub updated_at_unix: Option<i64>,
    pub version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyAdminDecision {
    Approve,
    Reject,
    ApplyLegalHold,
    ReleaseLegalHold,
    CompleteCorrection,
    CompleteErasure,
}

impl PrivacyAdminDecision {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::ApplyLegalHold => "apply_legal_hold",
            Self::ReleaseLegalHold => "release_legal_hold",
            Self::CompleteCorrection => "complete_correction",
            Self::CompleteErasure => "complete_erasure",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyAdminDecisionInput {
    pub universe_id: i64,
    pub request_id: i32,
    pub admin_user_id: i32,
    pub decision: PrivacyAdminDecision,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyAdminRequestFilter {
    /// `None` is every universe of this database.
    pub universes: Option<Vec<i64>>,
    pub request_type: Option<PrivacyRequestType>,
    pub status: Option<PrivacyRequestStatus>,
    pub user_id: Option<i32>,
    pub before_request_id: Option<i32>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyAdminDecisionRow {
    pub id: i64,
    pub admin_user_id: i32,
    pub decision: String,
    pub reason_code: String,
    pub decided_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyExecutionEventRow {
    pub id: i64,
    pub action: String,
    pub actor_type: String,
    pub actor_user_id: Option<i32>,
    pub reason_code: String,
    pub field_names: Vec<String>,
    pub created_at_unix: i64,
}

/// By when a request must be answered (PRV-018).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacyDueDate {
    pub due_at_unix: i64,
    /// It is past and nobody has answered. Not while a legal hold stops the request.
    pub overdue: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyAdminRequestDetail {
    pub request: PrivacyRequestRow,
    pub due: PrivacyDueDate,
    pub timeline: Vec<PrivacyRequestEventRow>,
    pub decisions: Vec<PrivacyAdminDecisionRow>,
    pub executions: Vec<PrivacyExecutionEventRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyCorrectionPatch {
    pub username: Option<String>,
    pub email: Option<String>,
    /// `None` leaves the phone untouched; `Some(None)` clears it.
    pub phone_number: Option<Option<String>>,
}

impl PrivacyCorrectionPatch {
    pub fn field_names(&self) -> Vec<String> {
        let mut fields = Vec::with_capacity(3);
        if self.username.is_some() {
            fields.push("username".to_string());
        }
        if self.email.is_some() {
            fields.push("email".to_string());
        }
        if self.phone_number.is_some() {
            fields.push("phone_number".to_string());
        }
        fields
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrivacyErasureResult {
    pub already_completed: bool,
    pub credentials_deleted: u64,
    pub sessions_deleted: u64,
    pub personal_content_deleted: u64,
    pub contact_evidence_redacted: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyJob {
    pub id: i64,
    pub request_id: i32,
    pub universe_id: i64,
    pub user_id: i32,
    pub event_type: String,
    pub attempt_count: i32,
    pub lease_expires_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedExportArtifact {
    pub ciphertext: Vec<u8>,
    pub encryption_key_id: String,
    pub encryption_nonce: [u8; 12],
    pub plaintext_sha256: [u8; 32],
    pub plaintext_size: i64,
    pub expires_in_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportDeliveryGrant {
    /// Returned once. This value is never persisted by the repository.
    pub token: String,
    pub expires_at_unix: i64,
    /// Numbers of the files that the token opens.
    pub parts: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportDownload {
    pub ciphertext: Vec<u8>,
    pub encryption_key_id: String,
    pub encryption_nonce: [u8; 12],
    pub plaintext_sha256: [u8; 32],
    pub plaintext_size: i64,
    pub format_version: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyAuthGuard {
    Allowed,
    StaleEpoch,
    Restricted,
}

/// Default of `privacy_evidence_retention_months` in migration 118.
pub const PRIVACY_EVIDENCE_RETENTION_DEFAULT_MONTHS: i32 = 6;

/// Who lifts a processing restriction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyRestrictionReleaseActor {
    /// The restricted player, for their own account.
    Subject,
    Admin {
        user_id: i32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyRestrictionEventRow {
    pub id: i64,
    pub request_id: Option<i32>,
    pub action: String,
    pub actor_type: String,
    pub actor_user_id: Option<i32>,
    pub reason_code: String,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyRestrictionState {
    pub active: bool,
    pub restricted_at_unix: Option<i64>,
    /// False when nothing is restricted, and while the account is being or has
    /// been erased.
    pub release_allowed: bool,
    /// Newest first, at most 50.
    pub events: Vec<PrivacyRestrictionEventRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacyRetentionSettings {
    pub evidence_retention_months: i32,
    /// In how many months a request must be answered (PRV-018).
    pub request_due_months: i32,
    /// None while the default applies.
    pub changed_by_admin_id: Option<i32>,
    pub changed_at_unix: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacyRetentionResult {
    pub artifacts_purged: u64,
    pub request_payloads_redacted: u64,
    pub outbox_rows_deleted: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacyRetentionAudit {
    pub universe_id: Option<i64>,
    pub admin_user_id: Option<i32>,
    pub communication_evidence_redacted: u64,
    pub communication_events_deleted: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivacyError {
    InvalidInput(&'static str),
    NotFound,
    Forbidden,
    /// Staff decide on requests of others only.
    OwnRequest,
    Conflict(&'static str),
    CoolingOff,
    LegalHold,
    LeaseLost,
    DeliveryDenied,
    Database(String),
}

impl fmt::Display for PrivacyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => write!(formatter, "invalid privacy input: {message}"),
            Self::NotFound => formatter.write_str("privacy record was not found"),
            Self::Forbidden => formatter.write_str("privacy operation is forbidden"),
            Self::OwnRequest => formatter.write_str("staff cannot decide their own request"),
            Self::Conflict(message) => write!(formatter, "privacy conflict: {message}"),
            Self::CoolingOff => formatter.write_str("privacy cooling-off period has not elapsed"),
            Self::LegalHold => formatter.write_str("privacy request is under legal hold"),
            Self::LeaseLost => formatter.write_str("privacy worker lease was lost"),
            Self::DeliveryDenied => formatter.write_str("export delivery is unavailable"),
            Self::Database(message) => write!(formatter, "privacy database error: {message}"),
        }
    }
}

impl std::error::Error for PrivacyError {}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

/// Produce a domain-separated keyed SHA-256 digest for privacy evidence.
/// Callers persist only the returned digest and must not log the evidence or
/// pepper. The production pepper must be independently generated and at least
/// 256 bits.
pub fn privacy_evidence_digest(pepper: &[u8], evidence: &[u8]) -> Result<[u8; 32], PrivacyError> {
    if !(32..=1024).contains(&pepper.len()) {
        return Err(PrivacyError::InvalidInput(
            "privacy evidence pepper is invalid",
        ));
    }
    if evidence.is_empty() || evidence.len() > 4096 {
        return Err(PrivacyError::InvalidInput("privacy evidence is invalid"));
    }

    let mut key = [0u8; 64];
    if pepper.len() > key.len() {
        key[..32].copy_from_slice(&Sha256::digest(pepper));
    } else {
        key[..pepper.len()].copy_from_slice(pepper);
    }
    let mut inner_pad = [0x36u8; 64];
    let mut outer_pad = [0x5cu8; 64];
    for index in 0..key.len() {
        inner_pad[index] ^= key[index];
        outer_pad[index] ^= key[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(b"universus-privacy-evidence:v1\0");
    inner.update(evidence);
    let mut inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest.as_slice());
    let digest: [u8; 32] = outer.finalize().into();
    key.fill(0);
    inner_pad.fill(0);
    outer_pad.fill(0);
    inner_digest.fill(0);
    Ok(digest)
}

pub(crate) fn validate_reason_code(reason: &str) -> Result<(), PrivacyError> {
    if reason.trim().is_empty()
        || reason.len() > 100
        || !reason
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(PrivacyError::InvalidInput("reason code is invalid"));
    }
    Ok(())
}

pub(crate) fn fixed_array<const N: usize>(value: Vec<u8>) -> Result<[u8; N], PrivacyError> {
    value
        .try_into()
        .map_err(|_| PrivacyError::Database("invalid fixed-length digest metadata".to_string()))
}

/// Names the cause without the values of a row, which can be personal data.
pub(crate) fn database_error(error: impl std::error::Error) -> PrivacyError {
    let mut cause: Option<&dyn std::error::Error> = error.source();
    while let Some(source) = cause {
        if let Some(refused) = source.downcast_ref::<tokio_postgres::error::DbError>() {
            let code = refused.code().code();
            let mut text = format!("{error} {code}");
            for name in [refused.table(), refused.constraint()]
                .into_iter()
                .flatten()
            {
                text.push(' ');
                text.push_str(name);
            }
            // Mistakes in a statement and refusals that a trigger words itself.
            if code.starts_with("42") || code.starts_with("P0") {
                text.push_str(": ");
                text.push_str(refused.message());
            }
            return PrivacyError::Database(text);
        }
        cause = source.source();
    }
    PrivacyError::Database(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_evidence_digest_is_keyed_domain_separated_and_bounded() {
        let evidence = b"192.0.2.10";
        let first = privacy_evidence_digest(&[7u8; 32], evidence).unwrap();
        assert_eq!(
            first,
            privacy_evidence_digest(&[7u8; 32], evidence).unwrap()
        );
        assert_ne!(
            first,
            privacy_evidence_digest(&[8u8; 32], evidence).unwrap()
        );
        assert_ne!(
            first,
            privacy_evidence_digest(&[7u8; 32], b"192.0.2.11").unwrap()
        );
        assert!(privacy_evidence_digest(&[7u8; 31], evidence).is_err());
        assert!(privacy_evidence_digest(&[7u8; 32], &[]).is_err());
    }

    #[test]
    fn communication_contract_is_the_complete_four_by_five_matrix() {
        assert_eq!(PRIVACY_COMMUNICATION_CHANNELS.len(), 4);
        assert_eq!(PRIVACY_COMMUNICATION_CATEGORIES.len(), 5);
        assert!(privacy_communication_category_is_essential("security"));
        assert!(privacy_communication_category_is_essential("transactional"));
        assert!(!privacy_communication_category_is_essential("marketing"));
    }
}
