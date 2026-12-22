//! Starts one disposable PostgreSQL, runs a command whose tests use it, and
//! judges the result against `known-failures.txt`. The container ends with this
//! process, however it ends. Use it through `scripts/test/pg-harness.{sh,ps1}`.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, ExitCode};

use platform_testkit::{report, TestServer, CONTAINER_ENV};

const DEFAULT_COMMAND: &[&str] = &[
    "cargo",
    "test",
    "--locked",
    "-p",
    "platform-testkit",
    "-p",
    "platform-db",
    "-p",
    "app-api-gateway",
    "-p",
    "app-admin-api",
    "-p",
    "app-privacy-worker",
    "-p",
    "app-scheduler-worker",
    "-p",
    "app-sharding-worker",
];

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("pg-harness: {error}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<bool, String> {
    let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("known-failures.txt");
    let known = std::fs::read_to_string(&list)
        .map_err(|error| format!("read {}: {error}", list.display()))
        .and_then(|text| report::parse_known_failures(&text))?;

    let mut command_line = std::env::args().skip(1).collect::<Vec<_>>();
    if command_line.is_empty() {
        command_line = DEFAULT_COMMAND.iter().map(|arg| arg.to_string()).collect();
    }
    run_every_target(&mut command_line);
    let selection = report::Selection::from_command(&command_line);

    let server = TestServer::start_blocking()?;
    eprintln!("pg-harness: started {}", server.container_name());
    eprintln!("pg-harness: {}", command_line.join(" "));

    // One pipe for both streams keeps cargo's target names in order with the
    // test results that belong to them.
    let (reader, writer) = std::io::pipe().map_err(|error| error.to_string())?;
    let mut child = {
        let mut command = Command::new(&command_line[0]);
        command
            .args(&command_line[1..])
            .env(CONTAINER_ENV, server.container_name())
            .env("CARGO_TERM_COLOR", "never")
            .stdout(writer.try_clone().map_err(|error| error.to_string())?)
            .stderr(writer);
        // `command` holds our copies of the writer; it must go before reading.
        command
            .spawn()
            .map_err(|error| format!("cannot run {}: {error}", command_line[0]))?
    };
    let mut lines = Vec::new();
    let mut output = std::io::stdout().lock();
    for line in BufReader::new(reader).split(b'\n') {
        let line = line.map_err(|error| error.to_string())?;
        let line = String::from_utf8_lossy(&line)
            .trim_end_matches('\r')
            .to_string();
        writeln!(output, "{line}").map_err(|error| error.to_string())?;
        lines.push(line);
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    drop(server);

    let parsed = report::Report::parse(lines.iter().map(String::as_str));
    let verdict = report::judge(&parsed, &known, &selection, status.success());
    writeln!(output, "\n==== pg-harness ====").map_err(|error| error.to_string())?;
    for line in &verdict.lines {
        writeln!(output, "{line}").map_err(|error| error.to_string())?;
    }
    let summary = if verdict.ok { "OK" } else { "FAILED" };
    writeln!(output, "pg-harness: {summary}").map_err(|error| error.to_string())?;
    Ok(verdict.ok)
}

/// A listed failure must not stop `cargo test` before the remaining targets.
fn run_every_target(command: &mut Vec<String>) {
    let end = command
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(command.len());
    let program = Path::new(&command[0])
        .file_stem()
        .and_then(|name| name.to_str());
    if program == Some("cargo")
        && command[..end].iter().any(|arg| arg == "test")
        && !command[..end].iter().any(|arg| arg == "--no-fail-fast")
    {
        command.insert(end, "--no-fail-fast".to_string());
    }
}
