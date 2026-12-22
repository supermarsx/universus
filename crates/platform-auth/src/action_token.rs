//! Tokens sent by email for password reset and address changes.
//!
//! A token is an HMAC of a random 256-bit event id. The database holds the
//! event id and the digest of the token. The gateway checks a token by its
//! digest; the email worker, which has the key, computes it when it writes the
//! message. A copy of the database alone yields no usable token.

use std::sync::Arc;

use rand_core::{OsRng, RngCore};
use zeroize::Zeroizing;

use crate::{base64url_encode, hmac_sha256, refresh_token_digest};

pub const ACTION_TOKEN_KEY_ENV: &str = "AUTH_ACTION_TOKEN_KEY";

#[derive(Clone)]
pub struct ActionTokenKey(Arc<Zeroizing<Vec<u8>>>);

impl std::fmt::Debug for ActionTokenKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ActionTokenKey([REDACTED])")
    }
}

/// A new event and the digest under which its token is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionTokenSeed {
    /// 64 lower-case hex digits, usable as `security_event:<id>`.
    pub event_id: String,
    pub token_digest: Vec<u8>,
}

impl ActionTokenKey {
    pub fn new(key: Vec<u8>) -> Result<Self, String> {
        if key.len() < 32 {
            return Err(format!(
                "{ACTION_TOKEN_KEY_ENV} must contain at least 32 bytes"
            ));
        }
        Ok(Self(Arc::new(Zeroizing::new(key))))
    }

    pub fn generate(&self, purpose: &str) -> ActionTokenSeed {
        let mut random = [0_u8; 32];
        OsRng.fill_bytes(&mut random);
        let event_id: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let token_digest = refresh_token_digest(&self.token(purpose, &event_id)).to_vec();
        ActionTokenSeed {
            event_id,
            token_digest,
        }
    }

    /// The token to write into the message for an event.
    pub fn token(&self, purpose: &str, event_id: &str) -> Zeroizing<String> {
        let message = format!("universus-action-token-v1\0{purpose}\0{event_id}");
        Zeroizing::new(base64url_encode(&hmac_sha256(&self.0, message.as_bytes())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_reproducible_only_with_the_key_and_purpose() {
        let key = ActionTokenKey::new(vec![1; 32]).unwrap();
        let seed = key.generate("password_reset");
        let token = key.token("password_reset", &seed.event_id);
        assert_eq!(refresh_token_digest(&token).to_vec(), seed.token_digest);
        assert_eq!((seed.event_id.len(), token.len()), (64, 43));
        assert_ne!(token, key.token("email_change", &seed.event_id));
        let other = ActionTokenKey::new(vec![2; 32]).unwrap();
        assert_ne!(token, other.token("password_reset", &seed.event_id));
        assert_ne!(seed, key.generate("password_reset"));
        assert!(ActionTokenKey::new(vec![1; 31]).is_err());
        assert!(!format!("{key:?}").contains('1'));
    }
}
