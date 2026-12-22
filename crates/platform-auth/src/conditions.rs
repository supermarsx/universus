//! What an account must have done before it may go on playing (IDN-003,
//! IDN-005). One rule for every service that lets players in.

use crate::{AcceptedTerms, LiveSession};

/// Version of the terms while the operator has not set one.
pub const DRAFT_TERMS_VERSION: &str = "draft";
const DEFAULT_MINIMUM_AGE: i32 = 16;

/// The terms and the minimum age that the operator asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredTerms {
    pub version: String,
    pub minimum_age: i32,
}

impl RequiredTerms {
    /// From `TERMS_VERSION` and `MINIMUM_AGE`.
    pub fn from_environment() -> Result<Self, String> {
        Self::read(|name| std::env::var(name).ok())
    }

    pub fn read(variable: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let setting = |name: &str| {
            variable(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let version = setting("TERMS_VERSION");
        if version
            .as_ref()
            .is_some_and(|version| version.chars().count() > 50 || version == DRAFT_TERMS_VERSION)
        {
            return Err("TERMS_VERSION must have at most 50 characters and not be draft".into());
        }
        let minimum_age = match setting("MINIMUM_AGE") {
            None => DEFAULT_MINIMUM_AGE,
            Some(age) => age
                .parse()
                .ok()
                .filter(|age| (0..=99).contains(age))
                .ok_or("MINIMUM_AGE must be a number from 0 to 99")?,
        };
        Ok(Self {
            version: version.unwrap_or_else(|| DRAFT_TERMS_VERSION.to_string()),
            minimum_age,
        })
    }

    /// Nobody has written the terms yet.
    pub fn is_draft(&self) -> bool {
        self.version == DRAFT_TERMS_VERSION
    }

    /// Whether an account has to be asked.
    pub fn outstanding(&self, accepted: Option<&AcceptedTerms>) -> bool {
        !self.is_draft()
            && !accepted.is_some_and(|accepted| {
                accepted.version == self.version && accepted.minimum_age >= self.minimum_age
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingCondition {
    Terms,
    Verification,
}

impl MissingCondition {
    /// The code by which the site leads the player to what is missing.
    pub fn code(self) -> &'static str {
        match self {
            Self::Terms => "terms_acceptance_required",
            Self::Verification => "verification_required",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Terms => "Accept the current terms to go on playing.",
            Self::Verification => "Verify your email address to go on playing.",
        }
    }
}

impl LiveSession {
    /// What the account has to do first. An error means wrong settings.
    pub fn missing_condition(&self) -> Result<Option<MissingCondition>, String> {
        let terms = RequiredTerms::from_environment()?;
        Ok(
            if terms.outstanding(self.conditions.accepted_terms.as_ref()) {
                Some(MissingCondition::Terms)
            } else if self.conditions.verification_overdue {
                Some(MissingCondition::Verification)
            } else {
                None
            },
        )
    }
}
