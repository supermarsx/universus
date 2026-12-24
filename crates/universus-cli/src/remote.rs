//! The same command on another machine, through the ssh that is there already.

use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::failure::{at, failed, usage, Code, Failure, Result};
use crate::people::port_of;
use crate::run::{is_stopped, quoted};
use crate::screen::Screen;
use crate::settings::Host;
use crate::words::Call;

/// What the shell over there runs. `secret`: a value follows on the input.
fn command_line(host: &Host, call: &Call, secret: bool) -> String {
    let mut words = vec!["./universus".to_string()];
    // Options first: everything behind `compose` belongs to Compose.
    for (flag, value) in call.flags() {
        match flag {
            "--host" => {}
            "--from-file" if secret => words.push("--from-file=-".to_string()),
            _ if value.is_empty() => words.push(flag.to_string()),
            _ => words.push(quoted(&format!("{flag}={value}"))),
        }
    }
    words.extend(call.word.name.split(' ').map(str::to_string));
    words.extend(call.arguments.iter().map(|argument| quoted(argument)));
    format!("cd {} && {}", quoted(&host.directory), words.join(" "))
}

fn start(arguments: &[&str]) -> Command {
    let mut command = Command::new("ssh");
    command.args(arguments);
    command
}

fn missing(error: &std::io::Error) -> Failure {
    Failure::new(Code::NoEngine, format!("ssh could not be started: {error}"))
        .next("Install OpenSSH")
}

/// Runs the command there. Returns its exit code.
pub fn run(host: &Host, call: &Call, screen: &Screen) -> Result<i32> {
    match call.word.name {
        "init" => {}
        "staff open" => return open(host, call, screen),
        "backup restore" | "rollback" if call.value("--identity").is_some() => {
            screen.say("NOTE: --identity names a file on that machine, not on this one");
        }
        _ => {}
    }
    let secret = match (call.word.name, call.value("--from-file")) {
        ("config set", Some(path)) => Some(read_input(path)?),
        ("config set", None) => {
            let name = call.argument(0).unwrap_or_default();
            Some(screen.read_secret(&format!("Value for {name} (not shown): "))?)
        }
        _ => None,
    };
    let line = match &secret {
        // Asked for here, so over there it is told where to read.
        Some(_) if !call.has("--from-file") => {
            command_line(host, call, false).replacen("./universus", "./universus --from-file=-", 1)
        }
        Some(_) => command_line(host, call, true),
        None => command_line(host, call, false),
    };
    let mut arguments = Vec::new();
    if secret.is_none()
        && !screen.json
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
    {
        arguments.push("-t");
    }
    arguments.extend([host.server.as_str(), &line]);
    let mut command = start(&arguments);
    if secret.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().map_err(|error| missing(&error))?;
    if let (Some(secret), Some(mut input)) = (secret, child.stdin.take()) {
        at("sending the value", input.write_all(secret.as_bytes()))?;
    }
    let status = at("waiting for ssh", child.wait())?;
    if status.code() == Some(255) {
        return Err(
            failed(format!("ssh to {} did not work, see above", host.server))
                .next("Try: ssh USER@SERVER"),
        );
    }
    Ok(status.code().unwrap_or(1))
}

pub fn read_input(path: &str) -> Result<String> {
    let mut text = String::new();
    if path == "-" {
        at(
            "reading the input",
            std::io::stdin().read_to_string(&mut text),
        )?;
    } else {
        text = at(
            format!("reading {path}"),
            std::fs::read_to_string(Path::new(path)),
        )?;
    }
    Ok(text.trim_end_matches(['\r', '\n']).to_string())
}

/// Asks over there for address and link, and keeps a tunnel open here.
fn open(host: &Host, call: &Call, screen: &Screen) -> Result<i32> {
    let port = port_of(call)?;
    if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
        return Err(usage(format!("port {port} of this computer is taken"))
            .next("Is a tunnel open already? Or choose --port"));
    }
    let line = format!(
        "cd {} && ./universus staff open --json",
        quoted(&host.directory)
    );
    let output = start(&[&host.server, &line])
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| missing(&error))?;
    let answer: Value = String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| json!({}));
    let (Some(path), Some(address), Some(there)) = (
        answer["path"].as_str(),
        answer["address"].as_str(),
        answer["port"].as_u64(),
    ) else {
        let why = answer["error"]
            .as_str()
            .unwrap_or("there was no answer, see above");
        return Err(failed(format!(
            "the machine did not say where the admin site is: {why}"
        ))
        .next("Run there: ./universus staff open"));
    };
    // The answer of another machine becomes an argument, so it must be an address.
    if address.parse::<std::net::IpAddr>().is_err() {
        return Err(failed("the machine named no address for the admin site"));
    }
    let forward = format!("127.0.0.1:{port}:{address}:{there}");
    let arguments = [
        "-N",
        "-o",
        "ExitOnForwardFailure=yes",
        "-L",
        &forward,
        &host.server,
    ];
    if call.has("--dry-run") {
        screen.say(format!(
            "   would run  ssh {}",
            arguments.map(quoted).join(" ")
        ));
        return Ok(0);
    }
    let link = format!("http://localhost:{port}{path}");
    screen.answer(&json!({ "ok": true, "link": link }));
    if !screen.json {
        screen.say(format!(
            "The admin site is here until you press Ctrl+C.\n\n    {link}\n"
        ));
        screen.say("The address is secret.");
    }
    let status = start(&arguments)
        .status()
        .map_err(|error| missing(&error))?;
    if is_stopped() || status.success() {
        screen.say("The way to the admin site is closed.");
        Ok(0)
    } else {
        Err(failed("the tunnel ended").next("Run the command again"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::read;

    fn line(command: &str, secret: bool) -> String {
        let words: Vec<String> = command.split('|').map(str::to_string).collect();
        let host = Host::read("admin@server:/srv/the game").unwrap();
        command_line(&host, &read(&words).unwrap(), secret)
    }

    #[test]
    fn the_command_arrives_as_it_was_typed() {
        assert_eq!(
            line(
                "logs|--host|admin@server:/srv/the game|backup|--tail|5",
                false
            ),
            "cd '/srv/the game' && ./universus --tail=5 logs backup"
        );
        assert_eq!(
            line("staff|first|a'; rm -rf /", false),
            r"cd '/srv/the game' && ./universus staff first 'a'\''; rm -rf /'"
        );
        assert_eq!(
            line("--dry-run|compose|logs|--tail|5", false),
            "cd '/srv/the game' && ./universus --dry-run compose logs --tail 5"
        );
    }

    #[test]
    fn a_secret_goes_over_the_input() {
        let sent = line(
            "config|set|EMAIL_SMTP_PASSWORD|--from-file|my-secret.txt",
            true,
        );
        assert!(
            sent.contains("--from-file=-") && !sent.contains("my-secret"),
            "{sent}"
        );
    }
}
