//! Terms and minimum age (IDN-003).
//!
//! The operator sets both. Until then sign-up asks for the draft, which is
//! recorded as such, and accounts that exist are not asked to accept a text
//! that nobody has written.

use axum::http::StatusCode;
use platform_auth::{production_like_environment, runtime_environment, AcceptedTerms, LiveSession};
use serde::{Deserialize, Serialize};

use crate::auth_guard::refusal;
use crate::response::Rejection;

const DRAFT_VERSION: &str = "draft";
const DEFAULT_MINIMUM_AGE: i32 = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TermsSettings {
    pub version: String,
    pub minimum_age: i32,
    pub terms_url: String,
    pub privacy_url: String,
    /// The texts are placeholders.
    pub draft: bool,
    #[serde(skip)]
    missing: Vec<&'static str>,
}

/// What a form sends. Both boxes start empty.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TermsAnswer {
    pub accept_terms: bool,
    pub confirm_age: bool,
    /// What the page showed, so that nobody confirms something else.
    pub terms_version: Option<String>,
    pub minimum_age: Option<i32>,
}

impl TermsSettings {
    pub fn from_environment() -> Result<Self, String> {
        Self::read(|name| std::env::var(name).ok())
    }

    fn read(variable: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let mut missing = Vec::new();
        let mut setting = |name: &'static str| {
            let value = variable(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            if value.is_none() {
                missing.push(name);
            }
            value
        };
        let version = setting("TERMS_VERSION");
        let minimum_age = setting("MINIMUM_AGE");
        let terms_url = setting("TERMS_URL");
        let privacy_url = setting("PRIVACY_POLICY_URL");
        if version
            .as_ref()
            .is_some_and(|version| version.chars().count() > 50 || version == DRAFT_VERSION)
        {
            return Err("TERMS_VERSION must have at most 50 characters and not be draft".into());
        }
        let minimum_age = match minimum_age {
            None => DEFAULT_MINIMUM_AGE,
            Some(age) => age
                .parse()
                .ok()
                .filter(|age| (0..=99).contains(age))
                .ok_or("MINIMUM_AGE must be a number from 0 to 99")?,
        };
        for (name, address) in [
            ("TERMS_URL", &terms_url),
            ("PRIVACY_POLICY_URL", &privacy_url),
        ] {
            let valid = address.as_deref().is_none_or(|address| {
                (address.starts_with("https://") || is_local_path(address))
                    && !address.chars().any(char::is_whitespace)
            });
            if !valid {
                return Err(format!("{name} must start with https:// or be a path"));
            }
        }
        Ok(Self {
            draft: version.is_none(),
            version: version.unwrap_or_else(|| DRAFT_VERSION.to_string()),
            minimum_age,
            terms_url: terms_url.unwrap_or_else(|| "/terms".to_string()),
            privacy_url: privacy_url.unwrap_or_else(|| "/privacy-policy".to_string()),
            missing,
        })
    }

    /// Tells the operator at startup what nobody has decided yet.
    pub fn warn_operator(&self) {
        if self.missing.is_empty() {
            return;
        }
        let missing = self.missing.join(", ");
        if production_like_environment(&runtime_environment()) {
            tracing::error!(
                %missing,
                "ACTION NEEDED BEFORE PLAYERS SIGN UP: terms, privacy policy or minimum age are \
                 not set. Players see placeholder texts and accept a draft"
            );
        } else {
            tracing::warn!(%missing, "terms, privacy policy or minimum age are not set");
        }
    }

    /// What to record, or why not.
    pub fn confirm(&self, answer: &TermsAnswer) -> Result<AcceptedTerms, Rejection> {
        let refuse =
            |status, code, message: &str| Err(Rejection::from(refusal(status, code, message)));
        let shown = answer.terms_version.as_ref();
        if shown.is_some_and(|shown| *shown != self.version)
            || answer
                .minimum_age
                .is_some_and(|age| age != self.minimum_age)
        {
            return refuse(
                StatusCode::CONFLICT,
                "terms_changed",
                "The terms have changed. Load the page again and read them.",
            );
        }
        if !answer.accept_terms {
            return refuse(
                StatusCode::BAD_REQUEST,
                "terms_not_accepted",
                "Accept the terms to go on.",
            );
        }
        if !answer.confirm_age {
            return refuse(
                StatusCode::BAD_REQUEST,
                "age_not_confirmed",
                &format!(
                    "Confirm that you are at least {} years old.",
                    self.minimum_age
                ),
            );
        }
        Ok(AcceptedTerms {
            version: self.version.clone(),
            minimum_age: self.minimum_age,
        })
    }

    /// Whether an account has to be asked.
    pub fn outstanding(&self, accepted: Option<&AcceptedTerms>) -> bool {
        !self.draft
            && !accepted.is_some_and(|accepted| {
                accepted.version == self.version && accepted.minimum_age >= self.minimum_age
            })
    }
}

/// Refuses to play on without verified address or accepted terms.
pub fn require_conditions(session: &LiveSession) -> Result<(), Rejection> {
    let settings = TermsSettings::from_environment().map_err(|error| {
        tracing::error!(%error, "invalid terms settings");
        crate::response::service_unavailable("Account service is unavailable")
    })?;
    if settings.outstanding(session.conditions.accepted_terms.as_ref()) {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "terms_acceptance_required",
            "Accept the current terms to go on playing.",
        )
        .into());
    }
    if session.conditions.verification_overdue {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "verification_required",
            "Verify your email address to go on playing.",
        )
        .into());
    }
    Ok(())
}

/// A path on this site, which a browser cannot read as another host.
pub fn is_local_path(path: &str) -> bool {
    path.len() <= 500
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(values: &[(&str, &str)]) -> Result<TermsSettings, String> {
        TermsSettings::read(|name| {
            values
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn nothing_set_means_a_draft_that_existing_accounts_are_not_asked_for() {
        let draft = settings(&[]).unwrap();
        assert!(draft.draft && draft.missing.len() == 4);
        assert_eq!((draft.version.as_str(), draft.minimum_age), ("draft", 16));
        assert!(!draft.outstanding(None));
    }

    #[test]
    fn a_new_version_or_a_higher_age_is_asked_for_again() {
        let terms = settings(&[("TERMS_VERSION", "2"), ("MINIMUM_AGE", "16")]).unwrap();
        let accepted = |version: &str, minimum_age| {
            terms.outstanding(Some(&AcceptedTerms {
                version: version.to_string(),
                minimum_age,
            }))
        };
        assert!(terms.outstanding(None));
        assert!(accepted("1", 16));
        assert!(accepted("draft", 16));
        assert!(accepted("2", 13));
        assert!(!accepted("2", 16));
        assert!(!accepted("2", 18));
    }

    #[test]
    fn wrong_settings_are_errors() {
        for (name, value) in [
            ("MINIMUM_AGE", "young"),
            ("MINIMUM_AGE", "-1"),
            ("TERMS_VERSION", "draft"),
            ("TERMS_URL", "http://example.com/terms"),
            ("TERMS_URL", "//example.com/terms"),
            ("PRIVACY_POLICY_URL", "javascript:alert(1)"),
        ] {
            assert!(settings(&[(name, value)]).is_err(), "{name}={value}");
        }
    }

    #[test]
    fn local_paths_stay_on_this_site() {
        for path in ["/", "/overview?tab=1#top"] {
            assert!(is_local_path(path), "{path}");
        }
        for path in [
            "",
            "overview",
            "//evil.example",
            "/\\evil.example",
            "https://evil",
            "/a\nb",
        ] {
            assert!(!is_local_path(path), "{path:?}");
        }
    }
}
