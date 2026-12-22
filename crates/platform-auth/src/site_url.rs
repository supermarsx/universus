//! `PUBLIC_SITE_URL`: the address at which players open the site.
//!
//! Links in emails and the return addresses of sign-in providers are built from
//! it, never from request headers, which a caller can choose.

use crate::{development_environment, runtime_environment};

pub const PUBLIC_SITE_URL_ENV: &str = "PUBLIC_SITE_URL";
const LOCAL_SITE_URL: &str = "http://localhost:8080";

/// The configured address without a slash at the end, for example
/// `https://play.example.com`. Local development has a default.
pub fn public_site_url() -> Result<String, String> {
    let configured = std::env::var(PUBLIC_SITE_URL_ENV).unwrap_or_default();
    parse_public_site_url(&configured, development_environment(&runtime_environment()))
}

/// `development` allows `http` on this machine only.
pub fn parse_public_site_url(value: &str, development: bool) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return if development {
            Ok(LOCAL_SITE_URL.to_string())
        } else {
            Err(format!("{PUBLIC_SITE_URL_ENV} is required"))
        };
    }
    let invalid = || {
        format!("{PUBLIC_SITE_URL_ENV} must be an address like https://play.example.com, without a path")
    };
    let (secure, authority) = match value.split_once("://") {
        Some(("https", rest)) => (true, rest),
        Some(("http", rest)) => (false, rest),
        _ => return Err(invalid()),
    };
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = match authority.strip_prefix('[') {
        Some(rest) => {
            let (address, port) = rest.split_once(']').ok_or_else(invalid)?;
            address
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| invalid())?;
            match port {
                "" => (address, None),
                port => (address, Some(port.strip_prefix(':').ok_or_else(invalid)?)),
            }
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    let named = !host.is_empty()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':'));
    if !named || port.is_some_and(|port| port.parse::<u16>().map_or(true, |port| port == 0)) {
        return Err(invalid());
    }
    let local = matches!(host, "localhost" | "127.0.0.1" | "::1");
    if !(secure || development && local) {
        return Err(format!(
            "{PUBLIC_SITE_URL_ENV} must use https, except for local development"
        ));
    }
    let scheme = if secure { "https" } else { "http" };
    Ok(format!("{scheme}://{}", authority.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_an_address_without_a_path() {
        for (value, expected) in [
            ("https://Play.Example.com/", "https://play.example.com"),
            (
                "https://play.example.com:8443",
                "https://play.example.com:8443",
            ),
            ("https://[2001:db8::1]:8443", "https://[2001:db8::1]:8443"),
        ] {
            assert_eq!(parse_public_site_url(value, false).as_deref(), Ok(expected));
        }
        assert_eq!(
            parse_public_site_url("", true).as_deref(),
            Ok(LOCAL_SITE_URL)
        );
        assert!(parse_public_site_url("http://127.0.0.1:9", true).is_ok());
    }

    #[test]
    fn refuses_anything_else() {
        for value in [
            "",
            "play.example.com",
            "ftp://play.example.com",
            "http://play.example.com",
            "http://localhost:8080",
            "https://play.example.com/game",
            "https://play.example.com?x=1",
            "https://play.example.com#x",
            "https://name:word@play.example.com",
            "https://",
            "https://a b.example",
            "https://play.example.com:0",
            "https://play.example.com:99999",
            "https://[::1",
            "https://play.example.com\r\nX: y",
        ] {
            assert!(parse_public_site_url(value, false).is_err(), "{value:?}");
        }
        assert!(parse_public_site_url("http://play.example.com", true).is_err());
    }
}
