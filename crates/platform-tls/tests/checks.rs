//! Each client against a server with the right certificate, one from a stranger,
//! one for another host, and none. `scripts/test/tls-stack.sh` repeats this with
//! the real servers.

use std::path::PathBuf;
use std::sync::Arc;

use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

struct Authority(CertifiedIssuer<'static, KeyPair>);

impl Authority {
    fn new(name: &str) -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        Self(CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap())
    }

    fn acceptor(&self, host: &str) -> TlsAcceptor {
        let key = KeyPair::generate().unwrap();
        let certificate = CertificateParams::new(vec![host.to_string()])
            .unwrap()
            .signed_by(&key, &self.0)
            .unwrap();
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der()));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)
            .unwrap();
        TlsAcceptor::from(Arc::new(config))
    }

    fn pem(&self) -> String {
        self.0.pem()
    }
}

struct File(PathBuf);

impl File {
    fn new(name: &str, text: &str) -> Self {
        let path = std::env::temp_dir().join(format!("tls-{}-{name}.pem", std::process::id()));
        std::fs::write(&path, text).unwrap();
        Self(path)
    }

    /// Encoded for an address, as Windows paths hold colons and backslashes.
    fn encoded(&self) -> String {
        self.0
            .to_str()
            .unwrap()
            .bytes()
            .map(|byte| format!("%{byte:02X}"))
            .collect()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Answers one connection like PostgreSQL up to the first encrypted message,
/// and returns whether that message arrived.
async fn postgres_server(acceptor: Option<TlsAcceptor>) -> (u16, tokio::task::JoinHandle<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 8];
        stream.read_exact(&mut request).await.unwrap();
        assert_eq!(request, [0, 0, 0, 8, 4, 210, 22, 47], "SSLRequest");
        let Some(acceptor) = acceptor else {
            stream.write_all(b"N").await.unwrap();
            // Anything more would be the password in plain text.
            return stream.read(&mut request).await.unwrap_or(0) > 0;
        };
        stream.write_all(b"S").await.unwrap();
        let Ok(mut stream) = acceptor.accept(stream).await else {
            return false;
        };
        stream.read(&mut request).await.unwrap_or(0) > 0
    });
    (port, server)
}

/// Whether the client said anything over the connection, and its error.
async fn try_postgres(
    acceptor: Option<TlsAcceptor>,
    authority: &Authority,
    name: &str,
) -> (bool, String) {
    let (port, server) = postgres_server(acceptor).await;
    let file = File::new(name, &authority.pem());
    let url = format!(
        "postgres://user:geheim@localhost:{port}/game?sslmode=verify-full&sslrootcert={}",
        file.encoded()
    );
    let target = platform_tls::postgres(&url).unwrap();
    let error = target
        .config
        .connect(target.tls.expect("TLS"))
        .await
        .err()
        .expect("the server ends the connection");
    let text = format!("{error:?}");
    (server.await.unwrap(), text)
}

#[tokio::test]
async fn postgres_talks_only_to_the_right_server() {
    let (ours, stranger) = (Authority::new("ours"), Authority::new("stranger"));

    let (reached, _) = try_postgres(Some(ours.acceptor("localhost")), &ours, "right").await;
    assert!(reached, "the right certificate is accepted");

    let (reached, error) =
        try_postgres(Some(stranger.acceptor("localhost")), &ours, "stranger").await;
    assert!(!reached && error.contains("UnknownIssuer"), "{error}");

    let (reached, error) = try_postgres(Some(ours.acceptor("elsewhere")), &ours, "host").await;
    assert!(!reached && error.contains("NotValidForName"), "{error}");

    let (reached, error) = try_postgres(None, &ours, "plain").await;
    assert!(
        !reached && error.contains("does not support TLS"),
        "{error}"
    );
}

#[cfg(feature = "redis")]
#[tokio::test]
async fn redis_talks_only_to_the_right_server() {
    let (ours, stranger) = (Authority::new("ours"), Authority::new("stranger"));
    for (acceptor, expected) in [
        (ours.acceptor("localhost"), true),
        (stranger.acceptor("localhost"), false),
        (ours.acceptor("elsewhere"), false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let Ok(mut stream) = acceptor.accept(stream).await else {
                return false;
            };
            let mut byte = [0];
            stream.read(&mut byte).await.unwrap_or(0) > 0
        });
        let client = platform_tls::redis_client_with(
            &format!("rediss://localhost:{port}"),
            Some(ours.pem().into_bytes()),
        )
        .unwrap();
        assert!(client.get_multiplexed_async_connection().await.is_err());
        assert_eq!(server.await.unwrap(), expected);
    }
    let insecure = platform_tls::redis_client_with("rediss://localhost/#insecure", None);
    assert!(insecure.is_err());
}
