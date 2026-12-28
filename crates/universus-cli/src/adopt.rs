//! `init --adopt`: takes over a game that somebody started step by step with plain
//! Compose. It looks at the containers, works out what `deploy` would start in their
//! place, and refuses if that would be anything but the same game with the same data,
//! reachable in the same way. Ports, names and networks are written down as they are;
//! nothing gets tighter here. It writes nothing but the particulars, after a yes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{json, Value};

use crate::compose::{Compose, ADMIN_DOOR, ADMIN_DOOR_PORT, DOOR, DOOR_PORT};
use crate::config::{found_proxy, must_be_new, set_limits};
use crate::deploy::backups_are_off;
use crate::engine::{choose, Kind};
use crate::failure::{at, failed, usage, Code, Failure, Result};
use crate::place::{close_to_others, write_private, Place};
use crate::reach::{self, containers, write_ports, Container, Port};
use crate::run::{shown, Runner};
use crate::settings::{looks_secret, EnvFile, Particulars, Site};
use crate::words::Call;

/// These are read from what runs, so an option could only contradict it.
const FOUND: &[&str] = &[
    "--site",
    "--site-url",
    "--proxy-network",
    "--alias",
    "--web-port",
    "--programs",
];
const BROKERS: &[&str] = &["rabbitmq", "message-broker"];
const MAIN: &str = "docker-compose.yml";
/// Its ports are kept like all others, and the rest is what SITE=local means.
const LOCAL: &str = "docker-compose.local.yml";
/// The form that `deploy.sh` and SITE=proxy use.
const BEHIND_PROXY: &str = "deploy/behind-proxy/compose.yml";

fn is_same_file(one: &Path, other: &Path) -> bool {
    match (one.canonicalize(), other.canonicalize()) {
        (Ok(one), Ok(other)) => one == other,
        _ => one == other,
    }
}

fn unclear(reasons: &[String]) -> Failure {
    failed(format!(
        "this installation is not taken over, and nothing was changed:\n  {}",
        reasons.join("\n  ")
    ))
}

// ── Which installation ───────────────────────────────────────────

/// The project that was started from this checkout. `doors` are the player sites of
/// all projects on the machine.
fn project_of(
    doors: &[Container],
    is_here: impl Fn(&Path) -> bool,
    wanted: Option<&str>,
) -> Result<String> {
    let mut here = BTreeSet::new();
    let mut elsewhere = BTreeSet::new();
    for door in doors.iter().filter(|door| !door.is_extra()) {
        let directory = door.label("project.working_dir");
        if is_here(Path::new(directory)) {
            here.insert(door.project());
        } else {
            elsewhere.insert(format!("{} from {directory}", door.project()));
        }
    }
    if let Some(wanted) = wanted {
        here.retain(|project| *project == wanted);
    }
    let mut found = here.iter();
    match (found.next(), found.next()) {
        (Some(project), None) => Ok((*project).to_string()),
        (Some(_), Some(_)) => {
            let names: Vec<&str> = here.iter().copied().collect();
            Err(failed(format!(
                "several installations run from this checkout: {}",
                names.join(", ")
            ))
            .next("Say which one: universus init --adopt --project NAME"))
        }
        _ if elsewhere.is_empty() => Err(Failure::new(
            Code::NotSetUp,
            "no game was started from this checkout",
        )
        .next("Start it as you always do, then try again. For a new one run: universus init")),
        _ => {
            let list: Vec<String> = elsewhere.into_iter().collect();
            Err(Failure::new(
                Code::NotSetUp,
                format!(
                    "no such game was started from this checkout. These run:\n  {}",
                    list.join("\n  ")
                ),
            )
            .next("Run the command in that directory"))
        }
    }
}

/// The one container of a service that runs.
fn the_one<'c, 'a>(all: &'c [Container<'a>], service: &str) -> Result<&'c Container<'a>> {
    let mut found = all
        .iter()
        .filter(|one| one.service() == service && one.runs());
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(failed(format!(
            "{service} does not run, so not everything can be compared"
        ))
        .next("Start the game as you always do, wait until it is healthy, and try again")),
        (Some(_), Some(_)) => Err(unclear(&[format!(
            "{service} runs more than once; the command starts every service once"
        )])),
    }
}

// ── Its particulars ──────────────────────────────────────────────

/// The Compose files of the last start.
#[derive(Debug, Default, PartialEq, Eq)]
struct Files {
    behind_proxy: bool,
    /// Those that the command would not know by itself.
    more: Vec<String>,
}

fn files_of(newest: &Container, place: &Place) -> Result<Files> {
    let list = |label: &str| -> Vec<&str> {
        let text = newest.label(label);
        text.split(',').filter(|one| !one.is_empty()).collect()
    };
    for file in list("project.environment_file") {
        if !is_same_file(&place.root.join(file), &place.env()) {
            return Err(unclear(&[format!(
                "it was started with the settings in {file}, and the command reads only .env"
            )]));
        }
    }
    let mut files = Files::default();
    let mut has_main = false;
    for file in list("project.config_files") {
        let path = place.root.join(file);
        let is = |name: &str| is_same_file(&place.root.join(name), &path);
        if is(MAIN) {
            has_main = true;
        } else if is(BEHIND_PROXY) {
            files.behind_proxy = true;
        } else if !is(LOCAL) && !is(".deploy.local/site.yml") && !is(".deploy.local/compose.yml") {
            let name = path.strip_prefix(&place.root).unwrap_or(&path);
            files.more.push(shown(name));
        }
    }
    if has_main {
        Ok(files)
    } else {
        Err(unclear(&[format!(
            "it was not started with {MAIN} of this checkout"
        )]))
    }
}

/// What the file would say. `proxy_on` finds the container of the proxy on a network.
fn particulars_of(
    all: &[Container],
    files: &Files,
    kind: Kind,
    call: &Call,
    proxy_on: impl Fn(&str) -> Option<String>,
) -> Result<Particulars> {
    let door = the_one(all, DOOR)?;
    let local = door.setting("UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE") == "true";
    let mut given = Particulars::default();
    if let Some(source) = call.value("--image-source") {
        given.set("IMAGE_SOURCE", source);
    }
    given.set("PROJECT", door.project());
    if kind == Kind::Podman || call.value("--engine").is_some() {
        given.set("ENGINE", kind.name());
    }
    given.set(
        "SITE",
        match (files.behind_proxy, local) {
            (true, _) => "proxy",
            (_, true) => "local",
            _ => "ports",
        },
    );
    let site = given.site();
    let address = door.setting("PUBLIC_SITE_URL").trim_end_matches('/');
    if address.is_empty() && site != Site::Local {
        return Err(unclear(&[
            "the game does not know its address: PUBLIC_SITE_URL is empty".to_string(),
        ])
        .next("Set it in .env, run docker compose up -d, and try again"));
    }
    given.set("SITE_URL", address);
    given.set("FILES", &files.more.join(","));
    if site == Site::Proxy {
        proxy_of(door, call, proxy_on, &mut given)?;
    } else {
        let mut ports: Vec<Port> = all.iter().flat_map(Container::ports).collect();
        ports.sort();
        ports.dedup();
        given.set("PORTS", &write_ports(&ports));
        for (name, service, inside) in [
            ("WEB_PORT", DOOR, DOOR_PORT),
            ("ADMIN_WEB_PORT", ADMIN_DOOR, ADMIN_DOOR_PORT),
        ] {
            let port = ports
                .iter()
                .find(|port| port.service == service && port.inside == inside);
            if let Some(port) = port {
                given.set(name, &port.outside.to_string());
            }
        }
    }
    // The command adds only the container of the proxy by itself.
    let more: Vec<&str> = door
        .setting("TRUSTED_PROXIES")
        .split(',')
        .map(str::trim)
        .filter(|one| !one.is_empty() && *one != given.get("PROXY_CONTAINER"))
        .collect();
    let more = more.join(",");
    given.set("EXTRA_TRUSTED_PROXIES", &more);
    let processors = std::thread::available_parallelism().map_or(1, usize::from);
    let usual = processors.div_ceil(2).to_string();
    given.set("BUILD_JOBS", call.value("--build-jobs").unwrap_or(&usual));
    set_limits(&mut given, processors);
    let faults = given.faults();
    if faults.is_empty() {
        Ok(given)
    } else {
        Err(unclear(&faults))
    }
}

/// Network, container and name for a game that was started with the file for a proxy.
fn proxy_of(
    door: &Container,
    call: &Call,
    proxy_on: impl Fn(&str) -> Option<String>,
    given: &mut Particulars,
) -> Result<()> {
    let networks = door.outside();
    let mut each = networks.iter();
    let (Some((network, names)), None) = (each.next(), each.next()) else {
        return Err(unclear(&[format!(
            "the site must be on one network of a proxy, and it is on {}",
            networks.len()
        )]));
    };
    given.set("PROXY_NETWORK", network);
    let proxy = call
        .value("--proxy-container")
        .map(str::to_string)
        .or_else(|| proxy_on(network))
        .ok_or_else(|| {
            unclear(&[format!(
                "it is not clear which container on the network {network} is the proxy"
            )])
            .next("Say it: --proxy-container NAME")
        })?;
    given.set("PROXY_CONTAINER", &proxy);
    let aliases: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| *name != door.service() && *name != door.name())
        .collect();
    let [alias] = aliases.as_slice() else {
        return Err(unclear(&[format!(
            "the site must have one name of its own on the network {network}, and it has {}",
            aliases.len()
        )]));
    };
    given.set("SITE_ALIAS", alias);
    Ok(())
}

// ── Would it be the same game? ───────────────────────────────────

#[derive(Debug, Default)]
struct Comparison {
    /// Why it must not be taken over.
    against: Vec<String>,
    /// What the next `deploy` changes.
    changes: Vec<String>,
}

/// `config` is what the command would start, `usual` the services without a profile
/// of their own, `ours` the settings that the command sets itself.
fn compare(all: &[Container], config: &Value, usual: &[String], ours: &[&str]) -> Comparison {
    let mut out = Comparison::default();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    let mut secrets = BTreeSet::new();
    let mut settings = BTreeSet::new();
    for one in all.iter().filter(|one| one.runs()) {
        let name = one.service();
        *count.entry(name).or_default() += 1;
        let planned = &config["services"][name];
        if planned.is_null() {
            out.against.push(format!(
                "{name} runs, but the files of this checkout do not know it. Take the game over with the version that runs, and update afterwards"
            ));
            continue;
        }
        if !usual.iter().any(|known| known == name) {
            let profile = planned["profiles"][0].as_str().unwrap_or("its profile");
            out.against.push(format!(
                "{name} runs only with a profile. Add {profile} to COMPOSE_PROFILES in .env, or it would not be updated"
            ));
        }
        compare_data(one, planned, config, &mut out);
        let environment = planned["environment"].as_object();
        let running = one.settings();
        for (setting, value) in environment.into_iter().flatten() {
            let (Some(is), Some(value)) = (running.get(setting.as_str()), value.as_str()) else {
                continue;
            };
            // Compose writes every $ twice.
            let will_be = value.replace("$$", "$");
            if *is == will_be {
                continue;
            }
            let secret = looks_secret(setting, is) || looks_secret(setting, &will_be);
            if secret && !ours.contains(&setting.as_str()) {
                secrets.insert(setting.as_str());
            } else {
                settings.insert(setting.as_str());
            }
        }
        if BROKERS.contains(&name) {
            let host = one.0["Config"]["Hostname"].as_str();
            if planned["hostname"].is_null() || planned["hostname"].as_str() != host {
                out.changes.push(format!(
                    "{name} starts with an empty queue, because its data belongs to the name of the container. Stop the game first and let the workers finish, or waiting events stay behind"
                ));
            }
        }
    }
    for (name, count) in count.iter().filter(|(_, count)| **count > 1) {
        out.against.push(format!(
            "{name} runs {count} times; the command starts every service once"
        ));
    }
    // The promise of the takeover: nobody outside notices it.
    let project = all.first().map(Container::project).unwrap_or_default();
    let before = reach::of_running(all);
    let after = reach::of_config(config, project, usual);
    for change in reach::changes(&before, &after) {
        out.against.push(format!(
            "the game would be reachable in another way: {change}"
        ));
    }
    let list = |names: BTreeSet<&str>| names.into_iter().collect::<Vec<_>>().join(", ");
    if !secrets.is_empty() {
        out.against.push(format!(
            "the game that runs has other values than .env for {}. If .env is right, run docker compose up -d first; if not, put the right one back",
            list(secrets)
        ));
    }
    if !settings.is_empty() {
        out.changes
            .push(format!("Other values for {}", list(settings)));
    }
    out
}

/// Everything that a container can write must be at the same place afterwards.
fn compare_data(one: &Container, planned: &Value, config: &Value, out: &mut Comparison) {
    let name = one.service();
    for mount in one.0["Mounts"].as_array().into_iter().flatten() {
        let text = |field: &str| mount[field].as_str().unwrap_or_default();
        let is_volume = text("Type") == "volume";
        // One without a name of its own is thrown away with its container.
        let is_nameless =
            text("Name").len() == 64 && text("Name").chars().all(|c| c.is_ascii_hexdigit());
        if (is_volume && is_nameless) || (!is_volume && text("Type") != "bind") {
            continue;
        }
        if !is_volume && mount["RW"] != true {
            continue;
        }
        let target = text("Destination").trim_end_matches('/');
        let next = planned["volumes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|next| next["target"].as_str().map(|t| t.trim_end_matches('/')) == Some(target));
        let source = next.and_then(|next| next["source"].as_str());
        let same = if is_volume {
            next.is_some_and(|next| next["type"] == "volume")
                && source.is_some_and(|source| config["volumes"][source]["name"] == text("Name"))
        } else {
            // Docker Desktop writes paths of the machine in another way.
            next.is_some_and(|next| next["type"] == "bind")
                && (!cfg!(target_os = "linux")
                    || source.is_some_and(|source| {
                        is_same_file(Path::new(source), Path::new(text("Source")))
                    }))
        };
        if !same {
            let place = if is_volume {
                text("Name")
            } else {
                text("Source")
            };
            out.against.push(format!(
                "{name} has its data for {target} in {place}, and the command would not use that"
            ));
        }
    }
}

// ── The command ──────────────────────────────────────────────────

/// Gone again with the value.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "universus-adopt-{}-{}",
            std::process::id(),
            crate::screen::now_unix()
        ));
        at(
            "making a directory for a moment",
            std::fs::create_dir(&path),
        )?;
        let scratch = Self(path);
        close_to_others(&scratch.0, 0o700)?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn adopt(place: &Place, runner: &Runner, call: &Call) -> Result<Value> {
    let screen = &runner.screen;
    must_be_new(place)?;
    if let Some(flag) = FOUND.iter().find(|flag| call.value(flag).is_some()) {
        return Err(usage(format!(
            "{flag} does not go with --adopt, which reads it from the game that runs"
        ))
        .next("Change it in .deploy.local/deploy.env afterwards"));
    }
    if place.private().join("state.json").exists() {
        return Err(unclear(&[
            ".deploy.local/state.json is left from another installation".to_string()
        ])
        .next("Move that file away if you do not need it"));
    }
    let env = EnvFile::read(&place.env())?.ok_or_else(|| {
        Failure::new(Code::NotSetUp, "there is no .env in this checkout")
            .next("Run the command in the directory from which you started the game")
    })?;
    let kind = choose(call.value("--engine"), &Particulars::default(), |program| {
        runner.has(program)
    })?;
    if kind == Kind::Systemd {
        return Err(usage("--adopt is for a game that runs in containers"));
    }
    let program = kind.name();

    let doors = containers(runner, program, &format!("service={DOOR}"))?;
    let doors: Vec<Container> = doors.iter().map(Container).collect();
    let is_here = |path: &Path| is_same_file(path, &place.root);
    let project = project_of(&doors, is_here, call.value("--project"))?;
    if let Some(other) = env
        .filled("DEPLOY_PROJECT")
        .filter(|other| *other != project)
    {
        return Err(unclear(&[format!(
            ".env belongs to the installation {other}, but {project} runs"
        )]));
    }
    let found = containers(runner, program, &format!("project={project}"))?;
    let all: Vec<Container> = found
        .iter()
        .map(Container)
        .filter(|one| !one.is_extra())
        .collect();
    the_one(&all, "database")?;
    // The labels of a container that did not change since are older.
    let newest = all
        .iter()
        .filter(|one| one.runs())
        .max_by_key(|one| one.0["Created"].as_str().unwrap_or_default());
    let files = match newest {
        Some(newest) => files_of(newest, place)?,
        None => Files::default(),
    };
    let given = particulars_of(&all, &files, kind, call, |network| {
        found_proxy(runner, program, network)
    })?;

    let scratch = Scratch::new()?;
    let next = Compose::preview(
        runner.clone(),
        kind,
        place.clone(),
        given.clone(),
        &scratch.0,
    )?;
    next.versions()?;
    next.must_be_here()?;
    let ours: Vec<&str> = next
        .runner
        .set
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    let mut compared = compare(&all, &next.config()?, &next.running_services()?, &ours);
    if !compared.against.is_empty() {
        return Err(unclear(&compared.against)
            .next("Put that in order, or stay with the plain Compose commands"));
    }
    next.check_config()?;
    if backups_are_off(&env) {
        compared.changes.push(
            "Before that, backups must be switched on: deploy refuses while .env has no BACKUP_ENCRYPTION_RECIPIENT, or has MIGRATE_WITHOUT_BACKUP=yes".to_string(),
        );
    }
    compared
        .changes
        .push("Limits for processors and memory, as in the file above".to_string());

    let running = all.iter().filter(|one| one.runs()).count();
    screen.say(format!(
        "Found {project}, started from this checkout with {program}: {running} containers run. Their data and .env fit."
    ));
    screen.say(format!(
        "\nThis would be .deploy.local/deploy.env:\n\n{}",
        given.text()
    ));
    screen.say("Nothing changes now. Ports, names and networks stay as they are, also with the next `universus deploy`. That one starts the containers anew, with these changes:");
    for change in &compared.changes {
        screen.say(format!("  - {change}"));
    }
    let answer = json!({
        "ok": true, "dryRun": runner.dry, "file": ".deploy.local/deploy.env",
        "project": project, "engine": program, "site": given.get("SITE"),
        "siteUrl": given.get("SITE_URL"), "ports": given.get("PORTS"),
        "changes": compared.changes,
    });
    if runner.dry {
        return Ok(answer);
    }
    screen.confirm("Write this file?")?;
    let _lock = place.lock("init --adopt")?;
    must_be_new(place)?;
    // .env has the keys and stays as it is, so this says that it is the right one.
    place.remember(|memory| memory["adopted"] = json!(project))?;
    if let Err(failure) = write_private(&place.particulars(), &given.text()) {
        let _ = std::fs::remove_file(place.private().join("state.json"));
        return Err(failure);
    }
    screen.step("Wrote .deploy.local/deploy.env");
    screen.say("Next: universus doctor, which also says what could be tighter, then universus deploy --dry-run");
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reach::read_ports;

    fn call(line: &str) -> Call {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        crate::words::read(&words).unwrap()
    }

    fn door(change: impl FnOnce(&mut Value)) -> Value {
        let mut door = json!({
            "Id": "0123456789abcdef", "Name": "/universus_web_frontend",
            "State": {"Running": true},
            "Config": {
                "Labels": {
                    "com.docker.compose.project": "game",
                    "com.docker.compose.service": DOOR,
                    "com.docker.compose.oneoff": "False",
                    "com.docker.compose.container-number": "1",
                    "com.docker.compose.project.working_dir": "/srv/game",
                },
                "Env": [
                    "PUBLIC_SITE_URL=https://play.example.com",
                    "TRUSTED_PROXIES=192.0.2.1, 192.0.2.7",
                    "UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=false",
                    "AUTH_SECRET=a$b",
                ],
            },
            "HostConfig": {"PortBindings": {"3005/tcp": [{"HostIp": "", "HostPort": "8090"}]}},
            "NetworkSettings": {"Networks": {"game_default": {"Gateway": "192.0.2.1"}}},
            "Mounts": [],
        });
        change(&mut door);
        door
    }

    fn database() -> Value {
        json!({
            "Name": "/universus_database", "State": {"Running": true},
            "Config": {"Labels": {
                "com.docker.compose.project": "game", "com.docker.compose.service": "database",
                "com.docker.compose.container-number": "1",
            }, "Env": ["POSTGRES_PASSWORD=one"]},
            "HostConfig": {"PortBindings": {
                "5432/tcp": [{"HostIp": "127.0.0.1", "HostPort": "5432"}],
            }},
            "Mounts": [
                {"Type": "volume", "Name": "game_postgres_data", "RW": true,
                 "Destination": "/var/lib/postgresql/data"},
                {"Type": "volume", "Name": "ab".repeat(32), "RW": true, "Destination": "/other"},
                {"Type": "bind", "Source": "/srv/game/x.sh", "RW": false, "Destination": "/x.sh"},
            ],
        })
    }

    /// What Compose makes of these ports.
    fn config(ports: &str) -> Value {
        let ports = read_ports(ports).unwrap();
        let of = |service: &str| -> Vec<Value> {
            ports
                .iter()
                .filter(|port| port.service == service)
                .map(|port| {
                    json!({
                        "host_ip": port.address, "published": port.outside.to_string(),
                        "target": port.inside, "protocol": port.protocol,
                    })
                })
                .collect()
        };
        json!({
            "services": {
                DOOR: {
                    "container_name": "universus_web_frontend",
                    "environment": {
                        "AUTH_SECRET": "a$$b", "TRUSTED_PROXIES": "192.0.2.1,192.0.2.7",
                    },
                    "ports": of(DOOR),
                    "networks": {"default": null},
                },
                "database": {
                    "container_name": "universus_database",
                    "environment": {"POSTGRES_PASSWORD": "one"},
                    "ports": of("database"),
                    "volumes": [{"type": "volume", "source": "postgres_data",
                                 "target": "/var/lib/postgresql/data"}],
                },
            },
            "volumes": {"postgres_data": {"name": "game_postgres_data"}},
            "networks": {"default": {"name": "game_default"}},
        })
    }

    const PORTS: &str = "database=127.0.0.1:5432:5432,rust-web-frontend=8090:3005";

    fn found(
        all: &[&Value],
        files: &Files,
        line: &str,
        proxy: Option<&str>,
    ) -> Result<Particulars> {
        let all: Vec<Container> = all.iter().map(|one| Container(one)).collect();
        particulars_of(&all, files, Kind::Docker, &call(line), |_| {
            proxy.map(str::to_string)
        })
    }

    fn compared(door: &Value, database: &Value, config: &Value) -> Comparison {
        compare(
            &[Container(door), Container(database)],
            config,
            &[DOOR.to_string(), "database".to_string()],
            &["TRUSTED_PROXIES"],
        )
    }

    #[test]
    fn the_project_of_this_checkout_is_found() {
        let one = door(|_| {});
        let other = door(|door| {
            door["Config"]["Labels"]["com.docker.compose.project"] = json!("other");
        });
        let here = |path: &Path| path == Path::new("/srv/game");
        let nowhere = |_: &Path| false;
        let ask = |doors: &[&Value], here: &dyn Fn(&Path) -> bool, wanted| {
            let doors: Vec<Container> = doors.iter().map(|door| Container(door)).collect();
            project_of(&doors, here, wanted)
        };
        assert_eq!(ask(&[&one], &here, None).unwrap(), "game");
        let several = ask(&[&one, &other], &here, None).unwrap_err();
        assert!(several.message.contains("game, other"), "{several:?}");
        assert_eq!(ask(&[&one, &other], &here, Some("other")).unwrap(), "other");
        let elsewhere = ask(&[&one], &nowhere, None).unwrap_err();
        assert!(elsewhere.message.contains("/srv/game"), "{elsewhere:?}");
        assert_eq!(ask(&[], &here, None).unwrap_err().code, Code::NotSetUp);
    }

    /// Compose writes project and service into the images it builds, and a container
    /// that somebody starts from one inherits them.
    #[test]
    fn a_container_with_labels_of_its_image_does_not_count() {
        let database = database();
        let mut helper = database.clone();
        let labels = helper["Config"]["Labels"].as_object_mut().unwrap();
        labels.remove("com.docker.compose.container-number");
        let mut extra = database.clone();
        extra["Config"]["Labels"]["com.docker.compose.oneoff"] = json!("True");

        let everything = [&database, &helper, &extra].map(Container);
        assert!(the_one(&everything, "database").is_err());
        let ours: Vec<Container> = everything
            .into_iter()
            .filter(|one| !one.is_extra())
            .collect();
        assert_eq!(ours.len(), 1);
        assert!(the_one(&ours, "database").is_ok());

        let copy = door(|door| {
            let labels = door["Config"]["Labels"].as_object_mut().unwrap();
            labels.remove("com.docker.compose.container-number");
            labels["com.docker.compose.project"] = json!("copy");
        });
        let door = door(|_| {});
        let doors = [&door, &copy].map(Container);
        assert_eq!(project_of(&doors, |_| true, None).unwrap(), "game");
    }

    #[test]
    fn a_game_is_written_down_as_it_is() {
        let plain = Files::default();
        let given = found(&[&door(|_| {}), &database()], &plain, "init --adopt", None).unwrap();
        for (name, value) in [
            ("PROJECT", "game"),
            ("SITE", "ports"),
            ("ENGINE", ""),
            ("SITE_URL", "https://play.example.com"),
            ("PORTS", PORTS),
            ("WEB_PORT", "8090"),
            ("EXTRA_TRUSTED_PROXIES", "192.0.2.1,192.0.2.7"),
        ] {
            assert_eq!(given.get(name), value, "{name}");
        }
        // And the file says the same when it is read again.
        let again = Particulars::parse(&given.text()).unwrap();
        assert_eq!(again.faults(), Vec::<String>::new());
        assert_eq!(again.ports(), read_ports(PORTS));

        let trial = door(|door| {
            door["Config"]["Env"] = json!([
                "PUBLIC_SITE_URL=http://localhost:8090",
                "UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=true",
            ]);
        });
        let given = found(&[&trial], &plain, "init --adopt", None).unwrap();
        assert_eq!(given.site(), Site::Local);

        // Only a proxy on a network of its own reaches this one.
        let inside = door(|door| door["HostConfig"]["PortBindings"] = json!({}));
        let given = found(&[&inside], &plain, "init --adopt", None).unwrap();
        assert_eq!(given.get("PORTS"), "none");
        let still = door(|door| door["State"]["Running"] = json!(false));
        assert!(found(&[&still], &plain, "init --adopt", None).is_err());
    }

    #[test]
    fn a_game_with_the_file_for_a_proxy_is_read_or_asked_about() {
        let behind = door(|door| {
            door["HostConfig"]["PortBindings"] = json!({});
            door["Config"]["Env"][1] = json!("TRUSTED_PROXIES=proxy-1,192.0.2.7");
            door["NetworkSettings"]["Networks"]["proxy"] =
                json!({"Aliases": [DOOR, "0123456789ab", "my-game"]});
        });
        let files = Files {
            behind_proxy: true,
            more: Vec::new(),
        };
        let given = found(&[&behind], &files, "init --adopt", Some("proxy-1")).unwrap();
        for (name, value) in [
            ("SITE", "proxy"),
            ("PROXY_NETWORK", "proxy"),
            ("PROXY_CONTAINER", "proxy-1"),
            ("SITE_ALIAS", "my-game"),
            ("PORTS", ""),
            ("EXTRA_TRUSTED_PROXIES", "192.0.2.7"),
        ] {
            assert_eq!(given.get(name), value, "{name}");
        }
        let no_proxy = found(&[&behind], &files, "init --adopt", None).unwrap_err();
        assert!(no_proxy.next.unwrap().contains("--proxy-container"));
    }

    /// Before the takeover, after it, and after the next deploy.
    #[test]
    fn the_site_stays_reachable_in_the_same_way() {
        let (door, database) = (door(|_| {}), database());
        let given = found(&[&door, &database], &Files::default(), "init --adopt", None).unwrap();
        let config = config(given.get("PORTS"));
        let result = compared(&door, &database, &config);
        assert_eq!(result.against, Vec::<String>::new());
        assert_eq!(result.changes, ["Other values for TRUSTED_PROXIES"]);

        // A tighter port, or a lost name on a network of others, is never taken.
        let tight =
            self::config("database=127.0.0.1:5432:5432,rust-web-frontend=127.0.0.1:8090:3005");
        let against = compared(&door, &database, &tight).against.join("\n");
        assert!(against.contains("reachable in another way"), "{against}");
        let shared = self::door(|door| {
            door["NetworkSettings"]["Networks"]["proxy"] = json!({"Aliases": [DOOR]});
        });
        let against = compared(&shared, &database, &config).against.join("\n");
        assert!(against.contains("network proxy"), "{against}");
    }

    #[test]
    fn anything_that_would_lose_something_is_refused_without_a_secret() {
        let refused = |config: &Value, says: &str| {
            let against = compared(&door(|_| {}), &database(), config)
                .against
                .join("\n");
            assert!(against.contains(says), "{says}: {against}");
            assert!(!against.contains("wrong-one"), "{against}");
        };
        let mut other = config(PORTS);
        other["volumes"]["postgres_data"]["name"] = json!("elsewhere");
        refused(&other, "game_postgres_data");
        let mut other = config(PORTS);
        other["services"]["database"]["volumes"] = json!([]);
        refused(&other, "would not use that");
        let mut other = config(PORTS);
        other["services"]["database"]["environment"]["POSTGRES_PASSWORD"] = json!("wrong-one");
        refused(&other, "POSTGRES_PASSWORD");
        let mut other = config(PORTS);
        other["services"]
            .as_object_mut()
            .unwrap()
            .remove("database");
        refused(&other, "do not know it");

        let (door, database) = (door(|_| {}), database());
        let all = [Container(&door), Container(&database), Container(&database)];
        let result = compare(&all, &config(PORTS), &[DOOR.to_string()], &[]);
        let against = result.against.join("\n");
        assert!(against.contains("runs 2 times"), "{against}");
        assert!(against.contains("COMPOSE_PROFILES"), "{against}");
    }

    #[test]
    fn further_files_are_written_down() {
        let place = Place {
            root: std::path::PathBuf::from("/srv/game"),
        };
        let started = |files: &str, env: &str| {
            let door = door(|door| {
                let labels = &mut door["Config"]["Labels"];
                labels["com.docker.compose.project.config_files"] = json!(files);
                labels["com.docker.compose.project.environment_file"] = json!(env);
            });
            files_of(&Container(&door), &place)
        };
        let main = "/srv/game/docker-compose.yml";
        let local = format!("{main},/srv/game/docker-compose.local.yml");
        assert_eq!(started(&local, "").unwrap(), Files::default());
        let more = started(
            &format!("{main},/srv/game/docker-compose.override.yml"),
            "/srv/game/.env",
        );
        assert_eq!(more.unwrap().more, ["docker-compose.override.yml"]);
        let proxy = started(&format!("{main},/srv/game/{BEHIND_PROXY}"), "");
        assert!(proxy.unwrap().behind_proxy);
        assert!(started("/srv/other.yml", "").is_err());
        assert!(started(main, "/srv/other.env").is_err());
    }
}
