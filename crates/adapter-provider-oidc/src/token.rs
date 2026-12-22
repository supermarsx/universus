//! ID tokens: signature, then every claim that ties the token to this sign-in.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::signature::{
    self, RsaPublicKeyComponents, UnparsedPublicKey, ECDSA_P256_SHA256_FIXED,
    ECDSA_P384_SHA384_FIXED, ED25519,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use subtle::ConstantTimeEq;

use crate::ProviderError;

const MAX_TOKEN_BYTES: usize = 64 * 1024;
const CLOCK_SKEW_SECONDS: i64 = 60;
/// A token comes straight from the provider, so it is new.
const MAX_AGE_SECONDS: i64 = 600;

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct KeySet {
    #[serde(default)]
    keys: Vec<Key>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Key {
    #[serde(default)]
    kty: String,
    kid: Option<String>,
    alg: Option<String>,
    #[serde(rename = "use")]
    purpose: Option<String>,
    crv: Option<String>,
    n: Option<String>,
    e: Option<String>,
    x: Option<String>,
    y: Option<String>,
}

pub(crate) struct Expected<'a> {
    pub(crate) issuer: &'a str,
    pub(crate) issuer_aliases: &'a [&'static str],
    pub(crate) client_id: &'a str,
    pub(crate) nonce: &'a str,
}

/// The names of key and algorithm in a token. They are not proved by anything.
#[derive(Debug, Deserialize)]
pub(crate) struct Header {
    alg: String,
    pub(crate) kid: Option<String>,
    #[serde(default)]
    crit: Option<Value>,
}

pub(crate) fn header(token: &str) -> Result<Header, ProviderError> {
    if token.len() > MAX_TOKEN_BYTES {
        return Err(ProviderError::Refused("token_malformed"));
    }
    let header: Header = token
        .split('.')
        .next()
        .and_then(decode)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or(ProviderError::Refused("token_malformed"))?;
    // Only signatures with a public key. With HS256 the "key" would be the
    // client secret, and with "none" there is none.
    let allowed = matches!(
        header.alg.as_str(),
        "RS256" | "RS384" | "RS512" | "PS256" | "PS384" | "PS512" | "ES256" | "ES384" | "EdDSA"
    );
    if !allowed || header.crit.is_some() {
        return Err(ProviderError::Refused("algorithm_not_allowed"));
    }
    Ok(header)
}

impl KeySet {
    /// Whether a key for this token is known. If not, the provider may have
    /// changed its keys.
    pub(crate) fn knows(&self, header: &Header) -> bool {
        self.candidates(header).next().is_some()
    }

    fn candidates<'a>(&'a self, header: &'a Header) -> impl Iterator<Item = &'a Key> {
        self.keys.iter().filter(move |key| {
            (header.kid.is_none() || key.kid == header.kid)
                && key
                    .purpose
                    .as_deref()
                    .is_none_or(|purpose| purpose == "sig")
                && key.alg.as_deref().is_none_or(|alg| alg == header.alg)
        })
    }
}

/// The claims of a token that this provider signed for this very sign-in.
pub(crate) fn verify(
    token: &str,
    keys: &KeySet,
    expected: &Expected<'_>,
) -> Result<Map<String, Value>, ProviderError> {
    let header = header(token)?;
    let malformed = ProviderError::Refused("token_malformed");
    let parts: Vec<&str> = token.split('.').collect();
    let &[head, body, signature] = parts.as_slice() else {
        return Err(malformed);
    };
    let signed = format!("{head}.{body}");
    let signature = decode(signature).ok_or(ProviderError::Refused("token_malformed"))?;
    let genuine = keys
        .candidates(&header)
        .any(|key| key.verifies(&header.alg, signed.as_bytes(), &signature));
    if !genuine {
        return Err(ProviderError::Refused("signature_invalid"));
    }
    let claims: Map<String, Value> = decode(body)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or(malformed)?;
    check_claims(&claims, expected, now())?;
    Ok(claims)
}

fn check_claims(
    claims: &Map<String, Value>,
    expected: &Expected<'_>,
    now: i64,
) -> Result<(), ProviderError> {
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    let time = |name: &str| claims.get(name).and_then(Value::as_f64).map(|at| at as i64);

    let issuer = text("iss").ok_or(ProviderError::Refused("wrong_issuer"))?;
    if issuer != expected.issuer && !expected.issuer_aliases.contains(&issuer) {
        return Err(ProviderError::Refused("wrong_issuer"));
    }
    let audiences: Vec<&str> = match claims.get("aud") {
        Some(Value::String(audience)) => vec![audience],
        Some(Value::Array(audiences)) => audiences.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !audiences.contains(&expected.client_id) {
        return Err(ProviderError::Refused("wrong_audience"));
    }
    // A token shared with others must name us as the one it was made for.
    let party = claims.get("azp").map(|party| party.as_str());
    let shared = audiences.len() > 1 && party.is_none();
    if shared || party.is_some_and(|party| party != Some(expected.client_id)) {
        return Err(ProviderError::Refused("wrong_audience"));
    }
    if time("exp").is_none_or(|at| at <= now - CLOCK_SKEW_SECONDS) {
        return Err(ProviderError::Refused("token_expired"));
    }
    let issued = time("iat").ok_or(ProviderError::Refused("token_expired"))?;
    if issued > now + CLOCK_SKEW_SECONDS
        || issued < now - MAX_AGE_SECONDS
        || time("nbf").is_some_and(|at| at > now + CLOCK_SKEW_SECONDS)
    {
        return Err(ProviderError::Refused("token_expired"));
    }
    let nonce = text("nonce").unwrap_or_default();
    if expected.nonce.is_empty() || !bool::from(nonce.as_bytes().ct_eq(expected.nonce.as_bytes())) {
        return Err(ProviderError::Refused("wrong_nonce"));
    }
    Ok(())
}

impl Key {
    fn verifies(&self, algorithm: &str, message: &[u8], signature: &[u8]) -> bool {
        let field = |field: &Option<String>| field.as_deref().and_then(decode);
        match (self.kty.as_str(), algorithm) {
            ("RSA", algorithm) => {
                let scheme = match algorithm {
                    "RS256" => &signature::RSA_PKCS1_2048_8192_SHA256,
                    "RS384" => &signature::RSA_PKCS1_2048_8192_SHA384,
                    "RS512" => &signature::RSA_PKCS1_2048_8192_SHA512,
                    "PS256" => &signature::RSA_PSS_2048_8192_SHA256,
                    "PS384" => &signature::RSA_PSS_2048_8192_SHA384,
                    "PS512" => &signature::RSA_PSS_2048_8192_SHA512,
                    _ => return false,
                };
                let (Some(n), Some(e)) = (field(&self.n), field(&self.e)) else {
                    return false;
                };
                RsaPublicKeyComponents { n, e }
                    .verify(scheme, message, signature)
                    .is_ok()
            }
            ("EC", "ES256" | "ES384") => {
                let (curve, size, scheme): (_, _, &dyn signature::VerificationAlgorithm) =
                    if algorithm == "ES256" {
                        ("P-256", 32, &ECDSA_P256_SHA256_FIXED)
                    } else {
                        ("P-384", 48, &ECDSA_P384_SHA384_FIXED)
                    };
                let (Some(x), Some(y)) = (field(&self.x), field(&self.y)) else {
                    return false;
                };
                if self.crv.as_deref() != Some(curve) || x.len() != size || y.len() != size {
                    return false;
                }
                UnparsedPublicKey::new(scheme, [&[4_u8][..], &x, &y].concat())
                    .verify(message, signature)
                    .is_ok()
            }
            ("OKP", "EdDSA") => {
                let Some(x) = field(&self.x) else {
                    return false;
                };
                self.crv.as_deref() == Some("Ed25519")
                    && UnparsedPublicKey::new(&ED25519, x)
                        .verify(message, signature)
                        .is_ok()
            }
            _ => false,
        }
    }
}

pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
