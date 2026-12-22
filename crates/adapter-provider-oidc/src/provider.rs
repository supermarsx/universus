//! One sign-in at one provider.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

use crate::config::{OauthEndpoints, ProviderConfig, ProviderKind};
use crate::http::{send, Outbound};
use crate::token::{self, Expected, KeySet};
use crate::ProviderError;

/// How long the provider's addresses and keys are used without asking again.
const KNOWLEDGE_KEPT: Duration = Duration::from_secs(3600);
/// Unknown keys are asked for at most this often.
const KEYS_PAUSE: Duration = Duration::from_secs(10);
/// How long ago a person may have signed in there when asked to do it again.
const FRESH_SECONDS: i64 = 300;
const MAX_GROUPS: usize = 1000;

/// Random values that tie a sign-in to one browser and one request.
pub struct SignInSecrets {
    pub state: Zeroizing<String>,
    pub nonce: Zeroizing<String>,
    /// PKCE verifier, 43 to 128 characters.
    pub verifier: Zeroizing<String>,
}

/// Who signed in at the provider.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderIdentity {
    pub issuer: String,
    /// The provider's own number of the person. It never changes, unlike the
    /// name and the address.
    pub subject: String,
    pub email: Option<String>,
    /// The provider says that it checked the address.
    pub email_verified: bool,
    /// A suggestion for a user name, unchecked.
    pub name: Option<String>,
    pub groups: Vec<String>,
}

impl std::fmt::Debug for ProviderIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "ProviderIdentity({})", self.issuer)
    }
}

#[derive(Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    userinfo_endpoint: Option<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
    code_challenge_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
}

#[derive(Default)]
struct Knowledge {
    discovery: Option<(Instant, Discovery)>,
    keys: Option<(Instant, KeySet)>,
    keys_asked: Option<Instant>,
}

pub struct Provider {
    config: ProviderConfig,
    outbound: Outbound,
    knowledge: Mutex<Knowledge>,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.config.fmt(formatter)
    }
}

impl Provider {
    pub fn new(config: ProviderConfig) -> Result<Self, String> {
        Ok(Self {
            outbound: config.outbound()?,
            config,
            knowledge: Mutex::default(),
        })
    }

    pub fn config(&self) -> &ProviderConfig {
        &self.config
    }

    /// Where to send the browser. `again` asks the provider to make the person
    /// sign in even if they are signed in there.
    pub async fn authorization_url(
        &self,
        secrets: &SignInSecrets,
        return_address: &str,
        again: bool,
    ) -> Result<String, ProviderError> {
        let endpoint = match &self.config.endpoints {
            Some(endpoints) => endpoints.authorization.clone(),
            None => self.discovery().await?.authorization_endpoint,
        };
        let mut url = self.outbound.checked(&endpoint)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(secrets.verifier.as_bytes()));
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", &self.config.client_id)
                .append_pair("redirect_uri", return_address)
                .append_pair("scope", &self.config.scopes)
                .append_pair("state", &secrets.state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
            if self.config.endpoints.is_none() {
                query.append_pair("nonce", &secrets.nonce);
            }
            match (again, self.config.kind) {
                (true, ProviderKind::Oidc) => {
                    query
                        .append_pair("prompt", "login")
                        .append_pair("max_age", "0");
                }
                (true, ProviderKind::Google | ProviderKind::Github) => {
                    query.append_pair("prompt", "select_account");
                }
                (true, ProviderKind::Discord) => {
                    query.append_pair("prompt", "consent");
                }
                (false, _) => {}
            }
        }
        Ok(url.into())
    }

    /// Exchanges the code from the return address and checks everything the
    /// provider says. `sender` is the `iss` parameter of that address.
    pub async fn identity(
        &self,
        code: &str,
        sender: Option<&str>,
        secrets: &SignInSecrets,
        return_address: &str,
        again: bool,
    ) -> Result<ProviderIdentity, ProviderError> {
        if code.is_empty() || code.len() > 4096 {
            return Err(ProviderError::Refused("code_malformed"));
        }
        match &self.config.endpoints {
            Some(endpoints) => {
                // GitHub documents no such parameter.
                let known = self.config.kind == ProviderKind::Discord;
                if known && sender.is_some_and(|sender| sender != self.config.issuer) {
                    return Err(ProviderError::Refused("wrong_issuer"));
                }
                let tokens = self
                    .exchange(&endpoints.token, true, code, secrets, return_address)
                    .await?;
                self.user(endpoints, &tokens).await
            }
            None => {
                let discovery = self.discovery().await?;
                let required = discovery.authorization_response_iss_parameter_supported;
                if sender.map_or(required, |sender| sender != self.config.issuer) {
                    return Err(ProviderError::Refused("wrong_issuer"));
                }
                let methods = &discovery.token_endpoint_auth_methods_supported;
                let in_body = methods.iter().any(|method| method == "client_secret_post");
                let tokens = self
                    .exchange(
                        &discovery.token_endpoint,
                        in_body,
                        code,
                        secrets,
                        return_address,
                    )
                    .await?;
                self.claims(&discovery, &tokens, secrets, again).await
            }
        }
    }

    async fn exchange(
        &self,
        address: &str,
        secret_in_body: bool,
        code: &str,
        secrets: &SignInSecrets,
        return_address: &str,
    ) -> Result<Tokens, ProviderError> {
        let ProviderConfig {
            client_id,
            client_secret,
            ..
        } = &self.config;
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", return_address),
            ("code_verifier", secrets.verifier.as_str()),
        ];
        let mut request = self
            .outbound
            .post(address)?
            .header("accept", "application/json");
        if secret_in_body {
            form.push(("client_id", client_id));
            form.push(("client_secret", client_secret));
        } else {
            let encode =
                |text: &str| url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
            let (id, secret): (String, String) = (encode(client_id), encode(client_secret));
            let mut header = reqwest::header::HeaderValue::from_str(&format!(
                "Basic {}",
                STANDARD.encode(format!("{id}:{secret}"))
            ))
            .map_err(|_| ProviderError::Refused("client_malformed"))?;
            header.set_sensitive(true);
            request = request.header("authorization", header);
        }
        let (status, body) = send(request.form(&form)).await?;
        let tokens: Tokens = serde_json::from_slice(&body)
            .map_err(|_| ProviderError::Refused("answer_malformed"))?;
        // GitHub reports errors with status 200.
        match tokens.error.as_deref() {
            Some("invalid_client" | "unauthorized_client" | "incorrect_client_credentials") => {
                Err(ProviderError::Unavailable("client_not_accepted"))
            }
            Some(_) => Err(ProviderError::Refused("code_not_accepted")),
            None if !status.is_success() => Err(ProviderError::Refused("code_not_accepted")),
            None => Ok(tokens),
        }
    }

    async fn claims(
        &self,
        discovery: &Discovery,
        tokens: &Tokens,
        secrets: &SignInSecrets,
        again: bool,
    ) -> Result<ProviderIdentity, ProviderError> {
        let id_token = tokens
            .id_token
            .as_deref()
            .ok_or(ProviderError::Refused("no_id_token"))?;
        let header = token::header(id_token)?;
        let mut keys = self.keys(&discovery.jwks_uri, false).await?;
        if !keys.knows(&header) {
            keys = self.keys(&discovery.jwks_uri, true).await?;
        }
        let mut claims = token::verify(
            id_token,
            &keys,
            &Expected {
                issuer: &self.config.issuer,
                issuer_aliases: self.config.issuer_aliases,
                client_id: &self.config.client_id,
                nonce: &secrets.nonce,
            },
        )?;
        let subject = subject(claims.get("sub"))?;
        if again && self.config.kind == ProviderKind::Oidc {
            let signed_in = claims.get("auth_time").and_then(Value::as_i64);
            if signed_in.is_none_or(|at| at < token::now() - FRESH_SECONDS) {
                return Err(ProviderError::Refused("not_signed_in_again"));
            }
        }

        let wanted = |claims: &Map<String, Value>| {
            claims.contains_key("email")
                // Staff can map groups to roles without a map in the settings.
                && (self.config.kind != ProviderKind::Oidc
                    || claims.contains_key(&self.config.groups_claim))
        };
        if let (false, Some(address), Some(access)) = (
            wanted(&claims),
            &discovery.userinfo_endpoint,
            &tokens.access_token,
        ) {
            let more: Map<String, Value> = self.fetch(address, access).await?;
            // Otherwise it would be about somebody else.
            if more.get("sub").and_then(Value::as_str) != Some(subject.as_str()) {
                return Err(ProviderError::Refused("wrong_subject"));
            }
            // An address and its check belong together.
            if !claims.contains_key("email") {
                claims.remove("email_verified");
            } else if more.contains_key("email") {
                claims.remove("email");
                claims.remove("email_verified");
            }
            for (name, value) in more {
                claims.entry(name).or_insert(value);
            }
        }
        let groups = match claims.get(&self.config.groups_claim) {
            Some(Value::Array(groups)) => groups
                .iter()
                .filter_map(Value::as_str)
                .take(MAX_GROUPS)
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };
        // Google writes the flag as text in some answers.
        let verified = match claims.get("email_verified") {
            Some(Value::Bool(verified)) => *verified,
            Some(Value::String(verified)) => verified == "true",
            _ => false,
        };
        Ok(self.person(
            subject,
            claims.get("email"),
            verified,
            claims.get("preferred_username").or(claims.get("nickname")),
            groups,
        ))
    }

    async fn user(
        &self,
        endpoints: &OauthEndpoints,
        tokens: &Tokens,
    ) -> Result<ProviderIdentity, ProviderError> {
        let access = tokens
            .access_token
            .as_deref()
            .ok_or(ProviderError::Refused("no_access_token"))?;
        let user: Map<String, Value> = self.fetch(&endpoints.user, access).await?;
        let subject = subject(user.get("id"))?;
        let Some(emails) = &endpoints.emails else {
            let verified = user.get("verified") == Some(&Value::Bool(true));
            return Ok(self.person(
                subject,
                user.get("email"),
                verified,
                user.get("username"),
                Vec::new(),
            ));
        };
        #[derive(Deserialize)]
        struct Address {
            email: Value,
            primary: bool,
            verified: bool,
        }
        let addresses: Vec<Address> = self.fetch(emails, access).await?;
        let primary = addresses.iter().find(|address| address.primary);
        Ok(self.person(
            subject,
            primary.map(|address| &address.email),
            primary.is_some_and(|address| address.verified),
            user.get("login"),
            Vec::new(),
        ))
    }

    fn person(
        &self,
        subject: String,
        email: Option<&Value>,
        verified: bool,
        name: Option<&Value>,
        groups: Vec<String>,
    ) -> ProviderIdentity {
        let text = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.len() <= 254)
                .map(str::to_string)
        };
        let email = text(email);
        ProviderIdentity {
            issuer: self.config.issuer.clone(),
            subject,
            email_verified: verified && email.is_some(),
            email,
            name: text(name),
            groups,
        }
    }

    async fn fetch<T: DeserializeOwned>(
        &self,
        address: &str,
        access_token: &str,
    ) -> Result<T, ProviderError> {
        let request = self
            .outbound
            .get(address)?
            .header("accept", "application/json")
            .bearer_auth(access_token);
        let (status, body) = send(request).await?;
        if !status.is_success() {
            return Err(ProviderError::Refused("access_not_accepted"));
        }
        serde_json::from_slice(&body).map_err(|_| ProviderError::Refused("answer_malformed"))
    }

    async fn discovery(&self) -> Result<Discovery, ProviderError> {
        if let Some((read, discovery)) = &self.knowledge().discovery {
            if read.elapsed() < KNOWLEDGE_KEPT {
                return Ok(discovery.clone());
            }
        }
        let address = format!(
            "{}/.well-known/openid-configuration",
            self.config.issuer.trim_end_matches('/')
        );
        let (status, body) = send(self.outbound.get(&address)?).await?;
        if !status.is_success() {
            return Err(ProviderError::Unavailable("no_discovery"));
        }
        let discovery: Discovery = serde_json::from_slice(&body)
            .map_err(|_| ProviderError::Refused("answer_malformed"))?;
        if discovery.issuer != self.config.issuer {
            return Err(ProviderError::Refused("wrong_issuer"));
        }
        let lacks_pkce = discovery
            .code_challenge_methods_supported
            .as_ref()
            .is_some_and(|methods| !methods.iter().any(|method| method == "S256"));
        if lacks_pkce {
            return Err(ProviderError::Refused("no_pkce"));
        }
        for address in [
            Some(&discovery.authorization_endpoint),
            Some(&discovery.token_endpoint),
            Some(&discovery.jwks_uri),
            discovery.userinfo_endpoint.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            self.outbound.checked(address)?;
        }
        self.knowledge().discovery = Some((Instant::now(), discovery.clone()));
        Ok(discovery)
    }

    /// The provider's keys. `missing` says that a token names an unknown one.
    async fn keys(&self, address: &str, missing: bool) -> Result<KeySet, ProviderError> {
        {
            let mut knowledge = self.knowledge();
            let asked = knowledge.keys_asked;
            if let Some((read, keys)) = &knowledge.keys {
                let paused = missing && asked.is_some_and(|at| at.elapsed() < KEYS_PAUSE);
                if paused || (!missing && read.elapsed() < KNOWLEDGE_KEPT) {
                    return Ok(keys.clone());
                }
            }
            if missing {
                knowledge.keys_asked = Some(Instant::now());
            }
        }
        let (status, body) = send(self.outbound.get(address)?).await?;
        if !status.is_success() {
            return Err(ProviderError::Unavailable("no_keys"));
        }
        let keys: KeySet = serde_json::from_slice(&body)
            .map_err(|_| ProviderError::Refused("answer_malformed"))?;
        self.knowledge().keys = Some((Instant::now(), keys.clone()));
        Ok(keys)
    }

    fn knowledge(&self) -> std::sync::MutexGuard<'_, Knowledge> {
        self.knowledge
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Deliberately without `Debug`.
#[derive(Deserialize)]
struct Tokens {
    access_token: Option<String>,
    id_token: Option<String>,
    error: Option<String>,
}

fn subject(value: Option<&Value>) -> Result<String, ProviderError> {
    let subject = match value {
        Some(Value::String(subject)) => subject.clone(),
        // GitHub numbers its users.
        Some(Value::Number(subject)) => subject
            .as_u64()
            .map(|subject| subject.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    };
    if subject.is_empty() || subject.len() > 255 || subject.chars().any(char::is_control) {
        return Err(ProviderError::Refused("no_subject"));
    }
    Ok(subject)
}

/// The host of an address, as a captcha names it.
pub fn host_of(address: &str) -> Option<String> {
    Url::parse(address)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
}
