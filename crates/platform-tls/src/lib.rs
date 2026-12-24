//! TLS to PostgreSQL, the cache and the message broker (OPS-013).
//!
//! It is off until an address asks for it, and then the certificate is always
//! checked, the host name included. There is no setting that encrypts without
//! checking, because that stops nobody who can redirect the connection.
//!
//! | Server | Address | Authority |
//! |---|---|---|
//! | PostgreSQL | `postgres://...?sslmode=verify-full` | `sslrootcert=<file>` in the address, else `DATABASE_CA_FILE` |
//! | Cache | `rediss://...` | `CACHE_CA_FILE` |
//! | Message broker | `amqps://...` | `MESSAGE_BROKER_CA_FILE` |
//!
//! Without a file of its own, the authorities that the system trusts count.

mod names;
mod postgres;

use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use rustls::{ClientConfig, RootCertStore};

pub use names::{cache_url, message_broker_url};
pub use postgres::{postgres, PostgresTarget, PostgresTls};

/// The authorities in a PEM file, as text. An unreadable file is an error, not
/// a reason to trust the system's authorities instead.
fn read_authorities(setting: &str, path: &str) -> Result<Vec<u8>, String> {
    let pem =
        std::fs::read(path).map_err(|error| format!("{setting}: cannot read {path}: {error}"))?;
    certificates(setting, &pem)?;
    Ok(pem)
}

fn certificates(setting: &str, pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, String> {
    let found = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("{setting}: {error}"))?;
    if found.is_empty() {
        return Err(format!("{setting}: the file holds no certificate"));
    }
    Ok(found)
}

#[cfg(any(feature = "redis", feature = "amqp"))]
fn authorities_from((setting, old): (&str, &str)) -> Result<Option<Vec<u8>>, String> {
    names::renamed(setting, old)?
        .map(|path| read_authorities(setting, &path))
        .transpose()
}

fn client_config(setting: &str, authorities: Option<&[u8]>) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    match authorities {
        Some(pem) => {
            for certificate in certificates(setting, pem)? {
                roots
                    .add(certificate)
                    .map_err(|error| format!("{setting}: {error}"))?;
            }
        }
        None => {
            let system = rustls_native_certs::load_native_certs();
            if let (true, Some(error)) = (system.certs.is_empty(), system.errors.first()) {
                return Err(format!("the authorities of the system: {error}"));
            }
            roots.add_parsable_certificates(system.certs);
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// A client for `redis://` or `rediss://`. The error never holds the address,
/// which can hold a password.
#[cfg(feature = "redis")]
pub fn redis_client(url: &str) -> Result<redis::Client, String> {
    redis_client_with(url, authorities_from(names::CACHE_AUTHORITY)?)
}

#[cfg(feature = "redis")]
pub fn redis_client_with(url: &str, authorities: Option<Vec<u8>>) -> Result<redis::Client, String> {
    let invalid = |error: redis::RedisError| {
        format!("the address of the cache is not valid: {:?}", error.kind())
    };
    if !url.starts_with("rediss://") {
        return redis::Client::open(url).map_err(invalid);
    }
    if url.ends_with("#insecure") {
        return Err("the address of the cache must not end with #insecure".to_string());
    }
    let certificates = redis::TlsCertificates {
        client_tls: None,
        root_cert: authorities,
    };
    redis::Client::build_with_tls(url, certificates).map_err(invalid)
}

/// What `lapin::Connection::connect_with_config` needs for `amqps://`.
#[cfg(feature = "amqp")]
pub fn amqp_config() -> Result<lapin::tcp::OwnedTLSConfig, String> {
    let cert_chain = authorities_from(names::BROKER_AUTHORITY)?
        .map(String::from_utf8)
        .transpose()
        .map_err(|_| "MESSAGE_BROKER_CA_FILE: the file is not text".to_string())?;
    Ok(lapin::tcp::OwnedTLSConfig {
        identity: None,
        cert_chain,
    })
}
