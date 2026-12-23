use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::tls::{ChannelBinding, MakeTlsConnect, TlsConnect, TlsStream};
use tokio_postgres::Config;
use tokio_rustls::TlsConnector;

/// An address of a database, and how to reach it.
pub struct PostgresTarget {
    pub config: Config,
    /// `None`: without TLS.
    pub tls: Option<PostgresTls>,
    /// With TLS, the file of the authorities or "system", as `PGSSLROOTCERT` has it.
    pub authority: Option<String>,
}

/// Reads an address. `sslmode` means what it means to `psql`, except that every
/// mode with TLS checks the certificate and the host name:
///
/// * absent, `disable`, `allow`, `prefer`: no TLS, as before;
/// * `require`, `verify-ca`, `verify-full`: TLS with the full check.
///
/// The error never holds the address, which can hold a password.
pub fn postgres(url: &str) -> Result<PostgresTarget, String> {
    let authority = std::env::var("DATABASE_CA_FILE").unwrap_or_default();
    postgres_with(url, authority.trim())
}

fn postgres_with(url: &str, default_authority: &str) -> Result<PostgresTarget, String> {
    // tokio-postgres knows neither the verify modes nor sslrootcert.
    let (address, query) = url.split_once('?').unwrap_or((url, ""));
    let (mut mode, mut authority) = (None, default_authority.to_string());
    let mut rest = Vec::new();
    for parameter in query.split('&').filter(|parameter| !parameter.is_empty()) {
        match parameter.split_once('=') {
            Some(("sslmode", value)) => mode = Some(value),
            Some(("sslrootcert", value)) => authority = decoded(value)?,
            Some(("sslcert" | "sslkey", _)) => {
                return Err("client certificates (sslcert, sslkey) are not supported".to_string())
            }
            _ => rest.push(parameter),
        }
    }
    let is_encrypted = match mode {
        None | Some("disable" | "allow" | "prefer") => false,
        Some("require" | "verify-ca" | "verify-full") => true,
        Some(_) => return Err("sslmode is not known".to_string()),
    };
    let address = if rest.is_empty() {
        address.to_string()
    } else {
        format!("{address}?{}", rest.join("&"))
    };
    let mut config = address
        .parse::<Config>()
        .map_err(|_| "it is not a valid PostgreSQL address".to_string())?;
    if !is_encrypted {
        config.ssl_mode(tokio_postgres::config::SslMode::Disable);
        return Ok(PostgresTarget {
            config,
            tls: None,
            authority: None,
        });
    }
    config.ssl_mode(tokio_postgres::config::SslMode::Require);
    let pem = match authority.as_str() {
        "" | "system" => None,
        path => Some(crate::read_authorities("sslrootcert", path)?),
    };
    let tls = PostgresTls {
        config: crate::client_config("sslrootcert", pem.as_deref())?,
    };
    if authority.is_empty() {
        authority = "system".to_string();
    }
    Ok(PostgresTarget {
        config,
        tls: Some(tls),
        authority: Some(authority),
    })
}

fn decoded(value: &str) -> Result<String, String> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut rest = value.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digit = |byte: Option<u8>| byte.and_then(|byte| char::from(byte).to_digit(16));
        match (digit(rest.next()), digit(rest.next())) {
            (Some(high), Some(low)) => bytes.push((high * 16 + low) as u8),
            _ => return Err("sslrootcert is not encoded correctly".to_string()),
        }
    }
    String::from_utf8(bytes).map_err(|_| "sslrootcert is not text".to_string())
}

/// Makes encrypted, checked connections for `tokio_postgres`.
#[derive(Clone)]
pub struct PostgresTls {
    config: Arc<ClientConfig>,
}

impl<S> MakeTlsConnect<S> for PostgresTls
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = Encrypted<S>;
    type TlsConnect = Handshake;
    type Error = io::Error;

    fn make_tls_connect(&mut self, host: &str) -> io::Result<Handshake> {
        let server = ServerName::try_from(host.to_string())
            .map_err(|_| io::Error::other("TLS needs a host name in the address"))?;
        Ok(Handshake {
            connector: self.config.clone().into(),
            server,
        })
    }
}

pub struct Handshake {
    connector: TlsConnector,
    server: ServerName<'static>,
}

impl<S> TlsConnect<S> for Handshake
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    type Stream = Encrypted<S>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Encrypted<S>>> + Send>>;

    fn connect(self, stream: S) -> Self::Future {
        Box::pin(async move {
            let stream = self.connector.connect(self.server, stream).await?;
            Ok(Encrypted(stream))
        })
    }
}

pub struct Encrypted<S>(tokio_rustls::client::TlsStream<S>);

impl<S: AsyncRead + AsyncWrite + Unpin> TlsStream for Encrypted<S> {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for Encrypted<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(context, buffer)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for Encrypted<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_postgres::config::SslMode;

    fn refused(url: &str) -> String {
        match postgres_with(url, "") {
            Ok(_) => panic!("{url} was accepted"),
            Err(error) => error,
        }
    }

    #[test]
    fn tls_is_off_until_the_address_asks_for_it() {
        for url in [
            "postgres://u:p@h/d",
            "postgres://u:p@h/d?sslmode=disable",
            "postgres://u:p@h/d?application_name=x&sslmode=prefer",
        ] {
            let target = postgres_with(url, "").unwrap();
            assert!(target.tls.is_none(), "{url}");
            assert_eq!(target.config.get_ssl_mode(), SslMode::Disable);
        }
    }

    #[test]
    fn other_parameters_are_kept() {
        let target = postgres_with("postgres://u:p@h/d?application_name=x&sslmode=disable", "");
        assert_eq!(target.unwrap().config.get_application_name(), Some("x"));
    }

    #[test]
    fn a_missing_or_empty_authority_is_an_error() {
        let missing = refused("postgres://u:p@h/d?sslmode=verify-full&sslrootcert=%2Fnot%2Fthere");
        assert!(missing.contains("/not/there"), "{missing}");
        let path = std::env::temp_dir().join(format!("platform-tls-{}.pem", std::process::id()));
        std::fs::write(&path, "no certificate").unwrap();
        let empty = postgres_with("postgres://u:p@h/d?sslmode=require", path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(empty.is_err_and(|error| error.contains("no certificate")));
    }

    #[test]
    fn errors_do_not_show_the_password() {
        for url in [
            "postgres://user:geheim@host:port/d",
            "postgres://user:geheim@h/d?sslmode=sometimes",
            "postgres://user:geheim@h/d?sslcert=x",
        ] {
            assert!(!refused(url).contains("geheim"), "{url}");
        }
    }
}
