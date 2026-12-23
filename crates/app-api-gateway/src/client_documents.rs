//! Reads what an MCP client publishes about itself at the address it uses as
//! its id (OAuth Client ID Metadata Documents, draft 00).
//!
//! The address comes from whoever wrote a link, so fetching it must not reach
//! anything of ours: only `https` on the usual port, only public addresses, no
//! redirects, and little time and space. The name is resolved here once, and
//! the connection goes to the addresses that were checked, so that a second
//! answer of the name server cannot lead elsewhere.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use platform_db::McpClient;
use platform_mcp::oauth::{is_redirect_uri, shown_name};
use reqwest::{header, Url};
use serde_json::Value;

const MAX_URL: usize = 500;
/// The draft recommends 5 KB. A long list of return addresses needs more.
const MAX_BYTES: usize = 16 * 1024;
const MAX_REDIRECT_URIS: usize = 50;
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long a document counts that says nothing about it, and the longest.
const KEPT_FOR: Duration = Duration::from_secs(300);
const KEPT_AT_MOST: Duration = Duration::from_secs(24 * 3_600);
const MAX_KEPT: usize = 500;

/// Why there is no usable document. For the log; players only hear that the
/// client is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not an address that may be an id.
    Address,
    /// The name leads to an address that is not public, or to none.
    NotPublic,
    Unreachable,
    /// Not a success: redirects are among these.
    Status,
    ContentType,
    TooLarge,
    Document,
}

#[derive(Default)]
pub struct ClientDocuments {
    known: Mutex<HashMap<String, (Instant, McpClient)>>,
}

impl ClientDocuments {
    /// The document, if it was read a short time ago.
    pub fn known(&self, client_id: &str) -> Option<McpClient> {
        self.locked()
            .get(client_id)
            .filter(|(until, _)| *until > Instant::now())
            .map(|(_, client)| client.clone())
    }

    /// Remembers a document. Errors are not remembered, as the draft demands.
    pub fn remember(&self, client: McpClient, keep: Duration) {
        let mut known = self.locked();
        let now = Instant::now();
        if known.len() >= MAX_KEPT {
            known.retain(|_, (until, _)| *until > now);
        }
        if known.len() >= MAX_KEPT {
            known.clear();
        }
        known.insert(
            client.client_id.clone(),
            (now + keep.min(KEPT_AT_MOST), client),
        );
    }

    pub async fn fetch(&self, client_id: &str) -> Result<McpClient, Refusal> {
        let url = document_address(client_id).ok_or(Refusal::Address)?;
        let host = url.host_str().ok_or(Refusal::Address)?.to_string();
        let addresses = tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((&*host, 443)))
            .await
            .map_err(|_| Refusal::Unreachable)?
            .map_err(|_| Refusal::Unreachable)?
            .collect();
        let connection = connection(&host, public_only(addresses)?, true)?;
        let (bytes, keep) = download(&connection, url).await?;
        let client = read(client_id, &bytes).ok_or(Refusal::Document)?;
        self.remember(client.clone(), keep);
        Ok(client)
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Instant, McpClient)>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether a client id is of the kind that is an address.
pub fn is_document_address(client_id: &str) -> bool {
    document_address(client_id).is_some()
}

fn document_address(client_id: &str) -> Option<Url> {
    if client_id.len() > MAX_URL || !client_id.bytes().all(|byte| byte.is_ascii_graphic()) {
        return None;
    }
    let url = Url::parse(client_id).ok()?;
    // Parsing resolves `.` and `..`, so these are looked for in the original.
    let path = client_id.split('?').next()?.to_ascii_lowercase();
    let plain = !path.contains('\\')
        && !["%2f", "%5c"].iter().any(|code| path.contains(code))
        && !path
            .replace("%2e", ".")
            .split('/')
            .any(|part| part == "." || part == "..");
    (plain
        && client_id.starts_with("https://")
        && url.domain().is_some_and(|name| name.contains('.'))
        && url.port().is_none()
        && url.path() != "/"
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

/// All of them must be public: one that is not shows that the name is a trap.
fn public_only(addresses: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, Refusal> {
    if addresses.is_empty() || !addresses.iter().all(|address| is_public(address.ip())) {
        return Err(Refusal::NotPublic);
    }
    Ok(addresses)
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let [a, b, c, _] = address.octets();
            !(matches!(a, 0 | 10 | 127)
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..32).contains(&b))
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 192 && b == 88 && c == 99)
                || (a == 192 && b == 168)
                || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113))
        }
        // Only what is handed out on the internet, without the parts that wrap
        // another address (6to4, Teredo) or are for examples. Addresses that
        // wrap an IPv4 address in another way are outside of 2000::/3.
        IpAddr::V6(address) => {
            let [a, b, ..] = address.segments();
            (0x2000..0x4000).contains(&a)
                && !(a == 0x2001 && b < 0x200)
                && !(a == 0x2001 && b == 0xdb8)
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

/// Goes to these addresses and nowhere else, whatever the name says later.
fn connection(
    host: &str,
    addresses: Vec<SocketAddr>,
    https_only: bool,
) -> Result<reqwest::Client, Refusal> {
    reqwest::Client::builder()
        .https_only(https_only)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(TIMEOUT)
        .resolve_to_addrs(host, &addresses)
        .user_agent("mcp-authorization-server")
        .build()
        .map_err(|_| Refusal::Unreachable)
}

async fn download(client: &reqwest::Client, url: Url) -> Result<(Vec<u8>, Duration), Refusal> {
    let mut response = client
        .get(url)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| Refusal::Unreachable)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(Refusal::Status);
    }
    let text = |name| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let kind = text(header::CONTENT_TYPE);
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if kind != "application/json" && !(kind.starts_with("application/") && kind.ends_with("+json"))
    {
        return Err(Refusal::ContentType);
    }
    let keep = keep_for(&text(header::CACHE_CONTROL));
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Refusal::Unreachable)? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err(Refusal::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((bytes, keep))
}

fn keep_for(cache_control: &str) -> Duration {
    let mut keep = KEPT_FOR;
    for directive in cache_control.split(',').map(str::trim) {
        if matches!(directive, "no-store" | "no-cache") {
            return Duration::ZERO;
        }
        if let Some(seconds) = directive.strip_prefix("max-age=") {
            keep = Duration::from_secs(seconds.parse().unwrap_or(0));
        }
    }
    keep
}

/// Only clients without a secret: nobody else can prove who they are here, and
/// one that says it would must not be let in without.
fn read(client_id: &str, bytes: &[u8]) -> Option<McpClient> {
    let document: Value = serde_json::from_slice(bytes).ok()?;
    let name = shown_name(document["client_name"].as_str()?);
    let redirect_uris: Vec<String> = document["redirect_uris"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|uri| is_redirect_uri(uri))
        .take(MAX_REDIRECT_URIS)
        .map(str::to_string)
        .collect();
    let method = &document["token_endpoint_auth_method"];
    let grants = &document["grant_types"];
    let usable = document["client_id"] == client_id
        && !name.is_empty()
        && !redirect_uris.is_empty()
        && (method.is_null() || method == "none")
        && document["client_secret"].is_null()
        && (grants.is_null()
            || grants
                .as_array()
                .is_some_and(|grants| grants.iter().any(|grant| grant == "authorization_code")));
    usable.then(|| McpClient {
        client_id: client_id.to_string(),
        name,
        redirect_uris,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::Router;
    use serde_json::json;

    const ID: &str = "https://app.example/oauth/client.json";

    #[test]
    fn only_plain_https_addresses_with_a_path_are_ids() {
        assert!(is_document_address(ID));
        assert!(is_document_address("https://app.example/a?v=1"));
        for bad in [
            "http://app.example/client.json",
            "https://app.example",
            "https://app.example/",
            "https://app.example:8443/client.json",
            "https://app.example/client.json#x",
            "https://a:b@app.example/client.json",
            "https://app.example/a/../client.json",
            "https://app.example/a/%2e%2E/client.json",
            "https://app.example/a%2fclient.json",
            "https://app.example\\client.json",
            "https://127.0.0.1/client.json",
            "https://2130706433/client.json",
            "https://0x7f.1/client.json",
            "https://[::1]/client.json",
            "https://[::ffff:10.0.0.1]/client.json",
            "https://localhost/client.json",
            "https://postgres/client.json",
            "file:///etc/passwd",
            "uvd_abc",
        ] {
            assert!(!is_document_address(bad), "{bad}");
        }
    }

    /// Whoever names the address writes the document.
    #[test]
    fn a_document_that_hides_its_depth_is_no_document() {
        let body = |extra: &str| {
            format!(
                r#"{{"client_id":"{ID}","client_name":"App","redirect_uris":["http://127.0.0.1/back"],"extra":{extra}}}"#
            )
        };
        assert!(read(ID, body("1").as_bytes()).is_some());
        assert!(read(ID, body(&platform_testkit::hidden_nesting()).as_bytes()).is_none());
    }

    #[test]
    fn addresses_that_are_not_public_are_refused() {
        for inside in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:10.0.0.1",
            "::ffff:8.8.8.8",
            "64:ff9b::a00:1",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "ff02::1",
            "2001::1",
            "2001:db8::1",
            "2002:a00:1::1",
        ] {
            assert!(!is_public(inside.parse().unwrap()), "{inside}");
        }
        for outside in ["8.8.8.8", "172.32.0.1", "100.128.0.1", "2606:4700::1111"] {
            assert!(is_public(outside.parse().unwrap()), "{outside}");
        }
        let address = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 443);
        assert!(public_only(vec![address("8.8.8.8")]).is_ok());
        for trap in [vec![], vec![address("8.8.8.8"), address("127.0.0.1")]] {
            assert_eq!(public_only(trap), Err(Refusal::NotPublic));
        }
    }

    /// Needs no network: such names are answered on the machine itself.
    #[tokio::test]
    async fn a_name_that_leads_inside_is_not_followed() {
        let documents = ClientDocuments::default();
        for name in [
            "https://localhost./client.json",
            "https://a.localhost/client.json",
        ] {
            let refused = documents.fetch(name).await.unwrap_err();
            assert!(
                matches!(
                    refused,
                    Refusal::NotPublic | Refusal::Unreachable | Refusal::Address
                ),
                "{name}: {refused:?}"
            );
            assert_eq!(documents.known(name), None);
        }
    }

    fn document() -> Value {
        json!({"client_id": ID, "client_name": "App", "redirect_uris": ["https://app.example/back"]})
    }

    /// The same client as for a real document, but for `https`, at a server here.
    #[tokio::test]
    async fn a_download_has_limits() {
        let json = [("content-type", "application/json")];
        let app = Router::new()
            .route(
                "/good",
                get(move || async move { (json, document().to_string()) }),
            )
            .route(
                "/moved",
                get(|| async { (StatusCode::FOUND, [("location", "/good")]).into_response() }),
            )
            .route("/html", get(|| async { document().to_string() }))
            .route(
                "/large",
                get(move || async move { (json, "x".repeat(MAX_BYTES + 1)) }),
            )
            .route(
                "/slow",
                get(|| async { tokio::time::sleep(Duration::from_secs(30)).await }),
            );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(
            axum::Server::from_tcp(listener)
                .unwrap()
                .serve(app.into_make_service()),
        );
        // The name exists nowhere: only the pinned address answers.
        let client = connection("app.example", vec![address], false).unwrap();
        let ask = |path: &str| {
            let url = format!("http://app.example:{}{path}", address.port());
            download(&client, url.parse().unwrap())
        };
        let (bytes, keep) = ask("/good").await.unwrap();
        assert_eq!(
            (read(ID, &bytes).unwrap().name, keep),
            ("App".into(), KEPT_FOR)
        );
        for (path, refusal) in [
            ("/moved", Refusal::Status),
            ("/missing", Refusal::Status),
            ("/html", Refusal::ContentType),
            ("/large", Refusal::TooLarge),
        ] {
            assert_eq!(ask(path).await.unwrap_err(), refusal, "{path}");
        }
        let started = Instant::now();
        assert_eq!(ask("/slow").await.unwrap_err(), Refusal::Unreachable);
        assert!(started.elapsed() < TIMEOUT * 2);
        let strict = connection("app.example", vec![address], true).unwrap();
        let url = format!("http://app.example:{}/good", address.port());
        let refused = download(&strict, url.parse().unwrap()).await;
        assert_eq!(refused.unwrap_err(), Refusal::Unreachable);
    }

    #[test]
    fn a_document_must_be_about_its_address() {
        let with = |name: &str, value: Value| {
            let mut changed = document();
            changed[name] = value;
            read(ID, changed.to_string().as_bytes())
        };
        assert!(read(ID, document().to_string().as_bytes()).is_some());
        assert!(with("token_endpoint_auth_method", json!("none")).is_some());
        let some = with("redirect_uris", json!(["app://x", "http://127.0.0.1/back"])).unwrap();
        assert_eq!(some.redirect_uris, ["http://127.0.0.1/back"]);
        for (name, value) in [
            ("client_id", json!("https://app.example/other.json")),
            ("client_id", Value::Null),
            ("client_name", json!("\u{200b}")),
            ("client_name", Value::Null),
            ("redirect_uris", json!([])),
            ("redirect_uris", json!(["http://app.example/back"])),
            ("redirect_uris", json!("https://app.example/back")),
            ("token_endpoint_auth_method", json!("private_key_jwt")),
            ("client_secret", json!("x")),
            ("grant_types", json!(["client_credentials"])),
        ] {
            assert_eq!(with(name, value.clone()), None, "{name} {value}");
        }
        assert_eq!(read(ID, b"not json"), None);
    }

    #[test]
    fn documents_are_kept_as_long_as_they_say() {
        assert_eq!(keep_for(""), KEPT_FOR);
        assert_eq!(keep_for("public, max-age=60"), Duration::from_secs(60));
        assert_eq!(keep_for("max-age=60, no-store"), Duration::ZERO);
        assert_eq!(keep_for("max-age=often"), Duration::ZERO);
        let documents = ClientDocuments::default();
        let client = read(ID, document().to_string().as_bytes()).unwrap();
        documents.remember(client.clone(), Duration::ZERO);
        assert_eq!(documents.known(ID), None);
        documents.remember(client.clone(), Duration::from_secs(60));
        assert_eq!(documents.known(ID), Some(client));
    }
}
