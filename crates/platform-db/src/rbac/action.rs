//! The one way to change something as staff.

use deadpool_postgres::{ClientWrapper, Object, Transaction};
use platform_auth::Permission;
use serde_json::{json, Value};

use super::access::{held_grants, held_roles};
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Identity {
    Session {
        user_id: i32,
        session_id: String,
        address: Option<String>,
    },
    /// Signed in on another shard, where the account, its rights and its session
    /// are. What it does here is on record here.
    Visitor {
        user_id: i32,
        session_id: String,
        address: Option<String>,
        home: Home,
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

/// The shard of an account.
#[derive(Clone)]
struct Home {
    shard_id: String,
    database: Database,
}

impl std::fmt::Debug for Home {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.shard_id)
    }
}

impl PartialEq for Home {
    fn eq(&self, other: &Self) -> bool {
        self.shard_id == other.shard_id
    }
}

impl Eq for Home {}

impl StaffActor {
    /// The same person, acting on another shard than that of the account.
    /// Somebody who reads through the MCP server is on record as before.
    pub fn visiting(&self, home_shard_id: &str, home: &Database) -> Self {
        match &self.identity {
            Identity::Session {
                user_id,
                session_id,
                address,
            } => Self {
                identity: Identity::Visitor {
                    user_id: *user_id,
                    session_id: session_id.clone(),
                    address: address.clone(),
                    home: Home {
                        shard_id: home_shard_id.to_string(),
                        database: home.clone(),
                    },
                },
            },
            _ => self.clone(),
        }
    }

    /// The database with the account, if it is another one than that acted on.
    pub(super) fn home(&self) -> Option<&Database> {
        match &self.identity {
            Identity::Visitor { home, .. } => Some(&home.database),
            _ => None,
        }
    }

    pub(crate) fn is_visitor(&self) -> bool {
        self.home().is_some()
    }

    /// Enters the person on this shard, which records may then name.
    pub async fn introduce(&self, home: &Database, here: &Database) -> Result<(), StaffError> {
        let Some(user_id) = self.user_id() else {
            return Ok(());
        };
        let username: String = home
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT username::TEXT FROM users WHERE id = $1",
                &[&user_id],
            )
            .await?
            .ok_or(StaffError::SessionRequired)?
            .get(0);
        here.pool
            .get()
            .await?
            .execute("SELECT person_elsewhere($1, $2)", &[&user_id, &username])
            .await?;
        Ok(())
    }

    pub fn session(user_id: i32, session_id: &str, address: Option<String>) -> Self {
        Self {
            identity: Identity::Session {
                user_id,
                session_id: session_id.to_string(),
                address,
            },
        }
    }

    /// The holder of a staff MCP token, for reading only.
    pub fn mcp(user_id: i32, token_id: i64, address: Option<String>) -> Self {
        Self {
            identity: Identity::Mcp {
                user_id,
                token_id,
                address,
            },
        }
    }

    /// Someone with a shell on the server. Only the local command uses this.
    pub(super) fn host() -> Self {
        Self {
            identity: Identity::Host,
        }
    }

    pub(crate) fn rule() -> Self {
        Self {
            identity: Identity::Rule,
        }
    }

    /// Only for the roles that follow a provider's groups.
    pub(super) fn provider() -> Self {
        Self {
            identity: Identity::Provider,
        }
    }

    pub fn user_id(&self) -> Option<i32> {
        match &self.identity {
            Identity::Session { user_id, .. }
            | Identity::Visitor { user_id, .. }
            | Identity::Mcp { user_id, .. } => Some(*user_id),
            Identity::Host | Identity::Rule | Identity::Provider => None,
        }
    }

    pub fn address(&self) -> Option<&str> {
        match &self.identity {
            Identity::Session { address, .. }
            | Identity::Visitor { address, .. }
            | Identity::Mcp { address, .. } => address.as_deref(),
            Identity::Host | Identity::Rule | Identity::Provider => None,
        }
    }

    pub(crate) fn session_id(&self) -> Option<&str> {
        match &self.identity {
            Identity::Session { session_id, .. } | Identity::Visitor { session_id, .. } => {
                Some(session_id)
            }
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
            Identity::Session { .. } | Identity::Visitor { .. } => "admin",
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
    /// Holds the rights of a visitor where they are, so that nobody takes them
    /// away while the action runs. The connection is closed with the action.
    _home: Option<ClientWrapper>,
}

/// What a visitor may do, and the hold on it.
struct Visit {
    hold: ClientWrapper,
    roles: Vec<String>,
    proved: bool,
    /// For `staff_permissions()` on this shard.
    grants: Value,
}

async fn visit(actor: &StaffActor, home: &Database) -> Result<Visit, StaffError> {
    let (user_id, session_id) = (actor.user_id(), actor.session_id());
    let hold = Object::take(home.pool.get().await?);
    hold.batch_execute("BEGIN").await?;
    hold.execute(
        "SELECT pg_advisory_xact_lock_shared($1)",
        &[&STAFF_RBAC_LOCK],
    )
    .await?;
    let proved: bool = hold
        .query_opt(
            "SELECT COALESCE(LEAST(session.authenticated_at, session.second_factor_at)
                             >= now() - make_interval(secs => settings.step_up_seconds)
                             AND session.second_factor_at IS NOT NULL, FALSE) AS proved
             FROM auth_sessions AS session
             CROSS JOIN staff_security_settings AS settings
             JOIN users ON users.id = session.user_id
             WHERE session.session_id = $1 AND session.user_id = $2
               AND session.revoked_at IS NULL AND session.expires_at > now()
               AND staff_session_is_open(session.session_id)
               AND NOT users.is_banned AND NOT users.privacy_restriction_active
               AND NOT users.privacy_erasure_pending AND users.privacy_erased_at IS NULL",
            &[&session_id, &user_id],
        )
        .await?
        .ok_or(StaffError::SessionRequired)?
        .get("proved");
    let user_id = user_id.ok_or(StaffError::SessionRequired)?;
    let grants: Vec<Value> = held_grants(&*hold, user_id)
        .await?
        .into_iter()
        .map(|(universe_id, permissions)| {
            json!({"universeId": universe_id, "permissions": permissions})
        })
        .collect();
    Ok(Visit {
        roles: held_roles(&*hold, user_id).await?,
        hold,
        proved,
        grants: json!({"userId": user_id, "grants": grants}),
    })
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
    pub(super) async fn begin_exclusive(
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
        let visit = match actor.home() {
            Some(home) => Some(visit(actor, home).await?),
            None => None,
        };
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
        let proved = visit.as_ref().map(|visit| visit.proved);
        let (roles, home) = match visit {
            Some(visit) => {
                transaction
                    .execute(
                        "SELECT set_config('app.visiting_staff', $1, TRUE)",
                        &[&visit.grants.to_string()],
                    )
                    .await?;
                (visit.roles, Some(visit.hold))
            }
            None => (Vec::new(), None),
        };
        let mut action = Self {
            transaction,
            actor,
            roles,
            spec,
            _home: home,
        };
        match action.check(proved).await {
            Ok(()) => Ok(action),
            Err(error @ (StaffError::Busy(_) | StaffError::Database(_))) => Err(error),
            Err(refusal) => Err(action.refuse(refusal).await),
        }
    }

    /// `visitor_proved`: of a visitor, whether there is a recent sign-in proof.
    async fn check(&mut self, visitor_proved: Option<bool>) -> Result<(), StaffError> {
        if let Some(token_id) = self.actor.mcp_token_id() {
            self.check_mcp_token(token_id).await?;
        }
        if let (Some(user_id), Some(session_id)) = (self.actor.user_id(), self.actor.session_id()) {
            let (allowed, proved) = match visitor_proved {
                Some(proved) => (self.may(user_id).await?, proved),
                None => {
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
                    (
                        row.get("allowed"),
                        row.get::<_, Option<bool>>("proved") == Some(true),
                    )
                }
            };
            if !allowed {
                return Err(StaffError::PermissionDenied);
            }
            if self.spec.destructive && !proved {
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
        if self.may(user_id).await? {
            Ok(())
        } else {
            Err(StaffError::PermissionDenied)
        }
    }

    async fn may(&self, user_id: i32) -> Result<bool, StaffError> {
        Ok(self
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
            .get("allowed"))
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
        self.write(before, after, None).await?;
        Ok(self.transaction.commit().await?)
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

impl Database {
    /// A connection for [`StaffAction::begin`].
    pub async fn staff_connection(&self) -> Result<deadpool_postgres::Client, StaffError> {
        Ok(self.pool.get().await?)
    }
}
