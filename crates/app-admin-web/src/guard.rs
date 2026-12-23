//! Which requests reach the admin site at all, and the headers of its answers.

use axum::body::Body;
use axum::http::header::{
    HeaderName, CACHE_CONTROL, CONTENT_SECURITY_POLICY, HOST, ORIGIN, REFERRER_POLICY,
    STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, Request, Uri};
use axum::middleware::Next;
use axum::response::Response;

/// Only files of this site, nothing inline, no form that posts by itself, and
/// never inside another page.
pub(crate) const CONTENT_POLICY: &str = "default-src 'none'; script-src 'self'; \
    style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; form-action 'none'; \
    base-uri 'none'; frame-ancestors 'none'";

const HEADERS: [(HeaderName, &str); 9] = [
    (CONTENT_SECURITY_POLICY, CONTENT_POLICY),
    (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (X_FRAME_OPTIONS, "DENY"),
    // The address is a secret: no other site may learn it from a link.
    (REFERRER_POLICY, "no-referrer"),
    (CACHE_CONTROL, "no-store"),
    (
        HeaderName::from_static("x-robots-tag"),
        "noindex, nofollow, noarchive",
    ),
    (
        HeaderName::from_static("cross-origin-opener-policy"),
        "same-origin",
    ),
    (
        HeaderName::from_static("cross-origin-resource-policy"),
        "same-origin",
    ),
    (
        HeaderName::from_static("permissions-policy"),
        "camera=(), geolocation=(), microphone=(), payment=(), usb=()",
    ),
];

pub(crate) fn add_headers(response: &mut Response, https: bool) {
    let headers = response.headers_mut();
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if https {
        headers.insert(
            STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
}

/// For the pages outside the address on the own port, which are all the same.
pub(crate) async fn plain_headers(request: Request<Body>, next: Next<Body>) -> Response {
    let mut response = next.run(request).await;
    add_headers(&mut response, false);
    response
}

/// The configured address under which browsers open the site, never one taken
/// from a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteUrl {
    https: bool,
    /// Lower case, without the default port.
    authority: String,
}

impl SiteUrl {
    /// `http` is accepted on this machine only.
    pub fn parse(name: &str, value: &str) -> Result<Self, String> {
        let url = platform_auth::parse_public_site_url(value, true)
            .map_err(|error| error.replace(platform_auth::PUBLIC_SITE_URL_ENV, name))?;
        let (scheme, authority) = url.split_once("://").unwrap_or_default();
        let https = scheme == "https";
        Ok(Self {
            https,
            authority: without_default_port(authority, https).to_string(),
        })
    }

    pub(crate) fn https(&self) -> bool {
        self.https
    }

    pub(crate) fn origin(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        format!("{scheme}://{}", self.authority)
    }

    /// Whether a request was sent to this address. A page of somebody else
    /// whose name was pointed at this machine carries its own name here.
    fn is_host_of(&self, headers: &HeaderMap, uri: &Uri) -> bool {
        let mut named = headers.get_all(HOST).iter();
        let host = match (named.next(), named.next()) {
            (Some(host), None) => host.to_str().unwrap_or_default(),
            (None, _) => uri.authority().map_or("", |authority| authority.as_str()),
            (Some(_), Some(_)) => return false,
        };
        without_default_port(&host.to_ascii_lowercase(), self.https) == self.authority
    }

    /// Whether a request may come from a page of this site or from the person
    /// at the browser.
    pub(crate) fn accepts(&self, method: &Method, headers: &HeaderMap, uri: &Uri) -> bool {
        if !self.is_host_of(headers, uri) {
            tracing::warn!(
                "a request for the admin site was refused, because its Host header is not the \
                 configured address of the site"
            );
            return false;
        }
        let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
        let reads = matches!(*method, Method::GET | Method::HEAD);
        match headers.get(ORIGIN) {
            // Also the `null` of a sandboxed frame.
            Some(origin) if origin.as_bytes() != self.origin().as_bytes() => return false,
            None if !reads => return false,
            _ => {}
        }
        if text("sec-fetch-dest")
            .is_some_and(|kind| matches!(kind, "iframe" | "frame" | "embed" | "object"))
        {
            return false;
        }
        match text("sec-fetch-site") {
            None | Some("same-origin" | "none") => true,
            // A link in a mail or on another site may open a page. It brings no
            // cookie along.
            Some(_) => {
                reads
                    && text("sec-fetch-mode") == Some("navigate")
                    && text("sec-fetch-dest") == Some("document")
            }
        }
    }
}

fn without_default_port(authority: &str, https: bool) -> &str {
    authority
        .strip_suffix(if https { ":443" } else { ":80" })
        .unwrap_or(authority)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepts(method: Method, headers: &[(&'static str, &str)]) -> bool {
        let site = SiteUrl::parse("X", "https://Ops.example.com:443/").unwrap();
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(*name, value.parse().unwrap());
        }
        site.accepts(&method, &map, &Uri::from_static("/x"))
    }

    #[test]
    fn a_plain_address_is_accepted_on_this_machine_only() {
        assert!(SiteUrl::parse("X", "http://localhost:4305").is_ok());
        let error = SiteUrl::parse("ADMIN_SITE_URL", "http://ops.example.com").unwrap_err();
        assert!(error.contains("ADMIN_SITE_URL") && !error.contains("PUBLIC"));
    }

    #[test]
    fn only_the_site_itself_and_the_person_get_through() {
        let host = ("host", "ops.example.com");
        let own = ("origin", "https://ops.example.com");
        assert!(accepts(Method::GET, &[host]));
        assert!(accepts(Method::GET, &[("host", "OPS.example.com:443")]));
        assert!(accepts(Method::POST, &[host, own]));
        assert!(accepts(
            Method::GET,
            &[
                host,
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-dest", "document"),
            ]
        ));
        for refused in [
            &[][..],
            &[("host", "evil.example.com")],
            &[("host", "ops.example.com:8443")],
            &[host, ("host", "evil.example.com")],
            &[host, ("origin", "https://evil.example.com")],
            &[host, ("origin", "http://ops.example.com")],
            &[host, ("origin", "null")],
            &[host, ("sec-fetch-dest", "iframe")],
            &[host, ("sec-fetch-site", "cross-site")],
            &[
                host,
                ("sec-fetch-site", "same-site"),
                ("sec-fetch-mode", "no-cors"),
                ("sec-fetch-dest", "image"),
            ],
        ] {
            assert!(!accepts(Method::GET, refused), "{refused:?}");
        }
        for refused in [
            &[host][..],
            &[host, ("sec-fetch-site", "same-origin")],
            &[
                host,
                own,
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-dest", "document"),
            ],
        ] {
            assert!(!accepts(Method::POST, refused), "{refused:?}");
        }
    }
}
