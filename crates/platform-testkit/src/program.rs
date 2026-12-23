//! A service as a real program that is told to stop while it works (WRK-005).
//!
//! The work is held up from outside, by a lock in the database or by a service
//! that does not answer, so that no test depends on being quick.

use std::fs::File;
#[cfg(target_os = "linux")]
use std::net::IpAddr;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_postgres::Client;

use crate::{random_token, TestDatabase};

const START: Duration = Duration::from_secs(60);

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
}

/// Killed when the test ends, however it ends. What it wrote is printed if the
/// test failed.
pub struct Program {
    process: Child,
    log: PathBuf,
}

impl Program {
    /// `path` is `env!("CARGO_BIN_EXE_…")`.
    pub fn start(path: &str, settings: &[(&str, &str)]) -> Self {
        let log = std::env::temp_dir().join(format!("universus-{}.log", random_token()));
        let file = File::create(&log).expect("log of the program");
        let process = Command::new(path)
            .env("UNIVERSUS_ENV", "test")
            .env("RUST_LOG", "info")
            .env("NO_COLOR", "1")
            .env("METRICS_PORT", free_port().to_string())
            .env_remove("LISTEN_ADDRESS")
            .envs(settings.iter().copied())
            .stdout(file.try_clone().expect("log of the program"))
            .stderr(file)
            .spawn()
            .expect("the program starts");
        Self { process, log }
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// Until its port answers.
    pub async fn listens(&mut self, port: u16) {
        let start = Instant::now();
        while status(port, "/health").await != Some(200) {
            assert!(self.runs(), "the program ended by itself");
            assert!(start.elapsed() < START, "the program does not answer");
            sleep(Duration::from_millis(100)).await;
        }
    }

    pub fn runs(&mut self) -> bool {
        matches!(self.process.try_wait(), Ok(None))
    }

    /// Fails if somebody else than this machine can reach the program. Windows
    /// asks an administrator about every such program.
    pub fn is_only_for_this_machine(&self) {
        let listening = listening(self.process.id());
        assert!(!listening.is_empty(), "it has no open port");
        for address in listening {
            assert!(address.ip().is_loopback(), "it listens on {address}");
        }
    }

    /// What Docker sends first.
    pub fn tell_to_stop(&self) {
        self.is_only_for_this_machine();
        let sent = Command::new("sh")
            .args(["-c", &format!("kill -TERM {}", self.process.id())])
            .status()
            .expect("a shell");
        assert!(sent.success(), "the signal was not sent");
    }

    /// It ends in time and well.
    pub async fn ends_within(&mut self, limit: Duration) {
        let start = Instant::now();
        loop {
            if let Some(status) = self.process.try_wait().expect("state of the program") {
                assert!(status.success(), "it ended with {status}");
                println!("ended after {:?}", start.elapsed());
                return;
            }
            assert!(start.elapsed() < limit, "it still runs after {limit:?}");
            sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        if std::thread::panicking() {
            eprintln!("{}", self.log());
        }
        let _ = std::fs::remove_file(&self.log);
    }
}

/// Where a process listens, by the tables of the system.
#[cfg(target_os = "linux")]
pub fn listening(process: u32) -> Vec<SocketAddr> {
    let sockets: Vec<String> = std::fs::read_dir(format!("/proc/{process}/fd"))
        .expect("the files of the process")
        .filter_map(|file| std::fs::read_link(file.ok()?.path()).ok())
        .filter_map(|target| {
            let inode = target.to_str()?.strip_prefix("socket:[")?;
            Some(inode.strip_suffix(']')?.to_string())
        })
        .collect();
    let mut found = Vec::new();
    for table in ["tcp", "tcp6"] {
        let table = std::fs::read_to_string(format!("/proc/{process}/net/{table}"));
        for line in table.unwrap_or_default().lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            // 0A is LISTEN; the tenth field is the socket.
            if fields[3] != "0A" || !sockets.iter().any(|socket| socket == fields[9]) {
                continue;
            }
            let (ip, port) = fields[1].split_once(':').expect("an address");
            let port = u16::from_str_radix(port, 16).expect("a port");
            // Words of four bytes in the order of the machine.
            let bytes: Vec<u8> = (0..ip.len())
                .step_by(8)
                .map(|at| u32::from_str_radix(&ip[at..at + 8], 16).expect("an address"))
                .flat_map(u32::to_ne_bytes)
                .collect();
            let ip = match <[u8; 4]>::try_from(bytes.as_slice()) {
                Ok(four) => IpAddr::from(four),
                Err(_) => IpAddr::from(<[u8; 16]>::try_from(bytes.as_slice()).expect("an address")),
            };
            found.push(SocketAddr::new(ip, port));
        }
    }
    found
}

#[cfg(not(target_os = "linux"))]
pub fn listening(process: u32) -> Vec<SocketAddr> {
    let output = Command::new("netstat")
        .arg("-ano")
        .output()
        .expect("netstat");
    let process = process.to_string();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        // The word for the state is in the language of the system; whoever listens
        // has no other side.
        .filter(|fields| {
            fields.len() == 5
                && fields[0] == "TCP"
                && fields[2].ends_with(":0")
                && fields[4] == process
        })
        .map(|fields| fields[1].parse().expect("an address"))
        .collect()
}

/// A table that nobody else can read or change until [`Held::release`].
pub struct Held {
    lock: Client,
    look: Client,
}

impl TestDatabase {
    pub async fn hold(&self, table: &str) -> Held {
        let lock = self.client().await;
        lock.batch_execute(&format!("BEGIN; LOCK TABLE {table}"))
            .await
            .expect("lock");
        Held {
            lock,
            look: self.client().await,
        }
    }
}

impl Held {
    /// Until the service has begun work that needs the table.
    pub async fn somebody_waits(&self) {
        let start = Instant::now();
        while !self.is_waited_for().await {
            assert!(start.elapsed() < START, "nobody wants the table");
            sleep(Duration::from_millis(50)).await;
        }
    }

    pub async fn is_waited_for(&self) -> bool {
        self.look
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE NOT granted AND database =
                    (SELECT oid FROM pg_database WHERE datname = current_database()))",
                &[],
            )
            .await
            .expect("locks")
            .get(0)
    }

    pub async fn release(self) {
        self.lock.batch_execute("ROLLBACK").await.expect("release");
    }
}

/// A service that gives one JSON answer to everything, except to what is held.
pub struct Upstream {
    pub url: String,
    held: watch::Sender<Option<&'static str>>,
    waiting: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for Upstream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Upstream {
    pub async fn start(answer: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("its address"));
        let (held, gate) = watch::channel(None::<&'static str>);
        let waiting = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&waiting);
        let answer = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             connection: close\r\n\r\n{answer}",
            answer.len()
        );
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (mut gate, answer) = (gate.clone(), answer.clone());
                let waiting = Arc::clone(&counted);
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
                        if stream.read_buf(&mut head).await.unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let head = String::from_utf8_lossy(&head).into_owned();
                    let path = head.split(' ').nth(1).unwrap_or_default();
                    let is_held = |held: Option<&str>| held.is_some_and(|part| path.contains(part));
                    let counts = is_held(*gate.borrow());
                    waiting.fetch_add(usize::from(counts), Ordering::SeqCst);
                    let _ = gate.wait_for(|held| !is_held(*held)).await;
                    waiting.fetch_sub(usize::from(counts), Ordering::SeqCst);
                    let _ = stream.write_all(answer.as_bytes()).await;
                });
            }
        });
        Self {
            url,
            held,
            waiting,
            task,
        }
    }

    /// Requests with this in their path get no answer until [`Self::release`].
    pub fn hold(&self, part_of_path: &'static str) {
        self.held.send_replace(Some(part_of_path));
    }

    pub fn release(&self) {
        self.held.send_replace(None);
    }

    pub async fn somebody_waits(&self) {
        let start = Instant::now();
        while self.waiting.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < START, "nobody asks");
            sleep(Duration::from_millis(50)).await;
        }
    }
}

/// A server that is told to stop while somebody waits for its answer, and
/// somebody else keeps a connection open without asking anything.
pub struct StoppingServer {
    program: Program,
    port: u16,
    answer: JoinHandle<std::io::Result<String>>,
    _idle: TcpStream,
}

impl StoppingServer {
    /// `request` is the whole text of it. The caller makes sure that its answer
    /// is held up, and that it has arrived before [`Self::tell`].
    pub async fn ask(mut program: Program, port: u16, request: String) -> Self {
        program.listens(port).await;
        let idle = connect(port).await.expect("an idle connection");
        let answer = tokio::spawn(async move {
            let mut stream = connect(port).await?;
            stream.write_all(request.as_bytes()).await?;
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).await?;
            Ok(String::from_utf8_lossy(&answer).into_owned())
        });
        Self {
            program,
            port,
            answer,
            _idle: idle,
        }
    }

    /// The signal: no load balancer sends anybody more, but nobody is cut off.
    pub async fn tell(&mut self) {
        assert!(!self.answer.is_finished(), "the answer was not held up");
        self.program.tell_to_stop();
        sleep(Duration::from_secs(1)).await;
        let health = status(self.port, "/health").await;
        assert!(matches!(health, None | Some(503)), "{health:?}");
        // Longer than it stays open for new requests.
        sleep(Duration::from_secs(6)).await;
        assert!(self.program.runs(), "it ended before its answer");
    }

    /// Once the answer is no longer held up. Returns the answer.
    pub async fn end(mut self) -> String {
        let answer = timeout(Duration::from_secs(10), &mut self.answer)
            .await
            .expect("an answer in time")
            .expect("the task of the request")
            .expect("a connection until the answer");
        assert!(answer.starts_with("HTTP/1.1 "), "cut off: {answer:?}");
        self.program.ends_within(Duration::from_secs(4)).await;
        answer
    }
}

/// The text of a request whose connection ends with its answer. A body is JSON.
pub fn request_text(port: u16, route: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut text = format!(
        "{route} HTTP/1.1\r\nhost: localhost:{port}\r\nconnection: close\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text + "\r\n" + body
}

async fn connect(port: u16) -> std::io::Result<TcpStream> {
    TcpStream::connect(("127.0.0.1", port)).await
}

async fn status(port: u16, path: &str) -> Option<u16> {
    let ask = async {
        let mut stream = connect(port).await.ok()?;
        let request = request_text(port, &format!("GET {path}"), &[], "");
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.ok()?;
        answer.split(' ').nth(1)?.parse().ok()
    };
    timeout(Duration::from_secs(5), ask).await.ok().flatten()
}
