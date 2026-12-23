//! The rules in force, and their changes by staff (ANT-004).

use game_antiabuse::{Mode, Rule, RuleAction, RuleKey};
use serde_json::{json, Value};
use tokio_postgres::GenericClient;

use crate::{Database, StaffError};

pub(crate) struct RuleSet(Vec<Rule>);

impl RuleSet {
    pub(crate) fn get(&self, key: RuleKey) -> &Rule {
        // `current_rules` puts every key in.
        self.0
            .iter()
            .find(|rule| rule.key == key)
            .expect("every rule is loaded")
    }
}

const VERSIONS: &str = "SELECT rule_key, version, mode, action, severity, window_hours, ban_hours,
        strong_evidence, params, is_reset, changed_by, reason,
        EXTRACT(EPOCH FROM changed_at)::BIGINT AS changed_at
     FROM antiabuse_rule_versions";

/// `None` if this program cannot read the row. It may still be a rule that is
/// refused today.
fn read_rule(row: &tokio_postgres::Row) -> Option<Rule> {
    let key = RuleKey::parse(row.get("rule_key"))?;
    let version = row.get("version");
    Some(if row.get("is_reset") {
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
    })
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
                "SELECT DISTINCT ON (rule_key) * FROM ({VERSIONS}) AS versions
                 ORDER BY rule_key, version DESC"
            ),
            &[],
        )
        .await?)
}

pub(crate) async fn current_rules(client: &impl GenericClient) -> Result<RuleSet, StaffError> {
    let rows = latest_versions(client).await?;
    let rules = RuleKey::ALL
        .iter()
        .map(|key| {
            let Some(row) = rows
                .iter()
                .find(|row| row.get::<_, &str>("rule_key") == key.as_str())
            else {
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
    Ok(RuleSet(rules))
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
) -> Result<(Rule, Rule), StaffError> {
    rule.check().map_err(StaffError::Invalid)?;
    client
        .execute(
            "SELECT pg_advisory_xact_lock(hashtext('antiabuse_rule_versions'))",
            &[],
        )
        .await?;
    let before = current_rules(client).await?.get(rule.key).clone();
    if before.version != expected {
        return Err(StaffError::Conflict("rule_changed"));
    }
    let after = Rule {
        version: before.version + 1,
        ..rule
    };
    let same = Rule {
        version: before.version,
        ..after.clone()
    } == before;
    if same {
        return Err(StaffError::Conflict("no_change"));
    }
    client
        .execute(
            "INSERT INTO antiabuse_rule_versions
                (rule_key, version, mode, action, severity, window_hours, ban_hours, params,
                 is_reset, changed_by, reason, strong_evidence)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
            &[
                &after.key.as_str(),
                &after.version,
                &after.mode.as_str(),
                &after.action.as_str(),
                &after.severity,
                &after.window_hours,
                &after.ban_hours,
                &json!(after.params),
                &is_reset,
                &staff_id,
                &reason,
                &after.strong_evidence,
            ],
        )
        .await?;
    Ok((before, after))
}

impl Database {
    pub(crate) async fn current_antiabuse_rules(&self) -> Result<RuleSet, StaffError> {
        current_rules(&**self.pool.get().await?).await
    }

    /// Every rule with its limits, its default and its last change.
    pub async fn antiabuse_rules(&self) -> Result<Value, StaffError> {
        let client = self.pool.get().await?;
        let rows = latest_versions(&**client).await?;
        let rules = current_rules(&**client).await?;
        Ok(RuleKey::ALL
            .iter()
            .map(|key| {
                let row = rows
                    .iter()
                    .find(|row| row.get::<_, &str>("rule_key") == key.as_str());
                json!({
                    "rule": rules.get(*key),
                    "default": Rule::default_for(*key),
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
        let rows = self
            .pool
            .get()
            .await?
            .query(
                &format!("{VERSIONS} WHERE rule_key = $1 ORDER BY version DESC LIMIT 200"),
                &[&key.as_str()],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| json!({"change": change_of(row), "rule": read_rule(row)}))
            .collect())
    }
}
