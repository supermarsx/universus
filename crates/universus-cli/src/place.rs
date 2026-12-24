//! The checkout with its private directory: the lock, and what is remembered from
//! one run to the next.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::failure::{at, failed, Code, Failure, Result};
use crate::screen::{now_unix, utc};

#[derive(Debug, Clone)]
pub struct Place {
    pub root: PathBuf,
}

impl Place {
    /// The checkout that the starter names, or the one around the current directory.
    pub fn find() -> Result<Self> {
        let is_it = |path: &Path| {
            path.join("docker-compose.yml").is_file()
                && path.join("crates/Dockerfile.service").is_file()
        };
        if let Some(root) = std::env::var_os("UNIVERSUS_ROOT").map(PathBuf::from) {
            return if is_it(&root) {
                Ok(Self { root })
            } else {
                Err(failed(format!(
                    "{} is not a checkout of the game",
                    root.display()
                )))
            };
        }
        let here = at("finding the current directory", std::env::current_dir())?;
        here.ancestors()
            .find(|path| is_it(path))
            .map(|root| Self {
                root: root.to_path_buf(),
            })
            .ok_or_else(|| {
                Failure::new(Code::NotSetUp, "this is not a checkout of the game")
                    .next("Go to the directory with docker-compose.yml, and run the command there")
            })
    }

    pub fn private(&self) -> PathBuf {
        self.root.join(".deploy.local")
    }

    pub fn particulars(&self) -> PathBuf {
        self.private().join("deploy.env")
    }

    pub fn env(&self) -> PathBuf {
        self.root.join(".env")
    }

    pub fn secrets(&self) -> PathBuf {
        self.root.join("secrets")
    }

    /// Makes the private directory, or refuses one that leads elsewhere.
    pub fn make_private(&self) -> Result<PathBuf> {
        let path = self.private();
        for path in [&path, &self.particulars(), &self.env(), &self.secrets()] {
            if path.is_symlink() {
                return Err(failed(format!("{} must not be a link", path.display())));
            }
        }
        at("making .deploy.local", std::fs::create_dir_all(&path))?;
        close_to_others(&path, 0o700)?;
        Ok(path)
    }

    /// Held as long as the value lives. A second run is refused at once.
    pub fn lock(&self, command: &str) -> Result<Lock> {
        let private = self.make_private()?;
        let file = at(
            "opening .deploy.local/lock",
            OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(private.join("lock")),
        )?;
        let note = private.join("running.json");
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let who = read_json(&note);
                let what = match (who["command"].as_str(), who["since"].as_i64()) {
                    (Some(command), Some(since)) => {
                        format!("`universus {command}` is running since {}", utc(since))
                    }
                    _ => "another run is going on".to_string(),
                };
                return Err(Failure::new(Code::Busy, what).next("Wait until it is through"));
            }
            Err(TryLockError::Error(error)) => return at("locking .deploy.local/lock", Err(error)),
        }
        write_private(
            &note,
            &json!({ "command": command, "since": now_unix() }).to_string(),
        )?;
        Ok(Lock { _file: file, note })
    }

    /// What is remembered: `version`, `before`, and `under_way` while something is.
    pub fn memory(&self) -> Value {
        read_json(&self.private().join("state.json"))
    }

    pub fn remember(&self, change: impl FnOnce(&mut Value)) -> Result<()> {
        let mut memory = self.memory();
        change(&mut memory);
        write_private(&self.private().join("state.json"), &format!("{memory:#}\n"))
    }
}

pub struct Lock {
    _file: File,
    note: PathBuf,
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.note);
    }
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// Only for the owner. Windows gives a file the rights of its directory.
pub fn close_to_others(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        at(
            format!("closing {} to others", path.display()),
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)),
        )?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// Whole or not at all, and never readable for others, not even for a moment.
pub fn write_private(path: &Path, text: &str) -> Result<()> {
    let what = format!("writing {}", path.display());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.new", std::process::id()));
    let next = path.with_file_name(name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&next).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&next, path)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&next);
    }
    at(what, written)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A directory of its own that is gone afterwards.
    pub struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("universus-cli-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn two_runs_never_go_on_at_once() {
        let scratch = Scratch::new("lock");
        let place = Place {
            root: scratch.0.clone(),
        };
        let first = place.lock("update").unwrap();
        let Err(second) = place.lock("deploy") else {
            panic!("a second lock was given");
        };
        assert_eq!(second.code, Code::Busy);
        assert!(
            second.message.contains("universus update"),
            "{}",
            second.message
        );
        drop(first);
        place.lock("deploy").unwrap();
    }

    #[test]
    fn a_file_is_replaced_whole_and_private() {
        let scratch = Scratch::new("write");
        let path = scratch.0.join("file");
        write_private(&path, "one").unwrap();
        write_private(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_broken_memory_is_an_empty_one() {
        let scratch = Scratch::new("memory");
        let place = Place {
            root: scratch.0.clone(),
        };
        assert_eq!(place.memory(), json!({}));
        place.make_private().unwrap();
        std::fs::write(place.private().join("state.json"), "{half").unwrap();
        assert_eq!(place.memory(), json!({}));
        place
            .remember(|memory| memory["version"] = json!("abc"))
            .unwrap();
        assert_eq!(place.memory()["version"], "abc");
    }
}
