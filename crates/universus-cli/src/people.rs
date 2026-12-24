//! Staff, players and universes. The services do all of it, with their rules and
//! their audit log; here are only the words around it.

use serde_json::{json, Value};

use crate::engine::Engine;
use crate::failure::{failed, usage, Code, Failure, Result};
use crate::screen::utc;
use crate::words::Call;

const ADMIN: &str = "rust-admin-api";
const GATEWAY: &str = "rust-api-gateway";

/// What a refusal of a service means, and what to do.
fn refusal(code: &str) -> Failure {
    let (message, next) = match code {
        "not_found" => (
            "nobody has that name",
            "The player registers on the site first. Mind capital letters",
        ),
        "unknown_role" => ("there is no such role", "See: universus staff list --roles"),
        "role_not_held" => (
            "that person does not hold the role",
            "See: universus staff list",
        ),
        "last_superadmin" => (
            "this is the last superadmin, who cannot be removed",
            "Make another one first: universus staff first NAME",
        ),
        "account_has_no_address" => (
            "the account has no e-mail address",
            "The player enters one in the settings of the account",
        ),
        "name_taken" | "universe_name_taken" => ("a universe has that name", "Choose another name"),
        "shard_unknown" => (
            "there is no database server of that name",
            "See SHARD_DATABASES in .env",
        ),
        "shard_draining" => (
            "that database server takes no new universes",
            "Choose another one with --server",
        ),
        "universe_id" => (
            "the number of the universe is wrong",
            "See: universus universe list",
        ),
        "busy" => ("the database is busy", "Try again in a moment"),
        "database_unavailable" => ("the database does not answer", "Run: universus status"),
        _ => {
            return failed(format!("the service refused: {code}"))
                .next("The log may say more: universus logs rust-admin-api")
        }
    };
    failed(message).next(next)
}

/// Asks a service and reads its line of JSON. `changes`: not with `--dry-run`.
pub fn ask(engine: &dyn Engine, service: &str, words: &[&str], changes: bool) -> Result<Value> {
    let mut words = words.to_vec();
    words.push("--json");
    let runner = engine.runner();
    if changes && runner.dry {
        runner
            .screen
            .say(format!("   would ask {service}: {}", words.join(" ")));
        return Ok(json!({ "dryRun": true }));
    }
    let output = engine.ask(service, &words)?;
    let answer = output
        .text
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .filter(Value::is_object);
    match answer {
        Some(answer) if output.worked => Ok(answer),
        Some(answer) if answer["error"].is_string() => {
            Err(refusal(answer["error"].as_str().unwrap_or_default()))
        }
        _ => {
            let runs = engine.services().is_ok_and(|all| {
                all.iter()
                    .any(|one| one.name == service && one.state == "running")
            });
            Err(if runs {
                failed(format!(
                    "{service} did not answer as expected:\n{}",
                    output.why()
                ))
                .next("An older version does not know this command yet: universus update")
            } else {
                Failure::new(Code::NotSetUp, format!("{service} does not run"))
                    .next("Run: universus start, or universus status")
            })
        }
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::Null => "-".to_string(),
        Value::String(text) => text.clone(),
        Value::Bool(yes) => if *yes { "yes" } else { "no" }.to_string(),
        other => other.to_string(),
    }
}

fn rows(list: &Value, names: &[&str]) -> Vec<Vec<String>> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|row| names.iter().map(|name| text(&row[*name])).collect())
        .collect()
}

/// A code works once, but whoever reads it first has it.
fn may_show_code(engine: &dyn Engine, call: &Call) -> Result<()> {
    if engine.runner().screen.json && !call.has("--show-code") {
        return Err(
            usage("the answer would hold a secret code, which then may end up in a log")
                .next("Add --show-code if you want that, or leave --json out"),
        );
    }
    Ok(())
}

fn show_code(engine: &dyn Engine, answer: &Value) {
    let screen = &engine.runner().screen;
    if let Some(code) = answer["code"].as_str() {
        screen.say(format!(
            "Code for {}, for one hour and one use:",
            text(&answer["username"])
        ));
        if !screen.json {
            screen.say(format!("\n    {code}\n"));
        }
        screen.say("It is secret, and it is not shown again. The admin site asks for it after the sign-in.");
        screen.say("Next: universus staff open");
    }
}

pub fn run(engine: &dyn Engine, call: &Call) -> Result<Value> {
    let screen = &engine.runner().screen;
    let name = call.argument(0).unwrap_or_default();
    let admin = |words: &[&str], changes: bool| ask(engine, ADMIN, words, changes);
    // What happened. With `--dry-run` nothing did.
    let tell = |text: String| {
        if !engine.runner().dry {
            screen.say(text);
        }
    };
    Ok(match call.word.name {
        "staff first" => {
            may_show_code(engine, call)?;
            let answer = admin(&["staff", "superadmin", name], true)?;
            show_code(engine, &answer);
            answer
        }
        "staff code" => {
            may_show_code(engine, call)?;
            let answer = admin(&["staff", "code", name], true)?;
            show_code(engine, &answer);
            answer
        }
        "staff reset-2fa" => {
            may_show_code(engine, call)?;
            screen.confirm(&format!(
                "Remove the second factor of {name} and end all sessions?"
            ))?;
            let answer = admin(&["staff", "reset-second-factor", name], true)?;
            show_code(engine, &answer);
            answer
        }
        "staff list" if call.has("--roles") => {
            let answer = admin(&["staff", "roles"], false)?;
            screen.table(
                &["ROLE", "HOLDERS", "ABOUT"],
                &rows(&answer["roles"], &["name", "holders", "description"]),
            );
            answer
        }
        "staff list" => {
            let answer = admin(&["staff", "list"], false)?;
            let table: Vec<Vec<String>> = answer["staff"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| {
                    vec![
                        text(&row["username"]),
                        text(&row["role"]),
                        row["universe"]
                            .as_i64()
                            .map_or("all".into(), |id| id.to_string()),
                        text(&row["secondFactorApproved"]),
                        match (row["expired"].as_bool(), row["expiresAtUnix"].as_i64()) {
                            (Some(true), _) => "expired".into(),
                            (_, Some(end)) => utc(end),
                            _ => "never".into(),
                        },
                    ]
                })
                .collect();
            if table.is_empty() {
                screen.say("There is no staff yet. Next: universus staff first NAME");
            } else {
                screen.table(
                    &["NAME", "ROLE", "UNIVERSE", "SECOND FACTOR", "ENDS"],
                    &table,
                );
            }
            answer
        }
        "staff add" => {
            may_show_code(engine, call)?;
            let role = call.argument(1).unwrap_or_default();
            let mut words = vec!["staff", "grant", name, role];
            words.extend(call.value("--universe"));
            let mut answer = admin(&words, true)?;
            let code = admin(&["staff", "code", name], true)?;
            tell(format!("{name} is now {role}."));
            show_code(engine, &code);
            answer["code"] = code["code"].clone();
            answer["validSeconds"] = code["validSeconds"].clone();
            answer
        }
        "staff role" => {
            let (old, new) = (
                call.argument(1).unwrap_or_default(),
                call.argument(2).unwrap_or_default(),
            );
            let staff = admin(&["staff", "list"], false)?;
            let held: Vec<&Value> = staff["staff"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| {
                    row["role"] == old
                        && row["username"]
                            .as_str()
                            .is_some_and(|known| known.eq_ignore_ascii_case(name))
                })
                .collect();
            if held.is_empty() {
                return Err(refusal("role_not_held"));
            }
            // First the new one, so that a refusal leaves everything as it is.
            for row in held {
                let universe = row["universe"].as_i64().map(|id| id.to_string());
                let mut words = vec!["staff", "grant", name, new];
                words.extend(universe.as_deref());
                admin(&words, true)?;
            }
            admin(&["staff", "revoke", name, old], true).map_err(|failure| Failure {
                message: format!(
                    "{name} has the role {new} now, but still {old} as well: {}",
                    failure.message
                ),
                ..failure
            })?;
            tell(format!("{name} is now {new} instead of {old}."));
            json!({ "username": name, "role": new, "before": old })
        }
        "staff remove" => {
            let role = call.argument(1).unwrap_or_default();
            screen.confirm(&format!("Take the role {role} from {name}?"))?;
            let answer = admin(&["staff", "revoke", name, role], true)?;
            tell(format!("{name} is not {role} any more."));
            answer
        }
        "staff address" => {
            let answer = admin(&["staff", "address"], false)?;
            show_address(engine, &answer);
            answer
        }
        "staff rotate-address" => {
            screen.confirm("Replace the secret address and sign all staff out?")?;
            let answer = admin(&["staff", "rotate-address"], true)?;
            show_address(engine, &answer);
            answer
        }
        "staff allow-all-addresses" => {
            screen.confirm("Let staff sign in from every network again?")?;
            let answer = admin(&["staff", "allow-all-addresses"], true)?;
            tell("Staff may sign in from everywhere. Set the list again on the admin site.".into());
            answer
        }
        "player show" => {
            let answer = admin(&["player", "show", name], true)?;
            for (field, title) in [
                ("username", "Name"),
                ("account", "Account"),
                ("universe", "Universe"),
                ("email", "E-mail"),
                ("emailVerified", "Confirmed"),
                ("banned", "Banned"),
                ("bot", "Bot"),
            ] {
                tell(format!("{title:<11} {}", text(&answer[field])));
            }
            if let Some(since) = answer["registeredAtUnix"].as_i64() {
                screen.say(format!("Registered  {}", utc(since)));
            }
            let roles: Vec<String> = answer["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .map(text)
                .collect();
            if !roles.is_empty() {
                screen.say(format!("Roles       {}", roles.join(", ")));
            }
            answer
        }
        "player verify-email" => {
            let answer = admin(&["player", "verify-email", name], true)?;
            tell(if answer["changed"] == false {
                format!("The address of {name} was confirmed already.")
            } else {
                format!("The address of {name} counts as confirmed.")
            });
            answer
        }
        "player unlock" => {
            let answer = ask(engine, GATEWAY, &["player", "unlock", name], true)?;
            tell(format!("{name} can try to sign in again."));
            answer
        }
        "universe list" => {
            let answer = admin(&["universe", "list"], false)?;
            screen.table(
                &["ID", "NAME", "STATE", "SPEED", "OPEN", "PLAYERS", "SERVER"],
                &rows(
                    &answer["universes"],
                    &[
                        "id",
                        "name",
                        "state",
                        "speed",
                        "registrationOpen",
                        "players",
                        "server",
                    ],
                ),
            );
            answer
        }
        "universe create" => {
            let speed = call.value("--speed").unwrap_or("1");
            let open = if call.has("--closed") {
                "closed"
            } else {
                "open"
            };
            let state = if call.has("--online") {
                "online"
            } else {
                "creating"
            };
            let mut words = vec!["universe", "create", name, speed, open, state];
            words.extend(call.value("--server"));
            let answer = admin(&words, true)?;
            if let Some(id) = answer["id"].as_i64() {
                screen.say(format!(
                    "Made universe {id}, {name}. It is {}.",
                    text(&answer["state"])
                ));
                if answer["inDirectory"] == false {
                    screen.say("NOTE: the directory does not know it yet. The sharding worker enters it within minutes.");
                }
            }
            answer
        }
        other => return Err(failed(format!("{other} is not a command for the services"))),
    })
}

fn show_address(engine: &dyn Engine, answer: &Value) {
    let screen = &engine.runner().screen;
    if let Some(path) = answer["path"].as_str() {
        if !screen.json {
            screen.say(format!("Address:  {path}"));
        }
        for (field, about) in [
            ("ownPort", "On its own port:"),
            ("sharedPort", "On the port of the players:"),
        ] {
            if let Some(link) = answer[field].as_str().filter(|_| !screen.json) {
                screen.say(format!("{about}  {link}"));
            }
        }
        screen.say("It is secret; only staff should know it. The way there: universus staff open");
    }
}

/// The way to the admin site, as seen from the machine where the game runs.
pub fn open(engine: &dyn Engine, call: &Call) -> Result<Value> {
    let screen = &engine.runner().screen;
    let answer = ask(engine, ADMIN, &["staff", "address"], false)?;
    let path = answer["path"].as_str().unwrap_or_default().to_string();
    let (address, port, on_machine) = engine.admin_door()?;
    let own = port_of(call)?;
    if on_machine {
        screen.say("On this machine:");
        if !screen.json {
            screen.say(format!("\n    http://localhost:{port}{path}\n"));
        }
        screen.say("From another computer, make a tunnel there first, and leave it open:");
    } else {
        screen.say("On your own computer, make a tunnel, and leave it open:");
    }
    screen.say(format!(
        "\n    ssh -N -L {own}:{address}:{port} YOU@THIS-SERVER\n"
    ));
    if !screen.json {
        screen.say(format!("Then open\n\n    http://localhost:{own}{path}\n"));
    }
    screen.say("The address is secret. `universus staff open --host YOU@THIS-SERVER:/DIR` does both at once.");
    Ok(json!({ "path": path, "address": address, "port": port, "onMachine": on_machine }))
}

/// The admin site is told that it is at port 4305, so another one is a rare wish.
pub fn port_of(call: &Call) -> Result<u16> {
    call.value("--port").map_or(Ok(4305), |port| {
        port.parse()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| usage("--port must be a number from 1 to 65535"))
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::engine::{Kind, Service};
    use crate::run::{Output, Runner};
    use crate::screen::Screen;
    use crate::words::read;
    use std::cell::RefCell;

    /// Answers with what the test says, and notes what was asked.
    struct Fake {
        runner: Runner,
        answers: RefCell<Vec<(bool, &'static str)>>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(dry: bool, answers: &[(bool, &'static str)]) -> Self {
            Self {
                runner: Runner {
                    screen: Screen::new(true, true, true),
                    dry,
                    root: ".".into(),
                    set: Vec::new(),
                    unset: Vec::new(),
                },
                answers: RefCell::new(answers.iter().rev().copied().collect()),
                asked: RefCell::default(),
            }
        }

        fn run(&self, line: &str) -> Result<Value> {
            let words: Vec<String> = line.split(' ').map(str::to_string).collect();
            run(self, &read(&words).unwrap())
        }
    }

    impl Engine for Fake {
        fn kind(&self) -> Kind {
            Kind::Docker
        }
        fn runner(&self) -> &Runner {
            &self.runner
        }
        fn services(&self) -> Result<Vec<Service>> {
            Ok(Vec::new())
        }
        fn logs(&self, _: Option<&str>, _: bool, _: &str) -> Result<()> {
            unreachable!()
        }
        fn start(&self, _: &[String]) -> Result<()> {
            unreachable!()
        }
        fn stop(&self, _: &[String]) -> Result<()> {
            unreachable!()
        }
        fn restart(&self, _: &[String]) -> Result<()> {
            unreachable!()
        }
        fn ask(&self, service: &str, arguments: &[&str]) -> Result<Output> {
            self.asked
                .borrow_mut()
                .push(format!("{service} {}", arguments.join(" ")));
            let (worked, text) = self
                .answers
                .borrow_mut()
                .pop()
                .expect("one question too many");
            Ok(Output {
                worked,
                text: format!("a line of the log\n{text}\n"),
                errors: String::new(),
            })
        }
        fn admin_door(&self) -> Result<(String, u16, bool)> {
            Ok(("192.0.2.9".into(), 3006, false))
        }
    }

    #[test]
    fn a_code_is_not_put_into_json_unasked() {
        let fake = Fake::new(false, &[]);
        for line in [
            "staff first Ann",
            "staff add Ann admin",
            "staff code Ann",
            "staff reset-2fa Ann",
        ] {
            assert_eq!(fake.run(line).unwrap_err().code, Code::Usage, "{line}");
        }
        assert!(
            fake.asked.borrow().is_empty(),
            "nothing was changed before the refusal"
        );
        let fake = Fake::new(false, &[(true, r#"{"username":"Ann","code":"AB-12"}"#)]);
        assert_eq!(
            fake.run("staff first Ann --show-code").unwrap()["code"],
            "AB-12"
        );
    }

    #[test]
    fn a_refusal_becomes_a_sentence() {
        let fake = Fake::new(
            false,
            &[
                (false, r#"{"error":"last_superadmin"}"#),
                (false, "Unable to start"),
            ],
        );
        let failure = fake.run("staff remove Ann superadmin").unwrap_err();
        assert!(failure.message.contains("last superadmin") && failure.next.is_some());
        assert_eq!(fake.run("staff list").unwrap_err().code, Code::NotSetUp);
    }

    #[test]
    fn a_role_is_exchanged_where_it_is_held() {
        let list = r#"{"staff":[{"username":"Ann","role":"moderator","universe":3},{"username":"Ben","role":"moderator","universe":null}]}"#;
        let fake = Fake::new(false, &[(true, list), (true, "{}"), (true, "{}")]);
        fake.run("staff role ann moderator admin").unwrap();
        assert_eq!(
            *fake.asked.borrow(),
            [
                "rust-admin-api staff list --json",
                "rust-admin-api staff grant ann admin 3 --json",
                "rust-admin-api staff revoke ann moderator --json",
            ]
        );
        let fake = Fake::new(false, &[(true, list)]);
        assert!(fake.run("staff role Ann admin owner").is_err());
        assert_eq!(fake.asked.borrow().len(), 1);
    }

    #[test]
    fn a_dry_run_asks_for_no_change() {
        let fake = Fake::new(true, &[]);
        for line in [
            "staff first Ann --show-code",
            "staff remove Ann admin",
            "player unlock Ann",
            "universe create X",
        ] {
            fake.run(line).unwrap();
        }
        assert!(fake.asked.borrow().is_empty());
    }
}
