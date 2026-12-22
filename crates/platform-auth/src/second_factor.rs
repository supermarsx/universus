//! Time-based one-time codes (RFC 6238), recovery codes, and the encryption of
//! stored TOTP secrets.

use std::sync::Arc;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use sha1::Sha1;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const TOTP_STEP_SECONDS: i64 = 30;
pub const RECOVERY_CODE_COUNT: usize = 10;

const TOTP_SECRET_BYTES: usize = 20;
const RECOVERY_CODE_BYTES: usize = 10;
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn generate_totp_secret() -> Zeroizing<Vec<u8>> {
    random_bytes(TOTP_SECRET_BYTES)
}

/// The secret as authenticator apps accept it when typed by hand.
pub fn totp_secret_text(secret: &[u8]) -> Zeroizing<String> {
    Zeroizing::new(base32(secret))
}

/// The address shown as a QR code. It contains the secret.
pub fn totp_uri(issuer: &str, account: &str, secret: &[u8]) -> Zeroizing<String> {
    let issuer = percent_encode(issuer);
    Zeroizing::new(format!(
        "otpauth://totp/{issuer}:{}?secret={}&issuer={issuer}&algorithm=SHA1&digits=6&period={TOTP_STEP_SECONDS}",
        percent_encode(account),
        base32(secret),
    ))
}

/// The time step a code belongs to: the current one, one before or one after,
/// and later than every step already used. The caller must record the step
/// before accepting the code.
pub fn matching_totp_step(
    secret: &[u8],
    code: &str,
    unix_time: i64,
    last_used_step: i64,
) -> Option<i64> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let current = unix_time.div_euclid(TOTP_STEP_SECONDS);
    let mut found = None;
    for step in (current - 1..=current + 1).rev() {
        let matches = bool::from(totp_code(secret, step).as_bytes().ct_eq(code.as_bytes()));
        if matches && step > last_used_step {
            found = Some(step);
        }
    }
    found
}

pub fn totp_code(secret: &[u8], step: i64) -> String {
    let mut mac =
        <Hmac<Sha1> as Mac>::new_from_slice(secret).expect("HMAC accepts keys of every length");
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[19] & 0x0f);
    let number = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    format!("{:06}", number % 1_000_000)
}

/// Recovery codes with 80 random bits each, as `XXXX-XXXX-XXXX-XXXX`.
pub fn generate_recovery_codes() -> Vec<Zeroizing<String>> {
    (0..RECOVERY_CODE_COUNT)
        .map(|_| {
            let text = Zeroizing::new(base32(&random_bytes(RECOVERY_CODE_BYTES)));
            let groups: Vec<&str> = (0..4)
                .map(|index| &text[index * 4..index * 4 + 4])
                .collect();
            Zeroizing::new(groups.join("-"))
        })
        .collect()
}

/// A recovery code as it was issued, however it was typed. `None` if the text
/// cannot be one.
pub fn normalize_recovery_code(input: &str) -> Option<Zeroizing<String>> {
    if input.len() > 64 {
        return None;
    }
    let code: Zeroizing<String> = Zeroizing::new(
        input
            .chars()
            .filter(|character| !matches!(character, ' ' | '-'))
            .map(|character| character.to_ascii_uppercase())
            .collect(),
    );
    (code.len() == 16 && code.bytes().all(|byte| BASE32.contains(&byte))).then_some(code)
}

/// A secret encrypted for storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedSecret {
    pub key_id: String,
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

/// AES-256-GCM keys for stored secrets. The first key encrypts; all of them
/// decrypt, so a key can be replaced without locking anybody out.
#[derive(Clone)]
pub struct SecretKeyring {
    keys: Arc<Vec<(String, Zeroizing<Vec<u8>>)>>,
}

impl std::fmt::Debug for SecretKeyring {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<&str> = self.keys.iter().map(|(id, _)| id.as_str()).collect();
        formatter
            .debug_struct("SecretKeyring")
            .field("key_ids", &ids)
            .field("keys", &"[REDACTED]")
            .finish()
    }
}

impl SecretKeyring {
    /// Parses `id:base64-key[,older-id:base64-key]`. Errors never quote the value.
    pub fn parse(value: &str) -> Result<Self, String> {
        let mut keys: Vec<(String, Zeroizing<Vec<u8>>)> = Vec::new();
        for entry in value.split(',') {
            let (id, key) = entry
                .trim()
                .split_once(':')
                .ok_or("every key must be written as id:base64-key")?;
            if !(1..=64).contains(&id.len())
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                || keys.iter().any(|(known, _)| known == id)
            {
                return Err("key ids must be unique and use letters, digits, - and _".to_string());
            }
            let key = Zeroizing::new(
                STANDARD
                    .decode(key.trim())
                    .map_err(|_| "a key is not valid base64")?,
            );
            if key.len() != 32 {
                return Err("every key must have exactly 32 bytes".to_string());
            }
            keys.push((id.to_string(), key));
        }
        Ok(Self {
            keys: Arc::new(keys),
        })
    }

    /// `owner` binds the result to one account: it cannot be moved to another row.
    pub fn seal(&self, owner: &str, secret: &[u8]) -> Result<SealedSecret, String> {
        let (key_id, key) = self.keys.first().ok_or("no encryption key")?;
        let nonce = random_bytes(12);
        let ciphertext = Aes256Gcm::new_from_slice(key)
            .map_err(|_| "invalid encryption key")?
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: secret,
                    aad: owner.as_bytes(),
                },
            )
            .map_err(|_| "encryption failed")?;
        Ok(SealedSecret {
            key_id: key_id.clone(),
            nonce: nonce.to_vec(),
            ciphertext,
        })
    }

    pub fn open(&self, owner: &str, sealed: &SealedSecret) -> Result<Zeroizing<Vec<u8>>, String> {
        let (_, key) = self
            .keys
            .iter()
            .find(|(id, _)| *id == sealed.key_id)
            .ok_or("the key that encrypted this secret is not configured")?;
        if sealed.nonce.len() != 12 {
            return Err("stored nonce is invalid".to_string());
        }
        Aes256Gcm::new_from_slice(key)
            .map_err(|_| "invalid encryption key")?
            .decrypt(
                Nonce::from_slice(&sealed.nonce),
                Payload {
                    msg: &sealed.ciphertext,
                    aad: owner.as_bytes(),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| "stored secret cannot be decrypted".to_string())
    }
}

fn random_bytes(length: usize) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(vec![0_u8; length]);
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn base32(data: &[u8]) -> String {
    let mut text = String::with_capacity(data.len() * 8 / 5 + 1);
    let (mut buffer, mut bits) = (0_u32, 0);
    for byte in data {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            text.push(char::from(BASE32[(buffer >> bits) as usize & 31]));
        }
    }
    if bits > 0 {
        text.push(char::from(BASE32[(buffer << (5 - bits)) as usize & 31]));
    }
    text
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC_SECRET: &[u8] = b"12345678901234567890";

    fn key(byte: u8) -> String {
        STANDARD.encode([byte; 32])
    }

    #[test]
    fn codes_match_the_rfc_6238_vectors() {
        for (time, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_234_567_890, "005924"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(totp_code(RFC_SECRET, time / 30), code);
        }
    }

    #[test]
    fn a_code_is_valid_for_three_steps_and_never_again_once_used() {
        let now = 1_234_567_890;
        let step = now / 30;
        for offset in -2..=2 {
            let code = totp_code(RFC_SECRET, step + offset);
            let expected = (offset.abs() <= 1).then_some(step + offset);
            assert_eq!(matching_totp_step(RFC_SECRET, &code, now, 0), expected);
        }
        let code = totp_code(RFC_SECRET, step);
        assert_eq!(matching_totp_step(RFC_SECRET, &code, now, step), None);
        assert_eq!(matching_totp_step(RFC_SECRET, &code, now, step + 1), None);
        for malformed in ["", "12345", "1234567", "12345a", "١٢٣"] {
            assert_eq!(matching_totp_step(RFC_SECRET, malformed, now, 0), None);
        }
    }

    #[test]
    fn enrolment_address_is_readable_by_apps() {
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(
            totp_uri("Universus", "A b", RFC_SECRET).as_str(),
            "otpauth://totp/Universus:A%20b?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Universus&algorithm=SHA1&digits=6&period=30"
        );
    }

    #[test]
    fn recovery_codes_are_distinct_and_forgiving_to_type() {
        let codes = generate_recovery_codes();
        assert_eq!(codes.len(), 10);
        let distinct: std::collections::HashSet<&str> =
            codes.iter().map(|code| code.as_str()).collect();
        assert_eq!(distinct.len(), 10);
        let issued = normalize_recovery_code(&codes[0]).unwrap();
        let typed = codes[0].to_lowercase().replace('-', " ");
        assert_eq!(normalize_recovery_code(&typed), Some(issued));
        for invalid in ["", "123456", "AAAA-AAAA-AAAA-AAA1", "AAAA-AAAA-AAAA-AAAAA"] {
            assert!(normalize_recovery_code(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn sealed_secrets_are_bound_to_the_account_and_survive_rotation() {
        let old = SecretKeyring::parse(&format!("old:{}", key(1))).unwrap();
        let sealed = old.seal("account:1", RFC_SECRET).unwrap();
        assert!(!sealed
            .ciphertext
            .windows(4)
            .any(|window| window == &RFC_SECRET[..4]));
        assert!(old.open("account:2", &sealed).is_err());

        let rotated = SecretKeyring::parse(&format!("new:{},old:{}", key(2), key(1))).unwrap();
        assert_eq!(
            rotated.open("account:1", &sealed).unwrap().as_slice(),
            RFC_SECRET
        );
        assert_eq!(rotated.seal("account:1", b"x").unwrap().key_id, "new");
        let dropped = SecretKeyring::parse(&format!("new:{}", key(2))).unwrap();
        assert!(dropped.open("account:1", &sealed).is_err());
        assert!(!format!("{rotated:?}").contains(&key(1)));
    }

    #[test]
    fn unusable_keys_are_refused_without_quoting_them() {
        for value in [
            "".to_string(),
            "replace-me".to_string(),
            "a:c2hvcnQ=".to_string(),
            format!("a:{0},a:{0}", key(1)),
            format!("a b:{}", key(1)),
        ] {
            let error = SecretKeyring::parse(&value).unwrap_err();
            assert!(value.is_empty() || !error.contains(&value));
        }
    }
}
