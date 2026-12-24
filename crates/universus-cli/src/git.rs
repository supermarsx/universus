//! The checkout: getting a new version, and going back without losing anything.

use crate::failure::{failed, Result};
use crate::run::{Output, Runner};

pub struct Git<'a> {
    runner: &'a Runner,
}

impl<'a> Git<'a> {
    pub fn new(runner: &'a Runner) -> Self {
        Self { runner }
    }

    fn look(&self, arguments: &[&str]) -> Result<Output> {
        self.runner.look("git", arguments)
    }

    fn line(&self, arguments: &[&str]) -> Option<String> {
        self.look(arguments)
            .ok()
            .filter(|output| output.worked)
            .map(|output| output.text.trim().to_string())
            .filter(|line| !line.is_empty())
    }

    pub fn head(&self) -> Option<String> {
        self.commit("HEAD")
    }

    pub fn commit(&self, name: &str) -> Option<String> {
        self.line(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ])
    }

    /// What was checked out before the last pull or checkout. Only a hint for a person:
    /// nobody knows whether it was ever installed.
    pub fn before_the_last_change(&self) -> Option<String> {
        self.commit("HEAD@{1}")
            .filter(|commit| Some(commit) != self.head().as_ref())
    }

    /// What was checked out at that time, as git noted it on this machine. Nothing if
    /// the checkout is younger.
    pub fn checked_out_at(&self, unix: i64) -> Option<String> {
        let output = self
            .look(&["reflog", "show", "--date=unix", "--format=%H %gd", "HEAD"])
            .ok()?;
        entry_at(&output.text, unix)
    }

    /// Changed files, or commits that are nowhere else. Going back must not take them.
    pub fn has_own_work(&self) -> bool {
        let known = self.line(&[
            "for-each-ref",
            "--count=1",
            "--contains=HEAD",
            "--format=%(refname)",
            "refs/remotes",
            "refs/tags",
        ]);
        self.must_be_clean().is_err() || known.is_none_or(|name| name.is_empty())
    }

    /// "1a2b3c4d docs: ... (2026-12-24)"
    pub fn describe(&self, commit: &str) -> String {
        self.line(&["show", "--no-patch", "--format=%h %s (%cs)", commit, "--"])
            .unwrap_or_else(|| commit.to_string())
    }

    /// Files that are not in git do not matter: no version overwrites them, and git
    /// refuses if one would.
    pub fn must_be_clean(&self) -> Result<()> {
        let state = self.look(&["status", "--porcelain", "--untracked-files=no"])?;
        if !state.worked {
            return Err(failed(format!("git does not know this directory:\n{}", state.why()))
                .next("Get the source with git clone, or put the new version in place by hand and run: universus deploy"));
        }
        let changed: Vec<&str> = state.text.lines().take(8).collect();
        if changed.is_empty() {
            return Ok(());
        }
        Err(failed(format!(
            "files of the checkout were changed here, so nothing was touched:\n  {}",
            changed.join("\n  ")
        ))
        .next("Keep your settings in .env and .deploy.local/, and put the files back with git"))
    }

    fn branch(&self) -> Option<String> {
        self.line(&["symbolic-ref", "--quiet", "--short", "HEAD"])
    }

    /// The commit to go to: `wanted`, or the newest of the branch.
    pub fn newer(&self, wanted: Option<&str>) -> Result<String> {
        let fetched = self.look(&["fetch", "--quiet", "--tags"])?;
        if !fetched.worked {
            // A version that is here already needs no network.
            if let Some(commit) = wanted.and_then(|name| self.commit(name)) {
                return Ok(commit);
            }
            return Err(failed(format!(
                "the new version could not be fetched:\n{}",
                fetched.why()
            ))
            .next("Is there a connection to the internet? The game runs on; try again later"));
        }
        let commit = match wanted {
            Some(name) => self
                .commit(name)
                .or_else(|| self.commit(&format!("origin/{name}"))),
            None => self
                .commit("@{upstream}")
                .or_else(|| self.commit("origin/HEAD")),
        };
        commit.ok_or_else(|| match wanted {
            Some(name) => {
                failed(format!("there is no version {name}")).next("`git tag` shows the versions")
            }
            None => failed("the checkout does not say where new versions come from")
                .next("Name one: universus update --to VERSION"),
        })
    }

    pub fn count_between(&self, old: &str, new: &str) -> usize {
        self.line(&["rev-list", "--count", &format!("{old}..{new}")])
            .and_then(|count| count.parse().ok())
            .unwrap_or(0)
    }

    /// Whether two versions expect the same database. If git cannot tell, they do not.
    pub fn same_database(&self, one: &str, other: &str) -> bool {
        self.look(&["diff", "--quiet", one, other, "--", "database/sql/steps"])
            .is_ok_and(|output| output.worked)
    }

    /// Forward only: commits of one's own are never left behind.
    pub fn forward_to(&self, commit: &str) -> Result<()> {
        let ahead = self.look(&["merge-base", "--is-ancestor", "HEAD", commit])?;
        if !ahead.worked {
            return Err(failed("this checkout has commits that the new version does not have, so nothing was touched")
                .next("Is it an older version? Then see: universus help rollback"));
        }
        let arguments = match self.branch() {
            Some(_) => vec!["merge", "--quiet", "--ff-only", commit],
            None => vec!["checkout", "--quiet", "--detach", commit],
        };
        self.runner
            .act_quietly("getting the new version", "git", &arguments)
            .map(drop)
    }

    /// `--keep` refuses if a changed file would be lost.
    pub fn back_to(&self, commit: &str) -> Result<()> {
        if self.head() == self.commit(commit) {
            return Ok(());
        }
        let arguments = match self.branch() {
            Some(_) => vec!["reset", "--quiet", "--keep", commit],
            None => vec!["checkout", "--quiet", "--detach", commit],
        };
        self.runner
            .act_quietly("going back to the version before", "git", &arguments)
            .map(drop)
    }
}

/// One line per change, the newest first: `hash HEAD@{1766588400}`.
fn entry_at(log: &str, unix: i64) -> Option<String> {
    log.lines().find_map(|line| {
        let (commit, time) = line.split_once(" HEAD@{")?;
        let time: i64 = time.strip_suffix('}')?.parse().ok()?;
        (time <= unix).then(|| commit.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::tests::Scratch;
    use crate::screen::Screen;
    use std::path::Path;

    fn runner(root: &Path) -> Runner {
        let nobody = |name: &str| (name.to_string(), "Test".to_string());
        Runner {
            screen: Screen::new(true, true, true),
            dry: false,
            root: root.to_path_buf(),
            set: vec![
                nobody("GIT_AUTHOR_NAME"),
                nobody("GIT_COMMITTER_NAME"),
                ("GIT_AUTHOR_EMAIL".into(), "test@example.com".into()),
                ("GIT_COMMITTER_EMAIL".into(), "test@example.com".into()),
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                (
                    "GIT_CONFIG_GLOBAL".into(),
                    if cfg!(windows) { "NUL" } else { "/dev/null" }.into(),
                ),
            ],
            unset: Vec::new(),
        }
    }

    fn git(runner: &Runner, arguments: &[&str]) {
        runner.read("git", "git", arguments).unwrap();
    }

    fn commit(runner: &Runner, text: &str) {
        std::fs::write(runner.root.join("file"), text).unwrap();
        git(runner, &["add", "file"]);
        git(runner, &["commit", "--quiet", "-m", text]);
    }

    #[test]
    fn versions_with_other_database_steps_are_told_apart() {
        let scratch = Scratch::new("git-steps");
        let here = runner(&scratch.0);
        let checkout = Git::new(&here);
        git(&here, &["init", "--quiet", "--initial-branch=main"]);
        commit(&here, "one");
        let first = checkout.head().unwrap();
        assert_eq!(checkout.before_the_last_change(), None);
        commit(&here, "two");
        let second = checkout.head().unwrap();
        assert_eq!(checkout.before_the_last_change(), Some(first.clone()));
        assert!(checkout.same_database(&first, &second));

        let steps = here.root.join("database/sql/steps");
        std::fs::create_dir_all(&steps).unwrap();
        std::fs::write(steps.join("001.sql"), "SELECT 1;").unwrap();
        git(&here, &["add", "database"]);
        commit(&here, "three");
        let third = checkout.head().unwrap();
        assert!(!checkout.same_database(&second, &third));
        assert!(!checkout.same_database("no-such-version", &third));
    }

    #[test]
    fn forward_and_back_without_losing_anything() {
        let scratch = Scratch::new("git");
        let origin = scratch.0.join("origin");
        std::fs::create_dir(&origin).unwrap();
        let there = runner(&origin);
        git(&there, &["init", "--quiet", "--initial-branch=main"]);
        commit(&there, "one");
        let outside = runner(&scratch.0);
        git(&outside, &["clone", "--quiet", "origin", "here"]);
        let here = runner(&scratch.0.join("here"));
        let checkout = Git::new(&here);
        let old = checkout.head().unwrap();
        assert_eq!(checkout.newer(None).unwrap(), old, "nothing new yet");

        commit(&there, "two");
        let new = checkout.newer(None).unwrap();
        assert_ne!(new, old);
        assert_eq!(checkout.count_between(&old, &new), 1);
        assert!(checkout.describe(&new).contains("two"));
        checkout.must_be_clean().unwrap();
        checkout.forward_to(&new).unwrap();
        assert_eq!(checkout.head().unwrap(), new);
        assert!(!checkout.has_own_work());
        assert_eq!(checkout.checked_out_at(i64::MAX).unwrap(), new);
        assert_eq!(checkout.checked_out_at(0), None);
        let log = "c HEAD@{300}\nb HEAD@{200}\na HEAD@{100}\n";
        assert_eq!(entry_at(log, 299).as_deref(), Some("b"));
        assert_eq!(entry_at(log, 99), None);

        // A private file is no reason to stop, a changed one is.
        std::fs::write(here.root.join(".env"), "x").unwrap();
        checkout.must_be_clean().unwrap();
        std::fs::write(here.root.join("file"), "mine").unwrap();
        assert!(checkout
            .must_be_clean()
            .unwrap_err()
            .message
            .contains("file"));
        assert!(checkout.has_own_work());
        assert!(checkout.back_to(&old).is_err());
        assert_eq!(
            std::fs::read_to_string(here.root.join("file")).unwrap(),
            "mine"
        );
        git(&here, &["checkout", "--quiet", "--", "file"]);
        checkout.back_to(&old).unwrap();
        assert_eq!(checkout.head().unwrap(), old);

        // Commits of one's own stop an update.
        commit(&here, "own");
        assert!(checkout.has_own_work(), "a commit that nobody else has");
        assert!(checkout
            .forward_to(&new)
            .unwrap_err()
            .message
            .contains("commits"));
        assert!(checkout.newer(Some("no-such-version")).is_err());
    }
}
