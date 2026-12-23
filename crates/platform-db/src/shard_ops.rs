//! Operating several shards: moving a universe from one to another, keeping what
//! is common to all of them the same, running migrations and showing their state
//! (SHD-015 to SHD-018).
//!
//! The admin API only writes down what staff want, in the directory. The sharding
//! service does it. It alone signs in as the owner of the databases, because the
//! other services may neither change evidence nor tables.

mod copy;
mod migrations;
mod moves;
mod numbers;
mod obstacles;
mod platform;
mod status;

pub use migrations::*;
pub use moves::*;
pub use numbers::*;
pub use status::*;

use tokio_postgres::error::SqlState;

use crate::{DirectoryError, LEASE_LOST};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveError {
    /// Trying again later may help.
    Database(String),
    /// Somebody has to change something first.
    Refused(String),
    /// Another process has taken over.
    LeaseLost,
}

impl std::fmt::Display for MoveError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(cause) | Self::Refused(cause) => formatter.write_str(cause),
            Self::LeaseLost => formatter.write_str("another process does this now"),
        }
    }
}

impl std::error::Error for MoveError {}

impl From<tokio_postgres::Error> for MoveError {
    fn from(error: tokio_postgres::Error) -> Self {
        let cause = match error.as_db_error() {
            Some(cause) => format!("{error}: {}", cause.message()),
            None => error.to_string(),
        };
        match error.code() {
            Some(code) if code.code() == LEASE_LOST => Self::LeaseLost,
            Some(
                &SqlState::UNIQUE_VIOLATION
                | &SqlState::FOREIGN_KEY_VIOLATION
                | &SqlState::CHECK_VIOLATION
                | &SqlState::NOT_NULL_VIOLATION
                | &SqlState::INSUFFICIENT_PRIVILEGE,
            ) => Self::Refused(cause),
            Some(code) if code.code() == "UV011" => Self::Refused(cause),
            _ => Self::Database(cause),
        }
    }
}

impl From<deadpool_postgres::PoolError> for MoveError {
    fn from(error: deadpool_postgres::PoolError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<DirectoryError> for MoveError {
    fn from(error: DirectoryError) -> Self {
        match error {
            DirectoryError::Refused(cause) => Self::Refused(cause),
            other => Self::Database(other.to_string()),
        }
    }
}
