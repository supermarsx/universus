use platform_auth::ActionTokenKey;

/// The key from which the codes for phone numbers are made. It is not the key
/// for links: the SMS service must not be able to make a password reset link.
pub const PHONE_CODE_KEY_ENV: &str = "COMMUNICATION_PHONE_CODE_KEY";
pub const LOCAL_PHONE_CODE_KEY: &str = "universus-local-phone-code-key-v1";

/// The token in the unsubscribe link of a message. It names the message and
/// proves that we wrote it, so it needs no row in the database. Ids repeat
/// across shards, so it names the shard as well.
pub fn unsubscribe_token(key: &ActionTokenKey, shard_id: &str, outbox_id: i64) -> String {
    let message = format!("{shard_id}.{outbox_id}");
    let proof = key.token("unsubscribe", &message);
    format!("{message}.{}", proof.as_str())
}

/// The shard and the message a token belongs to, if the token is genuine.
pub fn unsubscribe_message<'a>(key: &ActionTokenKey, token: &'a str) -> Option<(&'a str, i64)> {
    let (message, _) = token.rsplit_once('.')?;
    let (shard_id, id) = message.rsplit_once('.')?;
    let id: i64 = id.parse().ok().filter(|id| *id > 0)?;
    // Equal digests instead of equal texts, so that timing tells nothing.
    let digest = platform_auth::refresh_token_digest;
    (digest(&unsubscribe_token(key, shard_id, id)) == digest(token)).then_some((shard_id, id))
}

/// The six digits for a request to verify a phone number.
pub fn phone_code(key: &ActionTokenKey, event_id: &str) -> String {
    let digest = platform_auth::refresh_token_digest(&key.token("phone_code", event_id));
    let number = digest[..8]
        .iter()
        .fold(0_u64, |number, byte| number << 8 | u64::from(*byte));
    format!("{:06}", number % 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsubscribe_tokens_cannot_be_made_or_moved_without_the_key() {
        let key = ActionTokenKey::new(vec![1; 32]).unwrap();
        let other = ActionTokenKey::new(vec![2; 32]).unwrap();
        let token = unsubscribe_token(&key, "shard-1", 41);
        assert_eq!(unsubscribe_message(&key, &token), Some(("shard-1", 41)));
        assert_eq!(unsubscribe_message(&other, &token), None);
        let mac = token.rsplit_once('.').unwrap().1;
        for forged in [
            format!("shard-1.42.{mac}"),
            format!("shard-1.041.{mac}"),
            format!("shard-2.41.{mac}"),
            format!("41.{mac}"),
            "shard-1.41.".into(),
            "shard-1.41".into(),
            String::new(),
        ] {
            assert_eq!(unsubscribe_message(&key, &forged), None, "{forged}");
        }
    }

    #[test]
    fn a_code_has_six_digits_and_depends_on_the_key_and_the_request() {
        let key = ActionTokenKey::new(vec![1; 32]).unwrap();
        let code = phone_code(&key, "a");
        assert!(code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()));
        assert_eq!(code, phone_code(&key, "a"));
        assert_ne!(code, phone_code(&key, "b"));
        let other = ActionTokenKey::new(vec![2; 32]).unwrap();
        assert_ne!(code, phone_code(&other, "a"));
    }
}
