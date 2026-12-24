//! Without containers: the services as units of systemd, on a machine that has its own
//! PostgreSQL, cache and message broker.
//!
//! There is no second list of services. The units are made from docker-compose.yml,
//! with the names of other services replaced by 127.0.0.1.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use yaml_rust2::{Yaml, YamlLoader};

use crate::deploy::answers;
use crate::engine::{Engine, Kind, Service};
use crate::failure::{at, failed, Code, Failure, Result};
use crate::git::Git;
use crate::needs::{self, Need};
use crate::place::{close_to_others, write_private, Place};
use crate::run::{shown, unless_stopped, Output, Runner};
use crate::screen::{now_unix, utc};
use crate::settings::{EnvFile, Particulars};

/// The first port for health and metrics. In containers every service has the same.
const FIRST_METRICS_PORT: usize = 9464;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// rust-api-gateway
    pub service: String,
    /// app-api-gateway
    pub program: String,
    pub environment: Vec<(String, String)>,
    /// Name inside of the unit, and the file.
    pub secrets: Vec<(String, PathBuf)>,
    pub metrics_port: usize,
}

pub struct Systemd {
    pub runner: Runner,
    pub place: Place,
    pub particulars: Particulars,
}

// ── Reading docker-compose.yml ───────────────────────────────────

fn text_of(value: &Yaml) -> Option<String> {
    match value {
        Yaml::String(text) | Yaml::Real(text) => Some(text.clone()),
        Yaml::Integer(number) => Some(number.to_string()),
        Yaml::Boolean(yes) => Some(yes.to_string()),
        Yaml::Null => Some(String::new()),
        _ => None,
    }
}

/// Names and values with what `<<` brings in; the nearer one wins.
fn merged(value: &Yaml) -> Vec<(String, Yaml)> {
    let Some(map) = value.as_hash() else {
        return Vec::new();
    };
    let mut found: Vec<(String, Yaml)> = Vec::new();
    let mut add = |name: String, value: Yaml| {
        if !found.iter().any(|(known, _)| *known == name) {
            found.push((name, value));
        }
    };
    for (name, value) in map {
        if let Some(name) = text_of(name).filter(|name| name != "<<") {
            add(name, value.clone());
        }
    }
    if let Some(from) = map.get(&Yaml::String("<<".into())) {
        let all = from.as_vec().cloned().unwrap_or_else(|| vec![from.clone()]);
        for (name, value) in all.iter().flat_map(merged) {
            add(name, value);
        }
    }
    found
}

fn field(fields: &[(String, Yaml)], name: &str) -> Yaml {
    fields
        .iter()
        .find(|(known, _)| known == name)
        .map_or(Yaml::BadValue, |(_, value)| value.clone())
}

/// `${NAME}`, `${NAME:-otherwise}`, `${NAME:?message}` and `$$`, as Compose does it.
fn filled_in(text: &str, get: &dyn Fn(&str) -> Option<String>) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('$') {
            out.push('$');
            rest = after;
            continue;
        }
        let Some(inner) = rest.strip_prefix('{') else {
            out.push('$');
            continue;
        };
        let mut depth = 1;
        let end = inner
            .char_indices()
            .find(|(_, c)| {
                depth += match c {
                    '{' => 1,
                    '}' => -1,
                    _ => 0,
                };
                depth == 0
            })
            .map(|(at, _)| at)
            .ok_or_else(|| failed(format!("docker-compose.yml: no end of ${{ in {text}")))?;
        let (whole, after) = (&inner[..end], &inner[end + 1..]);
        rest = after;
        let length = whole
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(whole.len());
        let (name, rule) = whole.split_at(length);
        let value = get(name).filter(|value| !value.is_empty() || !rule.starts_with(':'));
        match (value, rule.trim_start_matches(':')) {
            (Some(value), _) => out.push_str(&value),
            (None, rule) if rule.starts_with('-') => out.push_str(&filled_in(&rule[1..], get)?),
            (None, rule) if rule.starts_with('?') => {
                return Err(Failure::new(
                    Code::NotSetUp,
                    format!(".env: {name} is missing. {}", &rule[1..]),
                )
                .next("Set it in .env; .env.example explains it"))
            }
            (None, _) => {}
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// `http://rust-bot-api:4001` -> `http://127.0.0.1:4001`, and the names in a list.
fn on_this_machine(value: &str, names: &[String], ports: &[(String, String)]) -> String {
    let mut value = value.to_string();
    for name in names {
        let mut out = String::new();
        let mut rest = value.as_str();
        while let Some(at) = rest.find(name.as_str()) {
            let (before, found) = rest.split_at(at);
            let after = &found[name.len()..];
            let begins = before
                .chars()
                .last()
                .or_else(|| out.chars().last())
                .is_none_or(|c| "/@,".contains(c));
            let port: String = after
                .strip_prefix(':')
                .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect())
                .unwrap_or_default();
            let in_list = name.contains('-') && (after.is_empty() || after.starts_with(','));
            out.push_str(before);
            if begins && !port.is_empty() {
                let own = ports.iter().find(|(known, _)| known == name);
                let port_here = own.map_or(port.as_str(), |(_, port)| port);
                out.push_str(&format!("127.0.0.1:{port_here}"));
                rest = &after[1 + port.len()..];
            } else if begins && in_list {
                out.push_str("127.0.0.1");
                rest = after;
            } else {
                out.push_str(name);
                rest = after;
            }
        }
        out.push_str(rest);
        value = out;
    }
    value
}

/// Every service of ours, with everything it is told.
pub fn units(file: &str, get: &dyn Fn(&str) -> Option<String>, root: &Path) -> Result<Vec<Unit>> {
    let documents = YamlLoader::load_from_str(file)
        .map_err(|error| failed(format!("docker-compose.yml cannot be read: {error}")))?;
    let whole = documents.first().map(merged).unwrap_or_default();
    let services = merged(&field(&whole, "services"));
    let files = merged(&field(&whole, "secrets"));
    let names: Vec<String> = services.iter().map(|(name, _)| name.clone()).collect();
    // Of the programs that the machine has of its own.
    let ports: Vec<(String, String)> = [
        ("database", "POSTGRES_PORT"),
        ("redis", "REDIS_PORT"),
        ("cache", "CACHE_PORT"),
        ("rabbitmq", "RABBITMQ_PORT"),
        ("message-broker", "MESSAGE_BROKER_PORT"),
    ]
    .iter()
    .filter_map(|(name, setting)| {
        Some((
            name.to_string(),
            get(setting).filter(|port| !port.is_empty())?,
        ))
    })
    .collect();
    let mut units = Vec::new();
    for (service, value) in &services {
        let fields = merged(value);
        let build = merged(&field(&fields, "build"));
        let arguments = merged(&field(&build, "args"));
        let named = arguments.iter().find(|(name, _)| name == "BIN_NAME");
        let Some(program) = named.and_then(|(_, value)| text_of(value)) else {
            continue;
        };
        let metrics_port = FIRST_METRICS_PORT + units.len();
        let mut environment = Vec::new();
        for (name, value) in merged(&field(&fields, "environment")) {
            let text = filled_in(&text_of(&value).unwrap_or_default(), get)?;
            let text = match name.as_str() {
                "METRICS_PORT" => metrics_port.to_string(),
                _ => on_this_machine(&text, &names, &ports),
            };
            environment.push((name, text));
        }
        let mut secrets = Vec::new();
        for secret in field(&fields, "secrets").as_vec().into_iter().flatten() {
            let parts = merged(secret);
            let source = text_of(&field(&parts, "source"))
                .or_else(|| text_of(secret))
                .unwrap_or_default();
            let target = text_of(&field(&parts, "target")).unwrap_or_else(|| source.clone());
            let file =
                text_of(&field(&merged(&field(&files, &source)), "file")).unwrap_or_default();
            secrets.push((target, root.join(filled_in(&file, get)?)));
        }
        units.push(Unit {
            service: service.clone(),
            program,
            environment,
            secrets,
            metrics_port,
        });
    }
    if units.is_empty() {
        return Err(failed("docker-compose.yml names no service of the game"));
    }
    Ok(units)
}

// ── Files for systemd ────────────────────────────────────────────

impl Unit {
    fn name(&self, project: &str) -> String {
        format!("{project}-{}.service", self.service)
    }

    /// Only root reads it; systemd hands it to the service.
    fn environment_file(&self, project: &str) -> String {
        let mut out = String::from("# Made by the command universus; change .env instead.\n");
        let unit = self.name(project);
        for (name, value) in &self.environment {
            let value = value.replace("/run/secrets/", &format!("/run/credentials/{unit}/"));
            let mut quoted = String::new();
            for c in value.chars() {
                if "\\\"$`".contains(c) {
                    quoted.push('\\');
                }
                quoted.push(c);
            }
            out.push_str(&format!("{name}=\"{quoted}\"\n"));
        }
        out
    }

    fn file(&self, project: &str) -> String {
        let secrets: String = self
            .secrets
            .iter()
            .map(|(target, path)| format!("LoadCredential={target}:{}\n", shown(path)))
            .collect();
        format!(
            "# Made by the command universus; it writes this file anew with every deploy.
[Unit]
Description=Universus {service} ({project})
Wants=network-online.target
After=network-online.target postgresql.service
PartOf={project}.target
StartLimitIntervalSec=0

[Service]
ExecStart={home}/bin/{program}
WorkingDirectory={home}
EnvironmentFile=/etc/{project}/{service}.env
{secrets}Restart=always
RestartSec=3
TimeoutStopSec=30
DynamicUser=yes
NoNewPrivileges=yes
CapabilityBoundingSet=
ProtectSystem=strict
ProtectHome=yes
PrivateDevices=yes
PrivateTmp=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictSUIDSGID=yes
MemoryMax=512M
TasksMax=1024

[Install]
WantedBy={project}.target
",
            service = self.service,
            program = self.program,
            home = home(project),
        )
    }
}

fn home(project: &str) -> String {
    format!("/usr/local/lib/{project}")
}

impl Systemd {
    fn project(&self) -> &str {
        self.particulars.get("PROJECT")
    }

    fn target(&self) -> String {
        format!("{}.target", self.project())
    }

    fn env(&self) -> Result<EnvFile> {
        EnvFile::read(&self.place.env())?.ok_or_else(|| {
            Failure::new(Code::NotSetUp, "there is no .env").next("Run: universus deploy")
        })
    }

    fn units(&self, env: &EnvFile) -> Result<Vec<Unit>> {
        let text = at(
            "reading docker-compose.yml",
            std::fs::read_to_string(self.place.root.join("docker-compose.yml")),
        )?;
        let site = self.particulars.get("SITE_URL").to_string();
        let proxies = match self.particulars.get("EXTRA_TRUSTED_PROXIES") {
            "" => "127.0.0.1".to_string(),
            more => format!("127.0.0.1,{more}"),
        };
        let get = |name: &str| match name {
            "PUBLIC_SITE_URL" | "REALTIME_ALLOWED_ORIGINS" if !site.is_empty() => {
                Some(site.clone())
            }
            "TRUSTED_PROXIES" => Some(proxies.clone()),
            "COOKIE_SECURE" => Some("true".to_string()),
            _ => env.get(name),
        };
        units(&text, &get, &self.place.root)
    }

    fn act(&self, arguments: &[&str]) -> Result<()> {
        self.runner.act(
            &format!("systemctl {}", arguments[0]),
            "systemctl",
            arguments,
        )
    }

    fn write(&self, path: &str, text: &str, open: bool) -> Result<()> {
        if self.runner.dry {
            self.runner.screen.say(format!("   would write {path}"));
            return Ok(());
        }
        let path = Path::new(path);
        write_private(path, text)?;
        if open {
            close_to_others(path, 0o644)?;
        }
        Ok(())
    }

    fn names(&self, services: &[String]) -> Vec<String> {
        if services.is_empty() {
            return vec![self.target()];
        }
        services
            .iter()
            .map(|name| format!("{}-{name}.service", self.project()))
            .collect()
    }

    fn on_units(&self, verb: &str, services: &[String]) -> Result<()> {
        let names = self.names(services);
        let mut arguments = vec![verb];
        arguments.extend(names.iter().map(String::as_str));
        self.act(&arguments)
    }

    /// The database, the cache and the broker as the services are told to find them.
    pub fn needs(&self) -> Result<Vec<Need>> {
        Ok(needs::of_units(&self.units(&self.env()?)?))
    }

    pub fn check_machine(&self) -> Result<Vec<String>> {
        let version = self.runner.look("systemctl", &["--version"]).map_err(|_| {
            Failure::new(Code::NoEngine, "this machine has no systemd").next("Use Docker or Podman")
        })?;
        let first = version.text.lines().next().unwrap_or_default().to_string();
        let number: u32 = first
            .split_whitespace()
            .nth(1)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if number < 247 {
            return Err(Failure::new(
                Code::NoEngine,
                format!("{first} is too old, 247 is needed"),
            ));
        }
        for program in ["psql", "pg_dump", "pg_isready", "bash"] {
            if !self.runner.has(program) {
                return Err(
                    Failure::new(Code::NoEngine, format!("{program} is missing"))
                        .next("Install the programs of PostgreSQL 16 for clients"),
                );
            }
        }
        Ok(vec![first])
    }

    fn must_be_root(&self) -> Result<()> {
        let id = self.runner.look("id", &["-u"])?;
        if id.text.trim() == "0" || self.runner.dry {
            Ok(())
        } else {
            Err(
                failed("units for the whole machine can only be written by root")
                    .next("Run the command with sudo"),
            )
        }
    }

    /// The script of the image makes them. So there is one place that knows them all.
    fn make_secrets(&self) -> Result<()> {
        if self.place.secrets().exists() {
            return Err(
                Failure::new(Code::NotSetUp, "there is secrets/ but no .env")
                    .next("Put the .env that belongs to it back"),
            );
        }
        let stage = self
            .place
            .make_private()?
            .join(format!("new.{}", std::process::id()));
        at(
            "making a directory for the new secrets",
            std::fs::create_dir(&stage),
        )?;
        let made = self.run_local_env(&stage, "new").and_then(|()| {
            let text = at("reading the new settings", std::fs::read_to_string(stage.join(".env")))?;
            let mut out = format!(
                "# Made by `universus deploy`. .env.example explains every setting.\nDEPLOY_PROJECT={}\nPAYMENTS_LIVE_ENABLED=false\n",
                self.project()
            );
            for line in text.lines() {
                let ours = ["MIGRATE_WITHOUT_BACKUP=", "DATABASE_URL=", "PUBLIC_SITE_URL=", "REALTIME_ALLOWED_ORIGINS=", "#"];
                if !ours.iter().any(|begin| line.starts_with(begin)) {
                    out.push_str(line);
                    out.push('\n');
                }
            }
            at("moving secrets/", std::fs::rename(stage.join("secrets"), self.place.secrets()))?;
            write_private(&self.place.env(), &out)
        });
        let _ = std::fs::remove_dir_all(&stage);
        made
    }

    fn run_local_env(&self, directory: &Path, mode: &str) -> Result<()> {
        let dockerfile = at(
            "reading crates/Dockerfile.service",
            std::fs::read_to_string(self.place.root.join("crates/Dockerfile.service")),
        )?;
        let script = local_env_script(&dockerfile)
            .ok_or_else(|| failed("crates/Dockerfile.service does not hold local-env any more"))?
            .replace("/out", &shown(directory));
        let path = self.place.make_private()?.join("local-env");
        write_private(&path, &script)?;
        let mut runner = self.runner.clone();
        let programs = self.particulars.get("PROGRAMS");
        let paths = std::env::var("PATH").unwrap_or_default();
        runner
            .set
            .push(("PATH".into(), format!("{programs}:{paths}")));
        runner
            .act_quietly("making the secrets", "bash", &[&shown(&path), mode])
            .map(drop)
    }

    pub fn renew_tokens(&self) -> Result<()> {
        self.must_be_root()?;
        self.run_local_env(&self.place.root.clone(), "renew")
    }

    /// For psql and the scripts of the migrations; the password is in the environment.
    fn database(&self, env: &EnvFile) -> Runner {
        let mut runner = self.runner.clone();
        let or =
            |name: &str, otherwise: &str| env.filled(name).unwrap_or_else(|| otherwise.to_string());
        runner.set.extend([
            ("PGHOST".to_string(), "127.0.0.1".to_string()),
            ("PGPORT".to_string(), or("POSTGRES_PORT", "5432")),
            ("PGDATABASE".to_string(), or("POSTGRES_DB", "universus_rpg")),
            ("PGUSER".to_string(), or("POSTGRES_USER", "postgres")),
            ("PGPASSWORD".to_string(), or("POSTGRES_PASSWORD", "")),
            (
                "DATABASE_SERVICE_PASSWORD".to_string(),
                or("DATABASE_SERVICE_PASSWORD", ""),
            ),
        ]);
        runner
    }

    fn copy_programs(&self, units: &[Unit]) -> Result<()> {
        let from = PathBuf::from(self.particulars.get("PROGRAMS"));
        let missing: Vec<&str> = units
            .iter()
            .map(|unit| unit.program.as_str())
            .filter(|program| !from.join(program).is_file())
            .collect();
        if !missing.is_empty() {
            return Err(
                failed(format!("{} has no {}", shown(&from), missing.join(", ")))
                    .next("Build them: cargo build --release --locked --workspace --bins"),
            );
        }
        let home = home(self.project());
        if self.runner.dry {
            self.runner.screen.say(format!(
                "   would copy {} programs to {home}/bin and keep the old ones in {home}/before",
                units.len()
            ));
            return Ok(());
        }
        let home = PathBuf::from(home);
        let next = home.join("next");
        let _ = std::fs::remove_dir_all(&next);
        at(
            "copying the programs",
            (|| {
                std::fs::create_dir_all(next.join("bin"))?;
                for unit in units {
                    std::fs::copy(
                        from.join(&unit.program),
                        next.join("bin").join(&unit.program),
                    )?;
                }
                copy_directory(&self.place.root.join("assets"), &next.join("assets"))
            })(),
        )
    }

    /// The new ones become `bin`, the old ones `before`. Swapped again, that is the
    /// way back.
    fn swap(&self, from: &str, old_to: Option<&str>) -> Result<()> {
        if self.runner.dry {
            return Ok(());
        }
        let home = PathBuf::from(home(self.project()));
        at(
            "putting the programs in place",
            (|| {
                for part in ["bin", "assets"] {
                    if let Some(old) = old_to {
                        let kept = home.join(old).join(part);
                        let _ = std::fs::remove_dir_all(&kept);
                        std::fs::create_dir_all(home.join(old))?;
                        if home.join(part).exists() {
                            std::fs::rename(home.join(part), kept)?;
                        }
                    } else {
                        let _ = std::fs::remove_dir_all(home.join(part));
                    }
                    std::fs::rename(home.join(from).join(part), home.join(part))?;
                }
                Ok(())
            })(),
        )
    }

    fn write_units(&self, units: &[Unit]) -> Result<()> {
        let project = self.project();
        let directory = format!("/etc/{project}");
        if !self.runner.dry {
            at(
                "making a directory for the settings",
                std::fs::create_dir_all(&directory),
            )?;
            close_to_others(Path::new(&directory), 0o700)?;
        }
        for unit in units {
            self.write(
                &format!("{directory}/{}.env", unit.service),
                &unit.environment_file(project),
                false,
            )?;
            self.write(
                &format!("/etc/systemd/system/{}", unit.name(project)),
                &unit.file(project),
                true,
            )?;
        }
        self.write(
            &format!("/etc/systemd/system/{}", self.target()),
            &format!("# Made by the command universus.\n[Unit]\nDescription=Universus ({project})\n\n[Install]\nWantedBy=multi-user.target\n"),
            true,
        )?;
        self.act(&["daemon-reload"])
    }

    fn wait_until_ready(&self, units: &[Unit]) -> Result<()> {
        if self.runner.dry {
            return Ok(());
        }
        let mut waiting: Vec<&Unit> = units.iter().collect();
        for _ in 0..120 {
            waiting.retain(|unit| !answers(unit.metrics_port as u16, "/ready"));
            if waiting.is_empty() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
            unless_stopped()?;
        }
        let names: Vec<&str> = waiting.iter().map(|unit| unit.service.as_str()).collect();
        Err(
            failed(format!("not ready after two minutes: {}", names.join(", ")))
                .next(format!("Run: universus logs {}", names[0])),
        )
    }

    pub fn deploy(&self, renew_tokens: bool) -> Result<Value> {
        let screen = &self.runner.screen;
        screen.step("Checking the machine");
        self.check_machine()?;
        self.must_be_root()?;
        if EnvFile::read(&self.place.env())?.is_none() {
            if self.runner.dry {
                screen.say(
                    "   would make .env and secrets/, and stop so that you can create the database",
                );
                return Ok(json!({ "ok": true, "dryRun": true }));
            }
            self.make_secrets()?;
            return Err(Failure::new(Code::NotSetUp, "made .env and secrets/ with new random passwords. PostgreSQL and the broker must know them now")
                .next("Create the owner POSTGRES_USER, the database POSTGRES_DB and the user of the broker as docs/server-admin/command.md says, then run: universus deploy"));
        }
        if renew_tokens {
            self.renew_tokens()?;
        }
        let env = self.env()?;
        let units = self.units(&env)?;
        let database = self.database(&env);
        if !database
            .look("psql", &["-X", "-At", "-c", "SELECT 1"])?
            .worked
        {
            return Err(failed("PostgreSQL does not let us in on 127.0.0.1 with POSTGRES_USER, POSTGRES_PASSWORD and POSTGRES_DB from .env")
                .next("docs/server-admin/command.md says how to create them"));
        }
        needs::all_there(&needs::of_units(&units), &self.runner)?;
        self.copy_programs(&units)?;
        screen.step("Stopping the game. Its data stays");
        if Path::new(&format!("/etc/systemd/system/{}", self.target())).exists() {
            self.act(&["stop", &self.target()])?;
        }
        let dumps = self.place.make_private()?.join("dumps");
        let dump = dumps.join(format!("{}.dump", utc(now_unix()).replace(['-', ':'], "")));
        screen.step(format!("Storing the database in {}", shown(&dump)));
        if !self.runner.dry {
            at(
                "making .deploy.local/dumps",
                std::fs::create_dir_all(&dumps),
            )?;
            close_to_others(&dumps, 0o700)?;
        }
        database.act(
            "storing the database",
            "pg_dump",
            &["-Fc", "-f", &shown(&dump)],
        )?;
        screen.step("Changing the database");
        for script in ["migrate-db.sh", "service-role.sh"] {
            database.act(script, "sh", &[&format!("database/scripts/{script}")])?;
        }
        self.swap("next", Some("before"))?;
        self.write_units(&units)?;
        self.act(&["enable", "--quiet", &self.target()])?;
        let names: Vec<String> = units.iter().map(|unit| unit.name(self.project())).collect();
        let mut enable = vec!["enable", "--quiet"];
        enable.extend(names.iter().map(String::as_str));
        self.act(&enable)?;
        screen.step("Starting");
        self.act(&["start", &self.target()])?;
        let head = Git::new(&self.runner).head();
        if !self.runner.dry {
            self.place.remember(|memory| {
                memory["before"] = json!({ "version": memory["version"], "dump": shown(&dump) });
                memory["version"] = json!(head);
            })?;
        }
        self.wait_until_ready(&units).map_err(|failure| failure.next(format!(
            "See: universus logs. universus rollback puts the old programs back; the database from before is in {}",
            shown(&dump)
        )))?;
        screen.step(format!(
            "The game runs. The proxy must forward {} to http://127.0.0.1:3005, with websockets",
            self.particulars.get("SITE_URL")
        ));
        screen.say(
            "NOTE: backups are yours without containers; docs/server-admin/command.md says how",
        );
        Ok(json!({ "ok": true, "dryRun": self.runner.dry, "version": head, "dump": shown(&dump) }))
    }

    /// Only the programs. The database is of the person who runs the machine.
    pub fn rollback(&self) -> Result<Value> {
        self.must_be_root()?;
        let before = self.place.memory()["before"].clone();
        if !Path::new(&home(self.project())).join("before/bin").is_dir() {
            return Err(Failure::new(
                Code::NotSetUp,
                "there are no programs of an earlier version",
            ));
        }
        let screen = &self.runner.screen;
        screen.say(format!(
            "The old programs come back. The database stays as it is. If the update changed it, put {} back first with pg_restore.",
            before["dump"].as_str().unwrap_or("the dump from before")
        ));
        screen.confirm("Go back now?")?;
        self.act(&["stop", &self.target()])?;
        self.swap("before", None)?;
        self.act(&["start", &self.target()])?;
        if !self.runner.dry {
            self.place.remember(|memory| {
                memory["version"] = before["version"].clone();
                memory["before"] = Value::Null;
            })?;
        }
        self.wait_until_ready(&self.units(&self.env()?)?)?;
        Ok(json!({ "ok": true, "dryRun": self.runner.dry, "version": before["version"] }))
    }

    pub fn uninstall(&self, name: Option<&str>) -> Result<Value> {
        self.must_be_root()?;
        let project = self.project();
        let screen = &self.runner.screen;
        let units: Vec<String> = self
            .services()?
            .iter()
            .map(|service| format!("{project}-{}.service", service.name))
            .collect();
        if units.is_empty() {
            return Err(Failure::new(
                Code::NotSetUp,
                format!("there is nothing of {project} here"),
            ));
        }
        screen.say(format!(
            "This deletes the units {}, /etc/{project} and {}.",
            units.join(", "),
            home(project)
        ));
        screen.say(
            "It keeps PostgreSQL with all its data, the broker, the checkout, .env and secrets/.",
        );
        if self.runner.dry {
            return Ok(json!({ "ok": true, "dryRun": true, "units": units }));
        }
        screen.confirm_name(project, name)?;
        self.act(&["disable", "--now", &self.target()])?;
        for unit in &units {
            self.act(&["disable", "--now", "--quiet", unit])?;
            let _ = std::fs::remove_file(format!("/etc/systemd/system/{unit}"));
        }
        let _ = std::fs::remove_file(format!("/etc/systemd/system/{}", self.target()));
        for directory in [format!("/etc/{project}"), home(project)] {
            let _ = std::fs::remove_dir_all(directory);
        }
        self.act(&["daemon-reload"])?;
        screen.step(format!("{project} is gone. Its database is still there"));
        Ok(json!({ "ok": true, "units": units }))
    }
}

fn copy_directory(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// What stands in crates/Dockerfile.service between the two lines SCRIPT.
fn local_env_script(dockerfile: &str) -> Option<String> {
    let text = dockerfile.replace('\r', "");
    let (_, after) = text.split_once("COPY <<'SCRIPT' /usr/local/bin/local-env\n")?;
    let (script, _) = after.split_once("\nSCRIPT\n")?;
    Some(format!("{script}\n"))
}

impl Engine for Systemd {
    fn kind(&self) -> Kind {
        Kind::Systemd
    }

    fn runner(&self) -> &Runner {
        &self.runner
    }

    fn services(&self) -> Result<Vec<Service>> {
        let pattern = format!("{}-rust-*.service", self.project());
        let list = self.runner.read(
            "asking systemd",
            "systemctl",
            &[
                "show",
                &pattern,
                "--all",
                "--property=Id,ActiveState,SubState,ExecMainStatus,ActiveEnterTimestamp",
            ],
        )?;
        let env = self.env().ok();
        let units = env
            .and_then(|env| self.units(&env).ok())
            .unwrap_or_default();
        let prefix = format!("{}-", self.project());
        let mut found = Vec::new();
        for block in list.split("\n\n") {
            let get = |name: &str| {
                block
                    .lines()
                    .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                    .unwrap_or_default()
                    .to_string()
            };
            let id = get("Id");
            let Some(name) = id
                .strip_prefix(&prefix)
                .and_then(|name| name.strip_suffix(".service"))
            else {
                continue;
            };
            let running = get("ActiveState") == "active";
            let unit = units.iter().find(|unit| unit.service == name);
            found.push(Service {
                name: name.to_string(),
                state: if running {
                    "running".into()
                } else {
                    get("SubState")
                },
                health: match unit.filter(|_| running) {
                    Some(unit) if answers(unit.metrics_port as u16, "/ready") => "healthy".into(),
                    Some(_) => "unhealthy".into(),
                    None => String::new(),
                },
                exit: get("ExecMainStatus").parse().unwrap_or(0),
                since: get("ActiveEnterTimestamp"),
            });
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(found)
    }

    fn logs(&self, service: Option<&str>, follow: bool, tail: &str) -> Result<()> {
        let unit = format!("{}-{}.service", self.project(), service.unwrap_or("rust-*"));
        let mut arguments = vec!["--no-pager", "--unit", &unit, "--lines", tail];
        if follow {
            arguments.push("--follow");
        }
        self.runner.act("showing the log", "journalctl", &arguments)
    }

    fn start(&self, services: &[String]) -> Result<()> {
        self.on_units("start", services)
    }

    fn stop(&self, services: &[String]) -> Result<()> {
        self.on_units("stop", services)
    }

    fn restart(&self, services: &[String]) -> Result<()> {
        self.on_units("restart", services)
    }

    /// In a unit of its own, so that no setting is seen in the list of processes.
    fn ask(&self, service: &str, arguments: &[&str]) -> Result<Output> {
        self.must_be_root()?;
        let units = self.units(&self.env()?)?;
        let unit = units
            .iter()
            .find(|unit| unit.service == service)
            .ok_or_else(|| failed(format!("there is no service {service}")))?;
        let project = self.project();
        let settings = format!("--property=EnvironmentFile=/etc/{project}/{service}.env");
        let directory = format!("--property=WorkingDirectory={}", home(project));
        let program = format!("{}/bin/{}", home(project), unit.program);
        let mut all = vec![
            "--quiet",
            "--pipe",
            "--wait",
            "--collect",
            "--property=DynamicUser=yes",
            &settings,
            &directory,
            &program,
        ];
        all.extend(arguments);
        self.runner.look("systemd-run", &all)
    }

    fn admin_door(&self) -> Result<(String, u16, bool)> {
        Ok((
            "127.0.0.1".to_string(),
            crate::compose::ADMIN_DOOR_PORT,
            true,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(name),
        )
        .unwrap()
    }

    #[test]
    fn every_service_of_ours_becomes_a_unit() {
        let file = read("docker-compose.yml");
        // Everything that must be set has a value with awkward characters.
        let set = |name: &str| match name {
            "POSTGRES_PORT" => Some("5433".to_string()),
            // Where a secret is, is none.
            _ if name.ends_with("_FILE") => Some(format!("./secrets/{}", name.to_lowercase())),
            _ if file.contains(&format!("${{{name}:?")) => {
                Some(format!("{}-$\"value", name.to_lowercase()))
            }
            _ => None,
        };
        let units = units(&file, &set, Path::new("/srv/game")).unwrap();
        assert_eq!(units.len(), file.matches("BIN_NAME: ").count());
        let names: Vec<String> = crate::compose::service_names(&file);
        let mut ports = std::collections::BTreeSet::new();
        for unit in &units {
            assert!(ports.insert(unit.metrics_port), "two with one port");
            for (name, value) in &unit.environment {
                assert!(!value.contains("${"), "{} {name}: {value}", unit.service);
                for other in &names {
                    for form in [
                        format!("//{other}:"),
                        format!("@{other}:"),
                        format!(",{other}"),
                    ] {
                        assert!(!value.contains(&form), "{} {name}: {value}", unit.service);
                    }
                }
            }
        }
        let gateway = units
            .iter()
            .find(|unit| unit.service == "rust-api-gateway")
            .unwrap();
        let get = |name: &str| {
            &gateway
                .environment
                .iter()
                .find(|(known, _)| known == name)
                .unwrap()
                .1
        };
        assert_eq!(get("TRUSTED_PROXIES"), "127.0.0.1,127.0.0.1");
        assert_eq!(get("AUTH_TOKEN_ISSUER"), "true");
        assert_eq!(
            get("UNIVERSUS_ENV"),
            "production",
            "from a merge in a merge"
        );
        assert!(get("DATABASE_URL").contains("@127.0.0.1:5433/universus_rpg"));
        let mail = units
            .iter()
            .find(|unit| unit.service == "rust-email-worker")
            .unwrap();
        assert_eq!(mail.secrets.len(), 1);
        let text = mail.environment_file("game");
        assert!(!text.contains("/run/secrets/"));
        assert!(text.contains("/run/credentials/game-rust-email-worker.service/"));
        assert!(mail
            .file("game")
            .contains("LoadCredential=email_worker_communication_token:"));
        // Others can read the unit, so nothing secret may be in it.
        assert!(units
            .iter()
            .all(|unit| !unit.file("game").contains("-$\"value")));
    }

    #[test]
    fn settings_are_filled_in_as_compose_does() {
        let get = |name: &str| match name {
            "A" => Some("a".to_string()),
            "EMPTY" => Some(String::new()),
            _ => None,
        };
        for (text, result) in [
            ("x${A}y", "xay"),
            ("${B:-b}", "b"),
            ("${EMPTY:-b}${EMPTY-c}", "b"),
            ("${B:-http://localhost:${C:-4305}}", "http://localhost:4305"),
            ("$$${B:-}", "$"),
            ("${A:?must be set}", "a"),
        ] {
            assert_eq!(filled_in(text, &get).unwrap(), result, "{text}");
        }
        assert!(filled_in("${B:?B must be set}", &get)
            .unwrap_err()
            .message
            .contains("B must be set"));
    }

    #[test]
    fn the_script_for_the_secrets_is_found() {
        let script = local_env_script(&read("crates/Dockerfile.service")).unwrap();
        assert!(script.starts_with("#!/bin/bash") && script.contains("AUTH_SESSION_DIGEST_KEY"));
        assert!(!script.contains("COPY"));
    }
}
