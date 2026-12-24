//! Backups. The scripts in the containers and scripts/backup/recover.sh do the work.

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use crate::compose::Compose;
use crate::deploy::Deploy;
use crate::failure::{failed, usage, Code, Failure, Result};
use crate::run::{shown, unless_stopped, Output};
use crate::screen::{bytes, duration, now_unix, utc};
use crate::words::Call;

const SCRIPTS: &str = "/opt/universus/database/scripts/backup";

/// Name, what it is, when, and bytes, one line per file of a backup.
const LIST: &str = r#"cd /backup || exit 1
for base in */*/base/*Z; do
    [ -f "$base/manifest" ] || continue
    echo "whole ${base%%/*} ${base##*/} $(($(du -sk "$base" | cut -f1) * 1024))"
done
for dump in $(find . -type f -name '*.dump*' ! -name '*.partial'); do
    echo "before-update $(echo "$dump" | cut -d/ -f2) $(date -u -r "$dump" +%Y%m%dT%H%M%SZ) $(stat -c %s "$dump")"
done"#;

fn in_container(compose: &Compose, arguments: &[&str]) -> Result<Output> {
    let mut all = vec!["exec", "-T", "backup"];
    all.extend(arguments);
    let output = compose.compose_look(&all)?;
    let running = compose.compose_look(&["ps", "--status", "running", "--services"])?;
    if !running.text.lines().any(|name| name == "backup") {
        return Err(
            Failure::new(Code::NotSetUp, "the backup service does not run")
                .next("Run: universus start"),
        );
    }
    Ok(output)
}

/// 20261224T033000Z -> 2026-12-24T03:30:00Z
fn moment(name: &str) -> String {
    if name.len() != 16 || !name.is_ascii() {
        return name.to_string();
    }
    format!(
        "{}-{}-{}T{}:{}:{}Z",
        &name[..4],
        &name[4..6],
        &name[6..8],
        &name[9..11],
        &name[11..13],
        &name[13..15]
    )
}

/// When, which server, what kind, and bytes; the oldest first.
type Backup = (String, String, String, u64);

/// The first moment that every one of these servers can go back to.
fn earliest(found: &[Backup], only: Option<&str>) -> Option<String> {
    let mut first: Vec<(&str, &str)> = Vec::new();
    for (time, server, kind, _) in found {
        let wanted = only.is_none_or(|only| only.split(',').any(|name| name == server));
        if kind == "whole" && wanted && !first.iter().any(|(known, _)| known == server) {
            first.push((server, time));
        }
    }
    first
        .iter()
        .map(|(_, time)| *time)
        .max()
        .map(str::to_string)
}

fn stored(compose: &Compose) -> Result<Vec<Backup>> {
    let output = in_container(compose, &["sh", "-c", LIST])?;
    if !output.worked {
        return Err(failed(format!(
            "the backups cannot be listed:\n{}",
            output.why()
        )));
    }
    let mut found: Vec<Backup> = output
        .text
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (kind, server, time) = (words.next()?, words.next()?, words.next()?);
            Some((
                moment(time),
                server.to_string(),
                kind.to_string(),
                words.next()?.parse().ok()?,
            ))
        })
        .collect();
    found.sort();
    Ok(found)
}

fn list(compose: &Compose) -> Result<Value> {
    let found = stored(compose)?;
    let screen = &compose.runner.screen;
    if found.is_empty() {
        screen.say("There is no backup yet. The first one is made soon after the first start, or now with: universus backup now");
    } else {
        let rows: Vec<Vec<String>> = found
            .iter()
            .map(|(time, server, kind, size)| {
                vec![time.clone(), server.clone(), kind.clone(), bytes(*size)]
            })
            .collect();
        screen.table(&["MADE", "SERVER", "KIND", "SIZE"], &rows);
        screen.say("Changes since then are in the archive as well, so every moment after the first whole backup can be restored.");
    }
    Ok(
        json!({ "backups": found.iter().map(|(time, server, kind, size)| json!({
        "made": time, "server": server, "kind": kind, "bytes": size,
    })).collect::<Vec<_>>() }),
    )
}

/// Whether all is well, and the lines that say what is not.
pub fn state(compose: &Compose) -> Result<(bool, Vec<String>)> {
    let output = in_container(compose, &[&format!("{SCRIPTS}/check.sh")])?;
    let lines = output
        .text
        .lines()
        .chain(output.errors.lines())
        .map(str::to_string);
    Ok((
        output.worked,
        lines.filter(|line| !line.trim().is_empty()).collect(),
    ))
}

/// The service looks once a minute whether a backup is due. We make it due.
fn now(compose: &Compose) -> Result<Value> {
    let screen = &compose.runner.screen;
    let read = "cd /backup/status && for n in $(ls | sed -n 's/\\.seen$//p'); do echo \"$n $(cat $n.success 2>/dev/null || echo 0) $(cat $n.failure 2>/dev/null || echo 0)\"; done";
    let states = || -> Result<Vec<(String, i64, i64)>> {
        let output = in_container(compose, &["sh", "-c", read])?;
        Ok(output
            .text
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                Some((
                    words.next()?.to_string(),
                    words.next()?.parse().ok()?,
                    words.next()?.parse().ok()?,
                ))
            })
            .collect())
    };
    let before = states()?;
    if before.is_empty() {
        return Err(
            failed("the backup service knows no database yet, or backups are off")
                .next("Run: universus backup check"),
        );
    }
    let names: Vec<&str> = before.iter().map(|(name, ..)| name.as_str()).collect();
    if compose.runner.dry {
        screen.say(format!(
            "   would make a whole backup of {}",
            names.join(", ")
        ));
        return Ok(json!({ "ok": true, "dryRun": true }));
    }
    let clock = in_container(compose, &["date", "+%s"])?
        .text
        .trim()
        .parse()
        .unwrap_or_else(|_| now_unix());
    screen.step(format!("Making a whole backup of {}", names.join(", ")));
    // tried: a failed attempt is otherwise repeated only after an hour.
    let due = "cd /backup/status && for n in $(ls | sed -n 's/\\.seen$//p'); do echo 0 >$n.success; echo 0 >$n.tried; done";
    if !in_container(compose, &["sh", "-c", due])?.worked {
        return Err(failed("the backup service cannot write to its directory")
            .next("Run: universus backup check"));
    }
    // A large database takes long. The service goes on, whatever happens here.
    for _ in 0..4_320 {
        std::thread::sleep(Duration::from_secs(5));
        unless_stopped().map_err(|failure| {
            failure.next("The backup goes on by itself; see: universus backup check")
        })?;
        let after = states()?;
        if let Some((name, ..)) = after.iter().find(|(_, _, failure)| *failure >= clock) {
            let log = in_container(
                compose,
                &["tail", "-n", "8", &format!("/backup/status/{name}.log")],
            )?;
            return Err(
                failed(format!("the backup of {name} failed:\n{}", log.why()))
                    .next("Run: universus doctor"),
            );
        }
        if after.iter().all(|(_, success, _)| *success >= clock) {
            screen.step("The backup is stored");
            return Ok(json!({ "ok": true, "servers": names }));
        }
    }
    Err(failed("the backup was not through after six hours").next("See: universus logs backup"))
}

fn is_moment(text: &str) -> bool {
    text.len() == 20
        && text
            .bytes()
            .zip("0000-00-00T00:00:00Z".bytes())
            .all(|(got, form)| {
                if form == b'0' {
                    got.is_ascii_digit()
                } else {
                    got == form
                }
            })
}

fn restore(compose: &Compose, call: &Call) -> Result<Value> {
    let screen = &compose.runner.screen;
    let deploy = Deploy { compose };
    let going_on = call.has("--continue");
    let only: Vec<&str> = call
        .value("--only")
        .map(|names| vec!["--only", names])
        .unwrap_or_default();
    let to = call.value("--to").unwrap_or("newest");
    if to != "newest" && !is_moment(to) {
        return Err(usage(
            "--to must be a time in UTC like 2026-12-22T18:30:00Z",
        ));
    }
    if !going_on {
        let identity = call.value("--identity").ok_or_else(|| {
            usage("--identity must name the file with your private key, backup-key.txt").next(
                "It is in your safe place; the key belongs on this machine only while you restore",
            )
        })?;
        if !crate::compose::is_filled(Path::new(identity)) {
            return Err(usage(format!("{identity} is not there, or empty")));
        }
        if to != "newest" {
            // Times of one length, so the order of the text is that of the time.
            if to > utc(now_unix()).as_str() {
                return Err(usage("--to is in the future; it is a time in UTC"));
            }
            // On a new machine nothing runs yet that could be asked; the script checks it.
            let first = stored(compose)
                .ok()
                .and_then(|found| earliest(&found, call.value("--only")));
            if let Some(first) = first.filter(|first| to < first.as_str()) {
                return Err(failed(format!(
                    "there is no whole backup from before {to}. Nothing was touched"
                ))
                .next(format!("The first moment to go back to is {first}")));
            }
        }
        let identity =
            std::fs::canonicalize(identity).map_or(identity.to_string(), |path| shown(&path));
        screen.say(format!(
            "The game stops, and its database goes back to {}.",
            if to == "newest" {
                "the newest state that is stored"
            } else {
                to
            }
        ));
        screen.say("What players did after that moment is lost. Payments, sent mail and erased accounts are carried over.");
        screen.say("The databases of now are kept until: universus backup clean");
        screen.confirm("Restore now?")?;
        if !compose.runner.dry {
            compose.place.make_private()?;
            compose
                .place
                .remember(|memory| memory["restore"] = json!({ "to": to, "since": now_unix() }))?;
        }
        deploy.close()?;
        let mut arguments = vec!["restore", "--to", to, "--identity", &identity];
        arguments.extend(&only);
        deploy.recover(&arguments).map_err(|failure| {
            failure.next("The messages above say in what state the databases are. The same command can be run again. If they are unchanged, universus start opens the game as it was")
        })?;
    }
    for step in ["settle", "release"] {
        let mut arguments = vec![step];
        arguments.extend(&only);
        deploy.recover(&arguments).map_err(|failure| Failure {
            message: format!(
                "{}. The database is restored, but the game stays closed",
                failure.message
            ),
            next: Some(
                "Solve what is named above, then run: universus backup restore --continue"
                    .to_string(),
            ),
            ..failure
        })?;
    }
    if !compose.runner.dry {
        compose
            .place
            .remember(|memory| memory["old_database_kept"] = json!(true))?;
    }
    deploy.start_and_open()?;
    screen.step("The game runs on the restored database");
    screen.say("Read \"todo\" above. Then take the private key off this machine, and within 30 days run: universus backup clean");
    Ok(json!({ "ok": true, "dryRun": compose.runner.dry, "to": to }))
}

/// The answer and whether a check found something.
pub fn run(compose: &Compose, call: &Call) -> Result<(Value, i32)> {
    let screen = &compose.runner.screen;
    let answer = match call.word.name {
        "backup now" => now(compose)?,
        "backup list" => list(compose)?,
        "backup check" => {
            let (well, lines) = state(compose)?;
            for line in &lines {
                screen.say(line);
            }
            let code = if well { 0 } else { Code::Problems as i32 };
            return Ok((json!({ "ok": well, "messages": lines }), code));
        }
        "backup restore" => {
            compose.must_be_here()?;
            restore(compose, call)?
        }
        _ => {
            screen.confirm("Delete the databases from before the last restore? There is no way back to them then.")?;
            let mut arguments = vec!["clean"];
            arguments.extend(
                call.value("--only")
                    .map(|names| ["--only", names])
                    .into_iter()
                    .flatten(),
            );
            Deploy { compose }.recover(&arguments)?;
            if !compose.runner.dry {
                compose
                    .place
                    .remember(|memory| memory["old_database_kept"] = Value::Null)?;
            }
            json!({ "ok": true, "dryRun": compose.runner.dry })
        }
    };
    Ok((answer, 0))
}

/// "3 hours ago", for the status.
pub fn last(compose: &Compose) -> Option<String> {
    let read = "cat /backup/status/*.success 2>/dev/null | sort -n | head -n 1";
    let time: i64 = in_container(compose, &["sh", "-c", read])
        .ok()?
        .text
        .trim()
        .parse()
        .ok()?;
    Some(if time == 0 {
        "none yet".to_string()
    } else {
        format!("{} ago ({})", duration(now_unix() - time), utc(time))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_checked_before_anything_stops() {
        assert!(is_moment("2026-12-22T18:30:00Z"));
        for wrong in [
            "2026-12-22",
            "2026-12-22 18:30:00Z",
            "2026-12-22T18:30:00+01",
            "yesterday",
        ] {
            assert!(!is_moment(wrong), "{wrong}");
        }
        assert_eq!(moment("20261224T033000Z"), "2026-12-24T03:30:00Z");
        assert_eq!(moment("odd"), "odd");
    }

    #[test]
    fn the_first_moment_is_one_that_every_server_has() {
        let one = |time: &str, server: &str, kind: &str| {
            (time.to_string(), server.to_string(), kind.to_string(), 1)
        };
        let found = [
            one("2026-12-20T00:00:00Z", "main", "before-update"),
            one("2026-12-21T00:00:00Z", "main", "whole"),
            one("2026-12-22T00:00:00Z", "shard-2", "whole"),
            one("2026-12-23T00:00:00Z", "main", "whole"),
        ];
        assert_eq!(
            earliest(&found, None).as_deref(),
            Some("2026-12-22T00:00:00Z")
        );
        assert_eq!(
            earliest(&found, Some("main")).as_deref(),
            Some("2026-12-21T00:00:00Z")
        );
        assert_eq!(earliest(&found[..1], None), None);
    }
}
