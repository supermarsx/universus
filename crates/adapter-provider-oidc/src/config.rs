//! Which providers are offered, from the environment.
//!
//! `OAUTH_<NAME>_...` with the names AUTHENTIK, GOOGLE, DISCORD, GITHUB and
//! OIDC (any other OpenID Connect provider). One is offered as soon as it has a
//! client id; an incomplete one is an error at startup.

use std::collections::BTreeMap;

use url::Url;
use zeroize::Zeroizing;

use crate::http::{is_this_machine, Outbound};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// OpenID Connect with discovery.
    Oidc,
    /// OpenID Connect that ignores `max_age` and allows only some prompts.
    Google,
    Discord,
    Github,
}

/// Fixed addresses of a provider without discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OauthEndpoints {
    pub authorization: String,
    pub token: String,
    pub user: String,
    /// GitHub lists addresses separately.
    pub emails: Option<String>,
}

#[derive(Clone)]
pub struct ProviderConfig {
    /// Part of the return address and of stored role grants.
    pub id: &'static str,
    pub kind: ProviderKind,
    /// Written on the button.
    pub label: String,
    pub client_id: String,
    pub client_secret: Zeroizing<String>,
    /// Exactly as the provider writes it. Together with the subject it names an
    /// identity, so changing it separates everybody from their accounts.
    pub issuer: String,
    /// Further values of `iss` that mean the same provider.
    pub issuer_aliases: &'static [&'static str],
    pub scopes: String,
    /// Hosts besides that of the issuer.
    pub hosts: Vec<String>,
    pub allow_private_addresses: bool,
    pub endpoints: Option<OauthEndpoints>,
    pub groups_claim: String,
    /// Staff role by group. Empty: the provider gives nobody a role.
    pub roles: BTreeMap<String, String>,
}

impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderConfig")
            .field("id", &self.id)
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

const NAMES: [(&str, &str); 5] = [
    ("authentik", "AUTHENTIK"),
    ("google", "GOOGLE"),
    ("discord", "DISCORD"),
    ("github", "GITHUB"),
    ("oidc", "OIDC"),
];

impl ProviderConfig {
    /// The configured providers, in the order of their buttons. Errors name the
    /// setting, never its value.
    pub fn all(variable: impl Fn(&str) -> Option<String>) -> Result<Vec<Self>, String> {
        let mut found = Vec::new();
        for (id, name) in NAMES {
            let setting = |suffix: &str| {
                variable(&format!("OAUTH_{name}_{suffix}"))
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            };
            let Some(client_id) = setting("CLIENT_ID") else {
                if setting("CLIENT_SECRET").is_some() {
                    return Err(format!("OAUTH_{name}_CLIENT_ID is missing"));
                }
                continue;
            };
            let config = Self::read(id, client_id, &setting)
                .map_err(|problem| format!("OAUTH_{name}_{problem}"))?;
            found.push(config);
        }
        Ok(found)
    }

    fn read(
        id: &'static str,
        client_id: String,
        setting: &impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let client_secret = setting("CLIENT_SECRET").ok_or("CLIENT_SECRET is missing")?;
        let mut config = Self {
            id,
            kind: ProviderKind::Oidc,
            label: String::new(),
            client_id,
            client_secret: Zeroizing::new(client_secret),
            issuer: String::new(),
            issuer_aliases: &[],
            scopes: "openid profile email".to_string(),
            hosts: Vec::new(),
            allow_private_addresses: false,
            endpoints: None,
            groups_claim: "groups".to_string(),
            roles: BTreeMap::new(),
        };
        match id {
            "google" => {
                config.kind = ProviderKind::Google;
                config.label = "Google".to_string();
                config.issuer = "https://accounts.google.com".to_string();
                config.issuer_aliases = &["accounts.google.com"];
                config.hosts = [
                    "oauth2.googleapis.com",
                    "openidconnect.googleapis.com",
                    "www.googleapis.com",
                ]
                .map(String::from)
                .to_vec();
            }
            "discord" => {
                config.kind = ProviderKind::Discord;
                config.label = "Discord".to_string();
                config.issuer = "https://discord.com".to_string();
                config.scopes = "identify email".to_string();
                config.endpoints = Some(OauthEndpoints {
                    authorization: "https://discord.com/oauth2/authorize".to_string(),
                    token: "https://discord.com/api/oauth2/token".to_string(),
                    user: "https://discord.com/api/v10/users/@me".to_string(),
                    emails: None,
                });
            }
            "github" => {
                config.kind = ProviderKind::Github;
                config.label = "GitHub".to_string();
                config.issuer = "https://github.com".to_string();
                config.scopes = "user:email".to_string();
                config.hosts = vec!["api.github.com".to_string()];
                config.endpoints = Some(OauthEndpoints {
                    authorization: "https://github.com/login/oauth/authorize".to_string(),
                    token: "https://github.com/login/oauth/access_token".to_string(),
                    user: "https://api.github.com/user".to_string(),
                    emails: Some("https://api.github.com/user/emails".to_string()),
                });
            }
            _ => {
                config.label = if id == "authentik" {
                    "authentik"
                } else {
                    "Single sign-on"
                }
                .to_string();
                config.issuer = setting("ISSUER").ok_or("ISSUER is missing")?;
                if let Some(scopes) = setting("SCOPES") {
                    if !scopes.split(' ').any(|scope| scope == "openid") {
                        return Err("SCOPES must contain openid".to_string());
                    }
                    config.scopes = scopes;
                }
                config.hosts = setting("EXTRA_HOSTS")
                    .unwrap_or_default()
                    .split(',')
                    .map(|host| host.trim().to_ascii_lowercase())
                    .filter(|host| !host.is_empty())
                    .collect();
                config.allow_private_addresses = match setting("ALLOW_PRIVATE_ADDRESSES").as_deref()
                {
                    None | Some("false") => false,
                    Some("true") => true,
                    Some(_) => {
                        return Err("ALLOW_PRIVATE_ADDRESSES must be true or false".to_string())
                    }
                };
                if let Some(claim) = setting("GROUPS_CLAIM") {
                    config.groups_claim = claim;
                }
                config.roles = parse_roles(&setting("ROLE_MAP").unwrap_or_default())?;
            }
        }
        if let Some(label) = setting("LABEL") {
            if label.chars().count() > 40 || label.chars().any(char::is_control) {
                return Err("LABEL must have at most 40 characters".to_string());
            }
            config.label = label;
        }
        config
            .outbound()
            .map_err(|error| format!("ISSUER: {error}"))?;
        Ok(config)
    }

    /// The client for this provider's hosts.
    pub(crate) fn outbound(&self) -> Result<Outbound, String> {
        let issuer = Url::parse(&self.issuer)
            .map_err(|_| "must be an address like https://id.example.com/".to_string())?;
        let host = issuer
            .host_str()
            .ok_or("must be an address like https://id.example.com/")?;
        if issuer.query().is_some() {
            return Err("must not contain a query".to_string());
        }
        if issuer.scheme() != "https" && !(self.allow_private_addresses && is_this_machine(&issuer))
        {
            return Err("must use https".to_string());
        }
        let mut hosts = self.hosts.clone();
        hosts.push(host.to_string());
        let outbound = Outbound::new(hosts, self.allow_private_addresses)?;
        outbound.checked(&self.issuer).map_err(|_| {
            "names a private address; that needs ALLOW_PRIVATE_ADDRESSES=true".to_string()
        })?;
        Ok(outbound)
    }
}

/// `group=role;another group=another_role`
fn parse_roles(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut roles = BTreeMap::new();
    for entry in text
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let (group, role) = entry
            .rsplit_once('=')
            .map(|(group, role)| (group.trim(), role.trim()))
            .filter(|(group, role)| !group.is_empty() && !role.is_empty())
            .ok_or("ROLE_MAP must be a list like moderators=mod;helpers=support")?;
        if role.eq_ignore_ascii_case("superadmin") || role == "*" {
            return Err("ROLE_MAP cannot give superadmin".to_string());
        }
        if roles.insert(group.to_string(), role.to_string()).is_some() {
            return Err("ROLE_MAP names a group twice".to_string());
        }
    }
    Ok(roles)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(settings: &[(&str, &str)]) -> Result<Vec<ProviderConfig>, String> {
        ProviderConfig::all(|name| {
            settings
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    const AUTHENTIK: [(&str, &str); 3] = [
        ("OAUTH_AUTHENTIK_CLIENT_ID", "id"),
        ("OAUTH_AUTHENTIK_CLIENT_SECRET", "very-secret"),
        (
            "OAUTH_AUTHENTIK_ISSUER",
            "https://id.example.com/application/o/universus/",
        ),
    ];

    #[test]
    fn nothing_is_offered_unless_it_is_configured() {
        assert_eq!(read(&[]).unwrap().len(), 0);
        assert_eq!(read(&[("OAUTH_GOOGLE_CLIENT_ID", " ")]).unwrap().len(), 0);
        let found = read(&[
            ("OAUTH_GITHUB_CLIENT_ID", "id"),
            ("OAUTH_GITHUB_CLIENT_SECRET", "secret"),
        ])
        .unwrap();
        assert_eq!((found.len(), found[0].id), (1, "github"));
        assert!(found[0].roles.is_empty());
    }

    #[test]
    fn incomplete_settings_are_named_without_their_values() {
        let error = read(&AUTHENTIK[..2]).unwrap_err();
        assert_eq!(error, "OAUTH_AUTHENTIK_ISSUER is missing");
        let error = read(&[("OAUTH_DISCORD_CLIENT_SECRET", "very-secret")]).unwrap_err();
        assert_eq!(error, "OAUTH_DISCORD_CLIENT_ID is missing");
        let shown = format!("{:?}", read(&AUTHENTIK).unwrap());
        assert!(!shown.contains("very-secret"));
    }

    #[test]
    fn the_issuer_must_be_public_and_https_unless_allowed() {
        let with = |issuer, private| {
            read(&[
                AUTHENTIK[0],
                AUTHENTIK[1],
                ("OAUTH_AUTHENTIK_ISSUER", issuer),
                ("OAUTH_AUTHENTIK_ALLOW_PRIVATE_ADDRESSES", private),
            ])
        };
        assert!(with("https://id.example.com/", "false").is_ok());
        assert!(with("https://192.168.1.5/", "true").is_ok());
        assert!(with("http://localhost:9000/", "true").is_ok());
        for (issuer, private) in [
            ("http://id.example.com/", "true"),
            ("http://localhost:9000/", "false"),
            ("https://192.168.1.5/", "false"),
            ("https://169.254.169.254/", "true"),
            ("id.example.com", "false"),
            ("https://id.example.com/", "yes"),
        ] {
            assert!(with(issuer, private).is_err(), "{issuer} {private}");
        }
    }

    #[test]
    fn role_mapping_never_names_superadmin() {
        let with = |map| {
            let mut settings = AUTHENTIK.to_vec();
            settings.push(("OAUTH_AUTHENTIK_ROLE_MAP", map));
            read(&settings).map(|found| found[0].roles.clone())
        };
        assert!(with("").unwrap().is_empty());
        let roles = with("Game mods=mod; helpers = support ;").unwrap();
        assert_eq!(roles["Game mods"], "mod");
        assert_eq!(roles["helpers"], "support");
        for map in [
            "a=superadmin",
            "a=SuperAdmin",
            "a=*",
            "a",
            "=mod",
            "a=",
            "a=mod;a=support",
        ] {
            assert!(with(map).is_err(), "{map}");
        }
    }
}
