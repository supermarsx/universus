//! The two files with settings: `.deploy.local/deploy.env`, the particulars of one
//! installation, and `.env`, which Compose reads. Both are read, never run.

use std::net::IpAddr;
use std::path::Path;

use crate::failure::{at, failed, Code, Failure, Result};
use crate::place::write_private;
use crate::reach::{read_ports, Port};

// ── deploy.env ───────────────────────────────────────────────────

/// Where players come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    /// A reverse proxy in a container; the game publishes no port.
    Proxy,
    /// A reverse proxy on this machine; ports on 127.0.0.1.
    Ports,
    /// A trial on this machine, without TLS.
    Local,
}

/// Name, whether it may be missing, and what it is for, in the order of the file.
const PARTICULARS: &[(&str, bool, &str)] = &[
    (
        "PROJECT",
        false,
        "Name of the installation. Never change it after the first deploy.",
    ),
    (
        "SITE",
        true,
        "proxy: a reverse proxy in a container. ports: one on this machine. local: a trial.",
    ),
    (
        "ENGINE",
        true,
        "docker, podman or systemd. Empty: the one that is found.",
    ),
    ("SITE_URL", true, "Where players open the site."),
    (
        "PROXY_NETWORK",
        true,
        "The proxy: the network it shares with its apps, and the name of its container.",
    ),
    ("PROXY_CONTAINER", true, ""),
    (
        "SITE_ALIAS",
        true,
        "Name of the site on that network. The proxy forwards to it, port 3005.",
    ),
    (
        "WEB_PORT",
        true,
        "For ports and local: ports of this machine for the site and the admin site.",
    ),
    ("ADMIN_WEB_PORT", true, ""),
    (
        "PORTS",
        true,
        "Written by `init --adopt`: the ports of the machine, exactly as they were. Without this line only the two sites have one, on 127.0.0.1.",
    ),
    (
        "FILES",
        true,
        "Further Compose files the game was started with, with commas between them.",
    ),
    (
        "EXTRA_TRUSTED_PROXIES",
        true,
        "Further proxies in front of that one, with commas between them. May stay empty.",
    ),
    (
        "IMAGE_SOURCE",
        true,
        "Docker images: build locally (default), or ghcr for this exact Git commit.",
    ),
    (
        "BUILD_JOBS",
        true,
        "Processors for the compiler. Another number compiles everything again.",
    ),
    (
        "SERVICE_CPUS",
        true,
        "Most processors for each service and for the database, and its memory.",
    ),
    ("DATABASE_CPUS", true, ""),
    ("DATABASE_MEMORY", true, ""),
    (
        "MIN_FREE_GB",
        true,
        "A deploy does not begin with less free disk space than this.",
    ),
    (
        "PROGRAMS",
        true,
        "Only for systemd: the directory with the programs of the game.",
    ),
    (
        "HOST",
        true,
        "Only on your own computer: user@server:/directory of the installation.",
    ),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Particulars {
    values: Vec<(&'static str, String)>,
}

fn is_name(value: &str, more: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
}

fn lower(value: &str) -> bool {
    !value.chars().any(|c| c.is_ascii_uppercase())
}

fn is_site_url(value: &str, scheme: &str) -> bool {
    let Some(rest) = value.strip_prefix(scheme) else {
        return false;
    };
    let (host, port) = rest.split_once(':').unwrap_or((rest, "1"));
    is_name(host, ".-")
        && lower(host)
        && !host.ends_with(['.', '-'])
        && !port.starts_with('0')
        && port.parse::<u16>().is_ok()
}

fn number(value: &str) -> Option<u32> {
    (!value.starts_with(['0', '+']))
        .then(|| value.parse().ok())
        .flatten()
        .filter(|number| *number <= 999_999)
}

impl Particulars {
    pub fn get(&self, name: &str) -> &str {
        self.values
            .iter()
            .find(|(known, _)| *known == name)
            .map_or("", |(_, value)| value)
    }

    pub fn set(&mut self, name: &str, value: &str) {
        let known = PARTICULARS
            .iter()
            .find(|(known, ..)| *known == name)
            .expect("only names of the table are set");
        self.values.retain(|(name, _)| *name != known.0);
        self.values.push((known.0, value.to_string()));
    }

    pub fn site(&self) -> Site {
        match self.get("SITE") {
            "ports" => Site::Ports,
            "local" => Site::Local,
            // The files of deploy.sh do not have the line.
            _ => Site::Proxy,
        }
    }

    /// Only of an installation that was taken over: its ports, which then are the whole
    /// truth, and a sign that its names stay as well.
    pub fn ports(&self) -> Option<Vec<Port>> {
        match self.get("PORTS") {
            "" => None,
            text => read_ports(text),
        }
    }

    pub fn or<'a>(&'a self, name: &str, otherwise: &'a str) -> &'a str {
        match self.get(name) {
            "" => otherwise,
            value => value,
        }
    }

    /// What is wrong with a value, or nothing.
    pub fn wrong(&self, name: &str) -> Option<String> {
        let value = self.get(name);
        let processors = std::thread::available_parallelism().map_or(1, usize::from);
        if value.is_empty() {
            let needed = match name {
                "PROJECT" => true,
                "SITE_URL" => self.site() != Site::Local,
                "PROXY_NETWORK" | "PROXY_CONTAINER" | "SITE_ALIAS" => {
                    self.site() == Site::Proxy && self.get("ENGINE") != "systemd"
                }
                "PROGRAMS" => self.get("ENGINE") == "systemd",
                _ => false,
            };
            return needed.then(|| "is missing".to_string());
        }
        let good = match name {
            "PROJECT" => {
                value.len() >= 2 && value.len() <= 41 && lower(value) && is_name(value, "-_")
            }
            "SITE" => ["proxy", "ports", "local"].contains(&value),
            "ENGINE" => ["docker", "podman", "systemd"].contains(&value),
            "SITE_URL" => {
                is_site_url(value, "https://")
                    || (self.site() == Site::Local && is_site_url(value, "http://"))
            }
            "PROXY_NETWORK" => {
                is_name(value, "_.-")
                    && !["bridge", "host", "none"].contains(&value)
                    && value != format!("{}_default", self.get("PROJECT"))
            }
            "PROXY_CONTAINER" => {
                is_name(value, "_.-") && value.contains(|c: char| c.is_ascii_alphabetic())
            }
            "SITE_ALIAS" => {
                value.len() >= 2
                    && value.len() <= 63
                    && value.starts_with(|c: char| c.is_ascii_lowercase())
                    && lower(value)
                    && is_name(value, "-")
                    && !value.ends_with('-')
            }
            "EXTRA_TRUSTED_PROXIES" => value.split(',').all(|entry| {
                let (address, bits) = entry.split_once('/').unwrap_or((entry, "1"));
                !address.is_empty()
                    && address
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || ":._-".contains(c))
                    && number(bits).is_some_and(|bits| bits <= 128)
            }),
            "IMAGE_SOURCE" => {
                value == "build" || (value == "ghcr" && matches!(self.get("ENGINE"), "" | "docker"))
            }
            "BUILD_JOBS" => number(value).is_some_and(|jobs| jobs as usize <= processors),
            "SERVICE_CPUS" | "DATABASE_CPUS" => {
                value.chars().all(|c| c.is_ascii_digit() || c == '.')
                    && value
                        .parse::<f64>()
                        .is_ok_and(|count| count > 0.0 && count <= processors as f64)
            }
            "DATABASE_MEMORY" => {
                value.ends_with(['m', 'g']) && number(&value[..value.len() - 1]).is_some()
            }
            "MIN_FREE_GB" => number(value).is_some(),
            "WEB_PORT" | "ADMIN_WEB_PORT" => number(value).is_some_and(|port| port <= 65_535),
            "PORTS" => read_ports(value).is_some() && self.site() != Site::Proxy,
            "PROGRAMS" => Path::new(value).is_absolute(),
            "HOST" => Host::read(value).is_ok(),
            _ => true,
        };
        if good {
            return None;
        }
        Some(match name {
            "PROJECT" => "must be small letters, digits, - and _, such as game-test".into(),
            "SITE" => "must be proxy, ports or local".into(),
            "ENGINE" => "must be docker, podman or systemd".into(),
            "IMAGE_SOURCE" => "must be build or, for Docker, ghcr".into(),
            "SITE_URL" => "must be https and a name in small letters without a path, such as https://play.example.com".into(),
            "PROXY_NETWORK" => "must be the network that the proxy shares with its apps, such as proxy".into(),
            "PROXY_CONTAINER" => "must be the name of the container of the proxy, such as proxy-1".into(),
            "SITE_ALIAS" => "must be small letters, digits and -, such as game-web".into(),
            "EXTRA_TRUSTED_PROXIES" => "must be addresses, networks or names with commas between them, without spaces".into(),
            "DATABASE_MEMORY" => "must be an amount such as 4g or 512m".into(),
            "MIN_FREE_GB" => "must be a whole number".into(),
            "WEB_PORT" | "ADMIN_WEB_PORT" => "must be a port from 1 to 65535".into(),
            "PORTS" => "must be none or a list such as rust-web-frontend=0.0.0.0:8080:3005, and does not go with SITE=proxy".into(),
            "PROGRAMS" => "must be a whole path, such as /opt/universus/bin".into(),
            "HOST" => "must look like user@server:/directory".into(),
            _ => format!("must be a number from 1 to {processors}"),
        })
    }

    /// Every fault, each with the name of the line.
    pub fn faults(&self) -> Vec<String> {
        if !self.get("HOST").is_empty() && self.get("PROJECT").is_empty() {
            return self
                .wrong("HOST")
                .map(|what| format!("HOST {what}"))
                .into_iter()
                .collect();
        }
        let mut faults: Vec<String> = PARTICULARS
            .iter()
            .filter_map(|(name, ..)| Some(format!("{name} {}", self.wrong(name)?)))
            .collect();
        if !self.get("HOST").is_empty() {
            faults.push(
                "HOST stands alone, on your own computer; PROJECT belongs to the server".into(),
            );
        }
        faults
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut found = Self::default();
        for (at, line) in text.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let bad = |what: String| {
                Failure::new(
                    Code::NotSetUp,
                    format!(".deploy.local/deploy.env, line {}: {what}", at + 1),
                )
                .next("Correct the file with an editor")
            };
            let known = line.split_once('=').and_then(|(name, value)| {
                let (name, ..) = PARTICULARS.iter().find(|(known, ..)| *known == name)?;
                Some((*name, value))
            });
            let Some((name, value)) = known else {
                let names: Vec<_> = PARTICULARS.iter().map(|(name, ..)| *name).collect();
                return Err(bad(format!("not one of {}", names.join(", "))));
            };
            if found.values.iter().any(|(known, _)| *known == name) {
                return Err(bad(format!("{name} is there twice")));
            }
            found.values.push((name, value.to_string()));
        }
        Ok(found)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Failure::new(
                    Code::NotSetUp,
                    "the game is not set up here: there is no .deploy.local/deploy.env",
                )
                .next("Run: universus init"))
            }
            Err(error) => return at("reading .deploy.local/deploy.env", Err(error)),
        };
        let particulars = Self::parse(&text)?;
        let faults = particulars.faults();
        if faults.is_empty() {
            Ok(particulars)
        } else {
            Err(Failure::new(
                Code::NotSetUp,
                format!(
                    ".deploy.local/deploy.env has to be corrected:\n  {}",
                    faults.join("\n  ")
                ),
            )
            .next("Correct the file with an editor, then run: universus check"))
        }
    }

    pub fn text(&self) -> String {
        let mut out = String::from(
            "# Particulars of this installation, for the command universus. Git ignores this file.\n\
             # Passwords do not belong here; they are in .env, which `universus deploy` makes.\n\n",
        );
        for (name, _, about) in PARTICULARS {
            let value = self.get(name);
            let always = ["PROJECT", "SITE", "SITE_URL", "EXTRA_TRUSTED_PROXIES"];
            if value.is_empty() && !always.contains(name) {
                continue;
            }
            if !about.is_empty() {
                out.push_str(&format!("# {about}\n"));
            }
            out.push_str(&format!("{name}={value}\n"));
        }
        out
    }
}

// ── Another machine ──────────────────────────────────────────────

/// user@server:/directory
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub server: String,
    pub directory: String,
}

impl Host {
    pub fn read(text: &str) -> Result<Self> {
        let wrong = || {
            crate::failure::usage("the machine must look like user@server:/directory")
                .next("For example: --host admin@server:/srv/universus")
        };
        let (server, directory) = text.split_once(":/").ok_or_else(wrong)?;
        // A name that begins with - would be an option for ssh.
        if !is_name(server, "@._-") && server.parse::<IpAddr>().is_err() {
            return Err(wrong());
        }
        Ok(Self {
            server: server.to_string(),
            directory: format!("/{directory}"),
        })
    }
}

// ── .env ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvFile {
    lines: Vec<String>,
}

impl EnvFile {
    pub fn parse(text: &str) -> Self {
        Self {
            lines: text.lines().map(str::to_string).collect(),
        }
    }

    pub fn read(path: &Path) -> Result<Option<Self>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(Self::parse(&text))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => at("reading .env", Err(error)),
        }
    }

    /// The last line counts, as with Compose.
    pub fn get(&self, name: &str) -> Option<String> {
        self.names()
            .filter(|(known, _)| *known == name)
            .last()
            .map(|(_, value)| plain_value(value))
    }

    /// Set to something.
    pub fn filled(&self, name: &str) -> Option<String> {
        self.get(name).filter(|value| !value.is_empty())
    }

    pub fn names(&self) -> impl Iterator<Item = (&str, &str)> {
        self.lines.iter().filter_map(|line| {
            let line = line.trim();
            if line.starts_with('#') {
                return None;
            }
            let (name, value) = line.split_once('=')?;
            Some((name.trim_start_matches("export ").trim(), value.trim()))
        })
    }

    /// Replaces the line, or adds one at the end. Comments stay.
    pub fn set(&mut self, name: &str, value: &str) -> Result<()> {
        let line = format!("{name}={}", written_value(value)?);
        let is_it = |line: &String| {
            !line.trim_start().starts_with('#')
                && line
                    .split_once('=')
                    .is_some_and(|(known, _)| known.trim() == name)
        };
        match self.lines.iter().rposition(is_it) {
            Some(at) => self.lines[at] = line,
            None => self.lines.push(line),
        }
        Ok(())
    }

    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        write_private(path, &self.text())
    }
}

fn plain_value(value: &str) -> String {
    for quote in ['\'', '"'] {
        if let Some(inner) = value.strip_prefix(quote) {
            if let Some((inner, _)) = inner.rsplit_once(quote) {
                return if quote == '"' {
                    inner
                        .replace("\\\"", "\"")
                        .replace("\\$", "$")
                        .replace("\\\\", "\\")
                } else {
                    inner.to_string()
                };
            }
        }
    }
    // Compose: a # after a space begins a comment.
    value
        .split(" #")
        .next()
        .unwrap_or("")
        .trim_end()
        .to_string()
}

fn written_value(value: &str) -> Result<String> {
    if value.contains(['\n', '\r', '\0']) {
        return Err(failed("a setting must be one line"));
    }
    let simple = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_./:@,+=-;?&%{}\"".contains(c))
        && !value.starts_with('"');
    if simple {
        Ok(value.to_string())
    } else if !value.contains('\'') {
        Ok(format!("'{value}'"))
    } else {
        let value = value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$");
        Ok(format!("\"{value}\""))
    }
}

/// Parts of names whose values are never shown.
const SECRET_PARTS: &[&str] = &[
    "PASSWORD",
    "SECRET",
    "TOKEN",
    "KEY",
    "PEPPER",
    "CREDENTIAL",
    "DATABASE",
    "USERNAME",
    "SID",
    "WEBHOOK",
    "PRIVATE",
    "OWNER",
];
/// Names with such a part whose values are public.
const PUBLIC_NAMES: &[&str] = &[
    "AUTH_JWT_SIGNING_KEY_ID",
    "AUTH_JWT_VERIFICATION_KEYS",
    "PRIVACY_EXPORT_ACTIVE_KEY_ID",
    "API_DATABASE_CONNECTIONS",
    "DATABASE_URL_OPTIONS",
];

/// Whether a value must not be shown. When in doubt it is a secret: a name that
/// `.env.example` does not know counts as one, too.
pub fn is_secret(name: &str, value: &str, example: &EnvFile) -> bool {
    if value.is_empty() {
        return false;
    }
    looks_secret(name, value)
        || (example.get(name).is_none()
            && !PUBLIC_NAMES.contains(&name)
            && !name.ends_with("_FILE"))
}

/// The same without `.env.example`, for the settings inside of a container.
pub fn looks_secret(name: &str, value: &str) -> bool {
    // user:password@ in an address.
    if value.contains("://") && value.contains('@') {
        return true;
    }
    if PUBLIC_NAMES.contains(&name) || name.ends_with("_FILE") {
        return false;
    }
    SECRET_PARTS.iter().any(|part| name.contains(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "# of deploy.sh\nPROJECT=game-test\nSITE_URL=https://play.example.com\n\
        PROXY_NETWORK=proxy\nPROXY_CONTAINER=proxy-1\nSITE_ALIAS=game-web\nEXTRA_TRUSTED_PROXIES=\n\
        BUILD_JOBS=1\nSERVICE_CPUS=1\nDATABASE_CPUS=1\nDATABASE_MEMORY=4g\nMIN_FREE_GB=60\r\n";

    #[test]
    fn the_file_of_deploy_sh_stays_valid() {
        let found = Particulars::parse(OLD).unwrap();
        assert_eq!(found.faults(), Vec::<String>::new());
        assert_eq!(found.site(), Site::Proxy);
        assert_eq!(found.get("MIN_FREE_GB"), "60");
        // And what we write is read again the same.
        let again = Particulars::parse(&found.text()).unwrap();
        for (name, ..) in PARTICULARS {
            assert_eq!(again.get(name), found.get(name), "{name}");
        }
    }

    #[test]
    fn prebuilt_images_are_an_explicit_docker_choice() {
        let mut given = Particulars::parse(OLD).unwrap();
        assert_eq!(given.or("IMAGE_SOURCE", "build"), "build");
        given.set("IMAGE_SOURCE", "ghcr");
        assert!(given.faults().is_empty());
        assert_eq!(
            Particulars::parse(&given.text())
                .unwrap()
                .get("IMAGE_SOURCE"),
            "ghcr"
        );
        given.set("ENGINE", "podman");
        assert!(given.wrong("IMAGE_SOURCE").is_some());
        given.set("ENGINE", "docker");
        given.set("IMAGE_SOURCE", "latest");
        assert!(given.wrong("IMAGE_SOURCE").is_some());
    }

    #[test]
    fn faults_of_the_file_are_named() {
        for (from, to, says) in [
            ("PROJECT=game-test", "PROJECT=Game", "small letters"),
            ("PROJECT=game-test", "", "PROJECT is missing"),
            ("https://play", "http://play", "must be https"),
            (".example.com", ".example.com/game", "without a path"),
            (
                "PROXY_NETWORK=proxy",
                "PROXY_NETWORK=host",
                "shares with its apps",
            ),
            (
                "PROXY_NETWORK=proxy",
                "PROXY_NETWORK=game-test_default",
                "shares with its apps",
            ),
            (
                "PROXY_CONTAINER=proxy-1",
                "PROXY_CONTAINER=192.0.2.1",
                "container of the proxy",
            ),
            ("SITE_ALIAS=game-web", "SITE_ALIAS=-web", "SITE_ALIAS must"),
            ("PROXIES=", "PROXIES=192.0.2.0/24,", "without spaces"),
            ("PROXIES=", "PROXIES=192.0.2.1, 192.0.2.2", "without spaces"),
            ("BUILD_JOBS=1", "BUILD_JOBS=100000", "from 1 to"),
            ("SERVICE_CPUS=1", "SERVICE_CPUS=0", "from 1 to"),
            ("MEMORY=4g", "MEMORY=4", "4g or 512m"),
            ("FREE_GB=60", "FREE_GB=lots", "whole number"),
        ] {
            let faults = Particulars::parse(&OLD.replace(from, to)).unwrap().faults();
            assert_eq!(faults.len(), 1, "{to}: {faults:?}");
            assert!(faults[0].contains(says), "{to}: {faults:?}");
        }
        for text in ["PROJEKT=x", "no equals sign", "PROJECT=a\nPROJECT=b"] {
            assert_eq!(Particulars::parse(text).unwrap_err().code, Code::NotSetUp);
        }
    }

    #[test]
    fn a_trial_needs_only_a_name() {
        let trial = Particulars::parse("PROJECT=try-it\nSITE=local\n").unwrap();
        assert_eq!(trial.faults(), Vec::<String>::new());
        let ports = Particulars::parse("PROJECT=try-it\nSITE=ports\n").unwrap();
        assert_eq!(ports.faults(), ["SITE_URL is missing"]);
        let far = Particulars::parse("HOST=admin@server:/srv/game\n").unwrap();
        assert_eq!(far.faults(), Vec::<String>::new());
    }

    #[test]
    fn a_machine_cannot_smuggle_an_option_into_ssh() {
        let host = Host::read("admin@server:/srv/the game").unwrap();
        assert_eq!(
            (host.server.as_str(), host.directory.as_str()),
            ("admin@server", "/srv/the game")
        );
        for wrong in [
            "-oProxyCommand=run:/y",
            "server",
            "server:relative",
            "a server:/x",
            ":/x",
        ] {
            assert!(Host::read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn env_keeps_comments_and_every_kind_of_value() {
        let mut env = EnvFile::parse("# mail\nEMAIL_FROM=a@b.c # why\n#EMAIL_FROM=old\nX=1\nX=2\n");
        assert_eq!(env.get("EMAIL_FROM").as_deref(), Some("a@b.c"));
        assert_eq!(env.get("X").as_deref(), Some("2"));
        for value in [
            "plain",
            "with space",
            "a$b#c",
            "it's \"$5\" \\ ok",
            "",
            "{\"v1\":\"a==\"}",
        ] {
            env.set("EMAIL_SMTP_PASSWORD", value).unwrap();
            let read = EnvFile::parse(&env.text());
            assert_eq!(
                read.get("EMAIL_SMTP_PASSWORD").as_deref(),
                Some(value),
                "{}",
                env.text()
            );
        }
        assert!(env.text().starts_with("# mail\n"));
        assert_eq!(env.text().matches("EMAIL_SMTP_PASSWORD").count(), 1);
        assert!(env.set("X", "two\nlines").is_err());
    }

    /// Every setting that Compose reads is either shown on purpose or hidden.
    #[test]
    fn no_secret_is_ever_shown() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let example = EnvFile::read(&root.join(".env.example")).unwrap().unwrap();
        for name in [
            "POSTGRES_PASSWORD",
            "DATABASE_SERVICE_PASSWORD",
            "BACKUP_DATABASE_PASSWORD",
            "AUTH_JWT_PRIVATE_KEY_BASE64",
            "AUTH_SESSION_DIGEST_KEY",
            "AUTH_ACTION_TOKEN_KEY",
            "AUTH_SECOND_FACTOR_KEYS",
            "SCHEDULER_WORKER_REALTIME_PUBLISH_TOKEN",
            "PRIVACY_EXPORT_KEYRING_JSON",
            "PRIVACY_REQUEST_IP_PEPPER",
            "STRIPE_SECRET_KEY",
            "STRIPE_WEBHOOK_SECRETS",
            "STRIPE_FUNDING_WEBHOOK_SECRET",
            "ADYEN_HMAC_KEYS",
            "SMS_ACCOUNT_SID",
            "SHARD_DATABASES",
            "SHARD_OWNER_DATABASES",
            "EMAIL_SMTP_PASSWORD",
            "ANTICHEAT_LLM_API_KEY",
            "SOMETHING_NEW_THAT_NOBODY_KNOWS",
        ] {
            assert!(is_secret(name, "value", &example), "{name}");
        }
        assert!(is_secret(
            "EMAIL_PROVIDER_URL",
            "smtp://me:pw@mail:587",
            &example
        ));
        for name in [
            "PUBLIC_SITE_URL",
            "BACKUP_ENCRYPTION_RECIPIENT",
            "BACKUP_VERIFY_IDENTITY_FILE",
        ] {
            assert!(!is_secret(name, "value", &example), "{name}");
        }
    }
}
