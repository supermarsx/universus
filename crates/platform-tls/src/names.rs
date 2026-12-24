//! Settings that have a new name. The old one is read for one more release, with
//! a warning. When both are set and differ, nobody can know which one is meant,
//! so that is an error and the program must not start.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

/// Address of the cache, `redis://` or `rediss://`. `None` if there is none.
pub fn cache_url() -> Result<Option<String>, String> {
    renamed("CACHE_URL", "REDIS_URL")
}

/// Address of the message broker, `amqp://` or `amqps://`. `None` if there is none.
pub fn message_broker_url() -> Result<Option<String>, String> {
    renamed("MESSAGE_BROKER_URL", "RABBITMQ_URL")
}

#[cfg(feature = "redis")]
pub(crate) const CACHE_AUTHORITY: (&str, &str) = ("CACHE_CA_FILE", "REDIS_CA_FILE");
#[cfg(feature = "amqp")]
pub(crate) const BROKER_AUTHORITY: (&str, &str) = ("MESSAGE_BROKER_CA_FILE", "RABBITMQ_CA_FILE");

/// The value of `new`, or of `old`. An empty value counts as none. No value is
/// ever repeated in a message, because addresses hold passwords.
pub(crate) fn renamed(new: &str, old: &str) -> Result<Option<String>, String> {
    let text = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let (chosen, is_old) = choose(new, old, text(new), text(old))?;
    if is_old {
        static WARNED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
        let mut warned = WARNED.lock().unwrap_or_else(PoisonError::into_inner);
        if warned.insert(old.to_string()) {
            tracing::warn!(
                "{old} is now called {new}. The old name stops working in the next release"
            );
        }
    }
    Ok(chosen)
}

/// The value, and whether it came from the old name alone.
fn choose(
    new: &str,
    old: &str,
    new_value: Option<String>,
    old_value: Option<String>,
) -> Result<(Option<String>, bool), String> {
    match (new_value, old_value) {
        (Some(new_value), Some(old_value)) if new_value != old_value => Err(format!(
            "{new} and {old} are both set and differ. Delete {old}, the name of before"
        )),
        (Some(value), _) => Ok((Some(value), false)),
        (None, Some(value)) => Ok((Some(value), true)),
        (None, None) => Ok((None, false)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_name_works_and_two_different_values_do_not() {
        let choose = |new: Option<&str>, old: Option<&str>| {
            super::choose("NEW", "OLD", new.map(Into::into), old.map(Into::into))
        };
        assert_eq!(choose(None, None), Ok((None, false)));
        assert_eq!(choose(Some("a"), None), Ok((Some("a".into()), false)));
        assert_eq!(choose(None, Some("a")), Ok((Some("a".into()), true)));
        assert_eq!(choose(Some("a"), Some("a")), Ok((Some("a".into()), false)));
        let error = choose(Some("amqp://u:hunter2@a"), Some("amqp://u:hunter3@a")).unwrap_err();
        assert!(error.contains("NEW") && error.contains("OLD"), "{error}");
        assert!(!error.contains("hunter"), "{error}");
    }

    /// The names are of this test only, so no other test sees them.
    #[test]
    fn it_reads_the_environment() {
        std::env::set_var("NAMES_TEST_OLD", " value ");
        std::env::set_var("NAMES_TEST_NEW", " ");
        let read = || renamed("NAMES_TEST_NEW", "NAMES_TEST_OLD");
        assert_eq!(read(), Ok(Some("value".to_string())));
        std::env::set_var("NAMES_TEST_NEW", "other");
        assert!(read().is_err());
    }
}
