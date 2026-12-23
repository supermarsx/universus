//! Writing and searching the append-only audit log.

use std::time::Duration;

use platform_auth::Claims;
use serde_json::Value;
use tokio_postgres::GenericClient;

use super::action::StaffActor;
use super::{StaffError, StaffScope};
use crate::{older_than, Database, StaffSessionState, STAFF_VIEW_PREFIX};

/// How long a refused caller may wait for the entry.
const NOTE_LIMIT: Duration = Duration::from_secs(5);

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
    insert_with_result(client, entry, result).await?;
    Ok(())
}

/// Returns the number of the entry.
async fn insert_with_result(
    client: &impl GenericClient,
    entry: AuditEntry<'_>,
    result: &str,
) -> Result<i64, StaffError> {
    let target_id: String = entry.target_id.chars().take(200).collect();
    let row = client
        .query_one(
            "INSERT INTO staff_audit_log (
                source, actor_user_id, actor_roles, action, target_type, target_id,
                universe_id, reason, before_state, after_state, result, refusal, client_address
             ) VALUES ($1, $2, $3, $4, $5, NULLIF($6, ''), $7, $8, $9, $10, $11, $12, $13)
             RETURNING id",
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
    Ok(row.get(0))
}

/// That private data of one player is about to be shown, and which parts.
pub(crate) async fn write_player_opened(
    client: &impl GenericClient,
    actor: &StaffActor,
    roles: &[String],
    universe_id: i64,
    user_id: i32,
    parts: Value,
) -> Result<(), StaffError> {
    insert_entry(
        client,
        AuditEntry {
            actor,
            roles,
            action: "player.open",
            target_type: "player",
            target_id: &user_id.to_string(),
            universe_id: Some(universe_id),
            reason: None,
            before: None,
            after: Some(parts),
            refusal: None,
        },
    )
    .await
}

/// That somebody made or ended one of their own staff MCP tokens.
pub(crate) async fn write_mcp_token_entry(
    client: &impl GenericClient,
    actor: &StaffActor,
    roles: &[String],
    action: &str,
    token_id: i64,
    after: Option<Value>,
) -> Result<(), StaffError> {
    insert_entry(
        client,
        AuditEntry {
            actor,
            roles,
            action,
            target_type: "mcp_token",
            target_id: &token_id.to_string(),
            universe_id: None,
            reason: None,
            before: None,
            after,
            refusal: None,
        },
    )
    .await
}

/// What an automatic rule did to a player, in the transaction that does it.
pub(crate) async fn write_rule_entry(
    client: &impl GenericClient,
    action: &str,
    universe_id: Option<i64>,
    user_id: i32,
    reason: &str,
    before: Value,
    after: Value,
) -> Result<(), StaffError> {
    insert_entry(
        client,
        AuditEntry {
            actor: &StaffActor::rule(),
            roles: &[],
            action,
            target_type: "player",
            target_id: &user_id.to_string(),
            universe_id,
            reason: Some(reason),
            before: Some(before),
            after: Some(after),
            refusal: None,
        },
    )
    .await
}

/// Blanks every field whose name suggests a secret, at any depth.
pub(crate) fn without_secrets(value: Value) -> Value {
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

/// What became of something. `failed`: it ended with an error of the service.
/// `running`: a request that began a moment ago. `unclear`: one that nobody
/// finished, because the service stopped or lost the caller.
pub const STAFF_AUDIT_RESULTS: [&str; 5] = ["done", "refused", "failed", "running", "unclear"];

#[derive(Debug, Clone, Default)]
pub struct StaffAuditFilter {
    pub actor_user_id: Option<i32>,
    /// The whole name, or a prefix that ends with a dot.
    pub action: Option<String>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub from_unix: Option<i64>,
    pub until_unix: Option<i64>,
    /// One of [`STAFF_AUDIT_RESULTS`].
    pub result: Option<String>,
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
    /// Account numbers repeat across shards. This, or the universe of the target,
    /// says which shard the entry is from.
    pub actor_universe_id: Option<i64>,
    pub actor_name: Option<String>,
    pub actor_roles: Vec<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub universe_id: Option<i64>,
    pub reason: Option<String>,
    pub before: Option<Value>,
    pub after: Option<Value>,
    /// One of [`STAFF_AUDIT_RESULTS`].
    pub result: String,
    pub refusal: Option<String>,
    pub client_address: Option<String>,
}

impl Database {
    /// Records a request that the guard refused, before any action began. After
    /// five of one account for one `route` (with its placeholders) and reason, the
    /// others of that hour are counted and become one entry. See step 247.
    pub async fn record_staff_refusal(
        &self,
        actor: &StaffActor,
        route: &str,
        path: &str,
        refusal: &str,
    ) -> Result<(), StaffError> {
        let client = self.pool.get().await?;
        client
            .execute(
                "SELECT staff_refusal_record($1, $2, $3, $4, $5, $6)",
                &[
                    &actor.source(),
                    &actor.user_id(),
                    &route,
                    &path,
                    &refusal,
                    &actor.address(),
                ],
            )
            .await?;
        Ok(())
    }

    /// The same for a caller who may be anybody. It cannot fail: the caller is
    /// refused also when that cannot be recorded, and then the service log says so.
    pub async fn note_refused_caller(
        &self,
        claims: &Claims,
        address: Option<String>,
        route: &str,
        path: &str,
        refusal: &str,
    ) {
        // A service stands for no person.
        let (true, Ok(user_id), Some(session_id)) = (
            claims.is_access_token(),
            claims.sub.parse::<i32>(),
            claims.sid.as_deref(),
        ) else {
            return;
        };
        let noted = tokio::time::timeout(NOTE_LIMIT, async {
            // Behind a look at somebody's game is staff, not that player.
            let staff = self.staff_behind_view(session_id).await?;
            let actor = StaffActor::session(staff.unwrap_or(user_id), session_id, address);
            self.record_staff_refusal(&actor, route, path, refusal)
                .await
        })
        .await;
        match noted {
            Ok(Ok(())) => {}
            Ok(Err(cause)) => {
                tracing::error!(%cause, user_id, route, refusal, "a refused staff request was not recorded");
            }
            Err(_) => {
                tracing::error!(
                    user_id,
                    route,
                    refusal,
                    "a refused staff request was not recorded in time"
                );
            }
        }
    }

    async fn staff_behind_view(&self, session_id: &str) -> Result<Option<i32>, StaffError> {
        if !session_id.starts_with(STAFF_VIEW_PREFIX) {
            return Ok(None);
        }
        let client = self.pool.get().await?;
        Ok(client
            .query_opt(
                "SELECT staff_id FROM staff_views WHERE view_id = $1",
                &[&session_id],
            )
            .await?
            .map(|row| row.get(0)))
    }

    /// Writes the entries for the refusals that were only counted, once their
    /// hour is over. Returns how many counts are done with.
    pub async fn close_staff_refusals(&self, limit: i64) -> Result<i64, StaffError> {
        let client = self.pool.get().await?;
        Ok(client
            .query_one("SELECT staff_refusals_close($1)", &[&limit])
            .await?
            .get(0))
    }

    /// Records that private data is about to be shown.
    pub async fn record_staff_read(
        &self,
        actor: &StaffActor,
        roles: &[String],
        route: &str,
    ) -> Result<(), StaffError> {
        self.record_route(actor, roles, "route.private_read", route, "done")
            .await?;
        Ok(())
    }

    /// For the admin routes of the API gateway and the bot API: a change there
    /// needs an open admin session, an allowed address and a sign-in proof of the
    /// last minutes, like one in the admin API, and is put on record before it
    /// begins. The service has already checked the role.
    ///
    /// Returns the number of the entry, for [`Database::record_staff_outcome`].
    pub async fn admit_staff_request(
        &self,
        actor: &StaffActor,
        route: &str,
        path: &str,
    ) -> Result<i64, StaffError> {
        let access = self
            .staff_access(actor)
            .await?
            .ok_or(StaffError::SessionRequired)?;
        let refused = if !access.is_staff() {
            Some(StaffError::PermissionDenied)
        } else if !access.address_allowed {
            Some(StaffError::AddressNotAllowed)
        } else if access.session != StaffSessionState::Open {
            Some(StaffError::SessionRequired)
        } else if !access.recently_proved {
            Some(StaffError::StepUpRequired)
        } else {
            None
        };
        match refused {
            None => {
                self.record_route(actor, &access.roles, "route.change", path, "requested")
                    .await
            }
            Some(refusal) => {
                // Refused either way, also when it cannot be recorded.
                if let Err(cause) = self
                    .record_staff_refusal(actor, route, path, refusal.code())
                    .await
                {
                    tracing::error!(%cause, route, "a refused staff change was not recorded");
                }
                Err(refusal)
            }
        }
    }

    /// Records how the service answered an admitted request of this person: the
    /// HTTP status. Only the first outcome counts. `service` is what the path
    /// begins with, so that no service reports for another one.
    pub async fn record_staff_outcome(
        &self,
        user_id: i32,
        request_id: i64,
        service: &str,
        status: u16,
    ) -> Result<(), StaffError> {
        let result = match status {
            0..=399 => "done",
            400..=499 => "refused",
            _ => "failed",
        };
        let refusal = (result != "done").then(|| format!("http_{status}"));
        let client = self.pool.get().await?;
        client
            .execute(
                "INSERT INTO staff_audit_log (source, actor_user_id, actor_roles, action,
                    target_type, target_id, universe_id, client_address, result, refusal,
                    request_id)
                 SELECT source, actor_user_id, actor_roles, action, target_type, target_id,
                        universe_id, client_address, $3, $4, id
                 FROM staff_audit_log
                 WHERE id = $1 AND actor_user_id = $2 AND result = 'requested'
                   AND starts_with(target_id, $5)
                 ON CONFLICT (request_id) WHERE request_id IS NOT NULL DO NOTHING",
                &[&request_id, &user_id, &result, &refusal, &service],
            )
            .await?;
        Ok(())
    }

    async fn record_route(
        &self,
        actor: &StaffActor,
        roles: &[String],
        action: &str,
        route: &str,
        result: &str,
    ) -> Result<i64, StaffError> {
        let client = self.pool.get().await?;
        insert_with_result(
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
                refusal: None,
            },
            result,
        )
        .await
    }

    /// Newest first. A scope limited to universes hides everything else. The
    /// outcome of a request is shown with it and not as another entry.
    pub async fn search_staff_audit(
        &self,
        scope: &StaffScope,
        filter: &StaffAuditFilter,
    ) -> Result<Vec<StaffAuditRow>, StaffError> {
        if !(1..=200).contains(&filter.limit) {
            return Err(StaffError::Invalid("limit"));
        }
        if filter
            .result
            .as_deref()
            .is_some_and(|result| !STAFF_AUDIT_RESULTS.contains(&result))
        {
            return Err(StaffError::Invalid("result"));
        }
        let universes = match scope {
            StaffScope::Everywhere => None,
            StaffScope::Universes(ids) => Some(ids.clone()),
        };
        let client = self.pool.get().await?;
        let rows = client
            .query(
                &format!(
                "SELECT log.id, unix_seconds(log.occurred_at) AS occurred_at_unix,
                        log.source, log.actor_user_id, users.username::TEXT AS actor_name,
                        users.universe_id AS actor_universe_id,
                        log.actor_roles, log.action, log.target_type, log.target_id,
                        log.universe_id, log.reason, log.before_state, log.after_state,
                        shown.result, COALESCE(outcome.refusal, log.refusal) AS refusal,
                        log.client_address
                 FROM staff_audit_log AS log
                 LEFT JOIN staff_audit_log AS outcome ON outcome.request_id = log.id
                 CROSS JOIN LATERAL (SELECT CASE
                     WHEN log.result <> 'requested' THEN log.result
                     WHEN outcome.id IS NOT NULL THEN outcome.result
                     WHEN log.occurred_at > now() - INTERVAL '2 minutes' THEN 'running'
                     ELSE 'unclear' END AS result) AS shown
                 LEFT JOIN users ON users.id = log.actor_user_id
                 WHERE log.request_id IS NULL AND ($1::BIGINT[] IS NULL OR log.universe_id = ANY($1))
                   AND ($2::INTEGER IS NULL OR log.actor_user_id = $2)
                   AND ($3::TEXT IS NULL OR log.action = $3
                        OR (right($3, 1) = '.' AND starts_with(log.action, $3)))
                   AND ($4::TEXT IS NULL OR log.target_type = $4)
                   AND ($5::TEXT IS NULL OR log.target_id = $5)
                   AND ($6::BIGINT IS NULL OR log.occurred_at >= to_timestamp($6::BIGINT))
                   AND ($7::BIGINT IS NULL OR log.occurred_at < to_timestamp($7::BIGINT))
                   AND {}
                   AND ($10::TEXT IS NULL OR shown.result = $10)
                 ORDER BY log.occurred_at DESC, log.id DESC
                 LIMIT $9",
                older_than("staff_audit_log", "log.", "occurred_at", "$8::BIGINT")
                ),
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
                    &filter.result,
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
                actor_universe_id: row.get("actor_universe_id"),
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
