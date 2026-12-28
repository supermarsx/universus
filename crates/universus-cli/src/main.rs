//! One command to install, update and manage the game, with Docker, with Podman, or
//! without containers. docs/server-admin/command.md explains it to its users.

mod adopt;
mod backup;
mod completion;
mod compose;
mod config;
mod deploy;
mod doctor;
mod engine;
mod failure;
mod ghcr;
mod git;
mod installed;
mod needs;
mod people;
mod place;
mod reach;
mod remote;
mod run;
mod screen;
mod settings;
mod systemd;
mod words;

use std::process::Stdio;

use serde_json::{json, Value};

use compose::Compose;
use deploy::{Deploy, Options};
use engine::{Engine, Kind};
use failure::{failed, usage, Code, Failure, Result};
use git::Git;
use place::Place;
use run::Runner;
use screen::Screen;
use settings::{EnvFile, Host, Particulars};
use systemd::Systemd;
use words::Call;

/// Set by `update` for the new version of this program: where to go back to.
const UPDATE_FROM: &str = "UNIVERSUS_UPDATE_FROM";
/// Set with it if nobody said --yes: the new version asks before it changes a port.
const UPDATE_ASK: &str = "UNIVERSUS_UPDATE_ASK";

fn main() {
    run::listen_for_stop();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let call = words::read(&arguments);
    // So that a script gets JSON even when it made a mistake.
    let json = match &call {
        Ok(call) => call.has("--json"),
        Err(_) => arguments.iter().any(|argument| argument == "--json"),
    };
    let screen = Screen::new(
        json,
        // Whoever wants to see the steps only is not asked about them.
        call.as_ref()
            .is_ok_and(|call| call.has("--yes") || call.has("--dry-run")),
        arguments.iter().any(|argument| argument == "--no-color"),
    );
    let code = match call.and_then(|call| dispatch(&call, &screen)) {
        Ok((answer, code)) => {
            if !answer.is_null() {
                screen.answer(&answer);
            }
            code
        }
        Err(mut failure) => {
            if let (Some(next), Ok(program), Ok(place)) = (
                failure.next.as_mut(),
                std::env::current_exe(),
                Place::find(),
            ) {
                // Going back may have stopped in a version from before this command.
                if place.root.join(".deploy.local").is_dir()
                    && !place.root.join("universus").is_file()
                {
                    next.push_str(&format!(
                        ". The version that is checked out has no ./universus, so call it as {} in {}",
                        run::shown(&program),
                        run::shown(&place.root)
                    ));
                }
            }
            screen.failure(&failure);
            failure.code as i32
        }
    };
    std::process::exit(code);
}

fn dispatch(call: &Call, screen: &Screen) -> Result<(Value, i32)> {
    let done = |text: String| {
        screen.say(text.trim_end());
        Ok((json!({ "ok": true, "text": text }), 0))
    };
    match call.word.name {
        "help" => return done(words::help(&call.arguments, Screen::width())?),
        "version" => return done(format!("universus {}", env!("CARGO_PKG_VERSION"))),
        "completion" => return done(completion::script(call.argument(0).unwrap_or_default())?),
        _ => {}
    }
    if let Some(host) = call.value("--host") {
        return Ok((Value::Null, remote::run(&Host::read(host)?, call, screen)?));
    }
    let place = Place::find()?;
    let runner = Runner {
        screen: screen.clone(),
        dry: call.has("--dry-run"),
        root: place.root.clone(),
        set: Vec::new(),
        unset: Vec::new(),
    };
    if call.word.name == "init" {
        let answer = if call.has("--adopt") {
            adopt::adopt(&place, &runner, call)?
        } else {
            config::init(&place, &runner, call)?
        };
        return Ok((answer, 0));
    }
    let particulars = Particulars::read(&place.particulars())?;
    if !particulars.get("HOST").is_empty() {
        let host = Host::read(particulars.get("HOST"))?;
        return Ok((Value::Null, remote::run(&host, call, screen)?));
    }
    match call.word.name {
        "config show" => return Ok((config::show(&place, &runner, call)?, 0)),
        "config tighten" => {
            let _lock = place.lock("config tighten")?;
            return Ok((config::tighten(&place, &runner, call)?, 0));
        }
        "config set" => {
            let _lock = place.lock("config set")?;
            return Ok((config::set(&place, &runner, call)?, 0));
        }
        _ => {}
    }
    let kind = engine::choose(call.value("--engine"), &particulars, |program| {
        runner.has(program)
    })?;
    if kind != Kind::Docker && particulars.get("IMAGE_SOURCE") == "ghcr" {
        return Err(crate::failure::usage("IMAGE_SOURCE=ghcr needs Docker"));
    }
    if kind == Kind::Systemd {
        return with_systemd(
            &Systemd {
                runner,
                place,
                particulars,
            },
            call,
        );
    }
    with_compose(&Compose::new(runner, kind, place, particulars)?, call)
}

/// The commands that are the same for every engine.
fn every_day(
    engine: &dyn Engine,
    place: &Place,
    project: &str,
    compose: Option<&Compose>,
    call: &Call,
) -> Result<(Value, i32)> {
    let screen = &engine.runner().screen;
    let answer = match call.word.name {
        "status" => return doctor::status(engine, place, project, compose),
        "logs" => {
            let tail = call.value("--tail").unwrap_or("100");
            if tail.parse::<u32>().is_err() {
                return Err(usage("--tail must be a number"));
            }
            engine.logs(call.argument(0), call.has("--follow"), tail)?;
            Value::Null
        }
        verb @ ("start" | "stop" | "restart") => {
            let _lock = place.lock(verb)?;
            let services = &call.arguments;
            if !services.is_empty() {
                let known = engine.services()?;
                if let Some(wrong) = services
                    .iter()
                    .find(|name| !known.iter().any(|one| one.name == **name))
                {
                    return Err(
                        usage(format!("there is no service {wrong}")).next("See: universus status")
                    );
                }
            }
            if verb != "stop" && place.memory()["under_way"]["step"] == "start" {
                return Err(failed(
                    "the last deploy did not come to its end, so the site stays closed",
                )
                .next("universus deploy goes on, universus rollback goes back"));
            }
            match verb {
                "start" => engine.start(services)?,
                "stop" => {
                    if services.is_empty() {
                        screen.confirm("Stop the game for all players?")?;
                    }
                    engine.stop(services)?;
                }
                _ => engine.restart(services)?,
            }
            json!({ "ok": true, "dryRun": engine.runner().dry })
        }
        "staff open" => people::open(engine, call)?,
        _ => people::run(engine, call)?,
    };
    Ok((answer, 0))
}

fn with_systemd(engine: &Systemd, call: &Call) -> Result<(Value, i32)> {
    let project = engine.particulars.get("PROJECT");
    let answer = match call.word.name {
        "rollback"
            if call.has("--with-database")
                || call.value("--version").is_some()
                || call.value("--identity").is_some() =>
        {
            return Err(usage(
                    "without containers, rollback only puts the programs of the version before back and takes no options",
                )
                .next("Run: universus rollback"));
        }
        "deploy" | "update" | "rollback" | "uninstall" | "keys renew" => {
            let _lock = engine.place.lock(call.word.name)?;
            match call.word.name {
                "deploy" => engine.deploy(call.has("--renew-tokens"))?,
                "rollback" => engine.rollback()?,
                "uninstall" => engine.uninstall(call.value("--project"))?,
                "keys renew" => engine.deploy(true)?,
                _ => {
                    return Err(
                        failed("without containers nobody builds the programs for you").next(
                            "Get the new version with git, build it, then run: universus deploy",
                        ),
                    )
                }
            }
        }
        "check" | "config check" => {
            engine.check_machine()?;
            engine.runner.screen.step("The settings are in order");
            json!({ "ok": true })
        }
        "doctor" => return doctor::doctor_systemd(engine),
        name if name.starts_with("backup ") => {
            return Err(
                failed("without containers PostgreSQL is yours, and so are its backups")
                    .next("docs/server-admin/command.md says which tools to use"),
            )
        }
        "compose" | "with" => {
            return Err(usage(format!("{} needs Docker or Podman", call.word.name)))
        }
        _ => return every_day(engine, &engine.place, project, None, call),
    };
    Ok((answer, 0))
}

fn with_compose(compose: &Compose, call: &Call) -> Result<(Value, i32)> {
    let name = call.word.name;
    let place = &compose.place;
    let deploy = Deploy { compose };
    let answer = match name {
        "deploy" => {
            let _lock = place.lock(name)?;
            deploy.deploy(&Options {
                renew_tokens: call.has("--renew-tokens"),
                leave_queue: call.has("--leave-queue-behind"),
                from: std::env::var(UPDATE_FROM)
                    .ok()
                    .filter(|from| !from.is_empty()),
                by_update: std::env::var(UPDATE_FROM).is_ok_and(|from| !from.is_empty()),
                ask_reach: std::env::var(UPDATE_ASK).is_ok_and(|ask| ask == "yes"),
            })?
        }
        "update" => return update(compose, call),
        "rollback" => {
            let _lock = place.lock(name)?;
            deploy.rollback(
                call.value("--version"),
                call.has("--with-database"),
                call.value("--identity"),
            )?
        }
        "uninstall" => {
            let _lock = place.lock(name)?;
            deploy.uninstall(call.has("--keep-data"), call.value("--project"))?
        }
        "keys renew" => {
            let _lock = place.lock(name)?;
            deploy.renew_tokens()?;
            // Only the services whose settings changed start again.
            compose.start(&[])?;
            compose.compose_act(
                "giving the workers their new tokens",
                &[
                    "up",
                    "-d",
                    "--no-build",
                    "--no-deps",
                    "--force-recreate",
                    "--wait",
                    "--wait-timeout",
                    "300",
                    "rust-email-worker",
                    "rust-sms-api",
                ],
            )?;
            json!({ "ok": true, "dryRun": compose.runner.dry })
        }
        "check" | "config check" => {
            deploy.check_machine()?;
            if let Some(env) = EnvFile::read(&place.env())? {
                deploy.check_env(&env)?;
                compose.check_config()?;
            }
            compose.runner.screen.step("The settings are in order");
            json!({ "ok": true })
        }
        "doctor" => return doctor::doctor(compose),
        "backup restore" | "backup clean" => {
            let _lock = place.lock(name)?;
            return backup::run(compose, call);
        }
        _ if name.starts_with("backup ") => return backup::run(compose, call),
        "compose" => {
            let mut arguments = vec!["compose"];
            arguments.extend(call.arguments.iter().map(String::as_str));
            return pass_on(compose, compose.program(), &arguments);
        }
        "with" => {
            let arguments: Vec<&str> = call.arguments[1..].iter().map(String::as_str).collect();
            return pass_on(compose, &call.arguments[0], &arguments);
        }
        _ => return every_day(compose, place, compose.project(), Some(compose), call),
    };
    Ok((answer, 0))
}

fn pass_on(compose: &Compose, program: &str, arguments: &[&str]) -> Result<(Value, i32)> {
    if compose.runner.dry {
        compose.runner.show(program, arguments);
        return Ok((Value::Null, 0));
    }
    Ok((Value::Null, compose.runner.code_of(program, arguments)?))
}

/// Gets the new version and lets it deploy itself: only the new one knows what it needs.
fn update(compose: &Compose, call: &Call) -> Result<(Value, i32)> {
    let runner = &compose.runner;
    let screen = &runner.screen;
    let place = &compose.place;
    let git = Git::new(runner);
    let lock = place.lock("update")?;
    let memory = place.memory();
    if matches!(memory["under_way"]["step"].as_str(), Some("start" | "open")) {
        return Err(failed("the last run did not come to its end")
            .next("First run universus deploy to go on, or universus rollback to go back"));
    }
    if !place.env().exists() {
        return Err(
            Failure::new(Code::NotSetUp, "the game is not installed here yet")
                .next("Run: universus deploy"),
        );
    }
    git.must_be_clean()?;
    screen.step("Looking for a new version");
    let old = git
        .head()
        .ok_or_else(|| failed("git does not know which version this is"))?;
    let new = git.newer(call.value("--to"))?;
    // After a stopped build, or a git pull by hand, the checkout is ahead of what runs.
    let runs = memory["version"].as_str().unwrap_or(&old);
    let from = memory["under_way"]["from"]
        .as_str()
        .unwrap_or(runs)
        .to_string();
    if new == old && runs == new && memory["under_way"].is_null() {
        screen.step("This is the newest version already");
        return Ok((json!({ "ok": true, "version": new, "changed": false }), 0));
    }
    screen.say(format!("From:  {}", git.describe(&from)));
    screen.say(format!(
        "To:    {}  ({} changes)",
        git.describe(&new),
        git.count_between(&from, &new)
    ));
    if runner.dry {
        runner.show("git", &["merge", "--ff-only", &new]);
        screen.say("   would then let the new version do these steps:");
        let options = Options {
            leave_queue: call.has("--leave-queue-behind"),
            from: Some(from),
            by_update: true,
            ..Options::default()
        };
        return Ok((Deploy { compose }.deploy(&options)?, 0));
    }
    Deploy { compose }.check_machine()?;
    screen.confirm("The game is built while the old version runs; then the site is closed for some minutes. Go on?")?;
    place.remember(|memory| {
        memory["under_way"] = json!({ "command": "update", "step": "build", "from": from, "since": screen::now_unix() });
    })?;
    git.forward_to(&new).inspect_err(|_| {
        let _ = place.remember(|memory| memory["under_way"] = Value::Null);
    })?;
    drop(lock);
    let code = hand_over(place, call, &from)?;
    if code == 0 {
        return Ok((Value::Null, 0));
    }
    // The new program ended before it had a hand in anything.
    if code != Code::Busy as i32 && place.memory()["under_way"]["step"] == "build" {
        run::go_on();
        let _lock = place.lock("update")?;
        git.back_to(&from)?;
        place.remember(|memory| memory["under_way"] = Value::Null)?;
        screen.say("The checkout is back at the version that runs. Nothing else was changed.");
    }
    Ok((Value::Null, code))
}

/// Starts the new program with the keyboard and the screen of this one.
fn hand_over(place: &Place, call: &Call, from: &str) -> Result<i32> {
    // Somebody who names a program wants that one.
    let mut command = if std::env::var_os("UNIVERSUS_PROGRAM").is_some() {
        std::process::Command::new(failure::at(
            "finding this program",
            std::env::current_exe(),
        )?)
    } else if cfg!(windows) {
        let mut command = std::process::Command::new("powershell");
        command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
        command.arg(run::shown(&place.root.join("universus.ps1")));
        command
    } else {
        let mut command = std::process::Command::new("sh");
        command.arg(place.root.join("universus"));
        command
    };
    command.arg("deploy").arg("--yes");
    for (flag, value) in call.flags() {
        match flag {
            "--to" | "--yes" => {}
            _ if value.is_empty() => {
                command.arg(flag);
            }
            _ => {
                command.arg(format!("{flag}={value}"));
            }
        }
    }
    let status = command
        .env(UPDATE_FROM, from)
        .env(UPDATE_ASK, if call.has("--yes") { "" } else { "yes" })
        .env("UNIVERSUS_ROOT", &place.root)
        .stdin(Stdio::inherit())
        .status();
    let status = failure::at("starting the new program", status)?;
    Ok(status.code().unwrap_or(Code::Interrupted as i32))
}

#[cfg(test)]
mod documents {
    use super::*;
    use std::path::Path;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// The table of commands and docs/server-admin/command.md say the same.
    #[test]
    fn the_document_names_every_command_and_no_other() {
        let text = std::fs::read_to_string(root().join("docs/server-admin/command.md")).unwrap();
        for word in words::all() {
            assert!(
                text.contains(&format!("`{}", word.name)),
                "command.md does not name {}",
                word.name
            );
            for flag in word.flags {
                assert!(
                    text.contains(flag.name),
                    "command.md does not name {} {}",
                    word.name,
                    flag.name
                );
            }
        }
        for flag in words::EVERYWHERE {
            assert!(
                text.contains(flag.name),
                "command.md does not name {}",
                flag.name
            );
        }
        for (code, about) in failure::CODES {
            assert!(
                text.contains(&format!("| {code} | {about} |")),
                "command.md does not explain {code}"
            );
        }
    }

    /// Every `universus ...` in any document can be typed like that.
    #[test]
    fn every_command_in_the_documents_works() {
        let mut files = vec![
            root().join("readme.md"),
            root().join("deploy/behind-proxy/README.md"),
        ];
        for entry in std::fs::read_dir(root().join("docs/server-admin")).unwrap() {
            files.push(entry.unwrap().path());
        }
        let mut count = 0;
        for file in files
            .iter()
            .filter(|file| file.extension().is_some_and(|end| end == "md"))
        {
            let text = std::fs::read_to_string(file).unwrap();
            for line in text.split(['`', '\n']) {
                let line = line
                    .trim()
                    .trim_start_matches("sudo ")
                    .trim_start_matches(".\\")
                    .trim_start_matches("./");
                let Some(command) = line.strip_prefix("universus ") else {
                    continue;
                };
                let command = command.split(" #").next().unwrap();
                let words: Vec<String> = command.split_whitespace().map(str::to_string).collect();
                if words.iter().any(|word| word == "..." || word == "COMMAND") {
                    continue;
                }
                assert!(
                    words::read(&words).is_ok(),
                    "{}: universus {command}: {:?}",
                    file.display(),
                    words::read(&words)
                );
                count += 1;
            }
        }
        // So that a change of the form does not make this test look at nothing.
        assert!(count > 10, "only {count} commands were found");
    }
}
