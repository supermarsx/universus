//! A versioned envelope keeps earlier PHC hashes usable during migration.
//! Only the account gateway reads the key. It is never stored alongside the hash.
use super::{AuthError, Hasher, OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use base64::Engine;
use std::sync::OnceLock;
use zeroize::Zeroizing;

const PREFIX: &str = "uvp1:";
static KEY: OnceLock<Zeroizing<Vec<u8>>> = OnceLock::new();

fn decode(value: &str) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    const ERROR: &str = "AUTH_PASSWORD_PEPPER_BASE64 must encode exactly 32 random bytes";
    let key = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(value)
            .map_err(|_| ERROR)?,
    );
    if key.len() != 32 || key.iter().all(|b| *b == key[0]) {
        return Err(ERROR);
    }
    Ok(key)
}

/// Configure once before handling any requests. Reject malformed secrets.
pub fn configure_password_pepper() -> Result<(), &'static str> {
    let value = match std::env::var("AUTH_PASSWORD_PEPPER_BASE64") {
        Ok(value) if !value.is_empty() => Zeroizing::new(value),
        Ok(_) | Err(std::env::VarError::NotPresent) => return Ok(()),
        Err(_) => return Err("invalid password pepper encoding"),
    };
    KEY.set(decode(&value)?)
        .map_err(|_| "password pepper already configured")
}

fn pepper() -> Option<&'static [u8]> {
    KEY.get().map(|key| key.as_slice())
}

pub fn needs_password_pepper(stored: &str) -> bool {
    pepper().is_some() && stored.starts_with("$argon2")
}

/// Argon2id with a fresh random salt. Run on a password worker.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    hash(password, pepper())
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    verify(password, stored, pepper())
}

fn hash(password: &str, secret: Option<&[u8]>) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut OsRng);
    let prefix = if secret.is_some() { PREFIX } else { "" };
    Hasher {
        secret,
        ..Hasher::default()
    }
    .hash_password(password.as_bytes(), &salt)
    .map(|phc| format!("{prefix}{phc}"))
    .map_err(|_| AuthError::PasswordHashFailed)
}

fn verify(password: &str, stored: &str, key: Option<&[u8]>) -> bool {
    let (phc, secret) = match stored.strip_prefix(PREFIX) {
        Some(_) if key.is_none() => return false,
        Some(phc) => (phc, key),
        None => (stored, None),
    };
    let Ok(parsed) = PasswordHash::new(phc) else {
        return false;
    };
    Hasher {
        secret,
        ..Hasher::default()
    }
    .verify_password(password.as_bytes(), &parsed)
    .is_ok()
}

#[test]
fn distinct_salts_and_pepper_required() {
    let key = decode("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap();
    assert!(decode("invalid").is_err());
    assert!(decode("AQI=").is_err());
    let stored = hash("Secret42!", Some(&key)).unwrap();
    assert_ne!(stored, hash("Secret42!", Some(&key)).unwrap());
    assert!(verify("Secret42!", &stored, Some(&key)));
    assert!(!verify("Secret42!", &stored, None));
    assert!(!verify("Secret42!", &stored, Some(&[9; 32])));
    assert!(!verify("bad", &stored, Some(&key)));
    assert!(!verify(
        "Secret42!",
        stored.strip_prefix(PREFIX).unwrap(),
        None
    ));
    let old = hash("Secret42!", None).unwrap();
    assert!(verify("Secret42!", &old, Some(&key)));
}
