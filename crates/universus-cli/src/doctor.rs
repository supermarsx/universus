//! `status` and `doctor`. Both only look, and neither shows a secret or the address of
//! the admin site.

use std::net::{TcpListener, ToSocketAddrs};

use serde_json::{json, Value};

use crate::backup;
use crate::compose::Compose;
use crate::deploy::{answers, token_days, Deploy, OLD_VOLUMES};
use crate::engine::{Engine, Kind, Service};
use crate::failure::{Code, Failure, Result};
use crate::git::Git;
use crate::place::Place;
use crate::screen::{duration, now_unix, utc, Colour, Screen};
use crate::settings::{EnvFile, Site};

/// Whether a run stopped after it had stopped the game.
fn is_closed(memory: &Value) -> bool {
    memory["restore"].is_object() || memory["under_way"]["step"] == "start"
}

/// The message about a run that did not come to its end.
fn unfinished(memory: &Value) -> Option<String> {
    if let Some(since) = memory["restore"]["since"].as_i64() {
        return Some(format!(
            "`universus backup restore` of {} did not come to its end; the site is closed. `universus backup restore --continue` goes on; if it left the databases unchanged, `universus start` opens the game as it was",
            utc(since)
        ));
    }
    let run = &memory["under_way"];
    let command = run["command"].as_str()?;
    let since = run["since"].as_i64().map(utc).unwrap_or_default();
    let state = match run["step"].as_str() {
        Some("build") => "nothing was stopped yet",
        Some("open") => "the game may run",
        _ => "the site is closed, and the data is safe",
    };
    Some(format!(
        "`universus {command}` of {since} did not come to its end; {state}"
    ))
}

fn state_of(service: &Service) -> String {
    match (service.state.as_str(), service.health.as_str()) {
        ("running", "") => "running".to_string(),
        ("running", health) => health.to_string(),
        ("exited", _) if service.is_well() => "done".to_string(),
        ("exited", _) => format!("ended with {}", service.exit),
        (state, _) => state.to_string(),
    }
}

pub fn status(
    engine: &dyn Engine,
    place: &Place,
    project: &str,
    compose: Option<&Compose>,
) -> Result<(Value, i32)> {
    let screen = &engine.runner().screen;
    let services = engine.services()?;
    let git = Git::new(engine.runner());
    let memory = place.memory();
    let version = memory["version"]
        .as_str()
        .map(|commit| git.describe(commit));
    screen.say(format!(
        "Installation  {project}, with {}",
        engine.kind().name()
    ));
    if let Some(version) = &version {
        screen.say(format!("Version       {version}"));
    }
    if let Some(head) = git
        .head()
        .filter(|head| memory["version"].is_string() && memory["version"] != head.as_str())
    {
        let next = match memory["under_way"]["command"].as_str() {
            Some("rollback") => "`universus rollback` goes on with it",
            _ => "`universus deploy` installs it",
        };
        screen.say(format!("Checked out   {}; {next}", git.describe(&head)));
    }
    if let Some(what) = unfinished(&memory) {
        screen.say(screen.paint(&format!("Unfinished    {what}"), Colour::Bad));
    }
    let backup = compose
        .filter(|_| {
            services
                .iter()
                .any(|one| one.name == "backup" && one.state == "running")
        })
        .and_then(backup::last);
    if let Some(backup) = &backup {
        screen.say(format!("Last backup   {backup}"));
    }
    if services.is_empty() {
        // Of a run that stopped, the line above says how it goes on.
        screen.say(if unfinished(&memory).is_some() {
            "The game does not run."
        } else {
            "The game does not run. Next: universus deploy"
        });
    } else {
        screen.say("");
        let rows: Vec<Vec<String>> = services
            .iter()
            .map(|service| {
                vec![
                    service.name.clone(),
                    state_of(service),
                    service.since.trim().to_string(),
                ]
            })
            .collect();
        screen.table(&["SERVICE", "STATE", "SINCE"], &rows);
    }
    let closed = is_closed(&memory);
    let bad: Vec<&str> = services
        .iter()
        .filter(|one| !one.is_well())
        .map(|one| one.name.as_str())
        .collect();
    if !services.is_empty() {
        screen.say("");
        if bad.is_empty() && closed {
            // What is left of a stopped run may be healthy and still be no game.
            screen.say(screen.paint(
                "The site is closed; the line \"Unfinished\" says how it goes on.",
                Colour::Bad,
            ));
        } else if bad.is_empty() {
            screen.say(screen.paint("Everything runs.", Colour::Good));
        } else {
            screen.say(screen.paint(&format!("Not well: {}", bad.join(", ")), Colour::Bad));
            screen.say(format!("Next: universus logs {}", bad[0]));
        }
    }
    let well = bad.is_empty() && !services.is_empty() && !closed;
    let answer = json!({
        "ok": well,
        "project": project,
        "engine": engine.kind().name(),
        "version": memory["version"],
        "unfinished": memory["under_way"],
        "lastBackup": backup,
        "services": services.iter().map(|one| json!({
            "name": one.name, "state": one.state, "health": one.health, "exit": one.exit, "well": one.is_well(),
        })).collect::<Vec<_>>(),
    });
    Ok((answer, if well { 0 } else { Code::Problems as i32 }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finding {
    Good,
    Warn,
    Bad,
}

pub struct Report<'a> {
    screen: &'a Screen,
    found: Vec<(Finding, String, String, String)>,
}

impl<'a> Report<'a> {
    fn new(screen: &'a Screen) -> Self {
        Self {
            screen,
            found: Vec::new(),
        }
    }

    fn add(
        &mut self,
        finding: Finding,
        name: &str,
        text: impl Into<String>,
        cure: impl Into<String>,
    ) {
        let (text, cure) = (text.into(), cure.into());
        let mark = match finding {
            Finding::Good => self.screen.paint("ok  ", Colour::Good),
            Finding::Warn => self.screen.paint("note", Colour::Warn),
            Finding::Bad => self.screen.paint("BAD ", Colour::Bad),
        };
        self.screen.say(format!(
            "{mark}  {name:<10} {}",
            text.replace('\n', "\n                 ")
        ));
        if !cure.is_empty() {
            self.screen.say(format!("                 -> {cure}"));
        }
        self.found.push((finding, name.to_string(), text, cure));
    }

    fn good(&mut self, name: &str, text: impl Into<String>) {
        self.add(Finding::Good, name, text, "");
    }

    /// A failure becomes a finding, so that the other checks go on.
    fn result<T>(
        &mut self,
        name: &str,
        good: impl FnOnce(&T) -> String,
        result: Result<T>,
    ) -> Option<T> {
        match result {
            Ok(value) => {
                self.good(name, good(&value));
                Some(value)
            }
            Err(Failure { message, next, .. }) => {
                self.add(Finding::Bad, name, message, next.unwrap_or_default());
                None
            }
        }
    }

    fn end(self) -> (Value, i32) {
        let bad = self
            .found
            .iter()
            .filter(|(finding, ..)| *finding == Finding::Bad)
            .count();
        self.screen.say("");
        self.screen.say(match bad {
            0 => self.screen.paint("No faults found.", Colour::Good),
            1 => self.screen.paint("1 fault found.", Colour::Bad),
            _ => self
                .screen
                .paint(&format!("{bad} faults found."), Colour::Bad),
        });
        let list: Vec<Value> = self
            .found
            .iter()
            .map(|(finding, name, text, cure)| {
                let state = match finding {
                    Finding::Good => "ok",
                    Finding::Warn => "note",
                    Finding::Bad => "bad",
                };
                json!({ "check": name, "state": state, "text": text, "next": cure })
            })
            .collect();
        (
            json!({ "ok": bad == 0, "checks": list }),
            if bad == 0 { 0 } else { Code::Problems as i32 },
        )
    }
}

/// Days that the new cache and broker have to run before the old volumes are named.
const OLD_VOLUMES_AFTER: i64 = 7;

/// What to say about the volumes of the old Redis and RabbitMQ, and how to delete them.
/// `there`: name and size of those that exist.
fn old_volumes(memory: &Value, there: &[(String, String)], now: i64) -> Option<(String, String)> {
    let days = (now - memory["old_services"]["since"].as_i64()?) / 86_400;
    if days < OLD_VOLUMES_AFTER || there.is_empty() {
        return None;
    }
    let list: Vec<String> = there
        .iter()
        .map(|(name, size)| format!("{name} ({size})"))
        .collect();
    let names: Vec<&str> = there.iter().map(|(name, _)| name.as_str()).collect();
    let mut text = format!(
        "{} are left from the old Redis and RabbitMQ. Nothing has used them for {days} days",
        list.join(" and ")
    );
    if memory["old_services"]["events_left"] == true {
        text.push_str("\nYou left usage events behind in the one of RabbitMQ; they go with it");
    }
    Some((
        text,
        format!(
            "If you will not go back to a version from before: docker volume rm {}",
            names.join(" ")
        ),
    ))
}

fn check_old_volumes(report: &mut Report, compose: &Compose, memory: &Value) {
    if memory["old_services"].is_null() {
        return;
    }
    let sizes: Vec<Value> = compose
        .look(&["system", "df", "--verbose", "--format", "{{json .Volumes}}"])
        .ok()
        .and_then(|output| serde_json::from_str(output.text.trim()).ok())
        .unwrap_or_default();
    let there: Vec<(String, String)> = OLD_VOLUMES
        .iter()
        .map(|name| format!("{}_{name}", compose.project()))
        .filter(|name| compose.exists("volume", name))
        .map(|name| {
            let size = sizes
                .iter()
                .find(|volume| volume["Name"] == name.as_str())
                .and_then(|volume| volume["Size"].as_str())
                .unwrap_or("size unknown");
            (name, size.to_string())
        })
        .collect();
    if let Some((text, cure)) = old_volumes(memory, &there, now_unix()) {
        report.add(Finding::Warn, "volumes", text, cure);
    }
}

/// Rights that let others on the machine read a secret.
#[cfg(unix)]
fn too_open(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|file| file.permissions().mode() & 0o077 != 0)
}

#[cfg(not(unix))]
fn too_open(_: &std::path::Path) -> bool {
    false
}

fn check_files(report: &mut Report, place: &Place) {
    let mut open = Vec::new();
    for path in [place.env(), place.particulars(), place.private()] {
        if path.exists() && too_open(&path) {
            open.push(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    for entry in std::fs::read_dir(place.secrets())
        .into_iter()
        .flatten()
        .flatten()
    {
        if too_open(&entry.path()) {
            open.push(format!("secrets/{}", entry.file_name().to_string_lossy()));
        }
    }
    if open.is_empty() {
        report.good("files", "only their owner can read the secrets");
    } else {
        report.add(
            Finding::Bad,
            "files",
            format!("others on this machine can read {}", open.join(", ")),
            "chmod go-rwx on each of them",
        );
    }
    if place.secrets().join("backup-key.txt").exists() {
        report.add(
            Finding::Warn,
            "files",
            "secrets/backup-key.txt is still on this machine",
            "Move it to a safe place elsewhere, with a copy of .env",
        );
    }
}

fn check_services(report: &mut Report, engine: &dyn Engine) {
    match engine.services() {
        Err(failure) => report.add(
            Finding::Bad,
            "services",
            failure.message,
            failure.next.unwrap_or_default(),
        ),
        Ok(services) if services.is_empty() => {
            report.add(
                Finding::Warn,
                "services",
                "the game is not installed yet, or stopped",
                "universus deploy",
            );
        }
        Ok(services) => {
            let bad: Vec<String> = services
                .iter()
                .filter(|one| !one.is_well())
                .map(|one| format!("{} ({})", one.name, state_of(one)))
                .collect();
            if bad.is_empty() {
                report.good("services", format!("all {} are well", services.len()));
            } else {
                let first = services
                    .iter()
                    .find(|one| !one.is_well())
                    .map_or("", |one| &one.name);
                report.add(
                    Finding::Bad,
                    "services",
                    format!("not well: {}", bad.join(", ")),
                    format!("universus logs {first}"),
                );
            }
        }
    }
}

/// Seconds between a clock inside of the engine and ours. Docker Desktop's goes wrong
/// after a sleep of the computer, and then every token is refused.
fn check_clock(report: &mut Report, compose: &Compose) {
    let output = compose.look(&[
        "run",
        "--rm",
        "--network",
        "none",
        "--pull",
        "never",
        "--entrypoint",
        "date",
        &compose.database_image(),
        "+%s",
    ]);
    let Some(there) = output
        .ok()
        .filter(|output| output.worked)
        .and_then(|output| output.text.trim().parse::<i64>().ok())
    else {
        return;
    };
    let apart = (there - now_unix()).abs();
    if apart > 30 {
        report.add(
            Finding::Bad,
            "clock",
            format!(
                "the clock of {} is {} off",
                compose.program(),
                duration(apart)
            ),
            "Correct the clock of the machine, or restart the engine",
        );
    } else {
        report.good("clock", "right");
    }
}

fn check_site(report: &mut Report, compose: &Compose, running: bool) {
    let given = &compose.particulars;
    let url = compose.site_url();
    let open: Vec<String> = given
        .ports()
        .unwrap_or_default()
        .iter()
        .filter(|port| !port.only_this_machine())
        .map(|port| format!("{} ({})", port.outside, port.service))
        .collect();
    if !open.is_empty() {
        report.add(
            Finding::Warn,
            "ports",
            format!("other machines can reach {}. Players need only the site", open.join(", ")),
            "Close them in the firewall, or run universus config tighten; with --sites-too also the sites, if your proxy runs on this machine and not in a container",
        );
    }
    if given.site() != Site::Proxy && given.ports().is_none() {
        for (name, port) in [
            ("site", compose.web_port()),
            ("admin site", compose.admin_port()),
        ] {
            if running {
                continue;
            }
            match TcpListener::bind(("127.0.0.1", port)) {
                Ok(_) => report.good("ports", format!("{port} is free for the {name}")),
                Err(_) => report.add(
                    Finding::Bad,
                    "ports",
                    format!("{port} for the {name} is taken by another program"),
                    "Stop that, or set WEB_PORT or ADMIN_WEB_PORT in .deploy.local/deploy.env",
                ),
            }
        }
    }
    if given.site() != Site::Local {
        let name = url.trim_start_matches("https://");
        let (host, port) = name.split_once(':').unwrap_or((name, "443"));
        let found = (host, port.parse().unwrap_or(443)).to_socket_addrs();
        if !found.is_ok_and(|mut found| found.next().is_some()) {
            report.add(
                Finding::Bad,
                "DNS",
                format!("{host} has no address"),
                "Make a DNS entry for it that points to the proxy",
            );
            return;
        }
        report.good("DNS", format!("{host} has an address"));
    }
    if !running {
        return;
    }
    report.result(
        "site",
        |()| "answers inside of the machine".to_string(),
        Deploy { compose }.ask_site(),
    );
    if given.site() == Site::Local {
        return;
    }
    // As a visitor comes, through DNS, TLS and proxy.
    let address = format!("{url}/ready");
    let output = compose.look(&[
        "run",
        "--rm",
        "--pull",
        "never",
        "--entrypoint",
        "wget",
        &compose.database_image(),
        "-q",
        "-T",
        "15",
        "-O",
        "/dev/null",
        &address,
    ]);
    match output {
        Ok(output) if output.worked => report.good("proxy", format!("{url} answers over https")),
        Ok(output) => report.add(
            Finding::Bad,
            "proxy",
            format!("{url} does not answer from here: {}", output.why()),
            "Check its entry in the proxy and the certificate. Some networks do not let a machine reach its own public address",
        ),
        Err(failure) => report.add(Finding::Bad, "proxy", failure.message, ""),
    }
}

pub fn doctor(compose: &Compose) -> Result<(Value, i32)> {
    let screen = &compose.runner.screen;
    let mut report = Report::new(screen);
    let versions = report.result(
        "engine",
        |(engine, compose_version)| {
            format!("{} {engine}, Compose {compose_version}", compose.program())
        },
        compose.versions(),
    );
    if versions.is_none() {
        return Ok(report.end());
    }
    if compose.is_remote() {
        report.add(
            Finding::Bad,
            "engine",
            "it is the Docker of another machine, which does not see the files of this checkout",
            "universus --host USER@SERVER:/DIR doctor",
        );
    }
    if !compose.has_limits() {
        report.add(Finding::Warn, "engine", "it cannot limit processors and memory here, so the limits do not count", "Hand the controllers on to users: Delegate=cpu cpuset io memory pids for user@.service");
    }
    let deploy = Deploy { compose };
    report.result(
        "neighbours",
        |()| "nothing else uses our names".to_string(),
        deploy.check_neighbours(),
    );
    match deploy.free_gb() {
        Some(free) => {
            let least: u64 = compose
                .particulars
                .or("MIN_FREE_GB", "60")
                .parse()
                .unwrap_or(60);
            let text = format!("{free} GB free, {least} GB needed for an update");
            if free < 5 {
                report.add(
                    Finding::Bad,
                    "disk",
                    text,
                    "Make room now: the database stops when the disk is full",
                );
            } else if free < least {
                report.add(
                    Finding::Warn,
                    "disk",
                    text,
                    "Make room, or lower MIN_FREE_GB in .deploy.local/deploy.env",
                );
            } else {
                report.good("disk", text);
            }
        }
        None => report.add(
            Finding::Warn,
            "disk",
            "the free space cannot be seen before the first deploy",
            "",
        ),
    }
    let memory = if compose.kind == Kind::Podman {
        "{{.Host.MemTotal}}"
    } else {
        "{{.MemTotal}}"
    };
    if let Some(total) = compose
        .look(&["info", "--format", memory])
        .ok()
        .and_then(|output| output.text.trim().parse::<u64>().ok())
    {
        let gb = total as f64 / 1_073_741_824.0;
        if gb < 7.5 {
            report.add(
                Finding::Warn,
                "memory",
                format!("{gb:.1} GB, 8 GB are better"),
                "A deploy compiles the game; give it more memory, or fewer BUILD_JOBS",
            );
        } else {
            report.good("memory", format!("{gb:.1} GB"));
        }
    }
    if compose.image_id(&compose.database_image()).is_some() {
        check_clock(&mut report, compose);
    }
    check_files(&mut report, &compose.place);
    let env = EnvFile::read(&compose.place.env())?;
    match &env {
        None => report.add(
            Finding::Warn,
            "settings",
            "there is no .env yet",
            "universus deploy makes it",
        ),
        Some(env) => {
            let checked = deploy.check_env(env).and_then(|()| compose.check_config());
            report.result("settings", |()| "in order".to_string(), checked);
        }
    }
    if let Some(days) = token_days(compose) {
        if days > 60 {
            let finding = if days >= 90 {
                Finding::Bad
            } else {
                Finding::Warn
            };
            report.add(
                finding,
                "tokens",
                format!("the tokens of the workers are {days} days old and end after 90"),
                "universus keys renew",
            );
        } else {
            report.good("tokens", format!("{days} days old, of 90"));
        }
    }
    let memory = compose.place.memory();
    if let Some(what) = unfinished(&memory) {
        report.add(
            Finding::Bad,
            "last run",
            what,
            if memory["restore"].is_object() {
                ""
            } else {
                "universus deploy goes on, universus rollback goes back"
            },
        );
    }
    if memory["old_database_kept"] == true {
        report.add(
            Finding::Warn,
            "last run",
            "the database from before the last rollback or restore is still kept; it holds personal data",
            "universus backup clean, within 30 days",
        );
    }
    check_old_volumes(&mut report, compose, &memory);
    let running = env.is_some()
        && compose.services().is_ok_and(|all| {
            all.iter()
                .any(|one| one.name == crate::compose::DOOR && one.state == "running")
        });
    if env.is_some() {
        check_services(&mut report, compose);
    }
    check_site(&mut report, compose, running);
    if running {
        match backup::state(compose) {
            Ok((true, _)) => report.good("backups", "in order"),
            Ok((false, lines)) => report.add(
                Finding::Bad,
                "backups",
                lines.join("\n"),
                "universus logs backup",
            ),
            Err(failure) => report.add(
                Finding::Bad,
                "backups",
                failure.message,
                failure.next.unwrap_or_default(),
            ),
        }
    }
    Ok(report.end())
}

/// Without containers there is less to look at.
pub fn doctor_systemd(engine: &crate::systemd::Systemd) -> Result<(Value, i32)> {
    let mut report = Report::new(&engine.runner.screen);
    report.result("engine", |lines| lines.join(", "), engine.check_machine());
    check_files(&mut report, &engine.place);
    // Before the services: when one of these is missing, it is the reason for the rest.
    match engine.needs() {
        Ok(needs) => {
            for need in needs {
                report.result(need.kind.name(), String::clone, need.ask(&engine.runner));
            }
        }
        Err(failure) => {
            report.result("settings", |()| String::new(), Err(failure));
        }
    }
    check_services(&mut report, engine);
    if answers(crate::compose::DOOR_PORT, "/ready") {
        report.good("site", "answers inside of the machine");
    } else {
        report.add(
            Finding::Bad,
            "site",
            "does not answer on 127.0.0.1:3005",
            "universus status",
        );
    }
    report.add(
        Finding::Warn,
        "backups",
        "without containers they are yours, and nobody looks at them here",
        "See docs/server-admin/command.md",
    );
    Ok(report.end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_fault_makes_the_code_and_the_others_are_still_said() {
        let screen = Screen::new(true, true, true);
        let mut report = Report::new(&screen);
        report.good("engine", "fine");
        report.add(Finding::Warn, "disk", "small", "more");
        assert_eq!(
            Report {
                screen: &screen,
                found: report.found.clone()
            }
            .end()
            .1,
            0
        );
        report.result(
            "site",
            |()| String::new(),
            Err(crate::failure::failed("silent").next("look")),
        );
        let (answer, code) = report.end();
        assert_eq!(code, 7);
        assert_eq!(
            answer["checks"][2],
            json!({"check": "site", "state": "bad", "text": "silent", "next": "look"})
        );
    }

    #[test]
    fn old_volumes_are_named_after_a_week_and_only_while_they_exist() {
        let day = 86_400;
        let there = [("game_redis_data".to_string(), "2MB".to_string())];
        let memory = json!({"old_services": {"since": day, "events_left": false}});
        assert_eq!(old_volumes(&memory, &there, 8 * day - 1), None);
        assert_eq!(old_volumes(&memory, &[], 9 * day), None);
        assert_eq!(old_volumes(&json!({}), &there, 9 * day), None);
        let (text, cure) = old_volumes(&memory, &there, 8 * day).unwrap();
        assert!(text.contains("game_redis_data (2MB)") && !text.contains("events"));
        assert!(cure.ends_with("docker volume rm game_redis_data"));
        let left = json!({"old_services": {"since": 0, "events_left": true}});
        assert!(old_volumes(&left, &there, 8 * day)
            .unwrap()
            .0
            .contains("usage events"));
    }

    #[test]
    fn an_unfinished_run_is_explained() {
        assert_eq!(unfinished(&json!({})), None);
        let text =
            unfinished(&json!({"under_way": {"command": "update", "step": "start", "since": 0}}))
                .unwrap();
        assert!(text.contains("universus update") && text.contains("data is safe"));
        let text = unfinished(&json!({"restore": {"to": "newest", "since": 0}})).unwrap();
        assert!(text.contains("restore --continue") && text.contains("universus start"));
        assert!(is_closed(&json!({"restore": {"since": 0}})));
        assert!(is_closed(&json!({"under_way": {"step": "start"}})));
        assert!(!is_closed(&json!({"under_way": {"step": "build"}})));
        assert!(!is_closed(&json!({})));
    }
}
