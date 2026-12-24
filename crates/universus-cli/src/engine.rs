//! What runs the services: Docker, Podman, or systemd without containers.

use crate::failure::{Code, Failure, Result};
use crate::run::{Output, Runner};
use crate::settings::Particulars;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Docker,
    Podman,
    Systemd,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
            Self::Systemd => "systemd",
        }
    }

    fn read(name: &str) -> Result<Self> {
        match name {
            "docker" => Ok(Self::Docker),
            "podman" => Ok(Self::Podman),
            "systemd" => Ok(Self::Systemd),
            _ => Err(crate::failure::usage(format!("there is no engine {name}"))
                .next("One of: docker, podman, systemd")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    pub state: String,
    /// Empty without a check.
    pub health: String,
    pub exit: i64,
    pub since: String,
}

impl Service {
    /// One that ends by itself, such as the migration, is well when it ended with 0.
    pub fn is_well(&self) -> bool {
        match self.state.as_str() {
            "running" => self.health != "unhealthy",
            "exited" => self.exit == 0 && self.name.contains("migrate"),
            _ => false,
        }
    }
}

/// What every engine can do.
pub trait Engine {
    fn kind(&self) -> Kind;
    fn runner(&self) -> &Runner;
    /// Empty while nothing is installed.
    fn services(&self) -> Result<Vec<Service>>;
    fn logs(&self, service: Option<&str>, follow: bool, tail: &str) -> Result<()>;
    fn start(&self, services: &[String]) -> Result<()>;
    fn stop(&self, services: &[String]) -> Result<()>;
    fn restart(&self, services: &[String]) -> Result<()>;
    /// Runs the program of a running service once more, with arguments and with the
    /// settings of that service.
    fn ask(&self, service: &str, arguments: &[&str]) -> Result<Output>;
    /// Address and port of the admin site as seen from this machine, and whether
    /// that is a port of the machine itself.
    fn admin_door(&self) -> Result<(String, u16, bool)>;
}

/// `--engine`, then the file, then what is there. `has` tells whether a program is.
pub fn choose(
    forced: Option<&str>,
    particulars: &Particulars,
    has: impl Fn(&str) -> bool,
) -> Result<Kind> {
    if let Some(name) = forced {
        return Kind::read(name);
    }
    match particulars.get("ENGINE") {
        // Never guessed: it needs the directory with the programs.
        "" => {}
        name => return Kind::read(name),
    }
    if has("docker") {
        Ok(Kind::Docker)
    } else if has("podman") {
        Ok(Kind::Podman)
    } else {
        Err(
            Failure::new(Code::NoEngine, "neither Docker nor Podman is installed")
                .next("Install one of them; without containers see docs/server-admin/command.md"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_is_found_or_forced() {
        let none = Particulars::default();
        let file = Particulars::parse("ENGINE=podman").unwrap();
        let everything = |_: &str| true;
        assert_eq!(choose(None, &none, everything), Ok(Kind::Docker));
        assert_eq!(
            choose(None, &none, |name| name == "podman"),
            Ok(Kind::Podman)
        );
        assert_eq!(choose(None, &file, everything), Ok(Kind::Podman));
        assert_eq!(
            choose(Some("systemd"), &file, everything),
            Ok(Kind::Systemd)
        );
        assert_eq!(
            choose(None, &none, |_| false).unwrap_err().code,
            Code::NoEngine
        );
        assert_eq!(
            choose(Some("lxc"), &none, everything).unwrap_err().code,
            Code::Usage
        );
    }

    #[test]
    fn a_service_that_ended_is_well_only_if_it_should() {
        let service = |name: &str, state: &str, health: &str, exit| Service {
            name: name.into(),
            state: state.into(),
            health: health.into(),
            exit,
            since: String::new(),
        };
        assert!(service("backup", "running", "healthy", 0).is_well());
        assert!(service("backup", "running", "starting", 0).is_well());
        assert!(service("database-migrate", "exited", "", 0).is_well());
        assert!(!service("database-migrate", "exited", "", 1).is_well());
        assert!(!service("backup", "exited", "", 0).is_well());
        assert!(!service("backup", "restarting", "", 1).is_well());
    }
}
