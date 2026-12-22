//! Settings, from the environment only.

use std::time::Duration;

use zeroize::Zeroizing;

/// Needs the 30 days of data retention that Anthropic has by default. For an
/// organization without retention, set `claude-opus-5-5`.
pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-6";
const ANTHROPIC_ENDPOINT: &str = "https://api.anthropic.com/v1/messages";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Anthropic,
    /// Anything that speaks the common chat completions format.
    Generic,
}

impl ProviderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Generic => "generic",
        }
    }
}

#[derive(Clone)]
pub struct LlmConfig {
    pub provider: ProviderKind,
    pub model: String,
    pub endpoint: String,
    pub api_key: Option<Zeroizing<String>>,
    /// For a model in the own network. Addresses of the machine that hold
    /// credentials stay forbidden.
    pub allow_private: bool,
    pub timeout: Duration,
    /// Requests of all staff of a shard within 24 hours.
    pub daily_limit: i64,
    /// Of one answer, with what the model thinks before it.
    pub max_tokens: i64,
}

impl std::fmt::Debug for LlmConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LlmConfig")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("endpoint", &self.endpoint)
            .field("api_key", &self.api_key.as_ref().map(|_| "[redacted]"))
            .field("allow_private", &self.allow_private)
            .field("timeout", &self.timeout)
            .field("daily_limit", &self.daily_limit)
            .field("max_tokens", &self.max_tokens)
            .finish()
    }
}

impl LlmConfig {
    pub(crate) fn from_environment() -> Result<Option<Self>, String> {
        Self::read(|name| std::env::var(name).ok())
    }

    pub(crate) fn read(variable: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let text = |name: &str| {
            variable(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let provider = match text("ANTICHEAT_LLM_PROVIDER").as_deref() {
            None | Some("off") => return Ok(None),
            Some("anthropic") => ProviderKind::Anthropic,
            Some("generic") => ProviderKind::Generic,
            Some(_) => {
                return Err("ANTICHEAT_LLM_PROVIDER must be off, anthropic or generic".to_string())
            }
        };
        let api_key = match (
            text("ANTICHEAT_LLM_API_KEY"),
            text("ANTICHEAT_LLM_API_KEY_FILE"),
        ) {
            (Some(_), Some(_)) => {
                return Err(
                    "set ANTICHEAT_LLM_API_KEY or ANTICHEAT_LLM_API_KEY_FILE, not both".to_string(),
                )
            }
            (Some(key), None) => Some(Zeroizing::new(key)),
            (None, Some(path)) => {
                let content = Zeroizing::new(
                    std::fs::read_to_string(path)
                        .map_err(|_| "ANTICHEAT_LLM_API_KEY_FILE cannot be read".to_string())?,
                );
                Some(Zeroizing::new(content.trim().to_string()))
            }
            (None, None) => None,
        };
        let api_key = api_key.filter(|key| !key.is_empty());
        if provider == ProviderKind::Anthropic && api_key.is_none() {
            return Err("ANTICHEAT_LLM_API_KEY is required for anthropic".to_string());
        }
        let needed = |name: &str, default: &str| match (text(name), provider) {
            (Some(value), _) => Ok(value),
            (None, ProviderKind::Anthropic) => Ok(default.to_string()),
            (None, ProviderKind::Generic) => Err(format!("{name} is required for generic")),
        };
        let number = |name: &str, default: i64, least: i64, most: i64| match text(name) {
            None => Ok(default),
            Some(value) => value
                .parse::<i64>()
                .ok()
                .filter(|value| (least..=most).contains(value))
                .ok_or_else(|| format!("{name} must be from {least} to {most}")),
        };
        let allow_private = match text("ANTICHEAT_LLM_ALLOW_PRIVATE").as_deref() {
            None | Some("false") => false,
            Some("true") => true,
            Some(_) => return Err("ANTICHEAT_LLM_ALLOW_PRIVATE must be true or false".to_string()),
        };
        let config = Self {
            provider,
            model: needed("ANTICHEAT_LLM_MODEL", DEFAULT_ANTHROPIC_MODEL)?,
            endpoint: needed("ANTICHEAT_LLM_ENDPOINT", ANTHROPIC_ENDPOINT)?,
            api_key,
            allow_private,
            timeout: Duration::from_secs(number("ANTICHEAT_LLM_TIMEOUT_SECS", 60, 5, 120)? as u64),
            daily_limit: number("ANTICHEAT_LLM_DAILY_LIMIT", 50, 0, 1_000)?,
            max_tokens: number("ANTICHEAT_LLM_MAX_TOKENS", 8_000, 1_000, 32_000)?,
        };
        if config.model.len() > 200 {
            return Err("ANTICHEAT_LLM_MODEL is too long".to_string());
        }
        Ok(Some(config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(settings: &[(&str, &str)]) -> Result<Option<LlmConfig>, String> {
        LlmConfig::read(|name| {
            settings
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn it_is_off_until_a_provider_is_named() {
        assert!(read(&[]).unwrap().is_none());
        assert!(read(&[("ANTICHEAT_LLM_API_KEY", "k")]).unwrap().is_none());
        assert!(read(&[("ANTICHEAT_LLM_PROVIDER", "off")])
            .unwrap()
            .is_none());
        assert!(read(&[("ANTICHEAT_LLM_PROVIDER", "other")]).is_err());
        assert!(read(&[("ANTICHEAT_LLM_PROVIDER", "anthropic")]).is_err());
        assert!(read(&[("ANTICHEAT_LLM_PROVIDER", "generic")]).is_err());
    }

    #[test]
    fn the_key_is_never_printed() {
        let config = read(&[
            ("ANTICHEAT_LLM_PROVIDER", "anthropic"),
            ("ANTICHEAT_LLM_API_KEY", "very-secret"),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(config.model, "claude-opus-5-6");
        assert_eq!(config.daily_limit, 50);
        assert!(!format!("{config:?}").contains("very-secret"));
    }
}
