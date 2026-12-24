//! Starting other programs. Reading ones always run; changing ones are only shown
//! with `--dry-run`. No secret is ever an argument: others can see those.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::failure::{failed, Code, Failure, Result};
use crate::screen::Screen;

static STOPPED: AtomicBool = AtomicBool::new(false);

/// Ctrl+C reaches the programs we started as well. We live on to say in what state
/// things are.
pub fn listen_for_stop() {
    let _ = ctrlc::set_handler(|| STOPPED.store(true, Ordering::SeqCst));
}

pub fn is_stopped() -> bool {
    STOPPED.load(Ordering::SeqCst)
}

/// For what has to be tidied up after Ctrl+C. The next one stops that, too.
pub fn go_on() {
    STOPPED.store(false, Ordering::SeqCst);
}

pub fn interrupted() -> Failure {
    Failure::new(Code::Interrupted, "Stopped with Ctrl+C")
}

pub fn unless_stopped() -> Result<()> {
    if is_stopped() {
        Err(interrupted())
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Output {
    pub worked: bool,
    pub text: String,
    pub errors: String,
}

impl Output {
    /// The last lines of what the program complained about, or said.
    pub fn why(&self) -> String {
        let text = if self.errors.trim().is_empty() {
            &self.text
        } else {
            &self.errors
        };
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        lines[lines.len().saturating_sub(6)..].join("\n")
    }
}

#[derive(Debug, Clone)]
pub struct Runner {
    pub screen: Screen,
    pub dry: bool,
    pub root: PathBuf,
    /// Set for every program.
    pub set: Vec<(String, String)>,
    /// Settings of the shell that would win over those in the files.
    pub unset: Vec<String>,
}

impl Runner {
    fn command(&self, program: &str, arguments: &[&str]) -> Command {
        let mut command = Command::new(program);
        command.args(arguments).current_dir(&self.root);
        for name in &self.unset {
            command.env_remove(name);
        }
        // Git Bash would change paths inside of containers.
        command.env("MSYS_NO_PATHCONV", "1");
        command.envs(self.set.iter().map(|(name, value)| (name, value)));
        command
    }

    fn missing(program: &str, error: &std::io::Error) -> Failure {
        if error.kind() == std::io::ErrorKind::NotFound {
            Failure::new(
                Code::NoEngine,
                format!("{program} is not installed, or not in the PATH"),
            )
        } else {
            failed(format!("{program} could not be started: {error}"))
        }
    }

    /// Runs also with `--dry-run`: for looking only.
    pub fn look(&self, program: &str, arguments: &[&str]) -> Result<Output> {
        unless_stopped()?;
        let output = self
            .command(program, arguments)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| Self::missing(program, &error))?;
        unless_stopped()?;
        Ok(Output {
            worked: output.status.success(),
            text: String::from_utf8_lossy(&output.stdout).into_owned(),
            errors: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    /// The output, or a failure that says what was asked.
    pub fn read(&self, what: &str, program: &str, arguments: &[&str]) -> Result<String> {
        let output = self.look(program, arguments)?;
        if output.worked {
            Ok(output.text)
        } else {
            Err(failed(format!("{what} failed:\n{}", output.why())))
        }
    }

    pub fn show(&self, program: &str, arguments: &[&str]) {
        let line: Vec<String> = std::iter::once(program)
            .chain(arguments.iter().copied())
            .map(quoted)
            .collect();
        self.screen.say(format!("   would run  {}", line.join(" ")));
    }

    /// Changes something. What the program writes goes to the screen.
    pub fn act(&self, what: &str, program: &str, arguments: &[&str]) -> Result<()> {
        if self.dry {
            self.show(program, arguments);
            return Ok(());
        }
        if self.stream(program, arguments)? {
            Ok(())
        } else {
            Err(failed(format!("{what} failed, see above")))
        }
    }

    /// Runs with the screen and the keyboard of the person. Says whether it worked.
    pub fn stream(&self, program: &str, arguments: &[&str]) -> Result<bool> {
        Ok(self.code_of(program, arguments)? == 0)
    }

    pub fn code_of(&self, program: &str, arguments: &[&str]) -> Result<i32> {
        unless_stopped()?;
        let _ = std::io::stdout().flush();
        let mut command = self.command(program, arguments);
        if self.screen.json {
            // The output belongs to the one answer in JSON.
            command.stdout(std::io::stderr());
        }
        let status = command
            .status()
            .map_err(|error| Self::missing(program, &error))?;
        unless_stopped()?;
        Ok(status.code().unwrap_or(1))
    }

    /// Changes something and returns what the program says, without showing it.
    pub fn act_quietly(&self, what: &str, program: &str, arguments: &[&str]) -> Result<String> {
        if self.dry {
            self.show(program, arguments);
            return Ok(String::new());
        }
        self.read(what, program, arguments)
    }

    pub fn has(&self, program: &str) -> bool {
        self.look(program, &["--version"])
            .is_ok_and(|output| output.worked)
    }
}

/// As a person would type it.
pub fn quoted(argument: &str) -> String {
    let plain = !argument.is_empty()
        && argument
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_./:=,@%+{}[]".contains(&byte));
    if plain {
        argument.to_string()
    } else {
        format!("'{}'", argument.replace('\'', "'\\''"))
    }
}

/// The `sh` for the scripts of the repository. Windows has none of its own, but the
/// one of git, which was needed to get the source.
pub fn shell(runner: &Runner) -> Result<String> {
    if !cfg!(windows) {
        return Ok("sh".to_string());
    }
    let place = runner
        .look("git", &["--exec-path"])
        .ok()
        .filter(|output| output.worked)
        .map(|output| PathBuf::from(output.text.trim()));
    let found = place
        .iter()
        .flat_map(|place| place.ancestors())
        .map(|place| place.join("bin").join("sh.exe"))
        .find(|path| path.is_file());
    found.map(|path| shown(&path)).ok_or_else(|| {
        failed("this needs the shell that comes with Git for Windows")
            .next("Install Git for Windows, then run the same command again")
    })
}

/// A path for people and other programs, without the \\?\ that Windows adds.
pub fn shown(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shown_command_can_be_typed() {
        assert_eq!(quoted("--tail=5"), "--tail=5");
        assert_eq!(quoted("two words"), "'two words'");
        assert_eq!(quoted("it's"), r"'it'\''s'");
        assert_eq!(quoted(""), "''");
    }

    #[test]
    fn only_the_last_lines_of_a_complaint_are_shown() {
        let output = Output {
            worked: false,
            text: "out".into(),
            errors: (1..=20).map(|n| format!("line {n}\n\n")).collect(),
        };
        assert_eq!(output.why().lines().count(), 6);
        assert!(output.why().ends_with("line 20"));
    }
}
