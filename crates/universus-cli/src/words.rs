//! The one table of commands. Reading the arguments, the help, the completion and
//! the check of the documents all use it; a new command needs an entry here and an
//! arm in `main.rs`.

use std::collections::BTreeMap;

use crate::failure::{usage, Result, CODES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flag {
    pub name: &'static str,
    /// What the value is called, if it has one.
    pub value: Option<&'static str>,
    pub about: &'static str,
}

const fn on(name: &'static str, about: &'static str) -> Flag {
    Flag {
        name,
        value: None,
        about,
    }
}

const fn with(name: &'static str, value: &'static str, about: &'static str) -> Flag {
    Flag {
        name,
        value: Some(value),
        about,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word {
    /// "staff first".
    pub name: &'static str,
    /// "NAME", "[SERVICE]", "SERVICE...": brackets for what may be left out.
    pub arguments: &'static str,
    pub about: &'static str,
    pub more: &'static str,
    pub flags: &'static [Flag],
    pub example: &'static str,
    /// Everything after the word belongs to another program.
    pub passes_on: bool,
}

const fn word(
    name: &'static str,
    arguments: &'static str,
    about: &'static str,
    more: &'static str,
    flags: &'static [Flag],
    example: &'static str,
) -> Word {
    Word {
        name,
        arguments,
        about,
        more,
        flags,
        example,
        passes_on: false,
    }
}

pub const EVERYWHERE: &[Flag] = &[
    on("--json", "answer in JSON, for scripts"),
    on("--yes", "ask nothing"),
    on("--dry-run", "show every step and change nothing"),
    with(
        "--engine",
        "NAME",
        "docker, podman or systemd instead of the one found",
    ),
    with(
        "--host",
        "USER@SERVER:/DIR",
        "run the command on that machine through ssh",
    ),
    on("--no-color", "no colours"),
    on("--help", "help on a command"),
];

const IDENTITY: Flag = with("--identity", "FILE", "the private key of the backups");
const LEAVE_QUEUE: Flag = on(
    "--leave-queue-behind",
    "go on although usage events wait in the old broker; they are not stored then",
);

/// Groups of the help, in its order.
pub const GROUPS: &[(&str, &[Word])] = &[
    (
        "Install and update",
        &[
            word(
                "init",
                "",
                "Ask for the particulars of this installation",
                "Writes .deploy.local/deploy.env, which git ignores. Every question has an option, for scripts. With --adopt it reads them from a game that you started with docker compose, shows them, and changes nothing that runs.",
                &[
                    on("--adopt", "take over the game that runs from this checkout"),
                    with("--project", "NAME", "name of the installation, such as game-test"),
                    with("--site", "KIND", "proxy: a reverse proxy in a container; ports: a proxy on this machine; local: a trial on this machine"),
                    with("--site-url", "URL", "address for the players, such as https://play.example.com"),
                    with("--proxy-network", "NAME", "network that the proxy shares with its apps"),
                    with("--proxy-container", "NAME", "container of the proxy"),
                    with("--alias", "NAME", "name of the site on that network"),
                    with("--web-port", "PORT", "port on this machine, for ports and local"),
                    with("--image-source", "SOURCE", "build (default) or ghcr for prebuilt Docker images of this commit"),
                    with("--build-jobs", "N", "processors for the compiler"),
                    with("--programs", "DIR", "with --engine systemd: where the built programs are"),
                ],
                "init --site local --project try-it",
            ),
            word(
                "deploy",
                "",
                "Install, or start the version that is checked out",
                "Builds or pulls images while the old version runs. Then the site closes, the database is stored and changed, and the site opens when everything is healthy. If another version than before does not become healthy, it goes back by itself, and the exit code is 8.",
                &[
                    on("--renew-tokens", "also make new tokens for the workers"),
                    LEAVE_QUEUE,
                ],
                "deploy",
            ),
            word(
                "update",
                "",
                "Get the new version and deploy it; go back if that fails",
                "Stops before anything is touched if files of the checkout were changed. If the new version does not become healthy, code, images and database go back, and the exit code is 8. Nobody plays meanwhile, so nothing is lost.",
                &[with("--to", "VERSION", "a tag or commit instead of the newest"), LEAVE_QUEUE],
                "update --dry-run",
            ),
            word(
                "rollback",
                "",
                "Go back to the version before the last update",
                "If the update changed the database and people played since, the database stays as it is unless you say --with-database: what they did since the update is lost then.",
                &[
                    on("--with-database", "also put back the database from before the update"),
                    with("--version", "COMMIT", "the version before, if the program does not know it"),
                    IDENTITY,
                ],
                "rollback --dry-run",
            ),
            word(
                "uninstall",
                "",
                "Delete the game with all players and backups",
                "Says exactly what goes, and asks for the name of the installation.",
                &[
                    on("--keep-data", "keep the volumes with players and backups"),
                    with("--project", "NAME", "the name, together with --yes"),
                ],
                "uninstall --dry-run",
            ),
        ],
    ),
    (
        "Every day",
        &[
            word("status", "", "Show the version and the state of every service", "", &[], "status"),
            word(
                "logs",
                "[SERVICE]",
                "Show what the services write",
                "",
                &[
                    on("--follow", "go on until Ctrl+C"),
                    with("--tail", "N", "how many lines, 100 without it"),
                ],
                "logs rust-api-gateway --follow",
            ),
            word("start", "[SERVICE...]", "Start the game, or some services", "", &[], "start"),
            word("stop", "[SERVICE...]", "Stop the game, or some services; data stays", "", &[], "stop"),
            word("restart", "[SERVICE...]", "Restart the game, or some services", "", &[], "restart rust-scheduler-worker"),
            word("check", "", "Check the settings only", "", &[], "check"),
            word(
                "doctor",
                "",
                "Find usual faults, each with its cure",
                "Looks at the engine, disk, memory, clock, ports, DNS, proxy, site, files, services and backups. Changes nothing.",
                &[],
                "doctor",
            ),
        ],
    ),
    (
        "Staff and players",
        &[
            word(
                "staff first",
                "NAME",
                "Make a player the first superadmin",
                "The player has to be registered. Prints a code that works once, for one hour, and is asked for at the first sign-in on the admin site.",
                &[on("--show-code", "with --json: put the code into the answer")],
                "staff first NAME",
            ),
            word(
                "staff open",
                "",
                "Open the way to the admin site and print its link",
                "With --host, or HOST in deploy.env, the tunnel runs until Ctrl+C. On the server itself it prints the command for your own computer.",
                &[with("--port", "PORT", "port on this computer, 4305 without it")],
                "staff open --host admin@server:/srv/universus",
            ),
            word("staff list", "", "Show who holds which role", "", &[on("--roles", "show the roles instead")], "staff list"),
            word(
                "staff add",
                "NAME ROLE",
                "Give somebody a role",
                "Prints the code that approves the second factor. `staff list --roles` shows the roles.",
                &[
                    with("--universe", "ID", "only in this universe"),
                    on("--show-code", "with --json: put the code into the answer"),
                ],
                "staff add NAME moderator",
            ),
            word("staff role", "NAME OLD NEW", "Exchange a role for another", "", &[], "staff role NAME moderator admin"),
            word("staff remove", "NAME ROLE", "Take a role away", "", &[], "staff remove NAME moderator"),
            word("staff code", "NAME", "Print a new code", "", &[on("--show-code", "with --json: put the code into the answer")], "staff code NAME"),
            word(
                "staff reset-2fa",
                "NAME",
                "Remove a lost second factor",
                "Ends all sessions of that person and prints a code for the next factor.",
                &[on("--show-code", "with --json: put the code into the answer")],
                "staff reset-2fa NAME",
            ),
            word("staff address", "", "Print the secret address of the admin site", "", &[], "staff address"),
            word("staff rotate-address", "", "Replace that address and sign all staff out", "", &[], "staff rotate-address"),
            word("staff allow-all-addresses", "", "Empty a list of networks that locks everybody out", "", &[], "staff allow-all-addresses"),
            word("player show", "NAME", "Show one player; this is on record", "", &[], "player show NAME"),
            word("player verify-email", "NAME", "Confirm the address of a player who gets no mail", "", &[], "player verify-email NAME"),
            word("player unlock", "NAME", "Let a player try to sign in again at once", "", &[], "player unlock NAME"),
            word("universe list", "", "Show the universes", "", &[], "universe list"),
            word(
                "universe create",
                "NAME",
                "Make a universe",
                "It takes players once it is online; without --online do that on the admin site.",
                &[
                    with("--speed", "N", "speed of the game, 1 without it"),
                    on("--closed", "nobody can register there yet"),
                    on("--online", "open it at once"),
                    with("--server", "ID", "on this database server"),
                ],
                "universe create Andromeda --speed 2",
            ),
        ],
    ),
    (
        "Backups, keys and settings",
        &[
            word("backup now", "", "Make a whole backup now", "", &[], "backup now"),
            word("backup list", "", "Show the backups", "", &[], "backup list"),
            word("backup check", "", "Say whether the backups are in order", "", &[], "backup check"),
            word(
                "backup restore",
                "",
                "Put a backup in the place of the database",
                "Stops the game, restores, settles payments, mail and erased accounts since then, and starts the game. The state before is kept until `backup clean`.",
                &[
                    IDENTITY,
                    with("--to", "TIME", "in UTC like 2026-12-22T18:30:00Z; newest without it"),
                    with("--only", "SERVER,...", "only these database servers"),
                    on("--continue", "go on with a restore that stopped to be solved by you"),
                ],
                "backup restore --identity backup-key.txt",
            ),
            word("backup clean", "", "Delete the old databases that a restore kept", "", &[with("--only", "SERVER,...", "only these database servers")], "backup clean"),
            word("keys renew", "", "Make new tokens for the workers; they end after 90 days", "", &[], "keys renew"),
            word("config show", "[NAME]", "Show the settings, never a secret", "", &[], "config show PUBLIC_SITE_URL"),
            word(
                "config set",
                "NAME",
                "Change a setting",
                "Asks for the value without showing it. Secrets are never given as an argument, because others could read them there.",
                &[with("--from-file", "FILE", "read the value from a file; - is the input")],
                "config set EMAIL_SMTP_PASSWORD",
            ),
            word(
                "config tighten",
                "",
                "Let only this machine reach the ports of a game that was taken over",
                "The site and the admin site stay as they are, because a proxy on another machine or in a container may use them. The next deploy applies it and asks once more.",
                &[on("--sites-too", "also the site and the admin site")],
                "config tighten --dry-run",
            ),
            word("config check", "", "Check the settings", "", &[], "config check"),
        ],
    ),
    (
        "Other",
        &[
            word("completion", "SHELL", "Print the completion for bash, zsh, fish or powershell", "", &[], "completion bash"),
            word("help", "[COMMAND...]", "Show help", "", &[], "help staff first"),
            word("version", "", "Show the version of this program", "", &[], "version"),
            Word {
                name: "compose",
                arguments: "ARGUMENTS...",
                about: "Run docker compose for this installation",
                more: "For experts. Everything after the word goes to Compose.",
                flags: &[],
                example: "compose ps",
                passes_on: true,
            },
            Word {
                name: "with",
                arguments: "COMMAND...",
                about: "Run a command that calls docker compose itself",
                more: "It gets the settings of this installation.",
                flags: &[],
                example: "with sh scripts/backup/recover.sh settle",
                passes_on: true,
            },
        ],
    ),
];

pub fn all() -> impl Iterator<Item = &'static Word> {
    GROUPS.iter().flat_map(|(_, words)| words.iter())
}

fn find(name: &str) -> Option<&'static Word> {
    all().find(|word| word.name == name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub word: &'static Word,
    pub arguments: Vec<String>,
    flags: BTreeMap<&'static str, String>,
}

impl Call {
    pub fn has(&self, flag: &str) -> bool {
        self.flags.contains_key(flag)
    }

    pub fn value(&self, flag: &str) -> Option<&str> {
        self.flags.get(flag).map(String::as_str)
    }

    pub fn argument(&self, index: usize) -> Option<&str> {
        self.arguments.get(index).map(String::as_str)
    }

    pub fn flags(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.flags
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
    }
}

/// How many arguments a word takes: at least, and at most.
fn counts(arguments: &str) -> (usize, usize) {
    let mut least = 0;
    let mut most = 0;
    for argument in arguments.split_whitespace() {
        if argument.contains("...") {
            most = usize::MAX;
        } else {
            most += 1;
        }
        if !argument.starts_with('[') {
            least += 1;
        }
    }
    (least, most)
}

/// The nearest known name, for a slip of the finger.
fn nearest<'a>(wrong: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    known
        .map(|name| (distance(wrong, name), name))
        .filter(|(steps, name)| *steps <= 1 + name.len() / 5)
        .min()
        .map(|(_, name)| name)
}

fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.bytes().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, right) in b.bytes().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (corner + usize::from(left != right))
                .min(above + 1)
                .min(row[j] + 1);
            corner = above;
        }
    }
    row[b.len()]
}

/// Reads the arguments. Options may stand anywhere, except behind `compose` and
/// `with`, whose arguments are not ours.
pub fn read(arguments: &[String]) -> Result<Call> {
    let mut plain: Vec<String> = Vec::new();
    let mut given: Vec<(String, Option<String>)> = Vec::new();
    let mut rest = arguments.iter();
    let mut word = None;
    while let Some(argument) = rest.next() {
        if argument.starts_with("--") && argument.len() > 2 {
            let (name, value) = match argument.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (argument.as_str(), None),
            };
            let takes_value = EVERYWHERE
                .iter()
                .chain(all().flat_map(|word| word.flags))
                .find(|flag| flag.name == name)
                .is_some_and(|flag| flag.value.is_some());
            let value = match value {
                None if takes_value => Some(
                    rest.next()
                        .ok_or_else(|| usage(format!("{name} needs a value")))?
                        .clone(),
                ),
                value => value,
            };
            given.push((name.to_string(), value));
        } else if argument == "-h" {
            given.push(("--help".to_string(), None));
        } else {
            plain.push(argument.clone());
            if word.is_none() {
                word = find(&plain.join(" "));
                if word.is_some_and(|word| word.passes_on) {
                    plain.extend(rest.by_ref().cloned());
                    break;
                }
            }
        }
    }
    let help = given.iter().any(|(name, _)| name == "--help");
    let Some(word) = word else {
        if plain.is_empty() || help {
            return Ok(Call {
                word: find("help").expect("help is in the table"),
                arguments: plain,
                flags: BTreeMap::new(),
            });
        }
        return Err(unknown(&plain));
    };
    let length = word.name.split(' ').count();
    let mut call = Call {
        word,
        arguments: plain.split_off(length),
        flags: BTreeMap::new(),
    };
    if help && word.name != "help" {
        call.arguments = word.name.split(' ').map(str::to_string).collect();
        call.word = find("help").expect("help is in the table");
        return Ok(call);
    }
    for (name, value) in given {
        let known = || word.flags.iter().chain(EVERYWHERE);
        let Some(flag) = known().find(|flag| flag.name == name) else {
            let failure = usage(format!("{} has no option {name}", word.name));
            return Err(match nearest(&name, known().map(|flag| flag.name)) {
                Some(near) => failure.next(format!("Did you mean {near}?")),
                None => failure.next(format!("See: universus help {}", word.name)),
            });
        };
        if flag.value.is_none() && value.is_some() {
            return Err(usage(format!("{name} takes no value")));
        }
        let value = value.unwrap_or_default();
        if flag.value.is_some() && value.is_empty() {
            return Err(usage(format!("{name} needs a value")));
        }
        if call.flags.insert(flag.name, value).is_some() {
            return Err(usage(format!("{name} is there twice")));
        }
    }
    let (least, most) = counts(word.arguments);
    if call.arguments.len() < least || call.arguments.len() > most {
        return Err(usage(format!(
            "{} takes {}",
            word.name,
            if word.arguments.is_empty() {
                "no arguments"
            } else {
                word.arguments
            }
        ))
        .next(format!("For example: universus {}", word.example)));
    }
    Ok(call)
}

fn unknown(plain: &[String]) -> crate::failure::Failure {
    let group: Vec<&str> = all()
        .filter(|word| word.name.split(' ').next() == Some(plain[0].as_str()))
        .map(|word| word.name)
        .collect();
    if !group.is_empty() {
        return usage(format!("{} needs one more word", plain[0]))
            .next(format!("One of: {}", group.join(", ")));
    }
    let typed = plain[..plain.len().min(2)].join(" ");
    let failure = usage(format!("there is no command {}", plain[0]));
    match nearest(&typed, all().map(|word| word.name))
        .or_else(|| nearest(&plain[0], all().map(|word| word.name)))
    {
        Some(near) => failure.next(format!("Did you mean: universus {near}?")),
        None => failure.next("See: universus help"),
    }
}

/// Breaks a text into lines of at most `width` characters.
fn wrapped(text: &str, width: usize, indent: &str) -> String {
    let mut out = String::new();
    let mut line = 0;
    for part in text.split_whitespace() {
        let length = part.chars().count();
        if line > 0 && line + 1 + length > width {
            out.push('\n');
            out.push_str(indent);
            line = 0;
        } else if line > 0 {
            out.push(' ');
            line += 1;
        }
        out.push_str(part);
        line += length;
    }
    out
}

fn columns(rows: &[(String, &str)], width: usize) -> String {
    let first = rows.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    let indent = " ".repeat(first + 4);
    let room = width.saturating_sub(indent.len()).max(24);
    rows.iter()
        .map(|(name, about)| format!("  {name:first$}  {}\n", wrapped(about, room, &indent)))
        .collect()
}

fn flag_rows(flags: &[Flag]) -> Vec<(String, &'static str)> {
    flags
        .iter()
        .map(|flag| match flag.value {
            Some(value) => (format!("{} {value}", flag.name), flag.about),
            None => (flag.name.to_string(), flag.about),
        })
        .collect()
}

/// `about`: the words after `help`, for example `["staff", "first"]` or `["staff"]`.
pub fn help(about: &[String], width: usize) -> Result<String> {
    let width = width.clamp(40, 100);
    let name = about.join(" ");
    if name.is_empty() {
        let mut out = String::from("universus: installs, updates and manages the game\n\n");
        out.push_str("  universus COMMAND [OPTIONS]\n");
        for (title, words) in GROUPS {
            let rows: Vec<_> = words
                .iter()
                .map(|word| {
                    let call = format!("{} {}", word.name, word.arguments);
                    (call.trim_end().to_string(), word.about)
                })
                .collect();
            out.push_str(&format!("\n{title}\n{}", columns(&rows, width)));
        }
        out.push_str(&format!(
            "\nWith every command\n{}",
            columns(&flag_rows(EVERYWHERE), width)
        ));
        out.push_str(
            "\nFor example\n  universus init\n  universus deploy\n  universus staff first NAME\n",
        );
        out.push_str("\nMore on one command: universus help COMMAND\n");
        return Ok(out);
    }
    if name == "exit-codes" {
        let rows: Vec<_> = CODES
            .iter()
            .map(|(code, about)| (code.to_string(), *about))
            .collect();
        return Ok(format!("Exit codes\n{}", columns(&rows, width)));
    }
    if let Some(word) = find(&name) {
        let mut out = format!("{}\n\n  universus {}", word.about, word.name);
        if !word.arguments.is_empty() {
            out.push_str(&format!(" {}", word.arguments));
        }
        if !word.flags.is_empty() {
            out.push_str(" [OPTIONS]");
        }
        out.push('\n');
        if !word.more.is_empty() {
            out.push_str(&format!("\n{}\n", wrapped(word.more, width, "")));
        }
        if !word.flags.is_empty() {
            out.push_str(&format!(
                "\nOptions\n{}",
                columns(&flag_rows(word.flags), width)
            ));
        }
        out.push_str(&format!("\nFor example\n  universus {}\n", word.example));
        return Ok(out);
    }
    let rows: Vec<_> = all()
        .filter(|word| word.name.split(' ').next() == Some(name.as_str()))
        .map(|word| {
            let call = format!("{} {}", word.name, word.arguments);
            (call.trim_end().to_string(), word.about)
        })
        .collect();
    if rows.is_empty() {
        return Err(unknown(about));
    }
    Ok(format!("universus {name} ...\n\n{}", columns(&rows, width)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::Code;

    fn call(line: &str) -> Result<Call> {
        read(
            &line
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn options_may_stand_anywhere() {
        for line in [
            "--json logs backup --tail 5",
            "logs --tail=5 --json backup",
            "logs backup --json --tail 5",
        ] {
            let call = call(line).unwrap();
            assert_eq!(call.word.name, "logs", "{line}");
            assert_eq!(call.arguments, ["backup"], "{line}");
            assert_eq!(call.value("--tail"), Some("5"), "{line}");
            assert!(call.has("--json"), "{line}");
        }
    }

    #[test]
    fn everything_after_compose_and_with_is_passed_on() {
        let call = call("--dry-run compose logs --tail 5 --json").unwrap();
        assert_eq!(call.arguments, ["logs", "--tail", "5", "--json"]);
        assert!(call.has("--dry-run") && !call.has("--json"));
    }

    #[test]
    fn wrong_use_is_refused_with_the_next_step() {
        for (line, says, next) in [
            ("depoly", "no command", "deploy"),
            ("staff", "one more word", "staff first"),
            ("staff frist Ann", "one more word", "staff first"),
            ("staff first", "takes NAME", "staff first NAME"),
            ("status now", "no arguments", "status"),
            ("logs --tial 5", "no option --tial", "--tail"),
            ("update --json --json", "twice", ""),
            ("logs --tail", "needs a value", ""),
            ("status --json=1", "takes no value", ""),
            ("deploy --tail 5", "no option --tail", "help deploy"),
        ] {
            let failure = call(line).unwrap_err();
            assert_eq!(failure.code, Code::Usage, "{line}");
            assert!(
                failure.message.contains(says),
                "{line}: {}",
                failure.message
            );
            assert!(failure.next.unwrap_or_default().contains(next), "{line}");
        }
    }

    #[test]
    fn no_arguments_and_help_everywhere_show_help() {
        for line in ["", "--help", "-h", "help"] {
            let call = call(line).unwrap();
            assert_eq!(
                (call.word.name, call.arguments.len()),
                ("help", 0),
                "{line}"
            );
        }
        let one = call("staff first --help").unwrap();
        assert_eq!(
            (one.word.name, one.arguments),
            ("help", vec!["staff".into(), "first".into()])
        );
        assert_eq!(call("staff --help").unwrap().arguments, ["staff"]);
    }

    #[test]
    fn every_command_has_help_that_fits_and_an_example_that_works() {
        let names: std::collections::BTreeSet<_> = all().map(|word| word.name).collect();
        assert_eq!(names.len(), all().count(), "a name is there twice");
        let everything = help(&[], 80).unwrap();
        for word in all() {
            assert!(everything.contains(word.name), "{}", word.name);
            let example: Vec<_> = word
                .example
                .split_whitespace()
                .map(str::to_string)
                .collect();
            assert_eq!(read(&example).unwrap().word.name, word.name);
            let about: Vec<_> = word.name.split(' ').map(str::to_string).collect();
            let text = help(&about, 80).unwrap();
            for flag in word.flags {
                assert!(text.contains(flag.name), "{} {}", word.name, flag.name);
            }
            for line in text.lines().chain(everything.lines()) {
                assert!(line.chars().count() <= 80, "{line}");
            }
        }
    }

    /// Nothing secret may be asked for as an argument, where others can read it.
    #[test]
    fn no_option_takes_a_secret() {
        for flag in all().flat_map(|word| word.flags).chain(EVERYWHERE) {
            if flag.value.is_some() {
                for secret in ["password", "token", "secret", "code"] {
                    assert!(!flag.name.contains(secret), "{}", flag.name);
                }
            }
        }
    }
}
