//! Docker Compose, and Podman with Docker Compose as its provider.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::engine::{Engine, Kind, Service};
use crate::failure::{failed, Code, Failure, Result};
use crate::place::{write_private, Place};
use crate::reach::{ports_of, Port};
use crate::run::{shown, Output, Runner};
use crate::settings::{EnvFile, Particulars, Site};

/// `!reset` and `!override` in the files need it.
const OLDEST_COMPOSE: (u32, u32, u32) = (2, 24, 4);
/// Only this service is reached by players.
pub const DOOR: &str = "rust-web-frontend";
pub const DOOR_PORT: u16 = 3005;
pub const ADMIN_DOOR: &str = "rust-admin-web";
pub const ADMIN_DOOR_PORT: u16 = 3006;

pub struct Compose {
    pub runner: Runner,
    pub kind: Kind,
    pub place: Place,
    pub particulars: Particulars,
    /// The file that stands on top of the main one when no proxy network is used.
    overlay: PathBuf,
    /// Of the database, as docker-compose.yml names it.
    image: Option<String>,
}

/// The names below `services:`, in the order of the file.
pub fn service_names(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim_end)
        .skip_while(|line| *line != "services:")
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with([' ', '#']))
        .filter_map(|line| line.strip_prefix("  ")?.strip_suffix(':'))
        .filter(|name| !name.starts_with([' ', '#']))
        .map(str::to_string)
        .collect()
}

/// The line `image:` of a service.
fn image_of(text: &str, service: &str) -> Option<String> {
    let title = format!("  {service}:");
    text.lines()
        .map(str::trim_end)
        // Shared blocks above have the same names in them.
        .skip_while(|line| *line != "services:")
        .skip_while(|line| *line != title)
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with("   "))
        .find_map(|line| line.strip_prefix("    image: "))
        .map(|image| image.trim().to_string())
}

/// `${NAME` in the files: a setting of the shell with such a name would win over the
/// one in `.env` without a word.
fn names_in(text: &str) -> Vec<String> {
    text.split("${")
        .skip(1)
        .map(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// What stands on top of docker-compose.yml when no proxy network is used: no fixed
/// names, limits, and only the two sites on ports of this machine alone. Made from
/// the names in the main file, so that a new service cannot be forgotten.
///
/// `kept`: the ports of an installation that was taken over. Then names and ports are
/// what they were, because a proxy may use any of them.
fn overlay(services: &[String], limits: bool, kept: Option<&[Port]>) -> String {
    let mut out = String::from("# Made by the command universus; do not change it.\nservices:\n");
    for name in services {
        let is_database = kept.is_none() && (name.starts_with("database") || name == "backup");
        out.push_str(&format!("  {name}:\n"));
        if let Some(kept) = kept {
            let ports: Vec<String> = ports_of(kept, name)
                .map(|port| format!("\"{}\"", port.binding()))
                .collect();
            out.push_str(&if ports.is_empty() {
                "    ports: !reset []\n".to_string()
            } else {
                format!("    ports: !override [{}]\n", ports.join(", "))
            });
        } else {
            out.push_str("    container_name: !reset null\n");
            out.push_str(match name.as_str() {
                DOOR => "    ports: !override [\"127.0.0.1:${WEB_PORT:-8080}:3005\"]\n",
                ADMIN_DOOR => "    ports: !override [\"127.0.0.1:${ADMIN_WEB_PORT:-4305}:3006\"]\n",
                _ => "    ports: !reset []\n",
            });
        }
        if limits {
            let kind = if name == "database" {
                "DATABASE"
            } else {
                "SERVICE"
            };
            out.push_str(&format!(
                "    cpus: ${{DEPLOY_{kind}_CPUS}}\n    pids_limit: 1024\n"
            ));
        }
        if is_database {
            out.push_str("    image: ${COMPOSE_PROJECT_NAME}-database:local\n");
        }
        if name == "database" {
            out.push_str("    restart: unless-stopped\n    shm_size: 256m\n");
            if limits {
                out.push_str("    mem_limit: ${DEPLOY_DATABASE_MEMORY}\n");
            }
        }
        if ["redis", "rabbitmq", "cache", "message-broker"].contains(&name.as_str()) {
            out.push_str("    restart: unless-stopped\n");
        }
        if name == "rabbitmq" {
            // Its data belongs to this name.
            out.push_str("    hostname: rabbitmq\n");
        }
        if name.starts_with("rust-") {
            out.push_str(
                "    build:\n      args:\n        CARGO_BUILD_JOBS: ${DEPLOY_BUILD_JOBS}\n",
            );
        }
    }
    out
}

impl Compose {
    pub fn new(runner: Runner, kind: Kind, place: Place, particulars: Particulars) -> Result<Self> {
        let path = place.private().join("site.yml");
        let (mut compose, services) = Self::prepare(runner, kind, place, particulars, path)?;
        if compose.particulars.site() != Site::Proxy {
            compose.place.make_private()?;
            compose.write_overlay(&services)?;
        }
        if kind == Kind::Podman {
            compose.stand_in_for_docker()?;
        }
        Ok(compose)
    }

    /// To look at what these particulars would give, without writing anything into the
    /// checkout. `scratch` is a directory for the one file that Compose has to read.
    pub fn preview(
        runner: Runner,
        kind: Kind,
        place: Place,
        particulars: Particulars,
        scratch: &Path,
    ) -> Result<Self> {
        let path = scratch.join("site.yml");
        let (compose, services) = Self::prepare(runner, kind, place, particulars, path)?;
        if compose.particulars.site() != Site::Proxy {
            compose.write_overlay(&services)?;
        }
        Ok(compose)
    }

    /// With the names of the services in the main file.
    fn prepare(
        mut runner: Runner,
        kind: Kind,
        place: Place,
        particulars: Particulars,
        overlay: PathBuf,
    ) -> Result<(Self, Vec<String>)> {
        let main = crate::failure::at(
            "reading docker-compose.yml",
            std::fs::read_to_string(place.root.join("docker-compose.yml")),
        )?;
        let more = particulars.get("FILES").split(',');
        for file in more.filter(|file| !file.is_empty()) {
            if !place.root.join(file).is_file() {
                return Err(Failure::new(
                    Code::NotSetUp,
                    format!("the file {file} is missing, and the game was started with it"),
                )
                .next("Put it back, or correct FILES in .deploy.local/deploy.env"));
            }
        }
        let env = EnvFile::read(&place.env())?;
        runner.unset = names_in(&main);
        if let Some(env) = &env {
            runner
                .unset
                .extend(env.names().map(|(name, _)| name.to_string()));
        }
        runner.unset.extend(
            [
                "COMPOSE_PROFILES",
                "COMPOSE_ENV_FILES",
                "COMPOSE_PATH_SEPARATOR",
            ]
            .map(str::to_string),
        );
        let mut compose = Self {
            runner,
            kind,
            place,
            particulars,
            overlay,
            image: image_of(&main, "database"),
        };
        compose.runner.set.extend(compose.settings(env.as_ref()));
        Ok((compose, service_names(&main)))
    }

    fn write_overlay(&self, services: &[String]) -> Result<()> {
        let kept = self.particulars.ports();
        let text = overlay(services, self.has_limits(), kept.as_deref());
        if std::fs::read_to_string(&self.overlay).ok().as_deref() != Some(&text) {
            write_private(&self.overlay, &text)?;
        }
        Ok(())
    }

    /// Rootless Podman can limit processors only if systemd hands that on.
    pub fn has_limits(&self) -> bool {
        self.kind == Kind::Docker
            || self
                .runner
                .look(
                    "podman",
                    &["info", "--format", "{{.Host.CgroupControllers}}"],
                )
                .is_ok_and(|output| {
                    ["cpu", "memory", "pids"]
                        .iter()
                        .all(|one| output.text.contains(one))
                })
    }

    /// The scripts of the repository call `docker`.
    fn stand_in_for_docker(&mut self) -> Result<()> {
        let directory = self.place.make_private()?.join("podman");
        crate::failure::at(
            "making .deploy.local/podman",
            std::fs::create_dir_all(&directory),
        )?;
        let path = directory.join("docker");
        if !path.exists() {
            write_private(&path, "#!/bin/sh\nexec podman \"$@\"\n")?;
            crate::place::close_to_others(&path, 0o700)?;
        }
        let paths = std::env::var_os("PATH").unwrap_or_default();
        let joined =
            std::env::join_paths(std::iter::once(directory).chain(std::env::split_paths(&paths)))
                .map_err(|error| failed(format!("the PATH cannot be used: {error}")))?;
        let set = &mut self.runner.set;
        set.push(("PATH".to_string(), joined.to_string_lossy().into_owned()));
        // Otherwise it names its provider before every answer.
        set.push((
            "PODMAN_COMPOSE_WARNING_LOGS".to_string(),
            "false".to_string(),
        ));
        Ok(())
    }

    fn settings(&self, env: Option<&EnvFile>) -> Vec<(String, String)> {
        let given = &self.particulars;
        let root = &self.place.root;
        let from_env = |name: &str| env.and_then(|env| env.filled(name));
        let processors = std::thread::available_parallelism().map_or(1, usize::from);
        let most = |count: usize| processors.min(count).to_string();

        let mut files = vec![root.join("docker-compose.yml")];
        // Such as docker-compose.tls.yml.
        let more = from_env("COMPOSE_FILE").unwrap_or_default();
        let in_env = more.split(if more.contains(';') { ';' } else { ':' });
        for name in given.get("FILES").split(',').chain(in_env) {
            let ours = ["", "docker-compose.yml", "docker-compose.local.yml"];
            let path = root.join(name.trim_start_matches("./"));
            if !ours.contains(&name.trim_start_matches("./"))
                && path.is_file()
                && !files.contains(&path)
            {
                files.push(path);
            }
        }
        files.push(match given.site() {
            Site::Proxy => root.join("deploy/behind-proxy/compose.yml"),
            _ => self.overlay.clone(),
        });
        let own = self.place.private().join("compose.yml");
        if own.is_file() {
            files.push(own);
        }
        let separator = if cfg!(windows) { ";" } else { ":" };
        let files: Vec<String> = files.iter().map(|path| shown(path)).collect();

        let mut set = vec![
            ("COMPOSE_PROJECT_NAME", given.get("PROJECT").to_string()),
            ("COMPOSE_FILE", files.join(separator)),
            (
                "DEPLOY_BUILD_JOBS",
                given
                    .or("BUILD_JOBS", &processors.div_ceil(2).to_string())
                    .to_string(),
            ),
            (
                "DEPLOY_SERVICE_CPUS",
                given.or("SERVICE_CPUS", &most(2)).to_string(),
            ),
            (
                "DEPLOY_DATABASE_CPUS",
                given.or("DATABASE_CPUS", &most(4)).to_string(),
            ),
            (
                "DEPLOY_DATABASE_MEMORY",
                given.or("DATABASE_MEMORY", "4g").to_string(),
            ),
            // For scripts/deploy/protect-secrets.sh.
            ("PROTECT_IMAGE", self.database_image()),
            ("PUBLIC_SITE_URL", self.site_url()),
            ("REALTIME_ALLOWED_ORIGINS", self.site_url()),
        ];
        let local = given.site() == Site::Local;
        set.push(("COOKIE_SECURE", (!local).to_string()));
        set.push((
            "UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE",
            local.to_string(),
        ));
        // Only what these write into X-Forwarded-For is believed.
        let mut proxies = Vec::new();
        if given.site() == Site::Proxy {
            set.push((
                "DEPLOY_PROXY_NETWORK",
                given.get("PROXY_NETWORK").to_string(),
            ));
            set.push(("DEPLOY_SITE_ALIAS", given.get("SITE_ALIAS").to_string()));
            proxies.push(given.get("PROXY_CONTAINER").to_string());
        } else {
            set.push(("WEB_PORT", self.web_port().to_string()));
            set.push(("ADMIN_WEB_PORT", self.admin_port().to_string()));
            // One that was taken over has its whole list in the file.
            if given.ports().is_none() {
                proxies.extend(self.gateway());
            }
        }
        proxies.push(given.get("EXTRA_TRUSTED_PROXIES").to_string());
        proxies.retain(|proxy| !proxy.is_empty());
        set.push(("TRUSTED_PROXIES", proxies.join(",")));
        set.into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect()
    }

    pub fn web_port(&self) -> u16 {
        self.particulars
            .or("WEB_PORT", "8080")
            .parse()
            .unwrap_or(8080)
    }

    pub fn admin_port(&self) -> u16 {
        self.particulars
            .or("ADMIN_WEB_PORT", "4305")
            .parse()
            .unwrap_or(4305)
    }

    pub fn site_url(&self) -> String {
        let trial = format!("http://localhost:{}", self.web_port());
        self.particulars.or("SITE_URL", &trial).to_string()
    }

    pub fn project(&self) -> &str {
        self.particulars.get("PROJECT")
    }

    pub fn database_image(&self) -> String {
        match &self.image {
            // One that was taken over keeps its names.
            Some(image) if self.particulars.ports().is_some() => image.clone(),
            _ => format!("{}-database:local", self.project()),
        }
    }

    /// Where this machine reaches a port of a service, if the machine has one for it.
    pub fn door(&self, service: &str, inside: u16) -> Option<(String, u16)> {
        let Some(ports) = self.particulars.ports() else {
            let port = match service {
                _ if self.particulars.site() == Site::Proxy => return None,
                DOOR => self.web_port(),
                ADMIN_DOOR => self.admin_port(),
                _ => return None,
            };
            return Some(("127.0.0.1".to_string(), port));
        };
        let door = ports_of(&ports, service)
            .find(|port| port.inside == inside)
            .map(|port| (port.address_inside(), port.outside));
        door
    }

    /// The address from which a proxy on this machine reaches a published port.
    fn gateway(&self) -> Option<String> {
        let network = format!("{}_default", self.project());
        let format = match self.kind {
            Kind::Podman => "{{range .Subnets}}{{.Gateway}} {{end}}",
            _ => "{{range .IPAM.Config}}{{.Gateway}} {{end}}",
        };
        let output = self
            .runner
            .look(
                self.program(),
                &["network", "inspect", &network, "--format", format],
            )
            .ok()?;
        output
            .text
            .split_whitespace()
            .next()
            .filter(|_| output.worked)
            .map(str::to_string)
    }

    pub fn program(&self) -> &'static str {
        match self.kind {
            Kind::Podman => "podman",
            _ => "docker",
        }
    }

    pub fn is_remote(&self) -> bool {
        if self.kind == Kind::Podman {
            return false;
        }
        let address = std::env::var("DOCKER_HOST")
            .ok()
            .filter(|host| !host.is_empty())
            .or_else(|| {
                self.runner
                    .look(
                        "docker",
                        &[
                            "context",
                            "inspect",
                            "--format",
                            "{{.Endpoints.docker.Host}}",
                        ],
                    )
                    .ok()
                    .filter(|output| output.worked)
                    .map(|output| output.text.trim().to_string())
            });
        address.is_some_and(|address| {
            address.starts_with("ssh://")
                || address.starts_with("tcp://")
                    && !["127.0.0.1", "localhost", "[::1]"]
                        .iter()
                        .any(|here| address[6..].starts_with(here))
        })
    }

    /// For everything that mounts files of this checkout.
    pub fn must_be_here(&self) -> Result<()> {
        if self.is_remote() {
            return Err(failed(
                "Docker of another machine is chosen, but the game mounts files of this checkout, which are not there",
            )
            .next("Run the command on that machine: universus --host USER@SERVER:/DIRECTORY ..."));
        }
        Ok(())
    }

    // ── Asking the engine ────────────────────────────────────────

    pub fn look(&self, arguments: &[&str]) -> Result<Output> {
        self.runner.look(self.program(), arguments)
    }

    pub fn compose_look(&self, arguments: &[&str]) -> Result<Output> {
        self.runner.look(self.program(), &with_compose(arguments))
    }

    pub fn compose_act(&self, what: &str, arguments: &[&str]) -> Result<()> {
        self.runner
            .act(what, self.program(), &with_compose(arguments))
    }

    /// A container for one command, without a network and gone afterwards.
    pub fn once(&self, what: &str, arguments: &[&str]) -> Result<String> {
        let mut all = vec!["run", "--rm", "--network", "none"];
        all.extend(arguments);
        self.runner.act_quietly(what, self.program(), &all)
    }

    /// The whole configuration. It holds the secrets: never show it.
    pub fn config(&self) -> Result<Value> {
        let output = self.compose_look(&["--profile", "*", "config", "--format", "json"])?;
        if !output.worked {
            return Err(Failure::new(
                Code::NotSetUp,
                format!("Compose does not accept the settings:\n{}", output.why()),
            )
            .next("Correct .env or .deploy.local/deploy.env, then run: universus check"));
        }
        serde_json::from_str(&output.text)
            .map_err(|_| failed("the answer of Compose cannot be read"))
    }

    /// Those that start without a profile.
    pub fn running_services(&self) -> Result<Vec<String>> {
        let output = self.compose_look(&["config", "--services"])?;
        if !output.worked {
            return Err(failed(format!(
                "Compose names no services:\n{}",
                output.why()
            )));
        }
        Ok(output.text.split_whitespace().map(str::to_string).collect())
    }

    /// Service and image, for all that are built here.
    pub fn images(&self, config: &Value) -> Vec<(String, String)> {
        let mut images = Vec::new();
        for (name, service) in config["services"].as_object().into_iter().flatten() {
            if service["build"].is_null() {
                continue;
            }
            let image = match service["image"].as_str() {
                Some(image) => image.to_string(),
                None => format!("{}-{name}", self.project()),
            };
            images.push((name.clone(), image));
        }
        images
    }

    /// The number of an image, if there is one of that name.
    pub fn image_id(&self, image: &str) -> Option<String> {
        self.look(&["image", "inspect", "--format", "{{.Id}}", image])
            .ok()
            .filter(|output| output.worked)
            .map(|output| output.text.trim().to_string())
    }

    pub fn exists(&self, kind: &str, name: &str) -> bool {
        self.look(&[kind, "inspect", name])
            .is_ok_and(|output| output.worked)
    }

    // ── Is it good enough? ───────────────────────────────────────

    /// Version of the engine and of Compose, or what is missing.
    pub fn versions(&self) -> Result<(String, String)> {
        let program = self.program();
        let no_engine = |message: String| Failure::new(Code::NoEngine, message);
        let format = if self.kind == Kind::Podman {
            "{{.Version.Version}}"
        } else {
            "{{.ServerVersion}}"
        };
        let engine = self.look(&["info", "--format", format])?;
        if !engine.worked {
            return Err(
                no_engine(format!("{program} does not answer:\n{}", engine.why())).next(
                    match (self.kind, cfg!(target_os = "linux")) {
                        (Kind::Podman, true) => "Try: podman info",
                        (Kind::Podman, false) => "Start its machine: podman machine start",
                        (_, true) => "Is the service running, and may you use it? Try: docker info",
                        (_, false) => "Start Docker Desktop, and wait until it is ready",
                    },
                ),
            );
        }
        let compose = self.compose_look(&["version", "--short"])?;
        let install = "Install Docker Compose 2.24.4 or later";
        if !compose.worked {
            return Err(no_engine(format!("{program} compose is missing")).next(install));
        }
        // podman-compose prints its own name and the version of Podman.
        let text = compose.text.trim().trim_start_matches('v').to_string();
        let Some(version) = version_of(&text) else {
            return Err(no_engine(
                "podman compose uses podman-compose, which does not know everything that the files of the game need".into(),
            )
            .next(format!("{install}; Podman then uses it as its provider")));
        };
        if version < OLDEST_COMPOSE {
            return Err(no_engine(format!("Docker Compose {text} is too old")).next(install));
        }
        Ok((engine.text.trim().to_string(), text))
    }

    /// Nothing that could touch other apps on the machine.
    pub fn check_config(&self) -> Result<()> {
        let config = self.config()?;
        let kept = self.particulars.ports().is_some();
        let faults = dangers(&config, self.particulars.site(), kept);
        if faults.is_empty() {
            return Ok(());
        }
        Err(Failure::new(
            Code::NotSetUp,
            format!(
                "the settings would touch other programs of this machine:\n  {}",
                faults.join("\n  ")
            ),
        )
        .next("Correct .deploy.local/compose.yml, or the file in deploy/ for a new service"))
    }

    pub fn has_data(&self) -> bool {
        self.exists("volume", &format!("{}_postgres_data", self.project()))
    }
}

/// `a.b.c` with whatever behind it.
fn version_of(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.splitn(3, '.');
    let mut next = || {
        let digits: String = parts
            .next()?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    };
    let version = (next()?, next()?, next()?);
    // Several lines are the talk of another program.
    (text.lines().count() == 1).then_some(version)
}

fn with_compose<'a>(arguments: &[&'a str]) -> Vec<&'a str> {
    let mut all = vec!["compose"];
    all.extend(arguments);
    all
}

/// Published ports, fixed names and the like, by service. `kept`: names and ports of
/// one that was taken over are what they were, and `deploy` asks about every change.
fn dangers(config: &Value, site: Site, kept: bool) -> Vec<String> {
    let mut found = Vec::new();
    for (name, service) in config["services"].as_object().into_iter().flatten() {
        if !kept && !service["container_name"].is_null() {
            found.push(format!("{name} has container_name"));
        }
        if !service["network_mode"].is_null() {
            found.push(format!("{name} has network_mode"));
        }
        if service["privileged"] == true {
            found.push(format!("{name} is privileged"));
        }
        if kept {
            continue;
        }
        for port in service["ports"].as_array().into_iter().flatten() {
            let published = &port["published"];
            let only_here = port["host_ip"] == "127.0.0.1" || port["host_ip"] == "::1";
            let named = published
                .as_str()
                .map_or_else(|| published.to_string(), str::to_string);
            if published.is_null() {
                continue;
            }
            if site == Site::Proxy {
                found.push(format!("{name} publishes port {named}"));
            } else if !only_here {
                found.push(format!(
                    "{name} publishes port {named} for everybody, not only for this machine"
                ));
            }
        }
    }
    let outside = config["networks"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, network)| network["external"] == true)
        .count();
    if site == Site::Proxy && outside != 1 {
        found.push(format!(
            "{outside} outside networks are used, not only the one of the proxy"
        ));
    }
    found
}

/// One JSON value per line, or a list of them: both exist.
pub fn json_rows(text: &str) -> Vec<Value> {
    if let Ok(Value::Array(rows)) = serde_json::from_str(text) {
        return rows;
    }
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

impl Engine for Compose {
    fn kind(&self) -> Kind {
        self.kind
    }

    fn runner(&self) -> &Runner {
        &self.runner
    }

    fn services(&self) -> Result<Vec<Service>> {
        let output = self.compose_look(&["ps", "--all", "--format", "json"])?;
        if !output.worked {
            // Without .env Compose refuses, and there is nothing yet.
            if !self.place.env().exists() {
                return Ok(Vec::new());
            }
            return Err(failed(format!(
                "Compose does not say what runs:\n{}",
                output.why()
            )));
        }
        let mut services: Vec<Service> = json_rows(&output.text).iter().map(service_of).collect();
        services.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(services)
    }

    fn logs(&self, service: Option<&str>, follow: bool, tail: &str) -> Result<()> {
        let mut arguments = vec!["logs", "--tail", tail];
        if follow {
            arguments.push("--follow");
        }
        arguments.extend(service);
        self.compose_act("showing the log", &arguments)
    }

    fn start(&self, services: &[String]) -> Result<()> {
        self.must_be_here()?;
        let deploy = crate::deploy::Deploy { compose: self };
        let stopped_restore = self.place.memory()["restore"].is_object();
        if services.is_empty() && (stopped_restore || deploy.is_closed()) {
            return deploy.start_and_open();
        }
        let mut arguments = vec!["up", "-d", "--no-build", "--wait", "--wait-timeout", "1200"];
        arguments.extend(services.iter().map(String::as_str));
        self.compose_act("starting", &arguments)
    }

    fn stop(&self, services: &[String]) -> Result<()> {
        let mut arguments = vec!["stop"];
        arguments.extend(services.iter().map(String::as_str));
        self.compose_act("stopping", &arguments)
    }

    fn restart(&self, services: &[String]) -> Result<()> {
        let mut arguments = vec!["restart"];
        arguments.extend(services.iter().map(String::as_str));
        self.compose_act("restarting", &arguments)?;
        self.start(services)
    }

    fn ask(&self, service: &str, arguments: &[&str]) -> Result<Output> {
        let mut all = vec!["compose", "exec", "-T", service, "service"];
        all.extend(arguments);
        self.runner.look(self.program(), &all)
    }

    fn admin_door(&self) -> Result<(String, u16, bool)> {
        if let Some((address, port)) = self.door(ADMIN_DOOR, ADMIN_DOOR_PORT) {
            return Ok((address, port, true));
        }
        let id = self.compose_look(&["ps", "--quiet", ADMIN_DOOR])?.text;
        let id = id.trim();
        if id.is_empty() {
            return Err(failed("the admin site does not run").next("Run: universus status"));
        }
        let addresses = self
            .look(&[
                "inspect",
                "--format",
                "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}",
                id,
            ])?
            .text;
        let address = addresses.split_whitespace().next().ok_or_else(|| {
            failed("the admin site has no address yet").next("Try again in a moment")
        })?;
        Ok((address.to_string(), ADMIN_DOOR_PORT, false))
    }
}

fn service_of(row: &Value) -> Service {
    let text = |name: &str| row[name].as_str().unwrap_or_default().to_string();
    let status = text("Status");
    Service {
        name: text("Service"),
        state: text("State"),
        health: text("Health"),
        exit: row["ExitCode"].as_i64().unwrap_or(0),
        // "Up 2 hours (healthy)", "Exited (0) 2 hours ago"
        since: status
            .split(" (")
            .next()
            .unwrap_or_default()
            .trim_start_matches("Up ")
            .trim_start_matches("Exited")
            .to_string(),
    }
}

/// Whether a file is there and has something in it. `/dev/null` is none.
pub fn is_filled(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|file| file.is_file() && file.len() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn main_file() -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docker-compose.yml"),
        )
        .unwrap()
    }

    #[test]
    fn the_overlay_names_every_service() {
        let names = service_names(&main_file());
        assert!(
            names.len() > 20 && names.contains(&DOOR.to_string()),
            "{names:?}"
        );
        assert!(
            !names
                .iter()
                .any(|name| name.contains("data") && name.contains('_')),
            "{names:?}"
        );
        let text = overlay(&names, true, None);
        assert_eq!(
            text.matches("container_name: !reset null").count(),
            names.len()
        );
        assert_eq!(text.matches("!override").count(), 2);
        assert!(!overlay(&names, false, None).contains("cpus"));
    }

    #[test]
    fn what_was_taken_over_keeps_its_ports_and_names() {
        assert_eq!(
            image_of(&main_file(), "database").as_deref(),
            Some("universus-database:local")
        );
        assert_eq!(image_of(&main_file(), "no-such-service"), None);
        let names = service_names(&main_file());
        let kept =
            crate::reach::read_ports("rust-web-frontend=8080:3005,rust-api-gateway=[::]:3300:3000")
                .unwrap();
        let text = overlay(&names, true, Some(&kept));
        assert!(!text.contains("container_name") && !text.contains("image:"));
        assert_eq!(text.matches("!override").count(), 2);
        assert!(text.contains("  rust-web-frontend:\n    ports: !override [\"8080:3005\"]\n"));
        assert!(text.contains("!override [\"[::]:3300:3000\"]"));
        assert_eq!(text.matches("ports: !reset []").count(), names.len() - 2);
    }

    #[test]
    fn settings_of_the_shell_do_not_win() {
        let names = names_in(&main_file());
        for name in [
            "POSTGRES_PASSWORD",
            "WEB_PORT",
            "TRUSTED_PROXIES",
            "PUBLIC_SITE_URL",
        ] {
            assert!(names.contains(&name.to_string()), "{name}");
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(version_of("2.24.4"), Some((2, 24, 4)));
        assert_eq!(version_of("5.1.3-desktop.1"), Some((5, 1, 3)));
        assert!(version_of("2.9.0").unwrap() < OLDEST_COMPOSE);
        assert_eq!(version_of("podman-compose version 1.0\npodman 4.9.3"), None);
        assert_eq!(version_of(""), None);
    }

    #[test]
    fn what_could_touch_other_apps_is_found() {
        let good = json!({
            "services": {"a": {"ports": [{"published": "8080", "host_ip": "127.0.0.1"}]}},
            "networks": {"default": {}},
        });
        assert_eq!(dangers(&good, Site::Ports, false), Vec::<String>::new());
        assert_eq!(dangers(&good, Site::Proxy, false).len(), 2);
        let bad = json!({"services": {
            "a": {"container_name": "x", "privileged": true, "network_mode": "host"},
            "b": {"ports": [{"published": "80"}]},
        }});
        assert_eq!(dangers(&bad, Site::Local, false).len(), 4);
        assert_eq!(dangers(&bad, Site::Local, true).len(), 2);
    }

    #[test]
    fn both_forms_of_ps_are_read() {
        let row = r#"{"Service":"backup","State":"running","Health":"unhealthy","Status":"Up 2 hours (unhealthy)","ExitCode":0}"#;
        for text in [format!("{row}\n{row}\n"), format!("[{row},{row}]")] {
            let rows = json_rows(&text);
            assert_eq!(rows.len(), 2);
            let service = service_of(&rows[0]);
            assert_eq!(
                (service.name.as_str(), service.since.as_str()),
                ("backup", "2 hours")
            );
            assert!(!service.is_well());
        }
    }
}
