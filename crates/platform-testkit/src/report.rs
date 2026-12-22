//! Reads `cargo test` output and compares it with `known-failures.txt`.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFailure {
    pub gap: String,
    pub reason: String,
}

/// Lines are `target::path::to::test | gap ids | reason`. Blank lines and lines
/// starting with `#` are ignored.
pub fn parse_known_failures(text: &str) -> Result<BTreeMap<String, KnownFailure>, String> {
    let mut known = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.splitn(3, '|').map(str::trim).collect::<Vec<_>>();
        let [test, gap, reason] = fields[..] else {
            return Err(format!(
                "line {}: expected `test | gap | reason`",
                index + 1
            ));
        };
        if test.is_empty() || gap.is_empty() || reason.is_empty() {
            return Err(format!("line {}: empty field", index + 1));
        }
        let entry = KnownFailure {
            gap: gap.to_string(),
            reason: reason.to_string(),
        };
        if known.insert(test.to_string(), entry).is_some() {
            return Err(format!("line {}: {test} is listed twice", index + 1));
        }
    }
    Ok(known)
}

#[derive(Debug, Default)]
pub struct Report {
    pub passed: BTreeSet<String>,
    pub failed: BTreeSet<String>,
    pub ignored: BTreeSet<String>,
    /// Output that cannot be trusted: crashed targets, unreadable counts.
    pub problems: Vec<String>,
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

    fn test_line(&mut self, rest: &str) {
        let Some((name, outcome)) = rest.rsplit_once(" ... ") else {
            return;
        };
        let name = name.split(" - should panic").next().unwrap_or(name);
        let id = format!("{}::{name}", self.target.as_deref().unwrap_or("unknown"));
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
        if let Some(target) = self.target.take() {
            self.problems
                .push(format!("{target}: ended without a test result"));
        }
    }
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

/// Success means: every failure is listed, no listed test passed or was
/// skipped, and nothing else went wrong.
pub fn judge(
    report: &Report,
    known: &BTreeMap<String, KnownFailure>,
    command_succeeded: bool,
) -> Verdict {
    let mut lines = vec![format!(
        "{} passed, {} failed, {} ignored",
        report.passed.len(),
        report.failed.len(),
        report.ignored.len()
    )];
    let mut faults = report.problems.clone();
    for test in &report.failed {
        match known.get(test) {
            Some(entry) => lines.push(format!(
                "known failure ({}): {test}: {}",
                entry.gap, entry.reason
            )),
            None => faults.push(format!("unlisted failure: {test}")),
        }
    }
    for test in &report.passed {
        if let Some(entry) = known.get(test) {
            faults.push(format!(
                "listed failure now passes, remove it from known-failures.txt ({}): {test}",
                entry.gap
            ));
        }
    }
    for test in &report.ignored {
        let target = test.split("::").next().unwrap_or_default();
        if known.contains_key(test) || target.ends_with("_postgres") {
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

    const OUTPUT: &str = r"   Compiling x
     Running unittests src\lib.rs (F:\t\debug\deps\platform_db-0a1b.exe)
test a::works ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/fleet_postgres.rs (target/debug/deps/fleet_postgres-0a1b)
test launch ... FAILED
test panics - should panic ... ok
test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
error: test failed, to rerun pass `-p platform-db --test fleet_postgres`
error: 1 target failed:
    `-p platform-db --test fleet_postgres`
";

    fn known(test: &str) -> BTreeMap<String, KnownFailure> {
        parse_known_failures(&format!("# note\n\n{test} | GAM-1 | because")).unwrap()
    }

    fn faults(output: &str, known: &BTreeMap<String, KnownFailure>, success: bool) -> Vec<String> {
        let verdict = judge(&Report::parse(output.lines()), known, success);
        assert_eq!(
            verdict.ok,
            !verdict.lines.iter().any(|l| l.contains("FAULT"))
        );
        verdict
            .lines
            .into_iter()
            .filter(|line| line.contains("FAULT"))
            .collect()
    }

    #[test]
    fn a_listed_failure_is_accepted_and_an_unlisted_one_is_not() {
        let report = Report::parse(OUTPUT.lines());
        assert!(report.passed.contains("platform_db::a::works"));
        assert!(report.passed.contains("fleet_postgres::panics"));
        assert!(faults(OUTPUT, &known("fleet_postgres::launch"), false).is_empty());
        let unlisted = faults(OUTPUT, &BTreeMap::new(), false);
        assert_eq!(unlisted.len(), 1);
        assert!(unlisted[0].contains("unlisted failure: fleet_postgres::launch"));
    }

    #[test]
    fn a_listed_test_that_passes_or_is_ignored_is_a_fault() {
        let passing = OUTPUT
            .replace("launch ... FAILED", "launch ... ok")
            .replace("FAILED. 1 passed; 1 failed", "ok. 2 passed; 0 failed");
        assert!(faults(&passing, &known("fleet_postgres::launch"), true)[0].contains("now passes"));
        let ignored = OUTPUT
            .replace("launch ... FAILED", "launch ... ignored, reason")
            .replace(
                "FAILED. 1 passed; 1 failed; 0 ignored",
                "ok. 1 passed; 0 failed; 1 ignored",
            );
        assert!(faults(&ignored, &BTreeMap::new(), true)[0].contains("is ignored"));
    }

    #[test]
    fn crashes_build_errors_and_unreadable_output_are_faults() {
        let listed = known("fleet_postgres::launch");
        let crashed = OUTPUT.replace(
            "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
            "",
        );
        assert!(faults(&crashed, &listed, false)
            .iter()
            .any(|fault| fault.contains("without a test result")));
        assert!(faults("error: could not compile `x`", &listed, false)[0]
            .contains("not because of a test"));
        let garbled = OUTPUT.replace("test launch ... FAILED", "test launch ... printed text");
        assert!(faults(&garbled, &listed, false)[0].contains("could be read"));
        let second_target = OUTPUT.replace("1 target failed", "2 targets failed");
        assert!(faults(&second_target, &listed, false)[0].contains("2 failed targets"));
    }

    #[test]
    fn malformed_lists_are_rejected() {
        assert!(parse_known_failures("only::a::name").is_err());
        assert!(parse_known_failures("a | | b").is_err());
        assert!(parse_known_failures("a | G | r\na | G | r").is_err());
        parse_known_failures(include_str!("../known-failures.txt")).unwrap();
    }
}
