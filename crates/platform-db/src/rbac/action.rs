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

/// What a token may do without a second person: a search that is an action only
/// to be on record, and changes that harm nobody. Never a destructive one.
const AT_ONCE: &[&str] = &["chat.search", "case.assign", "case.note", "fleet.retry"];

/// What no token does, not even with an approval (MCP-012).
const NEVER_BY_TOKEN: &[Permission] = &[
    Permission::AdminManage,
    Permission::SecurityManage,
    Permission::PaymentsRefund,
    Permission::UserImpersonate,
    Permission::McpApprove,
];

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
    /// Signed in on another shard, where the account, its rights and its session
    /// are. What it does here is on record here.
    Visitor {
        user_id: i32,
        session_id: String,
        address: Option<String>,
        home: Home,
    },
    /// Through the MCP server, without a session.
    Mcp {
        user_id: i32,
        token_id: i64,
        address: Option<String>,
        purpose: Purpose,
    },
    Host,
    /// An automatic rule, not a person.
    Rule,
    /// The groups of a sign-in provider.
    Provider,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Purpose {
    /// Reading, and what is in [`AT_ONCE`].
    AtOnce,
    /// Does a change to see what comes of it, and undoes it.
    Rehearsal,
    /// Somebody else looked at the request and wants it done.
    Approved {
        approval_id: i64,
        by: Box<StaffActor>,
    },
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
                seen: self.seen.clone(),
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
            seen: None,
        }
    }

    /// A change is then refused if somebody else changed the same thing after
    /// this [`Database::staff_revision`], on which the page was built.
    pub fn having_seen(mut self, revision: Option<String>) -> Self {
        self.seen = revision;
        self
    }

    /// The holder of a staff MCP token. Changes nothing but what is harmless.
    pub fn mcp(user_id: i32, token_id: i64, address: Option<String>) -> Self {
        Self {
            identity: Identity::Mcp {
                user_id,
                token_id,
                address,
                purpose: Purpose::AtOnce,
            },
            seen: None,
        }
    }

    fn mcp_for(&self, purpose: Purpose) -> Option<Self> {
        match &self.identity {
            Identity::Mcp {
                user_id,
                token_id,
                address,
                ..
            } => Some(Self {
                identity: Identity::Mcp {
                    user_id: *user_id,
                    token_id: *token_id,
                    address: address.clone(),
                    purpose,
                },
                seen: self.seen.clone(),
            }),
            _ => None,
        }
    }

    /// The same token, to find out what a change would do. `staff_change` then
    /// answers with the change and undoes it. `None` for any other actor.
    pub fn rehearsing(&self) -> Option<Self> {
        self.mcp_for(Purpose::Rehearsal)
    }

    /// The same token, for one request that `by` approves. Both must have the
    /// rights when the change runs. `None` for any other actor.
    pub fn approved(&self, approval_id: i64, by: Self) -> Option<Self> {
        self.mcp_for(Purpose::Approved {
            approval_id,
            by: Box::new(by),
        })
    }

    pub fn is_mcp(&self) -> bool {
        matches!(self.identity, Identity::Mcp { .. })
    }

    pub fn is_rehearsal(&self) -> bool {
        matches!(
            self.identity,
            Identity::Mcp {
                purpose: Purpose::Rehearsal,
                ..
            }
        )
    }

    /// The request this actor may carry out, and who approves it.
    pub fn approval(&self) -> Option<(i64, &Self)> {
        match &self.identity {
            Identity::Mcp {
                purpose: Purpose::Approved { approval_id, by },
                ..
            } => Some((*approval_id, by)),
            _ => None,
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
    /// Of an approved request, for the person who asked.
    answer: Option<Value>,
    /// Holds the rights of a visitor where they are, so that nobody takes them
    /// away while the action runs. The connection is closed with the action.
    _home: Option<ClientWrapper>,
}

/// What a person may do now in the open admin session they act with.
struct Standing {
    allowed: bool,
    proved: bool,
    roles: Vec<String>,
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
            answer: None,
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
            let standing = match visitor_proved {
                Some(proved) => Standing {
                    allowed: self.can(user_id, self.spec.permission).await?,
                    proved,
                    roles: std::mem::take(&mut self.roles),
                },
                None => self.standing(user_id, session_id).await?,
            };
            self.roles = standing.roles;
            if !standing.allowed {
                return Err(StaffError::PermissionDenied);
            }
            if self.spec.destructive && !standing.proved {
                return Err(StaffError::StepUpRequired);
            }
            self.check_rank(user_id).await?;
        }
        match &self.spec.reason {
            None if self.spec.destructive => Err(StaffError::Invalid("reason_required")),
            Some(reason) if reason.chars().count() > 500 => {
                Err(StaffError::Invalid("reason_too_long"))
            }
            _ => Ok(()),
        }
    }

    async fn standing(&self, user_id: i32, session_id: &str) -> Result<Standing, StaffError> {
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
        Ok(Standing {
            allowed: row.get("allowed"),
            proved: row.get::<_, Option<bool>>("proved") == Some(true),
            roles: row.get("roles"),
        })
    }

    /// Nobody acts on their own account, or on staff who are not below them.
    async fn check_rank(&self, user_id: i32) -> Result<(), StaffError> {
        let Some(player_id) = self.spec.target.player_id else {
            return Ok(());
        };
        if player_id == user_id {
            return Err(StaffError::OwnAccount);
        }
        // Roles have their own rule: nobody gives or takes what they do not hold.
        if self.spec.target.kind == STAFF_KIND {
            return Ok(());
        }
        let above: bool = self
            .transaction
            .query_one(
                "SELECT staff_outranks($1, $2, $3) AS above",
                &[&user_id, &player_id, &self.spec.target.universe_id],
            )
            .await?
            .get("above");
        if above {
            Ok(())
        } else {
            Err(StaffError::Outranked)
        }
    }

    async fn can(&self, user_id: i32, permission: Permission) -> Result<bool, StaffError> {
        Ok(self
            .transaction
            .query_one(
                "SELECT staff_can($1, $2, $3) AS allowed",
                &[
                    &user_id,
                    &self.spec.target.universe_id,
                    &permission.as_str(),
                ],
            )
            .await?
            .get("allowed"))
    }

    /// A token acts with the rights its owner has now. Alone it only does what
    /// is harmless; anything else needs a second person, who is checked too.
    async fn check_mcp_token(&mut self, token_id: i64) -> Result<(), StaffError> {
        let user_id = self.actor.user_id().ok_or(StaffError::SessionRequired)?;
        let approval = self.actor.approval();
        let alone = approval.is_none() && !self.actor.is_rehearsal();
        if alone && (self.spec.destructive || !AT_ONCE.contains(&self.spec.name)) {
            return Err(StaffError::SessionRequired);
        }
        if NEVER_BY_TOKEN.contains(&self.spec.permission) {
            return Err(StaffError::PermissionDenied);
        }
        if let Some((approval_id, by)) = approval {
            self.check_approval(approval_id, user_id, by).await?;
        }
        // The person who approves cannot do anything about this one.
        let lost = |refusal| match approval {
            Some(_) => StaffError::Conflict("requester_lost_access"),
            None => refusal,
        };
        usable_staff_token(&*self.transaction, token_id, user_id, self.actor.address())
            .await?
            .filter(|token| token.address_allowed)
            .ok_or(lost(StaffError::SessionRequired))?;
        self.roles = held_roles(&*self.transaction, user_id).await?;
        if !self.can(user_id, self.spec.permission).await? {
            return Err(lost(StaffError::PermissionDenied));
        }
        match self.check_rank(user_id).await {
            Err(refusal @ (StaffError::OwnAccount | StaffError::Outranked)) => Err(lost(refusal)),
            result => result,
        }
    }

    /// Keeps the request locked until the change is done, so that it is done
    /// once, and looks at the person who approves it.
    async fn check_approval(
        &self,
        approval_id: i64,
        user_id: i32,
        by: &StaffActor,
    ) -> Result<(), StaffError> {
        let row = self
            .transaction
            .query_opt(
                "SELECT status, user_id FROM mcp_approvals WHERE id = $1 FOR UPDATE",
                &[&approval_id],
            )
            .await?
            .filter(|row| row.get::<_, i32>("user_id") == user_id)
            .ok_or(StaffError::NotFound)?;
        if row.get::<_, &str>("status") != "waiting" {
            return Err(StaffError::Conflict("approval_done"));
        }
        // Only now, because the lock may have taken a while.
        let expired: bool = self
            .transaction
            .query_one(
                "SELECT expires_at <= clock_timestamp() AS expired
                 FROM mcp_approvals WHERE id = $1",
                &[&approval_id],
            )
            .await?
            .get("expired");
        if expired {
            return Err(StaffError::Conflict("approval_expired"));
        }
        let (Some(approver), Some(session_id)) = (by.user_id(), by.session_id()) else {
            return Err(StaffError::SessionRequired);
        };
        if approver == user_id {
            return Err(StaffError::Conflict("own_request"));
        }
        let standing = self.standing(approver, session_id).await?;
        if !standing.allowed || !self.can(approver, Permission::McpApprove).await? {
            return Err(StaffError::PermissionDenied);
        }
        if !standing.proved {
            return Err(StaffError::StepUpRequired);
        }
        self.check_rank(approver).await
    }

    pub fn transaction(&self) -> &Transaction<'a> {
        &self.transaction
    }

    /// Names the target once it is known, for example a row just created.
    pub fn set_target_id(&mut self, id: impl ToString) {
        self.spec.target.id = id.to_string();
    }

    /// What an approved request answers, for the person who asked.
    pub(crate) fn set_answer(&mut self, answer: Value) {
        self.answer = Some(answer);
    }

    /// The target as staff see it before they approve.
    pub(crate) fn described(&self) -> Value {
        let target = &self.spec.target;
        json!({
            "action": self.spec.name,
            "target": {
                "kind": target.kind,
                "id": target.id,
                "universeId": target.universe_id,
                "playerId": target.player_id,
            },
        })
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
        if self.actor.is_rehearsal() {
            // Dropping the transaction undoes everything.
            return Err(StaffError::SessionRequired);
        }
        if self.changed_meanwhile().await? {
            return Err(self.refuse(StaffError::Conflict("changed_meanwhile")).await);
        }
        self.write(before, after, None).await?;
        if let Some((approval_id, by)) = self.actor.approval() {
            self.close_approval(approval_id, by).await?;
        }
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

    async fn close_approval(&self, approval_id: i64, by: &StaffActor) -> Result<(), StaffError> {
        let approver = by.user_id().ok_or(StaffError::SessionRequired)?;
        let closed = self
            .transaction
            .execute(
                "UPDATE mcp_approvals
                 SET status = 'done', decided_by = $2, decided_at = clock_timestamp(), answer = $3
                 WHERE id = $1 AND status = 'waiting'",
                &[&approval_id, &approver, &self.answer],
            )
            .await?;
        if closed != 1 {
            return Err(StaffError::Conflict("approval_done"));
        }
        insert_entry(
            &*self.transaction,
            AuditEntry {
                actor: by,
                roles: &held_roles(&*self.transaction, approver).await?,
                action: "mcp.approval_approved",
                target_type: "mcp_approval",
                target_id: &approval_id.to_string(),
                universe_id: self.spec.target.universe_id,
                reason: None,
                before: None,
                after: Some(json!({
                    "action": self.spec.name,
                    "requestedBy": self.actor.user_id(),
                })),
                refusal: None,
            },
        )
        .await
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
        let after = match self.actor.approval() {
            None => after,
            Some((approval_id, by)) => {
                let mut state = match after {
                    Some(Value::Object(state)) => state,
                    None => serde_json::Map::new(),
                    Some(other) => serde_json::Map::from_iter([("state".to_string(), other)]),
                };
                state.insert("approvalId".to_string(), json!(approval_id));
                state.insert("approvedBy".to_string(), json!(by.user_id()));
                Some(Value::Object(state))
            }
        };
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
