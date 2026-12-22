//! Writing and searching the append-only audit log.

use serde_json::Value;
use tokio_postgres::GenericClient;

use super::action::StaffActor;
use super::{StaffError, StaffScope};
use crate::Database;

pub(super) struct AuditEntry<'a> {
    pub actor: &'a StaffActor,
    pub roles: &'a [String],
    pub action: &'a str,
    pub target_type: &'a str,
    pub target_id: &'a str,
    pub universe_id: Option<i64>,
    pub reason: Option<&'a str>,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub refusal: Option<&'a str>,
}

pub(super) async fn insert_entry(
    client: &impl GenericClient,
    entry: AuditEntry<'_>,
) -> Result<(), StaffError> {
    let result = if entry.refusal.is_some() {
        "refused"
    } else {
        "done"
    };
    let target_id: String = entry.target_id.chars().take(200).collect();
    client
        .execute(
            "INSERT INTO staff_audit_log (
                source, actor_user_id, actor_roles, action, target_type, target_id,
                universe_id, reason, before_state, after_state, result, refusal, client_address
             ) VALUES ($1, $2, $3, $4, $5, NULLIF($6, ''), $7, $8, $9, $10, $11, $12, $13)",
            &[
                &entry.actor.source(),
                &entry.actor.user_id(),
                &entry.roles,
                &entry.action,
                &entry.target_type,
                &target_id,
                &entry.universe_id,
                &entry.reason,
                &entry.before.map(without_secrets),
                &entry.after.map(without_secrets),
                &result,
                &entry.refusal,
                &entry.actor.address(),
            ],
        )
        .await?;
    Ok(())
}

/// Blanks every field whose name suggests a secret, at any depth.
fn without_secrets(value: Value) -> Value {
    const SECRET_NAMES: &[&str] = &[
        "password",
        "secret",
        "token",
        "credential",
        "privatekey",
        "apikey",
        "accesskey",
        "signingkey",
        "encryptionkey",
        "webhookkey",
        "recoverycode",
        "authorization",
        "cookie",
    ];
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(name, value)| {
                    let plain: String = name
                        .chars()
                        .filter(char::is_ascii_alphanumeric)
                        .collect::<String>()
                        .to_ascii_lowercase();
                    let secret = SECRET_NAMES.iter().any(|part| plain.contains(part));
                    let value = if secret {
                        Value::String("[removed]".to_string())
                    } else {
                        without_secrets(value)
                    };
                    (name, value)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(without_secrets).collect()),
        other => other,
    }
}

#[derive(Debug, Clone, Default)]
pub struct StaffAuditFilter {
    pub actor_user_id: Option<i32>,
    /// The whole name, or a prefix that ends with a dot.
    pub action: Option<String>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub from_unix: Option<i64>,
    pub until_unix: Option<i64>,
    /// Continue after this entry.
    pub before_id: Option<i64>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StaffAuditRow {
    pub id: i64,
    pub occurred_at_unix: i64,
    pub source: String,
    pub actor_user_id: Option<i32>,
    pub actor_name: Option<String>,
    pub actor_roles: Vec<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub universe_id: Option<i64>,
    pub reason: Option<String>,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub result: String,
    pub refusal: Option<String>,
    pub client_address: Option<String>,
}

impl Database {
    /// Records a request that the guard refused, before any action began.
    pub async fn record_staff_refusal(
        &self,
        actor: &StaffActor,
        roles: &[String],
        route: &str,
        refusal: &str,
    ) -> Result<(), StaffError> {
        self.record_route(actor, roles, "route.refused", route, Some(refusal))
            .await
    }

    /// Records that private data is about to be shown.
    pub async fn record_staff_read(
        &self,
        actor: &StaffActor,
        roles: &[String],
        route: &str,
    ) -> Result<(), StaffError> {
        self.record_route(actor, roles, "route.private_read", route, None)
            .await
    }

    async fn record_route(
        &self,
        actor: &StaffActor,
        roles: &[String],
        action: &str,
        route: &str,
        refusal: Option<&str>,
    ) -> Result<(), StaffError> {
        let client = self.pool.get().await?;
        insert_entry(
            &**client,
            AuditEntry {
                actor,
                roles,
                action,
                target_type: "route",
                target_id: route,
                universe_id: None,
                reason: None,
                before: None,
                after: None,
                refusal,
            },
        )
        .await
    }

    /// Newest first. A scope limited to universes hides everything else.
    pub async fn search_staff_audit(
        &self,
        scope: &StaffScope,
        filter: &StaffAuditFilter,
    ) -> Result<Vec<StaffAuditRow>, StaffError> {
        if !(1..=200).contains(&filter.limit) {
            return Err(StaffError::Invalid("limit"));
        }
        let universes = match scope {
            StaffScope::Everywhere => None,
            StaffScope::Universes(ids) => Some(ids.clone()),
        };
        let client = self.pool.get().await?;
        let rows = client
            .query(
                "SELECT log.id, EXTRACT(EPOCH FROM log.occurred_at)::BIGINT AS occurred_at_unix,
                        log.source, log.actor_user_id, users.username::TEXT AS actor_name,
                        log.actor_roles, log.action, log.target_type, log.target_id,
                        log.universe_id, log.reason, log.before_state, log.after_state,
                        log.result, log.refusal, log.client_address
                 FROM staff_audit_log AS log
                 LEFT JOIN users ON users.id = log.actor_user_id
                 WHERE ($1::BIGINT[] IS NULL OR log.universe_id = ANY($1))
                   AND ($2::INTEGER IS NULL OR log.actor_user_id = $2)
                   AND ($3::TEXT IS NULL OR log.action = $3
                        OR (right($3, 1) = '.' AND starts_with(log.action, $3)))
                   AND ($4::TEXT IS NULL OR log.target_type = $4)
                   AND ($5::TEXT IS NULL OR log.target_id = $5)
                   AND ($6::BIGINT IS NULL OR log.occurred_at >= to_timestamp($6::BIGINT))
                   AND ($7::BIGINT IS NULL OR log.occurred_at < to_timestamp($7::BIGINT))
                   AND ($8::BIGINT IS NULL OR log.id < $8)
                 ORDER BY log.id DESC
                 LIMIT $9",
                &[
                    &universes,
                    &filter.actor_user_id,
                    &filter.action,
                    &filter.target_type,
                    &filter.target_id,
                    &filter.from_unix,
                    &filter.until_unix,
                    &filter.before_id,
                    &filter.limit,
                ],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| StaffAuditRow {
                id: row.get("id"),
                occurred_at_unix: row.get("occurred_at_unix"),
                source: row.get("source"),
                actor_user_id: row.get("actor_user_id"),
                actor_name: row.get("actor_name"),
                actor_roles: row.get("actor_roles"),
                action: row.get("action"),
                target_type: row.get("target_type"),
                target_id: row.get("target_id"),
                universe_id: row.get("universe_id"),
                reason: row.get("reason"),
                before: row.get("before_state"),
                after: row.get("after_state"),
                result: row.get("result"),
                refusal: row.get("refusal"),
                client_address: row.get("client_address"),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::without_secrets;

    #[test]
    fn secrets_are_blanked_at_any_depth() {
        let entry = json!({
            "provider": "stripe",
            "webhook_secret": "whsec_1",
            "nested": [{"apiKey": "k", "accessToken": "t", "settingKey": "economy.speed"}],
            "newPassword": {"value": "p"},
        });
        assert_eq!(
            without_secrets(entry),
            json!({
                "provider": "stripe",
                "webhook_secret": "[removed]",
                "nested": [{"apiKey": "[removed]", "accessToken": "[removed]",
                            "settingKey": "economy.speed"}],
                "newPassword": "[removed]",
            })
        );
    }
}
