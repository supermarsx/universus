//! The rules in force, and their changes by staff (ANT-004).

use game_antiabuse::{Mode, Rule, RuleAction, RuleKey};
use serde_json::{json, Value};
use tokio_postgres::GenericClient;

use crate::{Database, StaffError};

pub(crate) struct RuleSet(Vec<Rule>);

pub(crate) struct RuleBook {
    pub(super) global: RuleSet,
    pub(super) scoped: std::collections::BTreeMap<i64, RuleSet>,
}

impl RuleBook {
    pub(super) fn for_world(&self, id: i64) -> &RuleSet {
        self.scoped.get(&id).unwrap_or(&self.global)
    }
}

impl RuleSet {
    pub(crate) fn get(&self, key: RuleKey) -> &Rule {
        // `current_rules` puts every key in.
        self.0
            .iter()
            .find(|rule| rule.key == key)
            .expect("every rule is loaded")
    }
}

const VERSIONS: &str =
    "SELECT universe_id, rule_key, version, mode, action, severity, window_hours, ban_hours,
        strong_evidence, params, is_reset, changed_by, reason,
        EXTRACT(EPOCH FROM changed_at)::BIGINT AS changed_at
     FROM (
        SELECT NULL::BIGINT AS universe_id, rule_key, version, mode, action, severity, window_hours, ban_hours,
          strong_evidence, params, is_reset, changed_by, reason, changed_at FROM antiabuse_rule_versions
        UNION ALL
        SELECT universe_id, rule_key, version, mode, action, severity, window_hours, ban_hours,
          strong_evidence, params, is_reset, changed_by, reason, changed_at FROM universe_antiabuse_rule_versions
     ) combined";

/// `None` if this program cannot read the row. It may still be a rule that is
/// refused today.
fn read_rule(row: &tokio_postgres::Row) -> Option<Rule> {
    let key = RuleKey::parse(row.get("rule_key"))?;
    let version = row.get("version");
    Some(
        if row.get("is_reset") && row.get::<_, Option<i64>>("universe_id").is_none() {
            Rule {
                version,
                ..Rule::default_for(key)
            }
        } else {
            Rule {
                key,
                version,
                mode: Mode::parse(row.get("mode"))?,
                action: RuleAction::parse(row.get("action"))?,
                severity: row.get("severity"),
                window_hours: row.get("window_hours"),
                ban_hours: row.get("ban_hours"),
                strong_evidence: row.get("strong_evidence"),
                params: serde_json::from_value(row.get("params")).ok()?,
            }
        },
    )
}

/// `None` if this program cannot work with the row.
fn stored_rule(row: &tokio_postgres::Row) -> Option<Rule> {
    read_rule(row).filter(|rule| rule.check().is_ok())
}

async fn latest_versions(
    client: &impl GenericClient,
) -> Result<Vec<tokio_postgres::Row>, StaffError> {
    Ok(client
        .query(
            &format!(
                "SELECT DISTINCT ON (universe_id, rule_key) * FROM ({VERSIONS}) AS versions
                 ORDER BY universe_id, rule_key, version DESC"
            ),
            &[],
        )
        .await?)
}

fn latest(
    rows: &[tokio_postgres::Row],
    world: Option<i64>,
    key: RuleKey,
) -> Option<&tokio_postgres::Row> {
    rows.iter().find(|row| {
        row.get::<_, Option<i64>>("universe_id") == world
            && row.get::<_, &str>("rule_key") == key.as_str()
    })
}

fn effective(
    rows: &[tokio_postgres::Row],
    world: Option<i64>,
    key: RuleKey,
) -> Option<&tokio_postgres::Row> {
    if world.is_some() {
        if let Some(row) = latest(rows, world, key).filter(|row| !row.get::<_, bool>("is_reset")) {
            return Some(row);
        }
    }
    latest(rows, None, key)
}

fn resolve(rows: &[tokio_postgres::Row], world: Option<i64>) -> RuleSet {
    let rules = RuleKey::ALL
        .iter()
        .map(|key| {
            let Some(row) = effective(rows, world, *key) else {
                return Rule::default_for(*key);
            };
            stored_rule(row).unwrap_or_else(|| {
                // Never guess what staff meant: a rule may ban.
                tracing::error!(
                    rule = key.as_str(),
                    "a stored rule is not valid and stays off"
                );
                Rule {
                    mode: Mode::Off,
                    version: row.get("version"),
                    ..Rule::default_for(*key)
                }
            })
        })
        .collect();
    RuleSet(rules)
}

pub(crate) async fn current_rules(client: &impl GenericClient) -> Result<RuleBook, StaffError> {
    let rows = latest_versions(client).await?;
    let mut scoped = std::collections::BTreeMap::new();
    for row in &rows {
        if let Some(id) = row
            .get::<_, Option<i64>>("universe_id")
            .filter(|_| !row.get::<_, bool>("is_reset"))
        {
            scoped.entry(id).or_insert_with(|| resolve(&rows, Some(id)));
        }
    }
    Ok(RuleBook {
        global: resolve(&rows, None),
        scoped,
    })
}

fn change_of(row: &tokio_postgres::Row) -> Value {
    json!({
        "version": row.get::<_, i32>("version"),
        "isReset": row.get::<_, bool>("is_reset"),
        "changedBy": row.get::<_, Option<i32>>("changed_by"),
        "changedAtUnix": row.get::<_, i64>("changed_at"),
        "reason": row.get::<_, String>("reason"),
    })
}

/// Adds a version. `expected` is the one that the person had on the screen.
pub(crate) async fn store_rule(
    client: &impl GenericClient,
    rule: Rule,
    expected: i32,
    is_reset: bool,
    staff_id: i32,
    reason: &str,
    scope: Option<(i64, Option<i32>)>,
) -> Result<(Rule, Rule), StaffError> {
    rule.check().map_err(StaffError::Invalid)?;
    client
        .execute(
            "SELECT pg_advisory_xact_lock(hashtext('antiabuse_rule_versions'))",
            &[],
        )
        .await?;
    let world = scope.map(|(id, _)| id);
    if let Some(id) = world {
        client
            .query_opt("SELECT id FROM universes WHERE id=$1 FOR SHARE", &[&id])
            .await?
            .ok_or(StaffError::NotFound)?;
    }
    let rows = latest_versions(client).await?;
    let before = resolve(&rows, world).get(rule.key).clone();
    let inherited =
        world.is_some() && latest(&rows, world, rule.key).is_none_or(|row| row.get("is_reset"));
    let rule = if let Some((_, global_version)) = scope.filter(|_| is_reset) {
        if inherited {
            return Err(StaffError::Conflict("no_change"));
        }
        let global = resolve(&rows, None).get(rule.key).clone();
        if global_version != Some(global.version) {
            return Err(StaffError::Conflict("rule_changed"));
        }
        global
    } else {
        rule
    };
    if before.version != expected {
        return Err(StaffError::Conflict("rule_changed"));
    }
    let after = Rule {
        version: latest(&rows, world, rule.key)
            .map(|row| row.get::<_, i32>("version"))
            .unwrap_or(if world.is_some() { 1_000_000_000 } else { 0 })
            .checked_add(1)
            .filter(|n| world.is_some() || *n <= 1_000_000_000)
            .ok_or(StaffError::Conflict("rule_changed"))?,
        ..rule
    };
    let same = Rule {
        version: before.version,
        ..after.clone()
    } == before;
    if same && !(inherited || (is_reset && world.is_some())) {
        return Err(StaffError::Conflict("no_change"));
    }
    let params = json!(after.params);
    let key = after.key.as_str();
    let mode = after.mode.as_str();
    let action = after.action.as_str();
    let mut args: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![
        &key,
        &after.version,
        &mode,
        &action,
        &after.severity,
        &after.window_hours,
        &after.ban_hours,
        &params,
        &is_reset,
        &staff_id,
        &reason,
        &after.strong_evidence,
    ];
    let sql = if world.is_some() {
        args.push(&world);
        "INSERT INTO universe_antiabuse_rule_versions
                (rule_key, version, mode, action, severity, window_hours, ban_hours, params,
                 is_reset, changed_by, reason, strong_evidence, universe_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"
    } else {
        "INSERT INTO antiabuse_rule_versions
                (rule_key, version, mode, action, severity, window_hours, ban_hours, params,
                 is_reset, changed_by, reason, strong_evidence)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)"
    };
    client.execute(sql, &args).await?;
    Ok((before, after))
}

impl Database {
    pub(crate) async fn current_antiabuse_rules(&self) -> Result<RuleBook, StaffError> {
        current_rules(&**self.pool.get().await?).await
    }

    /// Every rule with its limits, its default and its last change.
    pub async fn antiabuse_rules(&self) -> Result<Value, StaffError> {
        self.antiabuse_rules_for(None).await
    }

    pub async fn antiabuse_rules_for(&self, world: Option<i64>) -> Result<Value, StaffError> {
        let client = self.pool.get().await?;
        if let Some(id) = world {
            client
                .query_opt("SELECT id FROM universes WHERE id=$1", &[&id])
                .await?
                .ok_or(StaffError::NotFound)?;
        }
        let rows = latest_versions(&**client).await?;
        let rules = resolve(&rows, world);
        let global = resolve(&rows, None);
        Ok(RuleKey::ALL
            .iter()
            .map(|key| {
                let row = effective(&rows,world,*key);
                json!({
                    "rule": rules.get(*key),
                    "default": if world.is_some() {global.get(*key).clone()}else{Rule::default_for(*key)},
                    "inherited": world.is_some() && row.is_none_or(|r| r.get::<_,Option<i64>>("universe_id").is_none()),
                    "universeId": world,
                    "canBeStrong": key.can_be_strong(),
                    "params": key.params().iter().map(|spec| json!({
                        "name": spec.name, "default": spec.default,
                        "min": spec.min, "max": spec.max,
                    })).collect::<Vec<_>>(),
                    "isValid": row.is_none_or(|row| stored_rule(row).is_some()),
                    "lastChange": row.map(change_of),
                })
            })
            .collect())
    }

    /// Every version of one rule, the newest first.
    pub async fn antiabuse_rule_history(&self, key: RuleKey) -> Result<Value, StaffError> {
        self.antiabuse_rule_history_for(key, None).await
    }

    pub async fn antiabuse_rule_history_for(
        &self,
        key: RuleKey,
        world: Option<i64>,
    ) -> Result<Value, StaffError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                &format!("{VERSIONS} WHERE rule_key = $1 AND universe_id IS NOT DISTINCT FROM $2 ORDER BY version DESC LIMIT 200"),
                &[&key.as_str(),&world],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| json!({"change": change_of(row), "rule": read_rule(row)}))
            .collect())
    }
}
