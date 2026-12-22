//! Proof of work after repeated failures (IDN-031, IDN-032), and as another way
//! an optional third-party check (IDN-033).
//!
//! The browser looks for a number whose SHA-256 with the challenge begins with
//! enough zero bits. Nothing has to be seen, heard or solved by the person.
//! A challenge is signed, not stored: it names the form, the client and the time
//! it ends. Only solved ones are remembered, so that each works once.

use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::accounts::{AccountRepository, SessionSecurityConfig};
use crate::providers::SignInProviders;
use crate::response::Rejection;
use crate::routes::session_repository_error;

/// Failures before the first challenge.
pub const FREE_FAILURES: i32 = 3;
const LIFETIME_SECONDS: i64 = 300;
/// About a tenth of a second on a phone, doubled with every further failure.
const EASIEST_BITS: u32 = 16;
const HARDEST_BITS: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengeForm {
    Login,
    Register,
    Reset,
}

impl ChallengeForm {
    fn as_str(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::Register => "register",
            Self::Reset => "reset",
        }
    }
}

/// What a form sends back: a challenge with its number, or the answer of the
/// third-party check.
#[derive(Clone, Deserialize)]
pub struct ChallengeAnswer {
    #[serde(default)]
    token: String,
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    captcha: Option<String>,
}

pub struct ChallengeGate<'a> {
    pub accounts: &'a AccountRepository,
    pub security: &'a SessionSecurityConfig,
    pub providers: &'a SignInProviders,
    /// Address block of the client.
    pub client: Option<&'a str>,
}

impl ChallengeGate<'_> {
    /// Lets a request through after few failures or with a fresh answer.
    pub async fn pass(
        &self,
        form: ChallengeForm,
        failures: i32,
        answer: Option<&ChallengeAnswer>,
    ) -> Result<(), Rejection> {
        // Without a database an answer could be used twice, and only
        // development runs without one.
        if failures < FREE_FAILURES || !self.accounts.is_durable() {
            return Ok(());
        }
        let bits = difficulty(failures);
        if let Some(answer) = answer {
            let used = match &answer.captcha {
                Some(captcha) => self.captcha_is_good(form, captcha).await,
                None => self.is_solved(form, bits, answer),
            };
            if let Some(digest) = used {
                let fresh = self
                    .accounts
                    .use_challenge(&digest, LIFETIME_SECONDS * 2)
                    .await
                    .map_err(session_repository_error)?;
                if fresh {
                    return Ok(());
                }
            }
        }
        Err(self.challenge(form, bits))
    }

    fn challenge(&self, form: ChallengeForm, bits: u32) -> Rejection {
        let expires = unix_now() + LIFETIME_SECONDS;
        let content = format!(
            "{}.{bits}.{expires}.{}",
            form.as_str(),
            platform_auth::generate_secure_id()
        );
        let token = format!("{content}.{}", self.signature(&content));
        let captcha = self.providers.captcha().map(|captcha| {
            serde_json::json!({ "provider": captcha.provider, "siteKey": captcha.site_key })
        });
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "success": false,
                "code": "challenge_required",
                "error": "Your device has to do a short calculation first.",
                "challenge": {
                    "token": token,
                    "difficulty": bits,
                    "expiresInSeconds": LIFETIME_SECONDS,
                    "form": form.as_str(),
                    "captcha": captcha,
                },
            })),
        )
            .into_response()
            .into()
    }

    /// The digest under which a good answer is remembered.
    fn is_solved(
        &self,
        form: ChallengeForm,
        bits: u32,
        answer: &ChallengeAnswer,
    ) -> Option<Vec<u8>> {
        if answer.token.len() > 200 || answer.nonce.len() > 20 {
            return None;
        }
        let (content, signature) = answer.token.rsplit_once('.')?;
        let genuine: bool = self
            .signature(content)
            .as_bytes()
            .ct_eq(signature.as_bytes())
            .into();
        let mut parts = content.split('.');
        let (named, promised, expires) = (parts.next()?, parts.next()?, parts.next()?);
        let work = Sha256::digest(format!("{}:{}", answer.token, answer.nonce));
        let good = genuine
            && named == form.as_str()
            && promised.parse::<u32>().ok()? >= bits
            && expires.parse::<i64>().ok()? > unix_now()
            && leading_zero_bits(&work) >= promised.parse().ok()?;
        good.then(|| Sha256::digest(&answer.token).to_vec())
    }

    async fn captcha_is_good(&self, form: ChallengeForm, answer: &str) -> Option<Vec<u8>> {
        let captcha = self.providers.captcha()?;
        match captcha
            .accepts(answer, form.as_str(), self.providers.site_host())
            .await
        {
            Ok(true) => Some(Sha256::digest(format!("captcha:{answer}")).to_vec()),
            Ok(false) => None,
            // The calculation on the device is offered again and still works.
            Err(error) => {
                tracing::warn!(%error, "third-party check unavailable");
                None
            }
        }
    }

    fn signature(&self, content: &str) -> String {
        let client = self.client.unwrap_or("unavailable-peer");
        self.security
            .digest_labelled("challenge", &format!("{client}:{content}"))
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

fn difficulty(failures: i32) -> u32 {
    let more = u32::try_from(failures - FREE_FAILURES).unwrap_or(0);
    EASIEST_BITS.saturating_add(more).min(HARDEST_BITS)
}

fn leading_zero_bits(digest: &[u8]) -> u32 {
    let mut bits = 0;
    for byte in digest {
        bits += byte.leading_zeros();
        if *byte != 0 {
            break;
        }
    }
    bits
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_failures_mean_more_work_up_to_a_limit() {
        let bits: Vec<u32> = [3, 4, 5, 7, 100].map(difficulty).to_vec();
        assert_eq!(bits, [16, 17, 18, 20, 20]);
        assert_eq!(leading_zero_bits(&[0, 0, 0x0f, 0]), 20);
        assert_eq!(leading_zero_bits(&[0x80]), 0);
    }

    #[test]
    fn an_answer_counts_for_its_form_client_and_difficulty_only() {
        let accounts = AccountRepository::in_memory();
        let security = SessionSecurityConfig::from_environment().unwrap();
        let providers = SignInProviders::none();
        let gate = |client| ChallengeGate {
            accounts: &accounts,
            security: &security,
            providers: &providers,
            client: Some(client),
        };
        let token = |form: &str, bits: u32, lifetime: i64| {
            let content = format!("{form}.{bits}.{}.random", unix_now() + lifetime);
            format!("{content}.{}", gate("home").signature(&content))
        };
        let solve = |token: String, bits| {
            let nonce = (0_u64..)
                .map(|number| number.to_string())
                .find(|nonce| {
                    leading_zero_bits(&Sha256::digest(format!("{token}:{nonce}"))) >= bits
                })
                .unwrap();
            ChallengeAnswer {
                token,
                nonce,
                captcha: None,
            }
        };
        let good = solve(token("login", 8, 60), 8);
        let login = ChallengeForm::Login;
        assert!(gate("home").is_solved(login, 8, &good).is_some());
        assert!(gate("home").is_solved(login, 9, &good).is_none());
        assert!(gate("away").is_solved(login, 8, &good).is_none());
        assert!(gate("home")
            .is_solved(ChallengeForm::Register, 8, &good)
            .is_none());
        let late = solve(token("login", 8, -1), 8);
        assert!(gate("home").is_solved(login, 8, &late).is_none());
        let easier = ChallengeAnswer {
            token: good.token.replace("login.8.", "login.1."),
            ..good.clone()
        };
        assert!(gate("home").is_solved(login, 1, &easier).is_none());
        let unsolved = ChallengeAnswer {
            nonce: "x".to_string(),
            ..solve(token("login", 20, 60), 0)
        };
        assert!(gate("home").is_solved(login, 20, &unsolved).is_none());
    }
}
