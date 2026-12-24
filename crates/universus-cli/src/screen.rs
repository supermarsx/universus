//! What the person sees: tables that fit, colours only on a terminal, questions.

use std::io::{IsTerminal, Write};

use serde_json::{json, Value};

use crate::failure::{at, failed, Code, Failure, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    Good,
    Warn,
    Bad,
    Strong,
}

#[derive(Debug, Clone)]
pub struct Screen {
    pub json: bool,
    pub yes: bool,
    colours: bool,
}

impl Screen {
    pub fn new(json: bool, yes: bool, no_colour: bool) -> Self {
        let wanted = std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
            && std::env::var("TERM").map_or(true, |term| term != "dumb");
        Self {
            json,
            yes,
            colours: wanted && !no_colour && !json && std::io::stdout().is_terminal(),
        }
    }

    pub fn width() -> usize {
        terminal_size::terminal_size().map_or(100, |(width, _)| usize::from(width.0))
    }

    pub fn paint(&self, text: &str, colour: Colour) -> String {
        if !self.colours {
            return text.to_string();
        }
        let number = match colour {
            Colour::Good => "32",
            Colour::Warn => "33",
            Colour::Bad => "31",
            Colour::Strong => "1",
        };
        format!("\x1b[{number}m{text}\x1b[0m")
    }

    /// Results: to the output, unless that is for JSON.
    pub fn say(&self, text: impl AsRef<str>) {
        if self.json {
            eprintln!("{}", text.as_ref());
        } else {
            // A closed pipe, such as `| head`, is no reason to panic.
            let _ = writeln!(std::io::stdout(), "{}", text.as_ref());
        }
    }

    /// One step of something longer.
    pub fn step(&self, text: impl AsRef<str>) {
        self.say(self.paint(&format!("== {}", text.as_ref()), Colour::Strong));
    }

    pub fn answer(&self, value: &Value) {
        if self.json {
            let _ = writeln!(std::io::stdout(), "{value}");
        }
    }

    pub fn failure(&self, failure: &Failure) {
        if self.json {
            self.answer(&json!({
                "ok": false,
                "code": failure.code as i32,
                "error": failure.message,
                "next": failure.next,
            }));
            return;
        }
        let mark = if self.colours && std::io::stderr().is_terminal() {
            "\x1b[31mERROR\x1b[0m"
        } else {
            "ERROR"
        };
        eprintln!("{mark}  {}", failure.message);
        if let Some(next) = &failure.next {
            eprintln!("Next:  {next}");
        }
    }

    pub fn can_ask(&self) -> bool {
        !self.json && std::io::stdin().is_terminal()
    }

    /// For a dangerous step. Without a terminal `--yes` is needed.
    pub fn confirm(&self, question: &str) -> Result<()> {
        if self.yes {
            return Ok(());
        }
        if !self.can_ask() {
            return Err(Failure::new(
                Code::NotConfirmed,
                format!("{question} Nobody can answer here"),
            )
            .next("Add --yes if you are sure"));
        }
        let answer = self.read(&format!("{question} [y/N]: "))?;
        if matches!(answer.to_lowercase().as_str(), "y" | "yes") {
            Ok(())
        } else {
            Err(Failure::new(
                Code::NotConfirmed,
                "Stopped. Nothing was changed",
            ))
        }
    }

    /// For what cannot be undone: the person types the name.
    pub fn confirm_name(&self, name: &str, given: Option<&str>) -> Result<()> {
        let typed = match (self.yes, given) {
            (true, Some(given)) => given.to_string(),
            (true, None) => {
                return Err(
                    Failure::new(Code::NotConfirmed, "--yes alone is not enough for this")
                        .next(format!("Add --project {name}")),
                )
            }
            (false, _) if self.can_ask() => self.read(&format!(
                "Type the name of the installation, {name}, to go on: "
            ))?,
            (false, _) => {
                return Err(Failure::new(Code::NotConfirmed, "Nobody can answer here")
                    .next(format!("Add --yes --project {name} if you are sure")))
            }
        };
        if typed == name {
            Ok(())
        } else {
            Err(Failure::new(
                Code::NotConfirmed,
                "That is not the name. Nothing was changed",
            ))
        }
    }

    pub fn read(&self, prompt: &str) -> Result<String> {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let count = at("reading your answer", std::io::stdin().read_line(&mut line))?;
        if count == 0 {
            return Err(Failure::new(Code::NotConfirmed, "There was no answer"));
        }
        Ok(line.trim().to_string())
    }

    /// Without echo, and never in the history of the shell.
    pub fn read_secret(&self, prompt: &str) -> Result<String> {
        if !self.can_ask() {
            return Err(failed("the value cannot be asked for here")
                .next("Give it with --from-file FILE, or --from-file - for the input"));
        }
        at("reading the value", rpassword::prompt_password(prompt))
    }

    /// Rows below their titles, cut to the width of the terminal in the last column.
    pub fn table(&self, titles: &[&str], rows: &[Vec<String>]) {
        for line in table(titles, rows, Self::width()) {
            self.say(line);
        }
    }
}

pub fn table(titles: &[&str], rows: &[Vec<String>], width: usize) -> Vec<String> {
    let mut widths: Vec<usize> = titles.iter().map(|title| title.len()).collect();
    for row in rows {
        for (at, cell) in row.iter().enumerate() {
            widths[at] = widths[at].max(cell.chars().count());
        }
    }
    let line = |cells: Vec<&str>| {
        let mut out = String::new();
        for (at, cell) in cells.iter().enumerate() {
            if at + 1 == cells.len() {
                out.push_str(cell);
            } else {
                let room = widths[at] + 2 - cell.chars().count();
                out.push_str(cell);
                out.push_str(&" ".repeat(room));
            }
        }
        let out = out.trim_end();
        if out.chars().count() > width {
            let cut: String = out.chars().take(width.saturating_sub(3)).collect();
            format!("{cut}...")
        } else {
            out.to_string()
        }
    };
    std::iter::once(line(titles.to_vec()))
        .chain(
            rows.iter()
                .map(|row| line(row.iter().map(String::as_str).collect())),
        )
        .collect()
}

/// "2 hours", from seconds.
pub fn duration(seconds: i64) -> String {
    let (count, name) = match seconds.max(0) {
        s @ 0..=119 => (s, "second"),
        s @ 120..=7_199 => (s / 60, "minute"),
        s @ 7_200..=172_799 => (s / 3_600, "hour"),
        s => (s / 86_400, "day"),
    };
    format!("{count} {name}{}", if count == 1 { "" } else { "s" })
}

pub fn bytes(count: u64) -> String {
    let mut value = count as f64;
    for unit in ["bytes", "KB", "MB", "GB"] {
        if value < 1024.0 {
            return if unit == "bytes" {
                format!("{count} bytes")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    format!("{value:.1} TB")
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// 2026-12-24T03:30:00Z
pub fn utc(unix: i64) -> String {
    let (days, seconds) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    // Days to a date, after Howard Hinnant's civil_from_days.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let part = (5 * of_year + 2) / 153;
    let day = of_year - (153 * part + 2) / 5 + 1;
    let month = if part < 10 { part + 3 } else { part - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds / 3_600,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_fits_the_terminal() {
        let rows = vec![
            vec!["rust-api-gateway".into(), "running".into(), "x".repeat(200)],
            vec!["backup".into(), "exited".into(), String::new()],
        ];
        let lines = table(&["SERVICE", "STATE", "WHY"], &rows, 60);
        assert_eq!(lines[0], "SERVICE           STATE    WHY");
        assert_eq!(lines[2], "backup            exited");
        assert!(lines.iter().all(|line| line.chars().count() <= 60));
        assert!(lines[1].ends_with("..."));
    }

    #[test]
    fn times_and_sizes_are_readable() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(utc(1_798_083_000), "2026-12-24T03:30:00Z");
        assert_eq!(duration(1), "1 second");
        assert_eq!(duration(7_300), "2 hours");
        assert_eq!(bytes(900), "900 bytes");
        assert_eq!(bytes(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn a_dangerous_step_needs_an_answer() {
        let screen = Screen::new(true, false, true);
        assert_eq!(
            screen.confirm("Sure?").unwrap_err().code,
            Code::NotConfirmed
        );
        assert!(Screen::new(true, true, true).confirm("Sure?").is_ok());
        let screen = Screen::new(true, true, true);
        assert!(screen.confirm_name("game", None).is_err());
        assert!(screen.confirm_name("game", Some("gmae")).is_err());
        assert!(screen.confirm_name("game", Some("game")).is_ok());
    }
}
