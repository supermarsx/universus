//! Rules of the sign-in for MCP clients (MCP-001), shared by the site, where
//! the player agrees, and the MCP gateway, where the client gets its tokens.
//!
//! Follows the authorization part of the MCP specification of 2026-07-28: OAuth
//! 2.1 with PKCE (S256 only), resource indicators (RFC 8707), protected
//! resource metadata (RFC 9728), authorization server metadata (RFC 8414) and
//! the issuer in answers (RFC 9207). Only the player server takes part.

use std::collections::HashMap;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use platform_auth::{development_environment, public_site_url, runtime_environment};
use platform_policy::Server;
use sha2::{Digest, Sha256};
use url::{Host, Url};

/// Where the site asks the player.
pub const AUTHORIZE_PATH: &str = "/assistants/authorize";
const MAX_URI: usize = 2_000;
const MAX_VALUE: usize = 4_000;

/// The public addresses, as clients see them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// The MCP address. Tokens are for this resource and no other.
    pub resource: String,
    /// The authorization server: the origin of the MCP address.
    pub issuer: String,
    pub authorize: String,
    pub token: String,
    pub register: String,
    pub revoke: String,
    /// Where the metadata of the resource is.
    pub resource_metadata: String,
}

impl Endpoints {
    /// `development` allows `http` on this machine.
    pub fn new(mcp_url: &str, site_url: &str, development: bool) -> Result<Self, String> {
        let invalid = |why: &str| Err(format!("MCP_PUBLIC_URL {why}"));
        let resource = mcp_url.trim().trim_end_matches('/');
        let Ok(url) = Url::parse(resource) else {
            return invalid("must be an address like https://mcp.example.com/mcp");
        };
        if !(url.scheme() == "https" || development && is_loopback_http(&url)) {
            return invalid("must use https");
        }
        if url.path() == "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || has_login(&url)
            || url.as_str() != resource
        {
            return invalid("must be written plainly and end in the path of the server");
        }
        let issuer = url.origin().ascii_serialization();
        Ok(Self {
            resource: resource.to_string(),
            authorize: format!("{}{AUTHORIZE_PATH}", site_url.trim_end_matches('/')),
            token: format!("{resource}/oauth/token"),
            register: format!("{resource}/oauth/register"),
            revoke: format!("{resource}/oauth/revoke"),
            resource_metadata: format!(
                "{issuer}/.well-known/oauth-protected-resource{}",
                url.path()
            ),
            issuer,
        })
    }

    /// From `MCP_PUBLIC_URL` and `PUBLIC_SITE_URL`. `None` without the first:
    /// then there are only tokens made by hand.
    pub fn from_env() -> Result<Option<Self>, String> {
        let mcp_url = std::env::var("MCP_PUBLIC_URL").unwrap_or_default();
        if mcp_url.trim().is_empty() {
            return Ok(None);
        }
        let development = development_environment(&runtime_environment());
        Self::new(&mcp_url, &public_site_url()?, development).map(Some)
    }

    /// Whether a `resource` parameter means this server. Host and scheme may be
    /// in capitals.
    pub fn is_resource(&self, asked: &str) -> bool {
        asked.len() <= MAX_URI
            && Url::parse(asked).is_ok_and(|asked| asked.as_str() == self.resource)
    }
}

fn has_login(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

fn is_loopback_http(url: &Url) -> bool {
    url.scheme() == "http"
        && match url.host() {
            Some(Host::Domain(name)) => name == "localhost",
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        }
}

fn is_plain(text: &str) -> bool {
    text.bytes()
        .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'\\' | b'"' | b'<' | b'>'))
}

/// An address a client may be sent back to: `https`, or `http` on the player's
/// own machine. The specification allows nothing else.
pub fn is_redirect_uri(uri: &str) -> bool {
    uri.len() <= MAX_URI
        && is_plain(uri)
        && Url::parse(uri).is_ok_and(|url| {
            (url.scheme() == "https" && url.has_host() || is_loopback_http(&url))
                && url.fragment().is_none()
                && !has_login(&url)
        })
}

/// Whether the address leads to the player's own machine, where any program
/// can pretend to be the client.
pub fn is_local(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| is_loopback_http(&url))
}

pub fn host_of(uri: &str) -> Option<String> {
    Url::parse(uri).ok()?.host_str().map(str::to_string)
}

/// Exactly one of the registered addresses. Only the port of an address on the
/// player's own machine may differ: programs take a free one, and OAuth 2.1
/// (RFC 8252, section 7.3) demands that this works.
pub fn redirect_uri_matches(registered: &[String], asked: &str) -> bool {
    let without_port = |uri: &str| {
        let mut url = Url::parse(uri).ok()?;
        if !is_loopback_http(&url) {
            return None;
        }
        url.set_port(None).ok()?;
        Some(url)
    };
    is_redirect_uri(asked)
        && registered.iter().any(|known| {
            known == asked
                || without_port(known).is_some_and(|known| Some(known) == without_port(asked))
        })
}

/// The address with an answer for the client added to its query.
pub fn answer_uri(redirect_uri: &str, answer: &[(&str, &str)]) -> Option<String> {
    let mut url = Url::parse(redirect_uri).ok()?;
    url.query_pairs_mut().extend_pairs(answer);
    Some(url.into())
}

pub fn is_code_challenge(text: &str) -> bool {
    text.len() == 43 && URL_SAFE_NO_PAD.decode(text).is_ok()
}

/// The S256 challenge of a verifier, if that has the prescribed form.
pub fn challenge_of(verifier: &str) -> Option<String> {
    let valid = (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte));
    valid.then(|| URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)))
}

/// Parameters of a query or form. `None` if one is repeated, which OAuth
/// forbids because readers could disagree on which one counts. Empty ones are
/// left out.
pub fn parameters(form: &[u8]) -> Option<HashMap<String, String>> {
    let mut found = HashMap::new();
    for (name, value) in url::form_urlencoded::parse(form) {
        if value.len() > MAX_VALUE
            || found
                .insert(name.into_owned(), value.into_owned())
                .is_some()
        {
            return None;
        }
    }
    found.retain(|_, value| !value.is_empty());
    Some(found)
}

/// The name a client gives itself, fit to be shown: nothing invisible and
/// nothing that turns the direction of writing around.
pub fn shown_name(name: &str) -> String {
    let shown: String = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(*c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                    | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
        })
        .take(60)
        .collect();
    shown.trim().to_string()
}

/// What a client asks the player for. Its identity and return address are not
/// checked yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizationRequest {
    pub client_id: String,
    pub redirect_uri: String,
    pub state: Option<String>,
    rest: HashMap<String, String>,
}

/// What it may be granted, once the client is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub code_challenge: String,
    pub scopes: Vec<String>,
}

impl AuthorizationRequest {
    /// `None` if it does not even say whom the answer is for.
    pub fn read(query: &str) -> Option<Self> {
        let mut rest = parameters(query.as_bytes())?;
        Some(Self {
            client_id: rest.remove("client_id")?,
            redirect_uri: rest.remove("redirect_uri")?,
            state: rest.remove("state"),
            rest,
        })
    }

    /// The error is a code of OAuth, for the client.
    pub fn wanted(&self, endpoints: &Endpoints) -> Result<Wanted, &'static str> {
        let given = |name: &str| self.rest.get(name).map(String::as_str);
        match given("response_type") {
            Some("code") => {}
            Some(_) => return Err("unsupported_response_type"),
            None => return Err("invalid_request"),
        }
        // Left out, the method would be `plain`.
        let code_challenge = given("code_challenge")
            .filter(|text| {
                is_code_challenge(text) && given("code_challenge_method") == Some("S256")
            })
            .ok_or("invalid_request")?;
        if !given("resource").is_some_and(|asked| endpoints.is_resource(asked)) {
            return Err("invalid_target");
        }
        Ok(Wanted {
            code_challenge: code_challenge.to_string(),
            scopes: scopes_named(given("scope")).ok_or("invalid_scope")?,
        })
    }

    pub fn answer(&self, endpoints: &Endpoints, name: &str, value: &str) -> Option<String> {
        let mut answer = vec![(name, value)];
        if let Some(state) = &self.state {
            answer.push(("state", state));
        }
        answer.push(("iss", &endpoints.issuer));
        answer_uri(&self.redirect_uri, &answer)
    }
}

/// The scopes of a `scope` parameter, all of them without one. `None` if one
/// does not exist. `offline_access` is asked for by some clients to get a
/// refresh token, which every client gets.
fn scopes_named(asked: Option<&str>) -> Option<Vec<String>> {
    let known = crate::scopes(Server::Player);
    let everything = || known.iter().map(|(scope, _)| scope.to_string()).collect();
    let Some(asked) = asked else {
        return Some(everything());
    };
    let mut scopes: Vec<String> = Vec::new();
    for scope in asked.split(' ').filter(|scope| !scope.is_empty()) {
        if scope == "offline_access" {
            continue;
        }
        if !known.iter().any(|(known, _)| *known == scope) {
            return None;
        }
        if !scopes.iter().any(|known| known == scope) {
            scopes.push(scope.to_string());
        }
    }
    Some(if scopes.is_empty() {
        everything()
    } else {
        scopes
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoints() -> Endpoints {
        Endpoints::new(
            "https://mcp.example.com/mcp",
            "https://play.example.com",
            false,
        )
        .unwrap()
    }

    #[test]
    fn addresses_follow_from_the_two_public_ones() {
        let known = endpoints();
        assert_eq!(known.issuer, "https://mcp.example.com");
        assert_eq!(
            known.resource_metadata,
            "https://mcp.example.com/.well-known/oauth-protected-resource/mcp"
        );
        assert_eq!(
            known.authorize,
            "https://play.example.com/assistants/authorize"
        );
        assert_eq!(known.token, "https://mcp.example.com/mcp/oauth/token");
        for wrong in [
            "mcp.example.com/mcp",
            "http://mcp.example.com/mcp",
            "http://127.0.0.1:3020/mcp",
            "https://mcp.example.com",
            "https://mcp.example.com/mcp?x=1",
            "https://mcp.example.com/mcp#x",
            "https://a:b@mcp.example.com/mcp",
            "https://MCP.example.com/mcp",
        ] {
            assert!(
                Endpoints::new(wrong, "https://p.example", false).is_err(),
                "{wrong}"
            );
        }
        assert!(Endpoints::new("http://127.0.0.1:3020/mcp", "http://localhost", true).is_ok());
        assert!(Endpoints::new("http://mcp.example.com/mcp", "http://localhost", true).is_err());
    }

    #[test]
    fn only_this_server_is_the_resource() {
        let known = endpoints();
        assert!(known.is_resource("https://mcp.example.com/mcp"));
        assert!(known.is_resource("HTTPS://MCP.example.com/mcp"));
        for other in [
            "https://mcp.example.com",
            "https://mcp.example.com/mcp2",
            "https://mcp.example.com/mcp#a",
            "https://mcp.example.com:8443/mcp",
            "https://other.example/mcp",
            "",
        ] {
            assert!(!known.is_resource(other), "{other}");
        }
    }

    #[test]
    fn clients_return_over_https_or_to_the_same_machine() {
        for good in [
            "https://app.example/callback?x=1",
            "http://127.0.0.1:4711/callback",
            "http://[::1]/callback",
            "http://localhost/callback",
        ] {
            assert!(is_redirect_uri(good), "{good}");
        }
        for bad in [
            "http://app.example/callback",
            "http://localhost.app.example/callback",
            "http://127.0.0.1.app.example/callback",
            "http://0.0.0.0/callback",
            "https://app.example/callback#x",
            "https://good.example@app.example/callback",
            "https://good.example\\@app.example/callback",
            "javascript:alert(1)",
            "data:text/html,x",
            "myapp://callback",
            "//app.example/callback",
            "https://app.example/a b",
            "",
        ] {
            assert!(!is_redirect_uri(bad), "{bad}");
        }
    }

    #[test]
    fn a_return_address_matches_exactly_but_for_a_local_port() {
        let known = [
            "https://app.example/callback".to_string(),
            "http://127.0.0.1/callback".to_string(),
        ];
        for same in [
            "https://app.example/callback",
            "http://127.0.0.1/callback",
            "http://127.0.0.1:4711/callback",
        ] {
            assert!(redirect_uri_matches(&known, same), "{same}");
        }
        for other in [
            "https://app.example:8443/callback",
            "https://app.example/callback/",
            "https://app.example/callback?next=x",
            "https://APP.example/callback",
            "https://app.example/other",
            "https://sub.app.example/callback",
            "https://app.example/x/../callback",
            "http://localhost:4711/callback",
            "http://127.0.0.1:4711/callback?x=1",
            "http://127.0.0.1:4711/other",
            "http://app.example/callback",
        ] {
            assert!(!redirect_uri_matches(&known, other), "{other}");
        }
    }

    #[test]
    fn the_challenge_is_that_of_rfc_7636() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(challenge_of(verifier).as_deref(), Some(challenge));
        assert!(is_code_challenge(challenge));
        for wrong in [
            "",
            "short",
            &"a".repeat(129),
            &format!("{}=", "a".repeat(43)),
        ] {
            assert_eq!(challenge_of(wrong), None);
            assert!(!is_code_challenge(wrong));
        }
    }

    fn query(changes: &[(&str, Option<&str>)]) -> String {
        let mut all = vec![
            ("response_type", "code"),
            ("client_id", "c"),
            ("redirect_uri", "https://app.example/callback?a=1"),
            (
                "code_challenge",
                "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
            ),
            ("code_challenge_method", "S256"),
            ("resource", "https://mcp.example.com/mcp"),
            ("state", "a&b=c"),
        ];
        for (name, value) in changes {
            all.retain(|(known, _)| known != name);
            all.extend(value.map(|value| (*name, value)));
        }
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(all)
            .finish()
    }

    #[test]
    fn a_request_must_be_complete() {
        let known = endpoints();
        let judge = |changes: &[(&str, Option<&str>)]| {
            AuthorizationRequest::read(&query(changes))
                .unwrap()
                .wanted(&known)
        };
        let all = crate::scopes(Server::Player).len();
        assert_eq!(judge(&[]).unwrap().scopes.len(), all);
        assert_eq!(
            judge(&[("scope", Some("offline_access"))])
                .unwrap()
                .scopes
                .len(),
            all
        );
        let one = crate::scopes(Server::Player)[0].0;
        let asked = format!("{one} offline_access {one}");
        assert_eq!(judge(&[("scope", Some(&asked))]).unwrap().scopes, [one]);
        for (name, value, error) in [
            ("response_type", Some("token"), "unsupported_response_type"),
            ("response_type", None, "invalid_request"),
            ("code_challenge", None, "invalid_request"),
            ("code_challenge", Some("abc"), "invalid_request"),
            ("code_challenge_method", None, "invalid_request"),
            ("code_challenge_method", Some("plain"), "invalid_request"),
            ("resource", None, "invalid_target"),
            (
                "resource",
                Some("https://other.example/mcp"),
                "invalid_target",
            ),
            ("scope", Some("cases:read"), "invalid_scope"),
        ] {
            assert_eq!(judge(&[(name, value)]), Err(error), "{name} {value:?}");
        }
        for missing in ["client_id", "redirect_uri"] {
            assert_eq!(AuthorizationRequest::read(&query(&[(missing, None)])), None);
        }
        let twice = format!("{}&client_id=other", query(&[]));
        assert_eq!(AuthorizationRequest::read(&twice), None);
    }

    #[test]
    fn an_answer_keeps_the_query_and_names_the_issuer() {
        let request = AuthorizationRequest::read(&query(&[])).unwrap();
        assert_eq!(
            request.answer(&endpoints(), "code", "x y").unwrap(),
            "https://app.example/callback?a=1&code=x+y&state=a%26b%3Dc&iss=https%3A%2F%2Fmcp.example.com"
        );
    }

    #[test]
    fn a_name_shows_nothing_invisible() {
        assert_eq!(shown_name("  Good\u{202e}\u{200b}\nApp\u{0} "), "Good App");
        assert_eq!(shown_name(&"x".repeat(500)).len(), 60);
        assert_eq!(shown_name("\u{200b}"), "");
    }
}
