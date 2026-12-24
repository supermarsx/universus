//! Without containers the machine has its own database, cache and message broker. Here
//! they are asked in the way the services ask them: with the same address, user and
//! password. An open port is not enough, because a wrong password looks the same there.

use std::io::{Error, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::failure::{failed, Failure, Result};
use crate::run::{shown, Runner};
use crate::systemd::Unit;

const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Database,
    Cache,
    Broker,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Database => "database",
            Kind::Cache => "cache",
            Kind::Broker => "broker",
        }
    }

    fn of(setting: &str) -> Option<Self> {
        match setting {
            "DATABASE_URL" => Some(Kind::Database),
            "CACHE_URL" | "REDIS_URL" => Some(Kind::Cache),
            "MESSAGE_BROKER_URL" | "RABBITMQ_URL" => Some(Kind::Broker),
            _ => None,
        }
    }

    fn start(self) -> &'static str {
        match self {
            Kind::Database => "Start PostgreSQL: systemctl start postgresql",
            Kind::Cache => "Start the cache (Valkey), and compare its port with CACHE_PORT in .env",
            Kind::Broker => {
                "Start the message broker (LavinMQ), and compare its port with MESSAGE_BROKER_PORT in .env"
            }
        }
    }

    fn sign_in(self) -> &'static str {
        match self {
            Kind::Database => {
                "The user of the services is made by: universus deploy. If it was there before, compare DATABASE_SERVICE_PASSWORD in .env"
            }
            Kind::Cache => "The password of the cache must be the one that .env has",
            Kind::Broker => {
                "Make the user in the message broker with the name and the password from .env, with all rights on the virtual host"
            }
        }
    }
}

/// One address with everything that belongs to it. Never printed as a whole.
#[derive(Clone, PartialEq, Eq)]
pub struct Need {
    pub kind: Kind,
    tls: bool,
    user: String,
    password: String,
    host: String,
    port: u16,
    path: String,
    options: Vec<(String, String)>,
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Need {
    fn read(kind: Kind, url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (user, rest) = rest.rsplit_once('@').unwrap_or(("", rest));
        let (user, password) = user.split_once(':').unwrap_or((user, ""));
        let (place, path) = rest.split_once('/').unwrap_or((rest, ""));
        let tls = matches!(scheme, "rediss" | "amqps");
        let usual = match (kind, tls) {
            (Kind::Database, _) => 5432,
            (Kind::Cache, _) => 6379,
            (Kind::Broker, false) => 5672,
            (Kind::Broker, true) => 5671,
        };
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) if !port.ends_with(']') => (host, port.parse().ok()?),
            _ => (place, usual),
        };
        Some(Self {
            kind,
            tls,
            user: decoded(user),
            password: decoded(password),
            host: host.trim_matches(|c| c == '[' || c == ']').to_string(),
            port,
            path: decoded(path),
            options: query
                .split('&')
                .filter_map(|option| option.split_once('='))
                .map(|(name, value)| (name.to_string(), decoded(value)))
                .collect(),
        })
    }

    fn at(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    fn connect(&self) -> std::io::Result<TcpStream> {
        let mut last = Error::new(ErrorKind::NotFound, "the name has no address");
        for address in (self.host.as_str(), self.port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, PATIENCE) {
                Ok(stream) => {
                    stream.set_read_timeout(Some(PATIENCE))?;
                    stream.set_write_timeout(Some(PATIENCE))?;
                    return Ok(stream);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// What answered, or what is wrong and the next step.
    pub fn ask(&self, runner: &Runner) -> Result<String> {
        if self.kind == Kind::Database {
            return self.ask_database(runner);
        }
        let stream = self.connect().map_err(|error| {
            failed(format!("nothing answers on {}: {error}", self.at())).next(self.kind.start())
        })?;
        if self.tls {
            return Ok(format!(
                "{} is open. It speaks TLS, so signing in was not tried",
                self.at()
            ));
        }
        let answer = match self.kind {
            Kind::Cache => self.ask_cache(stream),
            _ => self.ask_broker(stream),
        };
        answer
            .map_err(|error| match error.kind() {
                ErrorKind::PermissionDenied => failed(format!(
                    "{} answers, but does not let the services in: {error}",
                    self.at()
                ))
                .next(self.kind.sign_in()),
                _ => failed(format!(
                    "{} is open, but what answers there is not the {}: {error}",
                    self.at(),
                    self.kind.name()
                ))
                .next(self.kind.start()),
            })
            .map(|()| format!("lets the services in on {}", self.at()))
    }

    fn ask_database(&self, runner: &Runner) -> Result<String> {
        let mut runner = runner.clone();
        // In the environment, because everybody can read the arguments of a program.
        for (name, value) in [
            ("PGHOST", self.host.clone()),
            ("PGPORT", self.port.to_string()),
            ("PGUSER", self.user.clone()),
            ("PGPASSWORD", self.password.clone()),
            ("PGDATABASE", self.path.clone()),
            ("PGCONNECT_TIMEOUT", PATIENCE.as_secs().to_string()),
        ] {
            runner.set.push((name.to_string(), value));
        }
        for (option, name) in [("sslmode", "PGSSLMODE"), ("sslrootcert", "PGSSLROOTCERT")] {
            if let Some((_, value)) = self.options.iter().find(|(known, _)| known == option) {
                runner.set.push((name.to_string(), value.clone()));
            }
        }
        let output = runner.look("psql", &["-X", "-w", "-At", "-c", "SELECT 1"])?;
        if output.worked {
            return Ok(format!("lets the services in on {}", self.at()));
        }
        let next = if self.connect().is_ok() {
            self.kind.sign_in()
        } else {
            self.kind.start()
        };
        Err(failed(format!(
            "does not let the services in on {}:\n{}",
            self.at(),
            output.why()
        ))
        .next(next))
    }

    fn ask_cache(&self, mut stream: TcpStream) -> std::io::Result<()> {
        if !self.password.is_empty() {
            let mut words = vec!["AUTH"];
            if !self.user.is_empty() {
                words.push(&self.user);
            }
            words.push(&self.password);
            cache_says(&mut stream, &words)?;
        }
        cache_says(&mut stream, &["PING"]).and_then(|answer| match answer.as_str() {
            "+PONG" => Ok(()),
            _ => Err(Error::new(ErrorKind::InvalidData, "no answer to PING")),
        })
    }

    /// The first steps of AMQP 0-9-1, up to the open virtual host.
    fn ask_broker(&self, mut stream: TcpStream) -> std::io::Result<()> {
        stream.write_all(b"AMQP\x00\x00\x09\x01")?;
        broker_says(&mut stream, 10)?;

        let mut start_ok = vec![0, 10, 0, 11, 0, 0, 0, 0];
        short(&mut start_ok, "PLAIN");
        let secret = format!("\0{}\0{}", self.user, self.password);
        start_ok.extend((secret.len() as u32).to_be_bytes());
        start_ok.extend(secret.as_bytes());
        short(&mut start_ok, "en_US");
        stream.write_all(&framed(&start_ok))?;
        // Some brokers hang up instead of saying that the password is wrong.
        let tune = broker_says(&mut stream, 30).map_err(|error| match error.kind() {
            ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted => {
                Error::new(ErrorKind::PermissionDenied, "it hangs up at the password")
            }
            _ => error,
        })?;

        let mut tune_ok = vec![0, 10, 0, 31];
        tune_ok.extend(tune.get(..6).unwrap_or(&[0; 6]));
        tune_ok.extend([0, 0]);
        let mut open = vec![0, 10, 0, 40];
        let room = if self.path.is_empty() {
            "/"
        } else {
            &self.path
        };
        short(&mut open, room);
        open.extend([0, 0]);
        // In one piece: a broker that refuses may hang up between the two.
        stream.write_all(&[framed(&tune_ok), framed(&open)].concat())?;
        broker_says(&mut stream, 41)?;

        let mut close = vec![0, 10, 0, 50, 0, 200];
        short(&mut close, "");
        close.extend([0; 4]);
        let _ = stream
            .write_all(&framed(&close))
            .and_then(|()| broker_says(&mut stream, 51));
        Ok(())
    }
}

fn cache_says(stream: &mut TcpStream, words: &[&str]) -> std::io::Result<String> {
    let mut text = format!("*{}\r\n", words.len());
    for word in words {
        text.push_str(&format!("${}\r\n{word}\r\n", word.len()));
    }
    stream.write_all(text.as_bytes())?;
    let mut line = Vec::new();
    let mut byte = [0];
    while !line.ends_with(b"\r\n") && line.len() < 512 {
        stream.read_exact(&mut byte)?;
        line.push(byte[0]);
    }
    let line = String::from_utf8_lossy(&line).trim_end().to_string();
    if ["-NOAUTH", "-WRONGPASS", "-NOPERM", "-ERR AUTH"]
        .iter()
        .any(|refusal| line.starts_with(refusal))
    {
        return Err(Error::new(ErrorKind::PermissionDenied, line));
    }
    Ok(line)
}

fn short(out: &mut Vec<u8>, text: &str) {
    let text = &text.as_bytes()[..text.len().min(255)];
    out.push(text.len() as u8);
    out.extend(text);
}

fn framed(payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![1, 0, 0];
    frame.extend((payload.len() as u32).to_be_bytes());
    frame.extend(payload);
    frame.push(0xCE);
    frame
}

/// The content of the expected message about the connection. A refusal is an error.
fn broker_says(stream: &mut TcpStream, expected: u8) -> std::io::Result<Vec<u8>> {
    let odd = || Error::new(ErrorKind::InvalidData, "it does not speak AMQP 0-9-1");
    let mut head = [0; 7];
    stream.read_exact(&mut head)?;
    let length = u32::from_be_bytes([head[3], head[4], head[5], head[6]]) as usize;
    if head[0] != 1 || !(4..=1 << 20).contains(&length) {
        return Err(odd());
    }
    let mut payload = vec![0; length + 1];
    stream.read_exact(&mut payload)?;
    payload.pop();
    let content = payload.split_off(4);
    match payload[..] {
        [0, 10, 0, method] if method == expected => Ok(content),
        // Close: a number, then a short text.
        [0, 10, 0, 50] => {
            let text = content.get(3..).unwrap_or_default();
            let length = content.get(2).map_or(0, |length| usize::from(*length));
            let text = &text[..length.min(text.len())];
            Err(Error::new(
                ErrorKind::PermissionDenied,
                String::from_utf8_lossy(text).into_owned(),
            ))
        }
        _ => Err(odd()),
    }
}

/// Everything that the services connect to, each address once.
pub fn of_units(units: &[Unit]) -> Vec<Need> {
    let mut needs: Vec<Need> = Vec::new();
    for unit in units {
        for (name, value) in &unit.environment {
            let need = Kind::of(name)
                .filter(|_| !value.is_empty())
                .and_then(|kind| Need::read(kind, value));
            let Some(mut need) = need else { continue };
            for (_, value) in &mut need.options {
                if let Some(name) = value.strip_prefix("/run/secrets/") {
                    if let Some((_, file)) = unit.secrets.iter().find(|(known, _)| known == name) {
                        *value = shown(file);
                    }
                }
            }
            if !needs.contains(&need) {
                needs.push(need);
            }
        }
    }
    needs.sort_by_key(|need| need.kind);
    needs
}

/// Before the game is stopped: a missing cache or broker would keep it closed.
pub fn all_there(needs: &[Need], runner: &Runner) -> Result<()> {
    for need in needs.iter().filter(|need| need.kind != Kind::Database) {
        need.ask(runner).map_err(|failure| Failure {
            message: format!("{}: {}", need.kind.name(), failure.message),
            ..failure
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Answers every connection with the given pieces, one for each time it hears something.
    fn server(answers: Vec<Vec<u8>>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut heard = [0; 1024];
            for answer in answers {
                if stream.read(&mut heard).unwrap_or(0) == 0 {
                    return;
                }
                let _ = stream.write_all(&answer);
            }
        });
        port
    }

    fn broker(answers: Vec<Vec<u8>>) -> std::io::Result<()> {
        let port = server(answers);
        let url = format!("amqp://game:geheim@127.0.0.1:{port}");
        let need = Need::read(Kind::Broker, &url).unwrap();
        need.ask_broker(need.connect().unwrap())
    }

    #[test]
    fn an_address_is_taken_apart() {
        let need = Need::read(
            Kind::Database,
            "postgres://us%40er:p%3Aw@127.0.0.1:5433/game?sslmode=require",
        )
        .unwrap();
        assert_eq!(
            (need.user.as_str(), need.password.as_str()),
            ("us@er", "p:w")
        );
        assert_eq!(
            (need.at().as_str(), need.path.as_str()),
            ("127.0.0.1:5433", "game")
        );
        assert_eq!(
            need.options,
            [("sslmode".to_string(), "require".to_string())]
        );

        let need = Need::read(Kind::Cache, "rediss://localhost").unwrap();
        assert!(need.tls);
        assert_eq!(need.at(), "localhost:6379");
        let need = Need::read(Kind::Broker, "amqps://[::1]/%2f").unwrap();
        assert_eq!((need.at().as_str(), need.path.as_str()), ("::1:5671", "/"));
    }

    #[test]
    fn the_cache_is_asked_with_its_password() {
        let ask = |answers: &[&str]| {
            let port = server(
                answers
                    .iter()
                    .map(|text| text.as_bytes().to_vec())
                    .collect(),
            );
            let url = format!("redis://:geheim@127.0.0.1:{port}");
            let need = Need::read(Kind::Cache, &url).unwrap();
            need.ask_cache(need.connect().unwrap())
        };
        assert!(ask(&["+OK\r\n", "+PONG\r\n"]).is_ok());
        let refused = ask(&["-WRONGPASS invalid password\r\n"]).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::PermissionDenied);
        assert!(!refused.to_string().contains("geheim"));
        let odd = ask(&["HTTP/1.1 400 Bad Request\r\n", "\r\n"]).unwrap_err();
        assert_ne!(odd.kind(), ErrorKind::PermissionDenied);
    }

    #[test]
    fn the_broker_is_asked_up_to_its_virtual_host() {
        let start = framed(&[0, 10, 0, 10, 0, 9]);
        let tune = framed(&[0, 10, 0, 30, 0, 0, 0, 2, 0, 0, 0, 60]);
        let refusal = |text: &str| {
            let mut payload = vec![0, 10, 0, 50, 1, 147];
            short(&mut payload, text);
            payload.extend([0; 4]);
            framed(&payload)
        };
        let open = framed(&[0, 10, 0, 41, 0]);
        broker(vec![start.clone(), tune.clone(), open]).unwrap();

        let wrong = broker(vec![start.clone(), refusal("ACCESS_REFUSED")]).unwrap_err();
        assert_eq!(wrong.kind(), ErrorKind::PermissionDenied);
        assert_eq!(wrong.to_string(), "ACCESS_REFUSED");
        let silent = broker(vec![start.clone()]).unwrap_err();
        assert_eq!(silent.kind(), ErrorKind::PermissionDenied);
        let no_room = broker(vec![start, tune, refusal("no access to /")]).unwrap_err();
        assert_eq!(no_room.to_string(), "no access to /");
        let odd = broker(vec![b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec()]).unwrap_err();
        assert_eq!(odd.kind(), ErrorKind::InvalidData);
    }
}
