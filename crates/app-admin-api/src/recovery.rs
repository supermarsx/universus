//! `app-admin-api recovery ...`: the steps between a restored database and
//! opening the game again. scripts/backup/recover.sh calls them in order.

use adapter_provider_payments::{environment_setting, Gateways};
use anyhow::{bail, Context, Result};
use platform_db::{CommunicationEvidenceKey, Database, Restore, ShardNumbers, WaitingRestore};
use serde_json::{json, Value};
use std::net::{IpAddr, ToSocketAddrs};
use std::time::{Duration, SystemTime};

pub const USAGE: &str = "\
usage: app-admin-api recovery <command>

  settle    bring restored databases into line with what happened after the
            chosen moment: payments, refunds, mail, erased accounts, numbers.
            Everybody has to sign in again, also at databases that were not
            restored; nothing else changes there
  check     compare the directory of names with the shards; repairs what it can
  release   let the services in again; refused before settle and check are done

Every command can be repeated. It prints a report and fails if something is left
that must not wait. The addresses are those of the owner of the tables:

  SHARD_OWNER_DATABASES   shard-1=postgres://...;shard-2=postgres://...
  DIRECTORY_OWNER_DATABASE_URL   empty if the first shard holds the directory
  LOST_HOST_FORMAT, LOST_DATABASE_FORMAT   where the same databases are as they
                          were in the end, as a pattern like old-{}; without
                          them everything unclear is settled carefully
  COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 and the settings of the payment gateways";

struct ShardToSettle {
    name: String,
    database: Database,
    /// As it was in the end.
    lost: Option<Database>,
}

type Shards = Vec<ShardToSettle>;

struct Waiting {
    restore: WaitingRestore,
    /// The time that no copy tells about. `None` if there is no such time.
    unknown: Option<Duration>,
}

impl ShardToSettle {
    /// The restore that is not released yet, if this one was restored.
    async fn waiting(&self) -> Result<Option<Waiting>> {
        let restore = self
            .database
            .waiting_restore()
            .await
            .map_err(anyhow::Error::msg)
            .with_context(|| self.name.clone())?;
        let Some(restore) = restore else {
            return Ok(None);
        };
        let known_until = match &self.lost {
            None => restore.restored_to,
            // After a rollback it is the database itself, with everything.
            Some(_) if setting("LOST_HOST_FORMAT").is_none() => restore.lost_until,
            Some(lost) => lost
                .lost_state_reaches()
                .await
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("{} as it was", self.name))?
                .unwrap_or(restore.restored_to),
        };
        let is_whole = known_until >= restore.lost_until && self.lost.is_some();
        Ok(Some(Waiting {
            restore,
            unknown: (!is_whole).then(|| {
                restore
                    .lost_until
                    .duration_since(known_until)
                    .unwrap_or_default()
            }),
        }))
    }
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn connect(name: &str, url: &str) -> Result<Database> {
    Database::from_database_url(url)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("the address of {name}"))
}

fn place(name: String, url: &str) -> Result<ShardToSettle> {
    let format = |name: &str| setting(name).filter(|format| format.contains("{}"));
    let (host, database) = (format("LOST_HOST_FORMAT"), format("LOST_DATABASE_FORMAT"));
    let lost = if host.is_some() || database.is_some() {
        let url = elsewhere(url, host.as_deref(), database.as_deref(), address_of)
            .with_context(|| format!("the address of {name} has no host or no database"))?;
        Some(connect(&format!("{name} as it was"), &url)?)
    } else {
        None
    };
    Ok(ShardToSettle {
        database: connect(&name, url)?,
        name,
        lost,
    })
}

fn databases() -> Result<Shards> {
    let variable = "SHARD_OWNER_DATABASES";
    let mut shards = Shards::new();
    for entry in setting(variable).unwrap_or_default().split(';') {
        if entry.trim().is_empty() {
            continue;
        }
        // Not quoted in the error: it holds a password.
        let (name, url) = entry
            .split_once('=')
            .with_context(|| format!("{variable} must be a list like shard-1=postgres://..."))?;
        let (name, url) = (name.trim().to_string(), url.trim());
        if shards.iter().any(|shard| shard.name == name) {
            bail!("{variable} names {name} twice");
        }
        shards.push(place(name, url)?);
    }
    Ok(shards)
}

fn address_of(host: &str) -> Option<IpAddr> {
    let mut found = (host, 5432).to_socket_addrs().ok()?;
    found.next().map(|address| address.ip())
}

/// The same address with another host and database. With TLS the copy shows the
/// certificate of the original, so the name stays and only the way there changes.
/// A copy that cannot be found keeps its own name, for the error when it is needed.
fn elsewhere(
    url: &str,
    host: Option<&str>,
    database: Option<&str>,
    find: impl Fn(&str) -> Option<IpAddr>,
) -> Option<String> {
    let (login, place) = url.rsplit_once('@')?;
    let (address, name) = place.split_once('/')?;
    let (name, mut options) = match name.split_once('?') {
        Some((name, options)) => (name, format!("?{options}")),
        None => (name, String::new()),
    };
    let (old_host, port) = match address.rsplit_once(':') {
        Some((host, port)) => (host, format!(":{port}")),
        None => (address, String::new()),
    };
    if old_host.is_empty() || name.is_empty() {
        return None;
    }
    let mut host = host.unwrap_or("{}").replace("{}", old_host);
    if host != old_host {
        if let Some(address) = find(&host) {
            let sign = if options.is_empty() { '?' } else { '&' };
            options.push_str(&format!("{sign}hostaddr={address}"));
            host = old_host.to_string();
        }
    }
    let name = database.unwrap_or("{}").replace("{}", name);
    Some(format!("{login}@{host}{port}/{name}{options}"))
}

pub async fn run(command: &[&str]) -> Result<()> {
    let shards = databases()?;
    if shards.is_empty() && matches!(command, ["settle" | "check" | "release"]) {
        bail!("SHARD_OWNER_DATABASES is required\n\n{USAGE}");
    }
    let directory = match setting("DIRECTORY_OWNER_DATABASE_URL") {
        Some(url) => Some(place("the directory".to_string(), &url)?),
        None => None,
    };
    match command {
        ["settle"] => settle(&shards, directory.as_ref()).await,
        ["check"] => check(&shards, directory.as_ref()).await,
        ["release"] => release(&shards, directory.as_ref()).await,
        _ => bail!("{USAGE}"),
    }
}

async fn settle(shards: &Shards, directory: Option<&ShardToSettle>) -> Result<()> {
    let key = setting("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64")
        .context("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 is required")?;
    let key =
        CommunicationEvidenceKey::from_base64(&key).map_err(|error| anyhow::anyhow!("{error}"))?;
    let gateways =
        Gateways::from_settings(environment_setting, &platform_auth::runtime_environment());

    // Perhaps only one of them was lost, and the others are as they were.
    let mut restores = Vec::new();
    for place in shards.iter().chain(directory) {
        restores.push(place.waiting().await?);
    }
    let Some(any) = restores.iter().flatten().next() else {
        bail!("nothing was restored, or it is released already; nothing was changed");
    };
    let everywhere = Restore {
        restored_to: any.restore.restored_to,
        lost_until: any.restore.lost_until,
        lost: None,
        erased: &[],
        evidence_key: &key,
        gateways: None,
    };

    // First, because the settling writes rows too.
    give_numbers(shards, directory, &restores).await?;

    let mut blocked = 0;
    let mut reports = Vec::new();
    for (place, waiting) in shards.iter().zip(&restores) {
        let name = &place.name;
        let Some(waiting) = waiting else {
            let closed = place
                .database
                .close_access_after_restore(&everywhere)
                .await
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("closing the access to {name}"))?;
            print(&json!({ "shard": name, "report": {
                "restored": false, "accessClosed": closed } }))?;
            reports.push(Value::Null);
            continue;
        };
        let restore = &waiting.restore;
        let erased = place
            .database
            .erased_before_the_restore()
            .await
            .map_err(anyhow::Error::msg)?;
        let mut report = place
            .database
            .settle_after_restore(&Restore {
                restored_to: restore.restored_to,
                lost_until: restore.lost_until,
                lost: place.lost.as_ref(),
                erased: &erased,
                evidence_key: &key,
                gateways: Some(&gateways),
            })
            .await
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("settling {name}"))?;
        print(&json!({ "shard": name, "report": &report }))?;
        blocked += blocking(&report);
        without_persons(&mut report);
        reports.push(report);
    }
    if directory.is_some() {
        reports.push(json!({ "directory": true }));
    }

    if blocked > 0 {
        bail!("{blocked} entries of \"todo\" marked \"blocks\" have to be solved first; then repeat this command");
    }
    let settled = shards.iter().chain(directory).zip(&restores).zip(&reports);
    for ((place, waiting), report) in settled {
        if let Some(waiting) = waiting {
            place
                .database
                .note_restore_settled(waiting.restore.id, report)
                .await
                .map_err(anyhow::Error::msg)?;
        }
    }
    Ok(())
}

/// Nobody gets a number that somebody had in the time that is lost.
async fn give_numbers(
    shards: &Shards,
    directory: Option<&ShardToSettle>,
    restores: &[Option<Waiting>],
) -> Result<()> {
    let open: Vec<Option<&Waiting>> = restores
        .iter()
        .map(|waiting| {
            waiting
                .as_ref()
                .filter(|waiting| !waiting.restore.has_numbers)
        })
        .collect();
    if open.iter().all(Option::is_none) {
        return Ok(());
    }
    for (place, waiting) in shards.iter().chain(directory).zip(&open) {
        if let Some(waiting) = waiting {
            place
                .database
                .skip_numbers_after_restore(place.lost.as_ref(), waiting.unknown)
                .await
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("the counters of {}", place.name))?;
        }
    }
    let numbers: Vec<ShardNumbers<'_>> = shards
        .iter()
        .zip(&open)
        .map(|(place, waiting)| ShardNumbers {
            shard_id: &place.name,
            database: &place.database,
            lost: waiting.and(place.lost.as_ref()),
            is_restored: waiting.is_some(),
            unknown: waiting.and_then(|waiting| waiting.unknown),
        })
        .collect();
    // The first shard holds the directory if it has no database of its own.
    let (place, waiting) = match directory {
        Some(place) => (place, open[shards.len()]),
        None => (&shards[0], open[0]),
    };
    let report = place
        .database
        .give_fresh_blocks(
            waiting.is_some(),
            waiting.and(place.lost.as_ref()),
            &numbers,
        )
        .await
        .map_err(anyhow::Error::msg)
        .context("new numbers")?;
    print(&json!({ "numbers": report }))?;
    for (place, waiting) in shards.iter().chain(directory).zip(&open) {
        if let Some(waiting) = waiting {
            place
                .database
                .note_restore_numbers(waiting.restore.id)
                .await
                .map_err(anyhow::Error::msg)?;
        }
    }
    Ok(())
}

fn print(report: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(report)?);
    Ok(())
}

async fn check(shards: &Shards, directory: Option<&ShardToSettle>) -> Result<()> {
    let named: Vec<(String, Database)> = shards
        .iter()
        .map(|shard| (shard.name.clone(), shard.database.clone()))
        .collect();
    let report = directory
        .map_or(&shards[0].database, |directory| &directory.database)
        .check_directory(&named, true)
        .await
        .map_err(anyhow::Error::msg)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    let problems = report["problems"].as_array().map_or(0, Vec::len);
    if problems > 0 {
        bail!("{problems} problems that need a person: a shard was perhaps restored to another time or under another name");
    }
    for (name, database) in every(shards, directory) {
        // The command also serves for looking at a game that runs.
        if let Some(restore) = database
            .waiting_restore()
            .await
            .map_err(anyhow::Error::msg)?
        {
            database
                .note_restore_checked(restore.id)
                .await
                .map_err(anyhow::Error::msg)
                .with_context(|| name.to_string())?;
        }
    }
    Ok(())
}

async fn release(shards: &Shards, directory: Option<&ShardToSettle>) -> Result<()> {
    let mut restores = Vec::new();
    for (name, database) in every(shards, directory) {
        // One that was released by an attempt that broke off is fine.
        let Some(restore) = database
            .waiting_restore()
            .await
            .map_err(anyhow::Error::msg)?
        else {
            println!("{name}: nothing to release");
            continue;
        };
        if !restore.is_settled || !restore.is_checked {
            bail!("{name}: run settle and check first");
        }
        restores.push((name, database, restore));
    }
    if let Some(first) = restores.first() {
        if let Some((name, ..)) = restores
            .iter()
            .find(|(_, _, restore)| hours_apart(restore.restored_to, first.2.restored_to))
        {
            bail!("{} and {name} were restored to different times", first.0);
        }
    }
    for (name, database, restore) in restores {
        database
            .release_restore(restore.id)
            .await
            .map_err(anyhow::Error::msg)?;
        println!("{name}: released. service-role.sh lets the services in again.");
    }
    Ok(())
}

fn every<'a>(
    shards: &'a Shards,
    directory: Option<&'a ShardToSettle>,
) -> impl Iterator<Item = (&'a str, &'a Database)> {
    shards
        .iter()
        .chain(directory)
        .map(|shard| (shard.name.as_str(), &shard.database))
}

/// A restore takes one moment for all; the dumps before an upgrade are made one
/// after the other.
fn hours_apart(one: SystemTime, other: SystemTime) -> bool {
    one.duration_since(other)
        .or_else(|_| other.duration_since(one))
        .is_ok_and(|between| between.as_secs() > 3600)
}

fn blocking(report: &Value) -> usize {
    report["todo"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["blocks"] == true)
        .count()
}

/// The report stays in the database for good, so it keeps numbers only.
fn without_persons(report: &mut Value) {
    if let Some(payments) = report["payments"]["imported"].as_object_mut() {
        payments.remove("orderIds");
    }
    for entry in report["todo"].as_array_mut().into_iter().flatten() {
        if let Some(entry) = entry.as_object_mut() {
            entry.retain(|key, _| {
                matches!(key.as_str(), "what" | "count" | "providers" | "failures")
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::elsewhere;

    #[test]
    fn the_lost_database_is_found_from_the_address() {
        let find = |name: &str| (name == "x-database-lost").then(|| [10, 0, 0, 7].into());
        let url = "postgres://postgres:p%40ss@database:5432/game?sslmode=require";
        // The name in the certificate stays.
        assert_eq!(
            elsewhere(url, Some("x-{}-lost"), None, find).unwrap(),
            "postgres://postgres:p%40ss@database:5432/game?sslmode=require&hostaddr=10.0.0.7"
        );
        assert_eq!(
            elsewhere(
                "postgres://a:b@database/game",
                Some("x-{}-lost"),
                None,
                find
            )
            .unwrap(),
            "postgres://a:b@database/game?hostaddr=10.0.0.7"
        );
        // One that is not there is never mistaken for the original.
        assert_eq!(
            elsewhere("postgres://a:b@host/game", Some("x-{}-lost"), None, find).unwrap(),
            "postgres://a:b@x-host-lost/game"
        );
        assert_eq!(
            elsewhere("postgres://a:b@host/game", None, Some("{}_old"), find).unwrap(),
            "postgres://a:b@host/game_old"
        );
        assert!(elsewhere("postgres://a:b@host", Some("{}"), None, find).is_none());
    }
}
