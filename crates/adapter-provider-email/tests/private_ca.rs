//! `EMAIL_SMTP_CA_FILE`: a mail server with a certificate of one's own
//! authority. Every test speaks TLS with a real server on this machine.

use std::sync::Arc;
use std::time::Duration;

use adapter_provider_email::{
    EmailDispatch, EmailProvider, EmailProviderError, ProviderEnvironment, SmtpEmailProvider,
};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio_rustls::rustls::crypto::ring::default_provider;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;
use url::Url;

struct Authority {
    pem: String,
    issuer: Issuer<'static, KeyPair>,
}

impl Authority {
    fn new() -> Self {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        Self {
            pem: params.self_signed(&key).unwrap().pem(),
            issuer: Issuer::new(params, key),
        }
    }

    /// A server certificate for `name`, valid until `year`.
    fn server(&self, name: &str, year: i32) -> TlsAcceptor {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec![name.to_string()]).unwrap();
        params.not_after = rcgen::date_time_ymd(year, 1, 1);
        let certificate = params.signed_by(&key, &self.issuer).unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
            )
            .unwrap();
        TlsAcceptor::from(Arc::new(config))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// `smtps://`
    Wrapped,
    /// `smtp://` with STARTTLS
    Upgraded,
    /// `smtp://` where somebody removed STARTTLS from the answer
    Stripped,
}

/// Every command the server saw after the encryption started, or without it.
struct Server {
    url: Url,
    said: UnboundedReceiver<String>,
}

impl Server {
    async fn start(way: Way, tls: TlsAcceptor) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, said) = unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                if way != Way::Wrapped {
                    let ready = talk(&mut stream, true, way == Way::Upgraded, &seen).await;
                    if !ready {
                        continue;
                    }
                }
                if let Ok(mut stream) = tls.accept(stream).await {
                    talk(&mut stream, way == Way::Wrapped, false, &seen).await;
                }
            }
        });
        let scheme = if way == Way::Wrapped { "smtps" } else { "smtp" };
        Self {
            url: Url::parse(&format!("{scheme}://127.0.0.1:{port}")).unwrap(),
            said,
        }
    }

    fn commands(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.said.try_recv().ok()).collect()
    }
}

/// Returns true when the client asked for STARTTLS.
async fn talk(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    greet: bool,
    offer: bool,
    seen: &UnboundedSender<String>,
) -> bool {
    let mut stream = BufReader::new(stream);
    if greet && stream.write_all(b"220 test\r\n").await.is_err() {
        return false;
    }
    let (mut line, mut body) = (String::new(), false);
    loop {
        let _ = stream.flush().await;
        line.clear();
        if !matches!(stream.read_line(&mut line).await, Ok(1..)) {
            return false;
        }
        if body {
            if line != ".\r\n" {
                continue;
            }
            body = false;
        }
        let command = line.trim_end().to_string();
        let answer: &[u8] = match command.split(' ').next().unwrap() {
            "EHLO" if offer => b"250-test\r\n250 STARTTLS\r\n",
            "EHLO" => b"250-test\r\n250 AUTH PLAIN\r\n",
            "STARTTLS" => {
                let _ = stream.write_all(b"220 go\r\n").await;
                let _ = stream.flush().await;
                return true;
            }
            "AUTH" => b"235 welcome\r\n",
            "DATA" => {
                body = true;
                b"354 go on\r\n"
            }
            _ => b"250 ok\r\n",
        };
        let _ = seen.send(command);
        let _ = stream.write_all(answer).await;
    }
}

fn provider(url: &Url, ca: Option<&str>) -> Result<EmailProvider, EmailProviderError> {
    SmtpEmailProvider::new(
        "email_smtp".to_string(),
        url,
        "Universus <game@example.test>",
        Some(("name".to_string(), "secret".to_string())),
        Duration::from_secs(10),
        ProviderEnvironment::Production,
        ca.map(str::as_bytes),
    )
    .map(EmailProvider::Smtp)
}

async fn send(provider: &EmailProvider) -> Result<(), EmailProviderError> {
    provider
        .dispatch(EmailDispatch {
            job_id: 1,
            destination: "player@example.test",
            subject: "Subject",
            text: "Text",
            html: "<p>Text</p>",
            unsubscribe_url: None,
            idempotency_key: "key-for-the-test-1",
        })
        .await
        .map(|_| ())
}

#[tokio::test]
async fn mail_goes_to_a_server_of_the_private_authority() {
    let ours = Authority::new();
    for way in [Way::Wrapped, Way::Upgraded] {
        let mut server = Server::start(way, ours.server("127.0.0.1", 2090)).await;
        send(&provider(&server.url, Some(&ours.pem)).unwrap())
            .await
            .unwrap();
        let commands = server.commands();
        assert!(commands.iter().any(|line| line.starts_with("AUTH")));
        assert!(commands
            .iter()
            .any(|line| line.starts_with("RCPT TO:<player@example.test>")));
    }
    // A file with several authorities, as during a change of authority.
    let next = Authority::new();
    let both = format!("{}{}", next.pem, ours.pem);
    let server = Server::start(Way::Wrapped, ours.server("127.0.0.1", 2090)).await;
    send(&provider(&server.url, Some(&both)).unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn nothing_is_said_to_any_other_server() {
    let (ours, other) = (Authority::new(), Authority::new());
    for way in [Way::Wrapped, Way::Upgraded] {
        for (case, tls, ca) in [
            ("no setting", ours.server("127.0.0.1", 2090), None),
            (
                "another authority",
                other.server("127.0.0.1", 2090),
                Some(&ours.pem),
            ),
            (
                "another name",
                ours.server("mail.example.test", 2090),
                Some(&ours.pem),
            ),
            ("expired", ours.server("127.0.0.1", 2020), Some(&ours.pem)),
        ] {
            refused(way, tls, ca.map(String::as_str), case).await;
        }
    }
    let tls = ours.server("127.0.0.1", 2090);
    refused(Way::Stripped, tls, Some(&ours.pem), "no STARTTLS").await;
}

async fn refused(way: Way, tls: TlsAcceptor, ca: Option<&str>, case: &str) {
    let mut server = Server::start(way, tls).await;
    let answer = send(&provider(&server.url, ca).unwrap()).await;
    assert!(
        matches!(answer, Err(EmailProviderError::DispatchFailed { .. })),
        "{case}: {answer:?}"
    );
    let commands = server.commands();
    assert!(
        commands.iter().all(|line| line.starts_with("EHLO")),
        "{case}: {commands:?}"
    );
}

#[test]
fn a_wrong_file_stops_the_worker() {
    let ours = Authority::new();
    let url = Url::parse("smtps://mail.example.test").unwrap();
    let garbage = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    for pem in ["", "not a certificate", garbage] {
        assert!(matches!(
            provider(&url, Some(pem)),
            Err(EmailProviderError::Configuration(_))
        ));
    }

    let folder = std::env::temp_dir().join(format!("universus-ca-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("ca.pem");
    std::fs::write(&file, &ours.pem).unwrap();
    std::env::set_var("UNIVERSUS_ENV", "development");
    std::env::set_var("EMAIL_FROM", "game@example.test");
    let from_env = |url: &str, path: &std::path::Path| {
        std::env::set_var("EMAIL_PROVIDER_URL", url);
        std::env::set_var("EMAIL_SMTP_CA_FILE", path);
        EmailProvider::from_env()
    };
    let missing = folder.join("missing.pem");
    let answers = [
        from_env("smtps://mail.example.test", &file),
        from_env("smtps://mail.example.test", &missing),
        // The setting would do nothing, so somebody expects too much of it.
        from_env("smtp+insecure://127.0.0.1", &file),
        from_env("http://127.0.0.1/send", &file),
    ];
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(matches!(answers[0], Ok(Some(_))), "{answers:?}");
    for answer in &answers[1..] {
        assert!(
            matches!(answer, Err(EmailProviderError::Configuration(_))),
            "{answer:?}"
        );
    }
}
