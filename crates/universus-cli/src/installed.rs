//! Without containers: installing a version, going back, and removing the game.
//!
//! Everything of one version is kept together in `/usr/local/lib/<project>`: programs,
//! pictures, database steps, settings and units. So the version before comes back whole.
//! The player site starts last. Until then nobody has played, and a deploy that fails
//! goes back by itself, with the database as it was.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::deploy::answers;
use crate::failure::{at, failed, Code, Failure, Result};
use crate::git::Git;
use crate::needs;
use crate::place::{close_to_others, write_private};
use crate::run::{go_on, shown, unless_stopped, Output, Runner};
use crate::screen::{now_unix, utc};
use crate::settings::EnvFile;
use crate::systemd::{home, Systemd, Unit};

/// What belongs to one version.
const PARTS: [&str; 5] = ["bin", "assets", "database", "settings", "units"];
/// Players come in here.
const FRONT: &str = "rust-web-frontend";
const UNITS: &str = "/etc/systemd/system";

/// Makes the database what it was in the dump. It reads the whole dump first, so that a
/// broken one costs nothing. Table by table, because all at once needs more locks than
/// PostgreSQL usually has. It can be repeated.
const PUT_BACK: &str = r#"set -e
pg_restore -f /dev/null "$1"
psql -X -q -v ON_ERROR_STOP=1 <<'SQL'
SET client_min_messages = warning;
DO $$
DECLARE
    next_one TEXT;
BEGIN
    IF (SELECT rolsuper FROM pg_roles WHERE rolname = current_user) THEN
        RAISE EXCEPTION 'POSTGRES_USER is a superuser, so what belongs to the game cannot be told from the rest. Put the dump back by hand';
    END IF;
    LOOP
        SELECT format('%I.%I', space.nspname, thing.relname) INTO next_one
        FROM pg_class AS thing JOIN pg_namespace AS space ON space.oid = thing.relnamespace
        WHERE thing.relkind IN ('r', 'p') AND NOT thing.relispartition
          AND thing.relowner = (SELECT oid FROM pg_roles WHERE rolname = current_user)
        LIMIT 1;
        EXIT WHEN next_one IS NULL;
        EXECUTE 'DROP TABLE ' || next_one || ' CASCADE';
        COMMIT;
    END LOOP;
END
$$;
DROP OWNED BY CURRENT_USER;
SQL
pg_restore --exit-on-error -d "$PGDATABASE" "$1""#;

/// The lines with an error if there are some. The scripts for the database say much more.
fn reason(output: &Output) -> String {
    let all = format!("{}\n{}", output.text, output.errors);
    let errors: Vec<&str> = all.lines().filter(|line| line.contains("ERROR:")).collect();
    if errors.is_empty() {
        output.why()
    } else {
        errors[..errors.len().min(3)].join("\n")
    }
}

/// How many steps the database has. An empty one has none.
fn steps(database: &Runner) -> Result<Option<i64>> {
    let output = database.look(
        "psql",
        &[
            "-X",
            "-At",
            "-c",
            "SELECT count(*) FROM universus_schema_migrations",
        ],
    )?;
    Ok(output
        .worked
        .then(|| output.text.trim().parse().ok())
        .flatten())
}

/// Puts the parts in place. The old ones go to `before`, but never over what is there
/// already: after a stopped run that is the version that ran.
fn put_in_place(home: &Path, keep: bool) -> std::io::Result<()> {
    for part in PARTS {
        let (now, before) = (home.join(part), home.join("before").join(part));
        if now.exists() {
            if keep && !before.exists() {
                std::fs::create_dir_all(home.join("before"))?;
                close(&home.join("before"), 0o700)?;
                std::fs::rename(&now, before)?;
            } else {
                std::fs::remove_dir_all(&now)?;
            }
        }
        std::fs::rename(home.join("next").join(part), now)?;
    }
    std::fs::remove_dir_all(home.join("next"))
}

/// Only what went to `before` comes back; the rest was never replaced.
fn take_back(home: &Path) -> std::io::Result<()> {
    for part in PARTS {
        let (now, before) = (home.join(part), home.join("before").join(part));
        if before.exists() {
            if now.exists() {
                std::fs::remove_dir_all(&now)?;
            }
            std::fs::rename(before, now)?;
        }
    }
    let _ = std::fs::remove_dir_all(home.join("before"));
    Ok(())
}

/// Rights are set, not taken over: whoever can change a program of a service is that
/// service.
fn close(path: &Path, mode: u32) -> std::io::Result<()> {
    close_to_others(path, mode).map_err(|failure| std::io::Error::other(failure.message))
}

fn copy_file(from: &Path, to: &Path, mode: u32) -> std::io::Result<()> {
    std::fs::copy(from, to)?;
    close(to, mode)
}

fn make_directory(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    close(path, 0o755)
}

fn copy_directory(from: &Path, to: &Path) -> std::io::Result<()> {
    make_directory(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else {
            copy_file(&entry.path(), &target, 0o644)?;
        }
    }
    Ok(())
}

impl Systemd {
    fn home(&self) -> PathBuf {
        PathBuf::from(home(self.project()))
    }

    /// The names of the services that are installed, from the files of their units.
    pub fn installed(&self) -> Vec<String> {
        let begin = format!("{}-", self.project());
        let mut names: Vec<String> = std::fs::read_dir(UNITS)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let service = name.strip_prefix(&begin)?.strip_suffix(".service")?;
                service.starts_with("rust-").then(|| service.to_string())
            })
            .collect();
        names.sort();
        names
    }

    /// Where the version that is in place answers. It may have other services than the
    /// checkout.
    pub fn port_of(&self, service: &str) -> Option<u16> {
        let file = self.home().join(format!("settings/{service}.env"));
        std::fs::read_to_string(file)
            .ok()?
            .lines()
            .find_map(|line| line.strip_prefix("METRICS_PORT=\"")?.strip_suffix('"'))?
            .parse()
            .ok()
    }

    fn unit_names(&self, services: &[String]) -> Vec<String> {
        services
            .iter()
            .map(|service| format!("{}-{service}.service", self.project()))
            .collect()
    }

    fn act_on(&self, words: &[&str], units: &[String]) -> Result<()> {
        if units.is_empty() {
            return Ok(());
        }
        let mut all = words.to_vec();
        all.extend(units.iter().map(String::as_str));
        self.act(&all)
    }

    /// Everything of the new version, next to the one that runs.
    fn prepare(&self, units: &[Unit]) -> Result<()> {
        let from = PathBuf::from(self.particulars.get("PROGRAMS"));
        let missing: Vec<&str> = units
            .iter()
            .map(|unit| unit.program.as_str())
            .filter(|program| !from.join(program).is_file())
            .collect();
        if !missing.is_empty() {
            return Err(
                failed(format!("{} has no {}", shown(&from), missing.join(", ")))
                    .next("Build them: cargo build --release --locked --workspace --bins"),
            );
        }
        let home = self.home();
        if self.runner.dry {
            self.runner.screen.say(format!(
                "   would copy {} programs to {}, and keep the version that runs in {}/before",
                units.len(),
                shown(&home),
                shown(&home)
            ));
            return Ok(());
        }
        let next = home.join("next");
        let root = &self.place.root;
        at(
            "copying the programs",
            (|| {
                if next.exists() {
                    std::fs::remove_dir_all(&next)?;
                }
                make_directory(&home)?;
                for part in ["bin", "settings", "units"] {
                    make_directory(&next.join(part))?;
                }
                close(&next, 0o700)?;
                close(&next.join("settings"), 0o700)?;
                for unit in units {
                    let program = next.join("bin").join(&unit.program);
                    copy_file(&from.join(&unit.program), &program, 0o755)?;
                }
                make_directory(&next.join("database/sql"))?;
                copy_directory(&root.join("assets"), &next.join("assets"))?;
                for part in ["database/scripts", "database/sql/steps"] {
                    copy_directory(&root.join(part), &next.join(part))?;
                }
                Ok(())
            })(),
        )?;
        let project = self.project();
        for unit in units {
            write_private(
                &next.join(format!("settings/{}.env", unit.service)),
                &unit.environment_file(project),
            )?;
            write_private(
                &next.join("units").join(unit.name(project)),
                &unit.file(project),
            )?;
        }
        Ok(())
    }

    /// Tells systemd about the version that is in place. A service that it does not have
    /// goes.
    fn use_units(&self) -> Result<()> {
        if self.runner.dry {
            self.runner
                .screen
                .say(format!("   would write the units to {UNITS}"));
            return Ok(());
        }
        let from = self.home().join("units");
        let mut gone = self.unit_names(&self.installed());
        gone.retain(|unit| !from.join(unit).is_file());
        self.act_on(&["disable", "--now", "--quiet"], &gone)?;
        for unit in &gone {
            at(
                format!("deleting {unit}"),
                std::fs::remove_file(Path::new(UNITS).join(unit)),
            )?;
        }
        at(
            "writing the units",
            (|| {
                for entry in std::fs::read_dir(&from)? {
                    let entry = entry?;
                    let to = Path::new(UNITS).join(entry.file_name());
                    copy_file(&entry.path(), &to, 0o644)?;
                }
                Ok(())
            })(),
        )?;
        let target = Path::new(UNITS).join(self.target());
        write_private(
            &target,
            &format!(
                "# Made by the command universus.\n[Unit]\nDescription=Universus ({})\n\n[Install]\nWantedBy=multi-user.target\n",
                self.project()
            ),
        )?;
        close_to_others(&target, 0o644)?;
        self.act(&["daemon-reload"])?;
        self.act_on(&["enable", "--quiet"], &self.unit_names(&self.installed()))
    }

    fn wait_for(&self, services: &[String]) -> Result<()> {
        if self.runner.dry {
            return Ok(());
        }
        let mut waiting: Vec<&String> = services.iter().collect();
        for _ in 0..120 {
            waiting.retain(|service| {
                !self
                    .port_of(service)
                    .is_some_and(|port| answers(port, "/ready"))
            });
            if waiting.is_empty() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
            unless_stopped()?;
        }
        let names: Vec<&str> = waiting.iter().map(|name| name.as_str()).collect();
        Err(
            failed(format!("not ready after two minutes: {}", names.join(", ")))
                .next(format!("Run: universus logs {}", names[0])),
        )
    }

    /// Everything but the player site, and that when the rest is ready.
    fn start_all(&self) -> Result<()> {
        let all = self.installed();
        let inner: Vec<String> = all.iter().filter(|name| *name != FRONT).cloned().collect();
        // Of a service that fails, systemd tells here already; the wait names it.
        self.act_on(&["start"], &self.unit_names(&inner))?;
        self.wait_for(&inner)
    }

    fn open(&self) -> Result<()> {
        if !self.runner.dry {
            self.place
                .remember(|memory| memory["under_way"]["step"] = json!("open"))?;
        }
        self.act(&["enable", "--now", "--quiet", &self.target()])?;
        self.wait_for(&self.installed())
    }

    /// Also not after a restart of the machine: then half a version would let players in.
    fn close(&self) -> Result<()> {
        if Path::new(UNITS).join(self.target()).exists() {
            self.act(&["disable", "--now", "--quiet", &self.target()])?;
        }
        self.act_on(&["stop"], &self.unit_names(&self.installed()))
    }

    /// Changes the database, puts the version in place and starts it, all but the site.
    fn bring_in(&self, database: &Runner, keep: bool) -> Result<()> {
        let screen = &self.runner.screen;
        screen.step("Changing the database");
        for script in ["migrate-db.sh", "service-role.sh"] {
            let path = format!("database/scripts/{script}");
            if self.runner.dry {
                self.runner.show("sh", &[&path]);
                continue;
            }
            // It writes a line for every table, so only what went wrong is shown.
            let output = database.look("sh", &[&path])?;
            if !output.worked {
                return Err(failed(format!("{script} failed:\n{}", reason(&output))));
            }
        }
        if !self.runner.dry {
            at(
                "putting the programs in place",
                put_in_place(&self.home(), keep),
            )?;
        }
        self.use_units()?;
        screen.step("Starting");
        self.start_all()
    }

    pub fn deploy(&self, renew_tokens: bool) -> Result<Value> {
        let screen = &self.runner.screen;
        screen.step("Checking the machine");
        self.check_machine()?;
        self.must_be_root()?;
        if EnvFile::read(&self.place.env())?.is_none() {
            if self.runner.dry {
                screen.say(
                    "   would make .env and secrets/, and stop so that you can create the database",
                );
                return Ok(json!({ "ok": true, "dryRun": true }));
            }
            self.make_secrets()?;
            return Err(Failure::new(Code::NotSetUp, "made .env and secrets/ with new random passwords. PostgreSQL and the message broker must know them now")
                .next("Create the accounts as docs/server-admin/command.md says, then run: universus deploy"));
        }
        if renew_tokens {
            self.renew_tokens()?;
        }
        let env = self.env()?;
        let units = self.units(&env)?;
        let database = self.database(&env);
        if !database
            .look("psql", &["-X", "-At", "-c", "SELECT 1"])?
            .worked
        {
            return Err(failed("PostgreSQL does not let us in on 127.0.0.1 with POSTGRES_USER, POSTGRES_PASSWORD and POSTGRES_DB from .env")
                .next("docs/server-admin/command.md says how to create them"));
        }
        needs::all_there(&needs::of_units(&units), &self.runner)?;
        self.prepare(&units)?;

        let memory = self.place.memory();
        // A run that was stopped before players were let in is taken up again.
        let goes_on = memory["under_way"]["step"] == "start";
        // Its dump stays the one to go back to: now the database may be half changed.
        let run = if goes_on {
            self.close()?;
            if memory["under_way"]["half_back"] == true {
                self.put_database_back(&database, &memory["under_way"])?;
            }
            memory["under_way"].clone()
        } else {
            self.close_and_store(&database, &memory["version"])?
        };
        let (from, dump, before) = (&run["from"], &run["dump"], &run["steps"]);
        let had_version = from.is_string();
        if let Err(failure) = self.bring_in(&database, had_version) {
            return Err(self.after_failure(failure, had_version));
        }
        let head = Git::new(&self.runner).head();
        if !self.runner.dry {
            self.place.remember(|memory| {
                memory["version"] = json!(head);
                memory["before"] = if had_version {
                    json!({ "version": from, "dump": dump, "steps": before })
                } else {
                    Value::Null
                };
            })?;
        }
        self.open()?;
        self.finished()?;
        if self.runner.dry {
            screen.step("Nothing was changed");
            return Ok(json!({ "ok": true, "dryRun": true }));
        }
        screen.step(format!(
            "The game runs. The proxy must forward {} to http://127.0.0.1:3005, with websockets",
            self.particulars.get("SITE_URL")
        ));
        screen.say(
            "NOTE: backups are yours without containers; docs/server-admin/command.md says how",
        );
        Ok(json!({ "ok": true, "dryRun": false, "version": head, "dump": dump }))
    }

    fn finished(&self) -> Result<()> {
        if self.runner.dry {
            return Ok(());
        }
        self.place
            .remember(|memory| memory["under_way"] = Value::Null)
    }

    /// Stops the game and notes what to go back to. If that fails, the game goes on.
    fn close_and_store(&self, database: &Runner, version: &Value) -> Result<Value> {
        self.runner.screen.step("Stopping the game. Its data stays");
        let runs = Path::new(UNITS).join(self.target()).exists();
        self.close()?;
        let noted = self.store_database(database).and_then(|dump| {
            let run = json!({
                "command": "deploy", "step": "start", "since": now_unix(),
                "from": version, "dump": dump, "steps": steps(database)?,
            });
            if !self.runner.dry {
                // The version before the last one makes room.
                let _ = std::fs::remove_dir_all(self.home().join("before"));
                self.place.remember(|memory| {
                    memory["before"] = Value::Null;
                    memory["under_way"] = run.clone();
                })?;
            }
            Ok(run)
        });
        noted.map_err(|failure| {
            go_on();
            if runs
                && self
                    .act(&["enable", "--now", "--quiet", &self.target()])
                    .and_then(|()| self.wait_for(&self.installed()))
                    .is_ok()
            {
                return Failure {
                    message: format!("{}. The game runs on as before", failure.message),
                    ..failure
                };
            }
            failure
        })
    }

    fn store_database(&self, database: &Runner) -> Result<String> {
        let dumps = self.place.make_private()?.join("dumps");
        let dump = dumps.join(format!("{}.dump", utc(now_unix()).replace(['-', ':'], "")));
        self.runner
            .screen
            .step(format!("Storing the database in {}", shown(&dump)));
        if !self.runner.dry {
            at(
                "making .deploy.local/dumps",
                std::fs::create_dir_all(&dumps),
            )?;
            close_to_others(&dumps, 0o700)?;
        }
        database
            .act(
                "storing the database",
                "pg_dump",
                &["-Fc", "-f", &shown(&dump)],
            )
            .map_err(|failure| {
                // Half a dump must not look like a whole one.
                let _ = std::fs::remove_file(&dump);
                failure.next("Correct what PostgreSQL says above, for example a full disk; then run: universus deploy")
            })?;
        Ok(shown(&dump))
    }

    fn after_failure(&self, failure: Failure, had_version: bool) -> Failure {
        if self.runner.dry {
            return failure;
        }
        go_on();
        if failure.code == Code::Interrupted {
            return Failure {
                message: format!(
                    "{}. The site is closed, and the data is safe",
                    failure.message
                ),
                ..failure
            }
            .next(if had_version {
                "universus deploy goes on, universus rollback goes back"
            } else {
                "universus deploy goes on"
            });
        }
        let message = format!("the new version did not start: {}", failure.message);
        if !had_version {
            return Failure { message, ..failure }
                .next("Correct what the message names, then run: universus deploy");
        }
        self.runner
            .screen
            .step("The new version did not start. Going back");
        match self.go_back() {
            Ok(_) => Failure::new(
                Code::WentBack,
                format!("{message}\nThe version before runs again, and nothing was lost. The code in the folder is still the new one"),
            )
            .next(
                failure
                    .next
                    .unwrap_or_else(|| "The message says why. Correct it, then run: universus deploy".into()),
            ),
            Err(also) => failed(format!(
                "{message}\nGoing back did not work either: {}\nThe site is closed, and the data is safe",
                also.message
            ))
            .next(
                also.next
                    .unwrap_or_else(|| "universus rollback tries again".into()),
            ),
        }
    }

    /// Until it is through, `half_back` is noted: a database that is half there may
    /// already have all its steps.
    fn put_database_back(&self, database: &Runner, run: &Value) -> Result<()> {
        let note = |half: bool| {
            if self.runner.dry {
                return Ok(());
            }
            self.place
                .remember(|memory| memory["under_way"]["half_back"] = json!(half))
        };
        let dump = run["dump"].as_str().unwrap_or_default();
        self.runner.screen.step("Putting the database back");
        note(true)?;
        database
            .act_quietly(
                "putting the database back",
                "bash",
                &["-c", PUT_BACK, "put-back", dump],
            )
            .map_err(|failure| {
                failure.next(format!(
                    "Correct what the message names, then run: universus rollback. The database from before is in {dump}"
                ))
            })?;
        // DROP OWNED also took the role of the services out of the one with the rights.
        database.act_quietly(
            "letting the services in again",
            "sh",
            &["database/scripts/service-role.sh"],
        )?;
        note(false)
    }

    /// From a run that did not let players in. Nobody played, so the database can be what
    /// it was.
    fn go_back(&self) -> Result<Value> {
        let run = self.place.memory()["under_way"].clone();
        let database = self.database(&self.env()?);
        self.close()?;
        if run["half_back"] == true || json!(steps(&database)?) != run["steps"] {
            self.put_database_back(&database, &run)?;
        }
        if !self.runner.dry {
            at("putting the old programs back", take_back(&self.home()))?;
        }
        self.use_units()?;
        self.start_all()?;
        self.open()?;
        if !self.runner.dry {
            self.place.remember(|memory| {
                memory["version"] = run["from"].clone();
                memory["before"] = Value::Null;
                memory["under_way"] = Value::Null;
            })?;
        }
        Ok(json!({ "ok": true, "dryRun": self.runner.dry, "version": run["from"] }))
    }

    /// Only the programs, because players have played since. The database is of the
    /// person who runs the machine.
    pub fn rollback(&self) -> Result<Value> {
        self.must_be_root()?;
        let memory = self.place.memory();
        let screen = &self.runner.screen;
        if memory["under_way"]["step"] == "start" {
            if !memory["under_way"]["from"].is_string() {
                return Err(
                    Failure::new(Code::NotSetUp, "there was no version before this one")
                        .next("universus deploy goes on"),
                );
            }
            screen.say("The last deploy did not come to its end. Programs and database become what they were before it.");
            screen.confirm("Go back now?")?;
            return self.go_back();
        }
        let before = memory["before"].clone();
        if !self.home().join("before/bin").is_dir() || !before.is_object() {
            return Err(Failure::new(
                Code::NotSetUp,
                "there is no version before this one",
            ));
        }
        if json!(steps(&self.database(&self.env()?))?) != before["steps"] {
            let dump = before["dump"].as_str().unwrap_or("the dump from before");
            return Err(failed("the last deploy changed the database, and the version before does not know the new form. Nothing was changed")
                .next(format!("Better correct the fault and deploy again. The database from before is in {dump}: with it, everything since then is lost. If you put it back yourself, run: universus rollback")));
        }
        screen.say("The programs of the version before come back. The database stays as it is.");
        screen.confirm("Go back now?")?;
        self.close()?;
        if !self.runner.dry {
            at("putting the old programs back", take_back(&self.home()))?;
            self.place.remember(|memory| {
                memory["version"] = before["version"].clone();
                memory["before"] = Value::Null;
            })?;
        }
        self.use_units()?;
        self.start_all()?;
        self.open()?;
        self.finished()?;
        Ok(json!({ "ok": true, "dryRun": self.runner.dry, "version": before["version"] }))
    }

    pub fn uninstall(&self, name: Option<&str>) -> Result<Value> {
        self.must_be_root()?;
        let project = self.project();
        let screen = &self.runner.screen;
        let units = self.unit_names(&self.installed());
        let home = self.home();
        if units.is_empty() && !home.exists() {
            return Err(Failure::new(
                Code::NotSetUp,
                format!("there is nothing of {project} here"),
            ));
        }
        screen.say(format!(
            "This deletes {} units of systemd and {}.",
            units.len(),
            shown(&home)
        ));
        screen.say(
            "It keeps PostgreSQL with all its data, the message broker, the checkout with .deploy.local/dumps, .env and secrets/.",
        );
        if self.runner.dry {
            return Ok(json!({ "ok": true, "dryRun": true, "units": units }));
        }
        screen.confirm_name(project, name)?;
        let mut all = units.clone();
        if Path::new(UNITS).join(self.target()).exists() {
            all.push(self.target());
        }
        self.act_on(&["disable", "--now", "--quiet"], &all)?;
        for unit in &all {
            at(
                format!("deleting {unit}"),
                std::fs::remove_file(Path::new(UNITS).join(unit)),
            )?;
        }
        if home.exists() {
            at(
                format!("deleting {}", shown(&home)),
                std::fs::remove_dir_all(&home),
            )?;
        }
        self.act(&["daemon-reload"])?;
        self.place.remember(|memory| *memory = json!({}))?;
        screen.step(format!("{project} is gone. Its database is still there"));
        Ok(json!({ "ok": true, "units": units }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::tests::Scratch;

    fn version(directory: &Path, parts: &[&str], text: &str) {
        for part in parts {
            std::fs::create_dir_all(directory.join(part)).unwrap();
            std::fs::write(directory.join(part).join("file"), text).unwrap();
        }
    }

    fn there(home: &Path) -> Vec<String> {
        PARTS
            .iter()
            .map(|part| std::fs::read_to_string(home.join(part).join("file")).unwrap_or_default())
            .collect()
    }

    #[test]
    fn the_failed_statement_is_named_and_not_the_notices() {
        let output = |text: &str| Output {
            worked: false,
            text: text.into(),
            errors: "NOTICE:  there already\nDatabase migrations failed".into(),
        };
        let found = reason(&output("BEGIN\npsql:9.sql:1: ERROR:  division by zero\n"));
        assert_eq!(found, "psql:9.sql:1: ERROR:  division by zero");
        assert!(reason(&output("BEGIN\n")).ends_with("Database migrations failed"));
    }

    #[test]
    fn a_version_comes_and_goes_whole() {
        let scratch = Scratch::new("versions");
        let home = &scratch.0;
        version(&home.join("next"), &PARTS, "one");
        put_in_place(home, false).unwrap();
        assert_eq!(there(home), ["one"; 5]);
        assert!(!home.join("before").exists());
        version(&home.join("next"), &PARTS, "two");
        put_in_place(home, true).unwrap();
        assert_eq!(there(home), ["two"; 5]);
        assert_eq!(there(&home.join("before")), ["one"; 5]);
        take_back(home).unwrap();
        assert_eq!(there(home), ["one"; 5]);
        assert!(!home.join("before").exists());
    }

    #[test]
    fn a_run_that_was_stopped_never_loses_the_version_that_ran() {
        let scratch = Scratch::new("half-versions");
        let home = &scratch.0;
        // Stopped after two parts: these are in `before`, the others still in place.
        version(&home.join("before"), &PARTS[..2], "one");
        version(home, &PARTS[..2], "two");
        version(home, &PARTS[2..], "one");
        version(&home.join("next"), &PARTS, "three");
        put_in_place(home, true).unwrap();
        assert_eq!(there(home), ["three"; 5]);
        assert_eq!(there(&home.join("before")), ["one"; 5]);
        // Stopped there and taken back instead.
        version(&home.join("before"), &PARTS[..3], "one");
        std::fs::remove_dir_all(home.join("before").join(PARTS[4])).unwrap();
        version(home, &PARTS[4..], "one");
        take_back(home).unwrap();
        assert_eq!(there(home), ["one"; 5]);
    }
}
