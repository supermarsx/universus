//! Asking for the particulars, and showing and changing settings.

use serde_json::{json, Value};

use crate::failure::{at, failed, usage, Code, Failure, Result};
use crate::place::{write_private, Place};
use crate::reach::{tighter, write_ports};
use crate::remote::read_input;
use crate::run::Runner;
use crate::settings::{is_secret, EnvFile, Particulars, Site};
use crate::words::Call;

/// The one container on the network that looks like a known proxy, or nothing.
pub fn found_proxy(runner: &Runner, program: &str, network: &str) -> Option<String> {
    let filter = format!("network={network}");
    let output = runner
        .look(
            program,
            &[
                "ps",
                "--filter",
                &filter,
                "--format",
                "{{.Names}} {{.Image}}",
            ],
        )
        .ok()?;
    let known = [
        "nginx-proxy-manager",
        "traefik",
        "caddy",
        "nginx",
        "haproxy",
    ];
    let mut found = output.text.lines().filter_map(|line| {
        let (name, image) = line.split_once(' ')?;
        known
            .iter()
            .any(|one| image.contains(one))
            .then(|| name.to_string())
    });
    found.next().filter(|_| found.next().is_none())
}

pub fn set_limits(given: &mut Particulars, processors: usize) {
    given.set("SERVICE_CPUS", &processors.min(2).to_string());
    given.set("DATABASE_CPUS", &processors.min(4).to_string());
    given.set("DATABASE_MEMORY", "4g");
    let free = if given.site() == Site::Local {
        "30"
    } else {
        "60"
    };
    given.set("MIN_FREE_GB", free);
}

pub fn must_be_new(place: &Place) -> Result<()> {
    if place.particulars().exists() {
        return Err(failed(".deploy.local/deploy.env is there already")
            .next("Change it with an editor, then run: universus check"));
    }
    Ok(())
}

pub fn init(place: &Place, runner: &Runner, call: &Call) -> Result<Value> {
    let screen = &runner.screen;
    let path = place.particulars();
    must_be_new(place)?;
    let mut given = Particulars::default();
    if let Some(source) = call.value("--image-source") {
        given.set("IMAGE_SOURCE", source);
    }
    if let Some(engine) = call.value("--engine") {
        given.set("ENGINE", engine);
    }
    let processors = std::thread::available_parallelism().map_or(1, usize::from);
    let ask = |given: &mut Particulars,
               name: &str,
               flag: &str,
               question: &str,
               usual: String|
     -> Result<()> {
        loop {
            let value = match call.value(flag) {
                Some(value) => value.to_string(),
                None if screen.can_ask() && !screen.yes => {
                    let hint = if usual.is_empty() {
                        String::new()
                    } else {
                        format!(" [{usual}]")
                    };
                    let answer = screen.read(&format!("{question}{hint}: "))?;
                    if answer.is_empty() {
                        usual.clone()
                    } else {
                        answer
                    }
                }
                None => usual.clone(),
            };
            given.set(name, &value);
            match given.wrong(name) {
                None => return Ok(()),
                // Only a person can try again.
                Some(what) if call.value(flag).is_some() || !screen.can_ask() || screen.yes => {
                    return Err(usage(format!("{name} {what}"))
                        .next(format!("Give it as an option: {flag}")))
                }
                Some(what) => screen.say(format!("  That {what}.")),
            }
        }
    };
    ask(
        &mut given,
        "PROJECT",
        "--project",
        "Name of this installation",
        String::new(),
    )?;
    if given.get("ENGINE") == "systemd" {
        given.set("SITE", "ports");
        ask(
            &mut given,
            "PROGRAMS",
            "--programs",
            "Directory with the programs of the game",
            String::new(),
        )?;
    } else {
        ask(
            &mut given,
            "SITE",
            "--site",
            "Where players come in: proxy (a reverse proxy in a container), ports (a proxy on this machine) or local (a trial)",
            if call.value("--proxy-network").is_some() { "proxy" } else { "local" }.to_string(),
        )?;
    }
    if given.site() != Site::Local {
        ask(
            &mut given,
            "SITE_URL",
            "--site-url",
            "Public address, for example https://play.example.com",
            String::new(),
        )?;
    }
    if given.site() == Site::Proxy {
        let program = if given.get("ENGINE") == "podman" || !runner.has("docker") {
            "podman"
        } else {
            "docker"
        };
        ask(
            &mut given,
            "PROXY_NETWORK",
            "--proxy-network",
            "Network that the proxy shares with its apps",
            String::new(),
        )?;
        let proxy = found_proxy(runner, program, given.get("PROXY_NETWORK")).unwrap_or_default();
        ask(
            &mut given,
            "PROXY_CONTAINER",
            "--proxy-container",
            "Name of the container of the proxy",
            proxy,
        )?;
        let alias = format!("{}-web", given.get("PROJECT").replace('_', "-"));
        ask(
            &mut given,
            "SITE_ALIAS",
            "--alias",
            "Name of the site on that network",
            alias,
        )?;
    } else if given.get("ENGINE") != "systemd" {
        ask(
            &mut given,
            "WEB_PORT",
            "--web-port",
            "Port on this machine for the site",
            "8080".to_string(),
        )?;
    }
    if given.get("ENGINE") != "systemd" {
        if given.get("IMAGE_SOURCE") != "ghcr" {
            ask(
                &mut given,
                "BUILD_JOBS",
                "--build-jobs",
                &format!("Processors for the compiler, of {processors}"),
                processors.div_ceil(2).to_string(),
            )?;
        }
        set_limits(&mut given, processors);
    }
    let faults = given.faults();
    if !faults.is_empty() {
        return Err(usage(faults.join("; ")));
    }
    if runner.dry {
        screen.say(format!(
            "   would write .deploy.local/deploy.env:\n\n{}",
            given.text()
        ));
        return Ok(json!({ "ok": true, "dryRun": true }));
    }
    place.make_private()?;
    write_private(&path, &given.text())?;
    screen.step("Wrote .deploy.local/deploy.env");
    screen.say("Next: look at it, then run: universus deploy");
    Ok(json!({ "ok": true, "file": ".deploy.local/deploy.env" }))
}

fn example(place: &Place) -> Result<EnvFile> {
    Ok(EnvFile::read(&place.root.join(".env.example"))?.unwrap_or_else(|| EnvFile::parse("")))
}

fn env(place: &Place) -> Result<EnvFile> {
    EnvFile::read(&place.env())?.ok_or_else(|| {
        Failure::new(Code::NotSetUp, "there is no .env yet").next("universus deploy makes it")
    })
}

pub fn show(place: &Place, runner: &Runner, call: &Call) -> Result<Value> {
    let screen = &runner.screen;
    let (env, example) = (env(place)?, example(place)?);
    let wanted = call.argument(0);
    let mut names: Vec<&str> = env.names().map(|(name, _)| name).collect();
    names.dedup();
    let mut answer = serde_json::Map::new();
    let mut rows = Vec::new();
    for name in names {
        if wanted.is_some_and(|wanted| wanted != name) || answer.contains_key(name) {
            continue;
        }
        let value = env.get(name).unwrap_or_default();
        if is_secret(name, &value, &example) {
            rows.push(vec![name.to_string(), "(set, not shown)".to_string()]);
            answer.insert(name.to_string(), json!({ "secret": true, "set": true }));
        } else {
            rows.push(vec![
                name.to_string(),
                if value.is_empty() {
                    "(empty)".to_string()
                } else {
                    value.clone()
                },
            ]);
            answer.insert(name.to_string(), json!({ "secret": false, "value": value }));
        }
    }
    if rows.is_empty() {
        let name = wanted.unwrap_or_default();
        return Err(if example.get(name).is_some() {
            failed(format!("{name} is not set, so its usual value counts")).next("See .env.example")
        } else {
            failed(format!("there is no setting {name}"))
                .next(".env.example explains every setting")
        });
    }
    screen.table(&["SETTING", "VALUE"], &rows);
    Ok(Value::Object(answer))
}

/// Settings whose change needs more than a restart, with the command for it.
const ELSEWHERE: &[(&str, &str)] = &[
    (
        "PUBLIC_SITE_URL",
        "Change SITE_URL in .deploy.local/deploy.env",
    ),
    (
        "REALTIME_ALLOWED_ORIGINS",
        "Change SITE_URL in .deploy.local/deploy.env",
    ),
    (
        "TRUSTED_PROXIES",
        "Change EXTRA_TRUSTED_PROXIES in .deploy.local/deploy.env",
    ),
    (
        "COOKIE_SECURE",
        "It follows from SITE in .deploy.local/deploy.env",
    ),
    (
        "DEPLOY_PROJECT",
        "It says to which installation this .env belongs",
    ),
    (
        "POSTGRES_PASSWORD",
        "The database keeps the old one; see docs/server-admin/keys.md",
    ),
];

pub fn set(place: &Place, runner: &Runner, call: &Call) -> Result<Value> {
    let screen = &runner.screen;
    let name = call.argument(0).unwrap_or_default();
    let mut env = env(place)?;
    if let Some((_, next)) = ELSEWHERE.iter().find(|(known, _)| *known == name) {
        return Err(usage(format!("{name} is not changed here")).next(*next));
    }
    // The example has the optional ones as comments.
    let text = std::fs::read_to_string(place.root.join(".env.example")).unwrap_or_default();
    let known = text.lines().any(|line| {
        line.trim_start_matches(['#', ' ']).split('=').next() == Some(name) && line.contains('=')
    });
    if !known && env.get(name).is_none() {
        return Err(usage(format!("there is no setting {name}"))
            .next(".env.example explains every setting"));
    }
    let value = match call.value("--from-file") {
        Some(path) => read_input(path)?,
        None => screen.read_secret(&format!("New value for {name} (not shown): "))?,
    };
    if env.get(name).as_deref() == Some(value.as_str()) {
        screen.say(format!("{name} has that value already."));
        return Ok(json!({ "ok": true, "changed": false }));
    }
    env.set(name, &value)?;
    if runner.dry {
        screen.say(format!("   would write {name} to .env"));
        return Ok(json!({ "ok": true, "dryRun": true }));
    }
    env.write(&place.env())?;
    screen.say(format!("Wrote {name} to .env."));
    screen.say("Next: universus config check, then universus start, which restarts what the setting changes");
    Ok(json!({ "ok": true, "changed": true }))
}

/// The step that `doctor` recommends after `init --adopt`. Only writes the line PORTS.
pub fn tighten(place: &Place, runner: &Runner, call: &Call) -> Result<Value> {
    let screen = &runner.screen;
    let path = place.particulars();
    let now = Particulars::read(&path)?.ports().unwrap_or_default();
    let next = tighter(&now, call.has("--sites-too"));
    if next == now {
        screen.say("There is nothing to tighten.");
        return Ok(json!({ "ok": true, "changed": false }));
    }
    screen.say("These ports would answer only programs on this machine, at 127.0.0.1:");
    for port in now.iter().filter(|port| !next.contains(port)) {
        screen.say(format!("  {} ({})", port.outside, port.service));
    }
    screen.say("A proxy in a container or on another machine that uses one of them loses it.");
    if runner.dry {
        return Ok(json!({ "ok": true, "dryRun": true, "ports": write_ports(&next) }));
    }
    screen.confirm("Write that to .deploy.local/deploy.env?")?;
    let text = at(
        "reading .deploy.local/deploy.env",
        std::fs::read_to_string(&path),
    )?;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            if line.starts_with("PORTS=") {
                format!("PORTS={}", write_ports(&next))
            } else {
                line.to_string()
            }
        })
        .collect();
    write_private(&path, &format!("{}\n", lines.join("\n")))?;
    screen.say("Next: universus deploy, which shows the change once more and applies it");
    Ok(json!({ "ok": true, "changed": true, "ports": write_ports(&next) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::tests::Scratch;
    use crate::screen::Screen;
    use crate::words::read;

    fn runner(root: &std::path::Path) -> Runner {
        Runner {
            screen: Screen::new(true, true, true),
            dry: false,
            root: root.to_path_buf(),
            set: Vec::new(),
            unset: Vec::new(),
        }
    }

    fn call(line: &str) -> Call {
        read(
            &line
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    #[test]
    fn init_without_a_person_uses_the_options() {
        let scratch = Scratch::new("init");
        let place = Place {
            root: scratch.0.clone(),
        };
        let runner = runner(&scratch.0);
        let missing = init(
            &place,
            &runner,
            &call("init --yes --site ports --project game"),
        )
        .unwrap_err();
        assert!(
            missing.message.contains("SITE_URL") && missing.next.unwrap().contains("--site-url")
        );
        assert!(!place.particulars().exists(), "nothing half is written");
        init(
            &place,
            &runner,
            &call("init --yes --site ports --project game --site-url https://play.example.com"),
        )
        .unwrap();
        let written = Particulars::read(&place.particulars()).unwrap();
        assert_eq!(
            (written.site(), written.get("WEB_PORT")),
            (Site::Ports, "8080")
        );
        assert!(
            init(&place, &runner, &call("init --yes --project other")).is_err(),
            "not overwritten"
        );
    }

    #[test]
    fn tighten_changes_one_line_and_leaves_the_sites() {
        let scratch = Scratch::new("tighten");
        let place = Place {
            root: scratch.0.clone(),
        };
        let runner = runner(&scratch.0);
        place.make_private().unwrap();
        let before =
            "# my own words\nPROJECT=game\nSITE=ports\nSITE_URL=https://play.example.com\n\
            PORTS=rust-web-frontend=8080:3005,rust-api-gateway=3300:3000\n";
        std::fs::write(place.particulars(), before).unwrap();
        let text = || std::fs::read_to_string(place.particulars()).unwrap();
        tighten(&place, &runner, &call("config tighten")).unwrap();
        assert_eq!(
            text(),
            before.replace("gateway=3300", "gateway=127.0.0.1:3300")
        );
        let again = tighten(&place, &runner, &call("config tighten")).unwrap();
        assert_eq!(again["changed"], false);
        tighten(&place, &runner, &call("config tighten --sites-too")).unwrap();
        assert!(text().contains("frontend=127.0.0.1:8080:3005"));
    }

    #[test]
    fn show_hides_and_set_reads_from_a_file() {
        let scratch = Scratch::new("config");
        let place = Place {
            root: scratch.0.clone(),
        };
        let runner = runner(&scratch.0);
        std::fs::write(
            scratch.0.join(".env.example"),
            "EMAIL_FROM=\n# EMAIL_SMTP_PASSWORD=\nTERMS_URL=\n",
        )
        .unwrap();
        std::fs::write(
            scratch.0.join(".env"),
            "EMAIL_FROM=a@b.example\nEMAIL_SMTP_PASSWORD=hunter2\n",
        )
        .unwrap();
        let shown = show(&place, &runner, &call("config show")).unwrap();
        assert_eq!(shown["EMAIL_FROM"]["value"], "a@b.example");
        assert!(!shown.to_string().contains("hunter2"));
        let file = scratch.0.join("value");
        std::fs::write(&file, "new secret\r\n").unwrap();
        let path = file.to_string_lossy();
        set(
            &place,
            &runner,
            &call(&format!(
                "config set EMAIL_SMTP_PASSWORD --from-file {path}"
            )),
        )
        .unwrap();
        let env = EnvFile::read(&place.env()).unwrap().unwrap();
        assert_eq!(
            env.get("EMAIL_SMTP_PASSWORD").as_deref(),
            Some("new secret")
        );
        for wrong in ["NO_SUCH_THING", "POSTGRES_PASSWORD"] {
            assert_eq!(
                set(
                    &place,
                    &runner,
                    &call(&format!("config set {wrong} --from-file {path}"))
                )
                .unwrap_err()
                .code,
                Code::Usage
            );
        }
    }
}
