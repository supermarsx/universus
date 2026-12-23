//! The real services as processes of their own, on the test database.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use platform_testkit::{TestDatabase, TestRedis};

/// Below the ports that the system gives to outgoing connections: one of those
/// can be taken again before the service has started.
fn free_port() -> u16 {
    loop {
        let port = 20_000 + rand::random::<u16>() % 12_000;
        // Windows gives out 0.0.0.0 although another program has 127.0.0.1.
        if ["127.0.0.1", "0.0.0.0"]
            .iter()
            .all(|address| TcpListener::bind((*address, port)).is_ok())
        {
            return port;
        }
    }
}

pub struct Service {
    pub name: &'static str,
    pub port: u16,
    settings: Vec<(String, String)>,
    process: Child,
    log: PathBuf,
}

impl Service {
    fn spawn(
        binaries: &Path,
        logs: &Path,
        name: &'static str,
        port: u16,
        settings: Vec<(String, String)>,
    ) -> Result<Self, String> {
        let log = logs.join(format!("{name}-{port}.log"));
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .map_err(|error| format!("{}: {error}", log.display()))?;
        let mut command = Command::new(binaries.join(name));
        // Nothing of the caller's own settings reaches a service.
        for (key, _) in std::env::vars() {
            let ours = [
                "DATABASE_",
                "SHARD_",
                "DIRECTORY_",
                "AUTH_",
                "PAYMENTS_",
                "STRIPE_",
            ];
            if ours.iter().any(|start| key.starts_with(start)) {
                command.env_remove(key);
            }
        }
        let process = command
            .envs(settings.iter().cloned())
            .stdin(Stdio::null())
            .stdout(file.try_clone().map_err(|error| error.to_string())?)
            .stderr(file)
            .spawn()
            .map_err(|error| format!("{name} does not start: {error}"))?;
        Ok(Self {
            name,
            port,
            settings,
            process,
            log,
        })
    }

    pub fn id(&self) -> u32 {
        self.process.id()
    }

    pub fn has_ended(&mut self) -> bool {
        !matches!(self.process.try_wait(), Ok(None))
    }

    /// As when the machine takes the process away: nothing is finished or said.
    pub fn kill(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }

    pub fn restart(&mut self, binaries: &Path, logs: &Path) -> Result<(), String> {
        *self = Self::spawn(binaries, logs, self.name, self.port, self.settings.clone())?;
        Ok(())
    }

    pub fn last_lines(&self, count: usize) -> String {
        let text =
            String::from_utf8_lossy(&std::fs::read(&self.log).unwrap_or_default()).into_owned();
        let lines: Vec<_> = text.lines().collect();
        lines[lines.len().saturating_sub(count)..].join("\n")
    }

    /// Lines that report an error, with how often each kind came.
    pub fn complaints(&self) -> Vec<(String, usize)> {
        let text =
            String::from_utf8_lossy(&std::fs::read(&self.log).unwrap_or_default()).into_owned();
        let mut found = std::collections::BTreeMap::<String, usize>::new();
        for line in text.lines() {
            let kind = match serde_json::from_str::<serde_json::Value>(line) {
                Ok(entry) if entry["level"] == "ERROR" || entry["level"] == "WARN" => {
                    let mut entry = entry;
                    // What differs from line to line.
                    if let Some(fields) = entry.as_object_mut() {
                        for name in ["time", "request_id", "job_id", "service", "tenant"] {
                            fields.remove(name);
                        }
                    }
                    entry.to_string()
                }
                Err(_) if line.contains("panicked") => line.to_string(),
                _ => continue,
            };
            let mut plain = String::new();
            for letter in kind.chars().take(600) {
                if !letter.is_ascii_digit() {
                    plain.push(letter);
                } else if !plain.ends_with('#') {
                    plain.push('#');
                }
            }
            *found.entry(plain).or_default() += 1;
        }
        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        found
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.kill();
    }
}

pub struct Services {
    pub gateways: Vec<Service>,
    pub realtime: Service,
    pub workers: Vec<Service>,
    pub binaries: PathBuf,
    pub logs: PathBuf,
    redis: TestRedis,
}

/// The port in an address like `redis://host:port/`.
pub fn port_of(url: &str) -> Option<u16> {
    let place = url.split("://").nth(1)?.split(['/', '?']).next()?;
    place.rsplit(':').next()?.parse().ok()
}

impl Services {
    pub async fn start(
        db: &TestDatabase,
        binaries: PathBuf,
        logs: PathBuf,
        gateways: usize,
        schedulers: usize,
        payments: Vec<(String, String)>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&logs).map_err(|error| error.to_string())?;
        let redis = tokio::task::spawn_blocking(TestRedis::start)
            .await
            .map_err(|error| error.to_string())?;
        let keys = Command::new(binaries.join("auth-keygen"))
            .arg("load")
            .output()
            .map_err(|error| format!("auth-keygen: {error}"))?;
        let secret = |name: &str| (name.to_string(), platform_testkit_secret());
        let given = |name: &str, value: &str| (name.to_string(), value.to_string());
        let keys: Vec<(String, String)> = String::from_utf8_lossy(&keys.stdout)
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(name, value)| given(name, value))
            .collect();
        let (realtime_port, metrics) = (free_port(), free_port());
        let mut common = vec![
            given("UNIVERSUS_ENV", "test"),
            given("AUTH_ALLOW_LEGACY_HS256", "false"),
            given("AUTH_JWT_ISSUER", "https://auth.test"),
            given("DATABASE_URL", &db.connection_url()),
            given("REDIS_URL", redis.url()),
            given("PUBLIC_SITE_URL", "http://localhost:8080"),
            given("TERMS_VERSION", "load-v1"),
            given("MINIMUM_AGE", "16"),
            given("RUST_LOG", "info"),
        ];
        common.extend(
            keys.iter()
                .filter(|(name, _)| name == "AUTH_JWT_VERIFICATION_KEYS")
                .cloned(),
        );
        let digest_key = secret("AUTH_SESSION_DIGEST_KEY");
        let action_key = secret("AUTH_ACTION_TOKEN_KEY");
        let pepper = secret("PRIVACY_REQUEST_IP_PEPPER");
        let with = |more: Vec<(String, String)>| {
            let mut all = common.clone();
            all.extend(more);
            all
        };
        let mut started = Vec::new();
        for _ in 0..gateways {
            let port = free_port();
            let mut settings = with(vec![
                given("PORT", &port.to_string()),
                given("AUTH_EXPECTED_AUDIENCE", "app-api-gateway"),
                given("AUTH_TOKEN_ISSUER", "true"),
                given(
                    "AUTH_TOKEN_AUDIENCES",
                    "app-api-gateway,app-web-frontend,app-bot-api,app-realtime-gateway",
                ),
                // Every player comes from an address of their own.
                given("TRUSTED_PROXIES", "127.0.0.1"),
                given("METRICS_PORT", &free_port().to_string()),
                digest_key.clone(),
                action_key.clone(),
                pepper.clone(),
            ]);
            settings.extend(keys.clone());
            settings.extend(payments.clone());
            started.push(Service::spawn(
                &binaries,
                &logs,
                "app-api-gateway",
                port,
                settings,
            )?);
        }
        let realtime = Service::spawn(
            &binaries,
            &logs,
            "app-realtime-gateway",
            realtime_port,
            with(vec![
                given("PORT", &realtime_port.to_string()),
                given("AUTH_EXPECTED_AUDIENCE", "app-realtime-gateway"),
                given("METRICS_PORT", &metrics.to_string()),
                digest_key.clone(),
            ]),
        )?;
        let mut worker_settings = with(vec![digest_key]);
        worker_settings.extend(payments);
        let mut workers = Vec::new();
        for _ in 0..schedulers {
            let name = "app-scheduler-worker";
            let port = free_port();
            let mut settings = worker_settings.clone();
            settings.push(given("METRICS_PORT", &port.to_string()));
            workers.push(Service::spawn(&binaries, &logs, name, port, settings)?);
        }
        let mut services = Self {
            gateways: started,
            realtime,
            workers,
            binaries,
            logs,
            redis,
        };
        services.wait_until_ready().await?;
        Ok(services)
    }

    pub async fn wait_until_ready(&mut self) -> Result<(), String> {
        let http = reqwest::Client::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        for service in self
            .gateways
            .iter_mut()
            .chain(std::iter::once(&mut self.realtime))
        {
            let url = format!("http://127.0.0.1:{}/ready", service.port);
            loop {
                if let Ok(answer) = http.get(&url).send().await {
                    if answer.status().is_success() {
                        break;
                    }
                }
                if service.has_ended() || Instant::now() > deadline {
                    return Err(format!(
                        "{} is not ready:\n{}",
                        service.name,
                        service.last_lines(20)
                    ));
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Ok(())
    }

    /// What connections go to, by name.
    pub fn ports(&self, database: &str, bank: &str) -> Vec<(String, u16)> {
        let mut ports: Vec<(String, u16)> = [
            ("database", database),
            ("redis", self.redis.url()),
            ("payment provider", bank),
        ]
        .into_iter()
        .filter_map(|(name, url)| Some((name.to_string(), port_of(url)?)))
        .collect();
        ports.push(("realtime".into(), self.realtime.port));
        ports.extend(self.gateways.iter().map(|one| ("gateway".into(), one.port)));
        ports
    }

    pub fn all(&mut self) -> impl Iterator<Item = &mut Service> {
        self.gateways
            .iter_mut()
            .chain(std::iter::once(&mut self.realtime))
            .chain(self.workers.iter_mut())
    }
}

/// 64 hexadecimal digits, new for every run.
fn platform_testkit_secret() -> String {
    format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    )
}
