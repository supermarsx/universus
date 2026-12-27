//! What sets the admin site apart from the player site: a secret address, a
//! cookie of its own, and tokens for other audiences.

use crate::{sha256, split_csv, AuthConfig};

/// The cookie of the admin site. Its path is the secret address, so browsers do
/// not send it anywhere else.
pub const STAFF_COOKIE: &str = "universus_staff";
/// Set by the admin site on a sign-in at the API gateway, which then demands a
/// staff role and issues a token for the staff audiences.
pub const STAFF_SITE_HEADER: &str = "x-universus-staff-site";
/// Fixed mode sent by the shared admin proxy. Never contains a URL or secret path.
pub const SHARED_STAFF_HEADER: &str = "x-universus-shared-staff";
/// The state of the data on which a page of the admin site was built. The admin
/// API refuses a change of something that somebody else changed after it.
pub const SEEN_REVISION_HEADER: &str = "x-universus-seen-revision";
/// Audiences of tokens issued at the admin site.
pub const STAFF_TOKEN_AUDIENCES_ENV: &str = "AUTH_STAFF_TOKEN_AUDIENCES";

/// How services recognise the secret address without knowing it.
pub fn site_slug_digest(slug: &str) -> [u8; 32] {
    sha256(slug.as_bytes())
}

impl AuthConfig {
    /// The same signing keys, for tokens of the admin site. `None` if this
    /// issuer has no staff audiences; it then refuses staff sign-in. Local runs
    /// have one audience for everything.
    pub fn for_staff_site(&self, lifetime_seconds: i64) -> Option<Self> {
        let configured = std::env::var(STAFF_TOKEN_AUDIENCES_ENV).unwrap_or_default();
        self.with_staff_audiences(&configured, lifetime_seconds)
    }

    fn with_staff_audiences(&self, configured: &str, lifetime_seconds: i64) -> Option<Self> {
        let mut token_audiences = split_csv(configured);
        if token_audiences.is_empty() {
            if !self.legacy_hmac_enabled {
                return None;
            }
            token_audiences = self.token_audiences.clone();
        }
        Some(Self {
            token_audiences,
            jwt_expiry_seconds: lifetime_seconds,
            ..self.clone()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staff_tokens_need_audiences_of_their_own_outside_local_runs() {
        let local = AuthConfig::default();
        let staff = local.with_staff_audiences("", 60).unwrap();
        assert_eq!(staff.token_audiences, local.token_audiences);
        assert_eq!(staff.jwt_expiry_seconds, 60);
        let strict = AuthConfig {
            legacy_hmac_enabled: false,
            ..AuthConfig::default()
        };
        assert!(strict.with_staff_audiences(" , ", 60).is_none());
        let staff = strict.with_staff_audiences("a, b", 60).unwrap();
        assert_eq!(staff.token_audiences, ["a", "b"]);
    }
}
