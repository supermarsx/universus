//! The one way to change something as staff.

use deadpool_postgres::Transaction;
use platform_auth::Permission;
use serde_json::Value;

use super::access::held_roles;
use super::audit_log::{insert_entry, AuditEntry};
use super::StaffError;
use crate::mcp::usable_staff_token;
use crate::Database;

/// Held shared by every staff action and exclusively by changes of roles, so an
/// action never runs on a permission that is being taken away.
const STAFF_RBAC_LOCK: i64 = 7_614_882_137;

/// Actions that change nothing but the audit log.
const SEARCHES: &[&str] = &["chat.search"];

/// Who acts. The guard of the admin API builds it; handlers pass it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffActor {
    identity: Identity,
    seen: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Identity {
    Session {
        user_id: i32,
        session_id: String,
        address: Option<String>,
    },
    /// Through the MCP server. It has no session and changes nothing.
    Mcp {
        user_id: i32,
        token_id: i64,
        address: Option<String>,
    },
    Host,
    /// An automatic rule, not a person.
    Rule,
    /// The groups of a sign-in provider.
    Provider,
}

impl StaffActor {
    pub fn session(user_id: i32, session_id: &str, address: Option<String>) -> Self {
        Self {
            identity: Identity::Session {
                user_id,
                session_id: session_id.to_string(),
                address,
            },
            seen: None,
        }
    }

    /// A change is then refused if somebody else changed the same thing after
    /// this [`Database::staff_revision`], on which the page was built.
    pub fn having_seen(mut self, revision: Option<String>) -> Self {
        self.seen = revision;
        self
    }

    /// The holder of a staff MCP token, for reading only.
    pub fn mcp(user_id: i32, token_id: i64, address: Option<String>) -> Self {
        Self {
            identity: Identity::Mcp {
                user_id,
                token_id,
                address,
            },
            seen: None,
        }
    }

    /// Someone with a shell on the server. Only the local command uses this.
    pub(super) fn host() -> Self {
        Self {
            identity: Identity::Host,
            seen: None,
        }
    }

    pub(crate) fn rule() -> Self {
        Self {
            identity: Identity::Rule,
            seen: None,
        }
    }

    /// Only for the roles that follow a provider's groups.
    pub(super) fn provider() -> Self {
        Self {
            identity: Identity::Provider,
            seen: None,
        }
    }

    pub fn user_id(&self) -> Option<i32> {
        match &self.identity {
            Identity::Session { user_id, .. } | Identity::Mcp { user_id, .. } => Some(*user_id),
            Identity::Host | Identity::Rule | Identity::Provider => None,
        }
    }

    pub fn address(&self) -> Option<&str> {
        match &self.identity {
            Identity::Session { address, .. } | Identity::Mcp { address, .. } => address.as_deref(),
            Identity::Host | Identity::Rule | Identity::Provider => None,
        }
    }

    pub(crate) fn session_id(&self) -> Option<&str> {
        match &self.identity {
            Identity::Session { session_id, .. } => Some(session_id),
            Identity::Mcp { .. } | Identity::Host | Identity::Rule | Identity::Provider => None,
        }
    }

    pub(super) fn mcp_token_id(&self) -> Option<i64> {
        match &self.identity {
            Identity::Mcp { token_id, .. } => Some(*token_id),
            _ => None,
        }
    }

    pub(super) fn source(&self) -> &'static str {
        match &self.identity {
            Identity::Session { .. } => "admin",
            Identity::Mcp { .. } => "mcp",
            Identity::Host => "host",
            Identity::Rule => "rule",
            Identity::Provider => "provider",
        }
    }
}

/// Kind of the targets of role changes.
pub(super) const STAFF_KIND: &str = "staff";

/// What an action is done to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffTarget {
    pub(super) kind: &'static str,
    pub(super) id: String,
    /// The permission must cover this universe. `None` needs a permission that
    /// is not limited to a universe.
    pub(super) universe_id: Option<i64>,
    /// Set when the target is a player account: nobody acts on their own, or on
    /// that of staff who are not below them.
    pub(super) player_id: Option<i32>,
}

impl StaffTarget {
    pub fn player(universe_id: i64, user_id: i32) -> Self {
        Self {
            kind: "player",
            id: user_id.to_string(),
            universe_id: Some(universe_id),
            player_id: Some(user_id),
        }
    }

    /// Something else inside one universe, such as a fleet or a report. Name
    /// the owner, if there is one, so that staff cannot act on their own.
    pub fn in_universe(
        universe_id: i64,
        kind: &'static str,
        id: impl ToString,
        owner: Option<i32>,
    ) -> Self {
        Self {
            kind,
            id: id.to_string(),
            universe_id: Some(universe_id),
            player_id: owner,
        }
    }

    /// Something that belongs to no universe, such as a setting or a role.
    pub fn platform(kind: &'static str, id: impl ToString) -> Self {
        Self {
            kind,
            id: id.to_string(),
            universe_id: None,
            player_id: None,
        }
    }
}

/// What is about to be done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffActionSpec {
    /// Lower case with dots, for example `player.ban`.
    pub name: &'static str,
    pub permission: Permission,
    /// Needs a recent sign-in proof (ADM-009) and a reason.
    pub destructive: bool,
    pub target: StaffTarget,
    pub reason: Option<String>,
}

/// An authorized staff action: one transaction that ends with an audit entry.
///
/// [`begin`](Self::begin) checks, inside the transaction, that the admin
/// session is still open, that the permission is still held for the target's
/// universe, that a destructive action has a recent step-up and a reason, and
/// that nobody acts on their own account. [`finish`](Self::finish) writes the
/// entry and commits both. If the entry cannot be written, nothing is
/// committed. An action that is dropped, for example by `?`, is rolled back.
///
/// ```ignore
/// pub async fn rename_player(
///     &self, actor: &StaffActor, universe_id: i64, user_id: i32, name: &str, reason: &str,
/// ) -> Result<(), StaffError> {
///     let mut client = self.pool.get().await?;
///     let action = StaffAction::begin(&mut client, actor, StaffActionSpec {
///         name: "player.rename",
///         permission: Permission::UserWrite,
///         destructive: true,
///         target: StaffTarget::player(universe_id, user_id),
///         reason: Some(reason.to_string()),
///     }).await?;
///     let Some(row) = action.transaction().query_opt(
///         "SELECT display_name FROM users WHERE id = $1 AND universe_id = $2 FOR UPDATE",
///         &[&user_id, &universe_id],
///     ).await? else {
///         return Err(action.refuse(StaffError::NotFound).await);
///     };
///     action.transaction().execute(
///         "UPDATE users SET display_name = $2 WHERE id = $1", &[&user_id, &name],
///     ).await?;
///     let old: String = row.get(0);
///     action.finish(Some(json!({"displayName": old})), Some(json!({"displayName": name}))).await
/// }
/// ```
///
/// Use `refuse` for a refusal that should be on record, and `?` for outages.
pub struct StaffAction<'a> {
    transaction: Transaction<'a>,
    actor: &'a StaffActor,
    roles: Vec<String>,
    spec: StaffActionSpec,
}

impl<'a> StaffAction<'a> {
    pub async fn begin(
        client: &'a mut deadpool_postgres::Client,
        actor: &'a StaffActor,
        spec: StaffActionSpec,
    ) -> Result<StaffAction<'a>, StaffError> {
        Self::start(client, actor, spec, false).await
    }

    /// For changes of roles and grants: no other action runs meanwhile.
    pub(crate) async fn begin_exclusive(
        client: &'a mut deadpool_postgres::Client,
        actor: &'a StaffActor,
        spec: StaffActionSpec,
    ) -> Result<StaffAction<'a>, StaffError> {
        Self::start(client, actor, spec, true).await
    }

    async fn start(
        client: &'a mut deadpool_postgres::Client,
        actor: &'a StaffActor,
        mut spec: StaffActionSpec,
        exclusive: bool,
    ) -> Result<StaffAction<'a>, StaffError> {
        spec.reason = spec
            .reason
            .map(|reason| reason.trim().to_string())
            .filter(|reason| !reason.is_empty());
        let transaction = client.transaction().await?;
        // Separate statement: the checks below must see what was committed
        // while this one waited.
        transaction
            .execute(
                "SELECT CASE WHEN $2 THEN pg_advisory_xact_lock($1)
                             ELSE pg_advisory_xact_lock_shared($1) END,
                        set_config('app.staff_audited', 'yes', TRUE)",
                &[&STAFF_RBAC_LOCK, &exclusive],
            )
            .await?;
        let mut action = Self {
            transaction,
            actor,
            roles: Vec::new(),
            spec,
        };
        match action.check().await {
            Ok(()) => Ok(action),
            Err(error @ (StaffError::Busy(_) | StaffError::Database(_))) => Err(error),
            Err(refusal) => Err(action.refuse(refusal).await),
        }
    }

    async fn check(&mut self) -> Result<(), StaffError> {
        if let Some(token_id) = self.actor.mcp_token_id() {
            self.check_mcp_token(token_id).await?;
        }
        if let (Some(user_id), Some(session_id)) = (self.actor.user_id(), self.actor.session_id()) {
            let row = self
                .transaction
                .query_opt(
                    "SELECT staff_can(session.user_id, $3, $4) AS allowed,
                            LEAST(session.authenticated_at, session.second_factor_at)
                                >= now() - make_interval(secs => settings.step_up_seconds)
                                AND session.second_factor_at IS NOT NULL AS proved,
                            ARRAY(SELECT roles.name::TEXT FROM staff_role_grants AS held
                                  JOIN roles ON roles.id = held.role_id
                                  WHERE held.user_id = session.user_id
                                    AND (held.expires_at IS NULL OR held.expires_at > now())
                                  ORDER BY 1) AS roles
                     FROM auth_sessions AS session
                     CROSS JOIN staff_security_settings AS settings
                     WHERE session.session_id = $1 AND session.user_id = $2
                       AND session.revoked_at IS NULL AND session.expires_at > now()
                       AND staff_session_is_open(session.session_id)",
                    &[
                        &session_id,
                        &user_id,
                        &self.spec.target.universe_id,
                        &self.spec.permission.as_str(),
                    ],
                )
                .await?
                .ok_or(StaffError::SessionRequired)?;
            self.roles = row.get("roles");
            if !row.get::<_, bool>("allowed") {
                return Err(StaffError::PermissionDenied);
            }
            if self.spec.destructive && row.get::<_, Option<bool>>("proved") != Some(true) {
                return Err(StaffError::StepUpRequired);
            }
            if self.spec.target.player_id == Some(user_id) {
                return Err(StaffError::OwnAccount);
            }
            // Roles have their own rule: nobody gives or takes what they do not hold.
            if let (Some(player_id), true) = (
                self.spec.target.player_id,
                self.spec.target.kind != STAFF_KIND,
            ) {
                let above: bool = self
                    .transaction
                    .query_one(
                        "SELECT staff_outranks($1, $2, $3) AS above",
                        &[&user_id, &player_id, &self.spec.target.universe_id],
                    )
                    .await?
                    .get("above");
                if !above {
                    return Err(StaffError::Outranked);
                }
            }
        }
        match &self.spec.reason {
            None if self.spec.destructive => Err(StaffError::Invalid("reason_required")),
            Some(reason) if reason.chars().count() > 500 => {
                Err(StaffError::Invalid("reason_too_long"))
            }
            _ => Ok(()),
        }
    }

    /// A token changes nothing, which needs an open admin session. It gets no
    /// further than the searches that are actions only to be on record.
    async fn check_mcp_token(&mut self, token_id: i64) -> Result<(), StaffError> {
        let user_id = self.actor.user_id().ok_or(StaffError::SessionRequired)?;
        if !SEARCHES.contains(&self.spec.name) || self.spec.destructive {
            return Err(StaffError::SessionRequired);
        }
        usable_staff_token(&*self.transaction, token_id, user_id, self.actor.address())
            .await?
            .filter(|token| token.address_allowed)
            .ok_or(StaffError::SessionRequired)?;
        self.roles = held_roles(&*self.transaction, user_id).await?;
        let allowed: bool = self
            .transaction
            .query_one(
                "SELECT staff_can($1, $2, $3) AS allowed",
                &[
                    &user_id,
                    &self.spec.target.universe_id,
                    &self.spec.permission.as_str(),
                ],
            )
            .await?
            .get("allowed");
        if allowed {
            Ok(())
        } else {
            Err(StaffError::PermissionDenied)
        }
    }

    pub fn transaction(&self) -> &Transaction<'a> {
        &self.transaction
    }

    /// Names the target once it is known, for example a row just created.
    pub fn set_target_id(&mut self, id: impl ToString) {
        self.spec.target.id = id.to_string();
    }

    /// Writes the audit entry and commits it together with the change.
    ///
    /// Put account numbers into the states, not names or addresses. Fields
    /// whose name suggests a secret are blanked.
    pub async fn finish(
        self,
        before: Option<Value>,
        after: Option<Value>,
    ) -> Result<(), StaffError> {
        if self.changed_meanwhile().await? {
            return Err(self.refuse(StaffError::Conflict("changed_meanwhile")).await);
        }
        self.write(before, after, None).await?;
        Ok(self.transaction.commit().await?)
    }

    /// Looks after the change has locked its rows, so that whoever was faster
    /// has committed and is seen.
    async fn changed_meanwhile(&self) -> Result<bool, StaffError> {
        let Some(seen) = &self.actor.seen else {
            return Ok(false);
        };
        if !is_revision(seen) {
            return Err(StaffError::Invalid("revision"));
        }
        Ok(self
            .transaction
            .query_one(
                // A setting also changes with its category. An admin session
                // lasts a day at most, and so does a page.
                "SELECT EXISTS (
                    SELECT 1 FROM staff_audit_log
                    WHERE result = 'done' AND occurred_at > now() - INTERVAL '25 hours'
                      AND transaction_id IS NOT NULL
                      AND NOT pg_visible_in_snapshot(transaction_id, $3::TEXT::pg_snapshot)
                      AND ((target_type, target_id) = ($1::TEXT, $2::TEXT)
                           OR $1::TEXT = 'setting' AND target_type = 'setting_category'
                              AND target_id = (SELECT category.category_name
                                               FROM config_parameters AS setting
                                               JOIN config_categories AS category
                                                 USING (category_id)
                                               WHERE setting.parameter_key = $2::TEXT))
                 ) AS changed",
                &[&self.spec.target.kind, &self.spec.target.id, seen],
            )
            .await?
            .get("changed"))
    }

    /// Undoes everything, puts the refusal on record and returns it.
    pub async fn refuse(self, error: StaffError) -> StaffError {
        let recorded = async {
            self.transaction.batch_execute("ROLLBACK; BEGIN").await?;
            self.write(None, None, Some(error.code())).await?;
            Ok::<_, StaffError>(self.transaction.commit().await?)
        };
        match recorded.await {
            Ok(()) => error,
            Err(cause) => cause,
        }
    }

    async fn write(
        &self,
        before: Option<Value>,
        after: Option<Value>,
        refusal: Option<&str>,
    ) -> Result<(), StaffError> {
        insert_entry(
            &*self.transaction,
            AuditEntry {
                actor: self.actor,
                roles: &self.roles,
                action: self.spec.name,
                target_type: self.spec.target.kind,
                target_id: &self.spec.target.id,
                universe_id: self.spec.target.universe_id,
                reason: self
                    .spec
                    .reason
                    .as_deref()
                    .filter(|reason| reason.chars().count() <= 500),
                before,
                after,
                refusal,
            },
        )
        .await
    }
}

/// The text form of a snapshot: the oldest running transaction, the next one,
/// and those running in between.
fn is_revision(text: &str) -> bool {
    let mut parts = text.split(':');
    let number = |part: Option<&str>| {
        part.filter(|part| part.bytes().all(|byte| byte.is_ascii_digit()))?
            .parse::<u64>()
            .ok()
    };
    let (Some(first), Some(next)) = (number(parts.next()), number(parts.next())) else {
        return false;
    };
    let (Some(running), None) = (parts.next(), parts.next()) else {
        return false;
    };
    let mut earlier = first;
    0 < first
        && first <= next
        && (running.is_empty()
            || running.split(',').all(|part| {
                let running = number(Some(part)).filter(|id| (earlier..next).contains(id));
                earlier = running.map_or(u64::MAX, |id| id + 1);
                running.is_some()
            }))
}

impl Database {
    /// The state of the database now, for [`StaffActor::having_seen`]. Read it
    /// before the data of a page.
    pub async fn staff_revision(&self) -> Result<String, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_one("SELECT pg_current_snapshot()::TEXT AS revision", &[])
            .await?
            .get("revision"))
    }

    /// A connection for [`StaffAction::begin`].
    pub async fn staff_connection(&self) -> Result<deadpool_postgres::Client, StaffError> {
        Ok(self.pool.get().await?)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_revision_is_a_snapshot() {
        for good in ["7:7:", "7:10:7", "7:10:7,9"] {
            assert!(super::is_revision(good), "{good}");
        }
        for bad in [
            "", "7", "7:7", "0:7:", "9:7:", "7:10:10", "7:10:9,8", "7:10:8,8", "7:10:,", "7:7::",
            "a:7:", "+7:8:", "7:10:6", "7:10:8;",
        ] {
            assert!(!super::is_revision(bad), "{bad}");
        }
    }
}
