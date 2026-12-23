//! Who handles privacy requests: anybody with the right for the universe,
//! wherever the account of that person is.

use tokio_postgres::GenericClient;

use super::types::PrivacyError;
use crate::rbac::Vouched;
use crate::{StaffActor, StaffError};

/// A number alone stands for an account of this database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyStaff {
    user_id: i32,
    actor: Option<StaffActor>,
}

impl From<i32> for PrivacyStaff {
    fn from(user_id: i32) -> Self {
        Self {
            user_id,
            actor: None,
        }
    }
}

impl PrivacyStaff {
    /// `None` for an actor who is no person.
    pub fn of(actor: &StaffActor) -> Option<Self> {
        Some(Self {
            user_id: actor.user_id()?,
            actor: Some(actor.clone()),
        })
    }

    pub fn user_id(&self) -> i32 {
        self.user_id
    }

    /// Call it first in the transaction, and keep the result until the commit.
    pub(super) async fn enter(
        &self,
        transaction: &impl GenericClient,
    ) -> Result<Option<Vouched>, PrivacyError> {
        match &self.actor {
            Some(actor) => actor
                .vouched_in(transaction)
                .await
                .map_err(|refused| match refused {
                    StaffError::Busy(cause) | StaffError::Database(cause) => {
                        PrivacyError::Database(cause)
                    }
                    _ => PrivacyError::Forbidden,
                }),
            None => Ok(None),
        }
    }
}
