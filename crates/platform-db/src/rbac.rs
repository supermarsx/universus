//! Staff: roles, permissions, admin sessions and the audit log.
//!
//! Every change by staff goes through [`StaffAction`], which holds the
//! permission check, the step-up, the audit entry and the transaction. See its
//! documentation for the pattern and an example.

mod access;
mod action;
mod audit_log;
mod host;
mod host_players;
mod provider_roles;
mod roles;
mod site_address;

pub use access::*;
pub(crate) use action::Vouched;
pub use action::*;
pub use audit_log::*;
pub(crate) use audit_log::{without_secrets, write_mcp_token_entry};
pub use host_players::HostPlayer;
pub(crate) use provider_roles::remove_provider_roles;
pub use provider_roles::{ProviderRoles, PROVIDER_ROLE_HOURS};
pub use roles::*;
pub(crate) use roles::{check_mapped_roles, refuse_staff_action};

use tokio_postgres::error::SqlState;

use crate::PrivacyError;

/// SQLSTATE raised by step 138 when no superadmin would be left.
const LAST_SUPERADMIN: &str = "UV001";

/// Why a staff request was not carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaffError {
    /// The admin session is over, or the permission was taken away meanwhile.
    PermissionDenied,
    SessionRequired,
    StepUpRequired,
    AddressNotAllowed,
    /// Staff do not act on their own player account or their own rights.
    OwnAccount,
    /// Nor do they give anything to somebody who lives with them.
    OwnHousehold,
    /// The target is staff of the same or a higher rank.
    Outranked,
    /// The role contains something the person granting it does not hold.
    Escalation,
    LastSuperadmin,
    NotFound,
    /// A short code that names the conflict.
    Conflict(&'static str),
    /// A short code that names the invalid input.
    Invalid(&'static str),
    /// Undone because of a concurrent change. The same request may succeed.
    Busy(String),
    /// For logs only.
    Database(String),
}

impl StaffError {
    pub fn status(&self) -> u16 {
        match self {
            Self::PermissionDenied
            | Self::SessionRequired
            | Self::StepUpRequired
            | Self::AddressNotAllowed
            | Self::OwnAccount
            | Self::OwnHousehold
            | Self::Outranked
            | Self::Escalation => 403,
            Self::NotFound => 404,
            Self::LastSuperadmin | Self::Conflict(_) => 409,
            Self::Invalid(_) => 400,
            Self::Busy(_) | Self::Database(_) => 503,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::PermissionDenied => "permission_denied",
            Self::SessionRequired => "admin_session_required",
            Self::StepUpRequired => "step_up_required",
            Self::AddressNotAllowed => "address_not_allowed",
            Self::OwnAccount => "own_account",
            Self::OwnHousehold => "own_household",
            Self::Outranked => "target_outranks",
            Self::Escalation => "permission_not_held",
            Self::LastSuperadmin => "last_superadmin",
            Self::NotFound => "not_found",
            Self::Conflict(code) | Self::Invalid(code) => code,
            Self::Busy(_) => "busy",
            Self::Database(_) => "database_unavailable",
        }
    }

    /// The code for the audit log. Its readers need not have the right that the
    /// answer to one person depended on.
    pub fn recorded_code(&self) -> &'static str {
        match self.code() {
            "player_held" | "player_banned" => GIFT_NOT_POSSIBLE,
            code => code,
        }
    }
}

/// An account can get nothing now, for a reason that is not told: a legal hold,
/// or a ban. With a code of its own for a ban, this one would mean the hold.
pub(crate) const GIFT_NOT_POSSIBLE: &str = "gift_not_possible";

impl std::fmt::Display for StaffError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LastSuperadmin => formatter.write_str(
                "This account is the last superadmin. Give the role to somebody else first.",
            ),
            Self::Busy(cause) | Self::Database(cause) => formatter.write_str(cause),
            other => formatter.write_str(other.code()),
        }
    }
}

impl std::error::Error for StaffError {}

impl From<tokio_postgres::Error> for StaffError {
    fn from(error: tokio_postgres::Error) -> Self {
        if is_last_superadmin(&error) {
            return Self::LastSuperadmin;
        }
        let cause = match error.as_db_error() {
            Some(cause) => format!("{error}: {}", cause.message()),
            None => error.to_string(),
        };
        match error.code() {
            Some(
                &SqlState::T_R_DEADLOCK_DETECTED
                | &SqlState::T_R_SERIALIZATION_FAILURE
                | &SqlState::LOCK_NOT_AVAILABLE,
            ) => Self::Busy(cause),
            _ => Self::Database(cause),
        }
    }
}

impl From<deadpool_postgres::PoolError> for StaffError {
    fn from(error: deadpool_postgres::PoolError) -> Self {
        Self::Database(error.to_string())
    }
}

pub(crate) fn is_last_superadmin(error: &tokio_postgres::Error) -> bool {
    error
        .code()
        .is_some_and(|code| code.code() == LAST_SUPERADMIN)
}

/// Message of the conflict when the last superadmin asks to be erased or
/// restricted, which would leave nobody in charge.
pub const LAST_SUPERADMIN_PRIVACY_CONFLICT: &str =
    "the last superadmin cannot be restricted or erased; give the role to somebody else first";

/// Restricting or erasing an account takes its staff roles away (step 138).
pub(crate) fn staff_account_error(error: tokio_postgres::Error) -> PrivacyError {
    if is_last_superadmin(&error) {
        PrivacyError::Conflict(LAST_SUPERADMIN_PRIVACY_CONFLICT)
    } else {
        PrivacyError::Database(error.to_string())
    }
}

/// Tells the person early. The trigger decides in the end.
pub(crate) async fn refuse_last_superadmin(
    client: &impl tokio_postgres::GenericClient,
    user_id: i32,
) -> Result<(), PrivacyError> {
    let last: bool = client
        .query_one(
            "SELECT is_admin AND NOT EXISTS (
                SELECT 1 FROM users AS other
                WHERE other.is_admin AND other.id <> users.id AND NOT other.is_banned
             ) AS last
             FROM users WHERE id = $1",
            &[&user_id],
        )
        .await
        .map_err(|error| PrivacyError::Database(error.to_string()))?
        .get("last");
    if last {
        Err(PrivacyError::Conflict(LAST_SUPERADMIN_PRIVACY_CONFLICT))
    } else {
        Ok(())
    }
}
