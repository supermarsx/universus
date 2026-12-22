//! Reads `cargo test` output and compares it with `known-failures.txt`.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFailure {
    pub package: String,
    pub gap: String,
    /// The failure must contain one of these.
    pub expected: Vec<String>,
}

/// Lines are `package | target::path::to::test | gap ids | expected error`,
/// where ` || ` separates alternative errors. Blank lines and lines starting
/// with `#` are ignored.
pub fn parse_known_failures(text: &str) -> Result<BTreeMap<String, KnownFailure>, String> {
    let mut known = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.splitn(4, '|').map(str::trim).collect::<Vec<_>>();
        let [package, test, gap, expected] = fields[..] else {
            return Err(format!(
                "line {}: expected `package | test | gap | expected error`",
                index + 1
            ));
        };
        let expected = expected
            .split("||")
            .map(|text| text.trim().to_string())
            .collect::<Vec<_>>();
        if [package, test, gap].contains(&"") || expected.iter().any(String::is_empty) {
            return Err(format!("line {}: empty field", index + 1));
        }
        let entry = KnownFailure {
            package: package.to_string(),
            gap: gap.to_string(),
            expected,
        };
        if known.insert(test.to_string(), entry).is_some() {
            return Err(format!("line {}: {test} is listed twice", index + 1));
        }
    }
    Ok(known)
}

/// The packages a cargo command selects. Anything not understood selects
/// everything, so that no listed failure escapes judgement by accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    AllExcept(BTreeSet<String>),
    Only(BTreeSet<String>),
}

impl Selection {
    pub fn from_command(command: &[String]) -> Self {
        let mut only = BTreeSet::new();
        let mut except = BTreeSet::new();
        let mut workspace = false;
        let mut arguments = command.iter().take_while(|argument| *argument != "--");
        while let Some(argument) = arguments.next() {
            if argument == "--workspace" || argument == "--all" {
                workspace = true;
                continue;
            }
            let (set, value) = if argument == "-p" || argument == "--package" {
                (&mut only, arguments.next().cloned())
            } else if argument == "--exclude" {
                (&mut except, arguments.next().cloned())
            } else if let Some(value) = argument.strip_prefix("--package=") {
                (&mut only, Some(value.to_string()))
            } else if let Some(value) = argument.strip_prefix("--exclude=") {
                (&mut except, Some(value.to_string()))
            } else if let Some(value) = argument
                .strip_prefix("-p")
                .filter(|_| !argument.starts_with("--"))
            {
                (&mut only, Some(value.trim_start_matches('=').to_string()))
            } else {
                continue;
            };
            let plain = |name: &String| {
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            };
            match value.filter(plain) {
                Some(name) => {
                    set.insert(name);
                }
                // A glob, path or package id.
                None => return Self::AllExcept(BTreeSet::new()),
            }
        }
        if workspace || only.is_empty() {
            Self::AllExcept(except)
        } else {
            Self::Only(only)
        }
    }

    pub fn contains(&self, package: &str) -> bool {
        match self {
            Self::AllExcept(packages) => !packages.contains(package),
            Self::Only(packages) => packages.contains(package),
        }
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub passed: BTreeSet<String>,
    pub failed: BTreeSet<String>,
    pub ignored: BTreeSet<String>,
    /// Output that cannot be trusted: crashed targets, unreadable counts.
    pub problems: Vec<String>,
    /// Captured output of failed tests.
    output: BTreeMap<String, String>,
    /// The test whose captured output is being read.
    capturing: Option<String>,
    /// Passed, failed, ignored. Two packages may have a test of the same name,
    /// so this can exceed the size of the sets.
    totals: [usize; 3],
    targets_failed: usize,
    cargo_failed_targets: usize,
    target: Option<String>,
    counts: [usize; 3],
}

impl Report {
    pub fn parse<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        let mut report = Self::default();
        for line in lines {
            report.line(line);
        }
        report.finish_target();
        report
    }

    fn line(&mut self, line: &str) {
        let trimmed = line.trim();
        if let Some(target) = running_target(trimmed) {
            self.finish_target();
            self.target = Some(target);
            self.counts = [0; 3];
        } else if let Some(name) = captured_test(line) {
            self.capturing = Some(self.id(name));
        } else if line == "failures:" || line == "successes:" {
            self.capturing = None;
        } else if let Some(id) = &self.capturing {
            let output = self.output.entry(id.clone()).or_default();
            output.push_str(line);
            output.push('\n');
        } else if let Some(rest) = line.strip_prefix("test result: ") {
            self.test_result(rest);
        } else if let Some(rest) = line.strip_prefix("test ") {
            self.test_line(rest);
        } else if let Some(count) = trimmed
            .strip_prefix("error: ")
            .and_then(|rest| {
                rest.strip_suffix(" targets failed:")
                    .or_else(|| rest.strip_suffix(" target failed:"))
            })
            .and_then(|count| count.parse().ok())
        {
            self.cargo_failed_targets = count;
        }
    }

    fn id(&self, test: &str) -> String {
        format!("{}::{test}", self.target.as_deref().unwrap_or("unknown"))
    }

    /// What made the test fail: its last panic or returned error. Earlier
    /// output is left out because it may mention other errors.
    fn failure(&self, id: &str) -> &str {
        let output = self.output.get(id).map_or("", String::as_str);
        let mut start = 0;
        let mut offset = 0;
        for line in output.split_inclusive('\n') {
            if line.starts_with("Error: ")
                || (line.starts_with("thread '") && line.contains("panicked at "))
            {
                start = offset;
            }
            offset += line.len();
        }
        &output[start..]
    }

    fn test_line(&mut self, rest: &str) {
        let Some((name, outcome)) = rest.rsplit_once(" ... ") else {
            return;
        };
        let name = name.split(" - should panic").next().unwrap_or(name);
        let id = self.id(name);
        let index = if outcome == "ok" {
            self.passed.insert(id);
            0
        } else if outcome.starts_with("FAILED") {
            self.failed.insert(id);
            1
        } else if outcome.starts_with("ignored") {
            self.ignored.insert(id);
            2
        } else {
            return;
        };
        self.counts[index] += 1;
        self.totals[index] += 1;
    }

    fn test_result(&mut self, rest: &str) {
        let target = self.target.take().unwrap_or_else(|| "unknown".to_string());
        let mut stated = [0; 3];
        for part in rest.split([';', '.']) {
            let mut words = part.split_whitespace();
            if let (Some(count), Some(kind)) = (words.next(), words.next()) {
                if let (Ok(count), Some(index)) = (
                    count.parse::<usize>(),
                    ["passed", "failed", "ignored"]
                        .iter()
                        .position(|name| *name == kind),
                ) {
                    stated[index] = count;
                }
            }
        }
        if stated != self.counts {
            self.problems.push(format!(
                "{target}: cargo counted {stated:?} passed/failed/ignored, \
                 {:?} could be read (do not use --nocapture or --quiet)",
                self.counts
            ));
        }
        if !rest.starts_with("ok") {
            self.targets_failed += 1;
        }
        self.counts = [0; 3];
    }

    fn finish_target(&mut self) {
        self.capturing = None;
        if let Some(target) = self.target.take() {
            self.problems
                .push(format!("{target}: ended without a test result"));
        }
    }
}

/// `---- path::to::test stdout ----`
fn captured_test(line: &str) -> Option<&str> {
    let name = line.strip_prefix("---- ")?.strip_suffix(" stdout ----")?;
    Some(name.split(" - should panic").next().unwrap_or(name))
}

/// `Running tests/a.rs (target/debug/deps/a-0123.exe)` or `Doc-tests name`.
fn running_target(line: &str) -> Option<String> {
    if let Some(name) = line.strip_prefix("Doc-tests ") {
        return Some(format!("doc:{name}"));
    }
    let path = line
        .strip_prefix("Running ")?
        .strip_suffix(')')?
        .rsplit_once('(')?
        .1;
    let file = path.rsplit(['/', '\\']).next()?;
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    Some(stem.rsplit_once('-')?.0.to_string())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    pub ok: bool,
    pub lines: Vec<String>,
}

/// Success means: tests ran, every failure is listed with the error that
/// happened, every listed test in a selected package failed that way, and
/// nothing else went wrong.
pub fn judge(
    report: &Report,
    known: &BTreeMap<String, KnownFailure>,
    selection: &Selection,
    command_succeeded: bool,
) -> Verdict {
    let [passed, failed, ignored] = report.totals;
    let mut lines = vec![format!(
        "{passed} passed, {failed} failed, {ignored} ignored"
    )];
    let mut faults = report.problems.clone();
    if passed + failed == 0 {
        faults.push("no test ran".to_string());
    }
    for test in &report.failed {
        if !known.contains_key(test) {
            faults.push(format!("unlisted failure: {test}"));
        }
    }
    for (test, entry) in known {
        let KnownFailure {
            package,
            gap,
            expected,
        } = entry;
        let has_passed = report.passed.contains(test);
        let has_failed = report.failed.contains(test);
        if !selection.contains(package) {
            if has_passed || has_failed {
                faults.push(format!(
                    "{test} ran, but its entry names {package}, which is not selected: \
                     fix the package in known-failures.txt"
                ));
            } else {
                lines.push(format!(
                    "not judged, package {package} is not selected ({gap}): {test}"
                ));
            }
        } else if has_passed {
            faults.push(format!(
                "listed failure now passes, remove it from known-failures.txt ({gap}): {test}"
            ));
        } else if !has_failed {
            faults.push(format!(
                "listed test did not run, fix or remove it in known-failures.txt, \
                 or run all tests of {package} ({gap}): {test}"
            ));
        } else {
            let failure = report.failure(test);
            match expected.iter().find(|text| failure.contains(*text)) {
                Some(text) => lines.push(format!("known failure ({gap}): {test}: {text}")),
                None => faults.push(format!(
                    "listed test failed with a different error, fix it or its entry in \
                     known-failures.txt ({gap}): {test}\n  expected: {}\n  actual: {}",
                    expected.join(" || "),
                    failure.trim().replace('\n', "\n    ")
                )),
            }
        }
    }
    for test in &report.ignored {
        let target = test.split("::").next().unwrap_or_default();
        if target.ends_with("_postgres") {
            faults.push(format!("database test is ignored: {test}"));
        } else {
            lines.push(format!("ignored: {test}"));
        }
    }
    if !command_succeeded {
        // A build error or a crash must not hide behind listed failures.
        if report.targets_failed == 0 {
            faults.push("the command failed, and not because of a test".to_string());
        } else if report.cargo_failed_targets != report.targets_failed {
            faults.push(format!(
                "cargo reports {} failed targets, {} had failing tests",
                report.cargo_failed_targets, report.targets_failed
            ));
        }
    }
    let ok = faults.is_empty();
    lines.extend(faults.into_iter().map(|fault| format!("FAULT: {fault}")));
    Verdict { ok, lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTED: &str = "fleet_postgres::launch";
    const OUTPUT: &str = r#"   Compiling x
     Running unittests src\lib.rs (F:\t\debug\deps\platform_db-0a1b.exe)
test a::works ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/fleet_postgres.rs (target/debug/deps/fleet_postgres-0a1b)
test launch ... FAILED
test panics - should panic ... ok

failures:

---- launch stdout ----
logged and handled: connection refused

thread 'launch' (12) panicked at tests/fleet_postgres.rs:1:1:
launch failed: "type of $6"
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    launch

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
error: test failed, to rerun pass `-p platform-db --test fleet_postgres`
error: 1 target failed:
    `-p platform-db --test fleet_postgres`
"#;

    fn selection(command: &str) -> Selection {
        let command = command.split(' ').map(String::from).collect::<Vec<_>>();
        Selection::from_command(&command)
    }

    fn verdict(output: &str, list: &str, command: &str, success: bool) -> Verdict {
        judge(
            &Report::parse(output.lines()),
            &parse_known_failures(list).unwrap(),
            &selection(command),
            success,
        )
    }

    /// Faults of a workspace run whose list has `launch` with this error.
    fn faults(output: &str, expected: &str, success: bool) -> Vec<String> {
        let list = format!("# note\n\nplatform-db | {LISTED} | GAM-1 | {expected}");
        let verdict = verdict(output, &list, "cargo test --workspace", success);
        let faults = verdict
            .lines
            .into_iter()
            .filter(|line| line.starts_with("FAULT"))
            .collect::<Vec<_>>();
        assert_eq!(verdict.ok, faults.is_empty());
        faults
    }

    fn assert_one(faults: &[String], text: &str) {
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains(text), "{faults:?}");
    }

    #[test]
    fn a_listed_failure_with_its_expected_error_is_accepted() {
        let report = Report::parse(OUTPUT.lines());
        assert!(report.passed.contains("platform_db::a::works"));
        assert!(report.passed.contains("fleet_postgres::panics"));
        assert!(faults(OUTPUT, "type of $6", false).is_empty());
        assert!(faults(OUTPUT, "other platform || type of $6", false).is_empty());
    }

    #[test]
    fn an_unlisted_failure_is_a_fault() {
        let verdict = verdict(OUTPUT, "", "cargo test", false);
        assert!(!verdict.ok);
        assert!(verdict
            .lines
            .contains(&format!("FAULT: unlisted failure: {LISTED}")));
    }

    #[test]
    fn a_listed_failure_with_another_error_is_a_fault() {
        let different = faults(OUTPUT, "deadlock detected", false);
        assert_one(&different, "different error");
        assert!(different[0].contains("type of $6"), "{different:?}");
        // Text printed before the panic is not the reason for the failure.
        assert_one(
            &faults(OUTPUT, "connection refused", false),
            "different error",
        );
    }

    #[test]
    fn a_returned_error_is_compared_too() {
        let returned = OUTPUT.replace(
            "thread 'launch' (12) panicked at tests/fleet_postgres.rs:1:1:",
            "Error: cannot launch\n\nCaused by:",
        );
        assert!(faults(&returned, "cannot launch", false).is_empty());
        assert!(faults(&returned, "type of $6", false).is_empty());
        assert_one(
            &faults(&returned, "connection refused", false),
            "different error",
        );
    }

    #[test]
    fn a_listed_test_that_passes_is_a_fault() {
        let passing = OUTPUT
            .replace("launch ... FAILED", "launch ... ok")
            .replace("FAILED. 1 passed; 1 failed", "ok. 2 passed; 0 failed");
        assert_one(
            &faults(&passing, "type of $6", true),
            "now passes, remove it",
        );
    }

    #[test]
    fn a_listed_test_that_does_not_run_is_a_fault() {
        let missing = OUTPUT
            .replace("test launch ... FAILED\n", "")
            .replace("FAILED. 1 passed; 1 failed", "ok. 1 passed; 0 failed");
        assert_one(
            &faults(&missing, "type of $6", true),
            "did not run, fix or remove it",
        );
        let ignored = OUTPUT
            .replace("launch ... FAILED", "launch ... ignored, reason")
            .replace(
                "FAILED. 1 passed; 1 failed; 0 ignored",
                "ok. 1 passed; 0 failed; 1 ignored",
            );
        let ignored = faults(&ignored, "type of $6", true);
        assert_eq!(ignored.len(), 2, "{ignored:?}");
        assert!(ignored[0].contains("did not run"));
        assert!(ignored[1].contains("is ignored"));
    }

    #[test]
    fn entries_of_unselected_packages_are_reported_but_not_judged() {
        let other = "adapter-db | sql_adapters::postgres | OPS-8 | lookup";
        let list = format!("platform-db | {LISTED} | GAM-1 | type of $6\n{other}");
        let partial = verdict(OUTPUT, &list, "cargo test -p platform-db", false);
        assert!(partial.ok, "{partial:?}");
        assert!(partial
            .lines
            .iter()
            .any(|line| line.starts_with("not judged, package adapter-db")));
        assert!(!verdict(OUTPUT, &list, "cargo test --workspace", false).ok);
        // A wrong package name must not take an entry out of judgement.
        let wrong = format!("adapter-db | {LISTED} | GAM-1 | type of $6");
        assert!(!verdict(OUTPUT, &wrong, "cargo test -p platform-db", false).ok);
    }

    #[test]
    fn package_selection_follows_cargo() {
        for (command, a, b) in [
            ("cargo test", true, true),
            ("cargo test --workspace --locked", true, true),
            ("cargo test --workspace --exclude a", false, true),
            ("cargo test -p a", true, false),
            ("cargo test -pa --package=c", true, false),
            ("cargo test --package a --package b", true, true),
            ("cargo test --workspace -p a", true, true),
            ("cargo test -p a -- -p b", true, false),
            // Not understood, so everything is judged.
            ("cargo test -p a*", true, true),
        ] {
            let selection = selection(command);
            assert_eq!(selection.contains("a"), a, "{command}");
            assert_eq!(selection.contains("b"), b, "{command}");
        }
    }

    #[test]
    fn a_run_without_tests_is_a_fault() {
        let empty = "     Running tests/a.rs (target/debug/deps/a-0123)\n\
            test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out\n";
        for output in ["", empty] {
            let verdict = verdict(output, "", "cargo test", true);
            assert!(!verdict.ok);
            assert!(verdict.lines.contains(&"FAULT: no test ran".to_string()));
        }
    }

    #[test]
    fn crashes_build_errors_and_unreadable_output_are_faults() {
        let expect = |output: &str, text: &str| {
            let faults = faults(output, "type of $6", false);
            assert!(
                faults.iter().any(|fault| fault.contains(text)),
                "{faults:?}"
            );
        };
        expect(
            &OUTPUT.replace("test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n", ""),
            "without a test result",
        );
        expect("error: could not compile `x`", "not because of a test");
        expect(
            &OUTPUT.replace("test launch ... FAILED", "test launch ... printed text"),
            "could be read",
        );
        expect(
            &OUTPUT.replace("1 target failed", "2 targets failed"),
            "2 failed targets",
        );
    }

    #[test]
    fn malformed_lists_are_rejected() {
        for list in [
            "only::a::name",
            "p | t | G",
            "p | t | | e",
            "p | t | G |",
            "p | t | G | e ||",
            "p | t | G | e\np | t | G | e",
        ] {
            assert!(parse_known_failures(list).is_err(), "{list}");
        }
        parse_known_failures(include_str!("../known-failures.txt")).unwrap();
    }
}
