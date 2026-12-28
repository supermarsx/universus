//! The one way to change something as staff.

use deadpool_postgres::{ClientWrapper, Object, Transaction};
use platform_auth::Permission;
use serde_json::{json, Value};
use tokio_postgres::GenericClient;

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
    Permission::PaymentsPrices,
    Permission::PaymentsRefund,
    Permission::UserImpersonate,
    Permission::UserVerifyEmail,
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
        /// The shard of the account and the token, if it is not the one acted on.
        home: Option<Home>,
    },
    /// Approved a change for another shard a moment ago, in the session that had
    /// this sign-in proof. Only looks over the change of somebody else.
    Approver {
        user_id: i32,
        proof_at: String,
        home: Option<Home>,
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
    /// Does a change to see what comes of it, and undoes it. With somebody who
    /// is about to approve it, their rights are looked at as well.
    Rehearsal { by: Option<Box<StaffActor>> },
    /// Somebody else looked at the request and wants it done.
    Approved {
        approval_id: i64,
        by: Box<StaffActor>,
        elsewhere: Option<ChangeElsewhere>,
    },
}

/// A change whose request is on another shard. See step 284.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeElsewhere {
    pub change_id: String,
    /// Where the request is.
    pub home_shard_id: String,
    pub tool: String,
    /// What the request is about, as it was shown.
    pub universe_id: Option<i64>,
}

/// One change at a time looks at the receipt with its number.
pub(crate) const LOCK_CHANGE: &str =
    "SELECT pg_advisory_xact_lock(hashtextextended('mcp_change ' || $1::TEXT, 0))";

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
    pub fn visiting(&self, home_shard_id: &str, home: &Database) -> Self {
        let place = Home {
            shard_id: home_shard_id.to_string(),
            database: home.clone(),
        };
        let mut visiting = self.clone();
        match &mut visiting.identity {
            Identity::Mcp { home, .. } | Identity::Approver { home, .. } => {
                *home = Some(place);
                return visiting;
            }
            _ => {}
        }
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
                    home: place,
                },
                seen: self.seen.clone(),
            },
            _ => visiting,
        }
    }

    /// The database with the account, if it is another one than that acted on.
    pub(super) fn home(&self) -> Option<&Database> {
        match &self.identity {
            Identity::Visitor { home, .. } => Some(&home.database),
            Identity::Mcp { home, .. } | Identity::Approver { home, .. } => {
                home.as_ref().map(|home| &home.database)
            }
            _ => None,
        }
    }

    /// Whoever approved a change for another shard. `proof_at` is what
    /// [`McpApproval`](crate::McpApproval) keeps of their session.
    pub fn approver(user_id: i32, proof_at: String) -> Self {
        Self {
            identity: Identity::Approver {
                user_id,
                proof_at,
                home: None,
            },
            seen: None,
        }
    }

    /// The person of an admin session as seen from the shard of the account.
    pub fn at_home(&self) -> Self {
        match &self.identity {
            Identity::Visitor {
                user_id,
                session_id,
                address,
                ..
            } => Self {
                identity: Identity::Session {
                    user_id: *user_id,
                    session_id: session_id.clone(),
                    address: address.clone(),
                },
                seen: self.seen.clone(),
            },
            _ => self.clone(),
        }
    }

    /// For changes that check the rights in the database by themselves, as those
    /// of privacy do: lets them know what a visitor holds, and keeps it so until
    /// the returned hold is dropped. Drop it after the commit.
    pub(crate) async fn vouched_in(
        &self,
        transaction: &impl GenericClient,
    ) -> Result<Option<Vouched>, StaffError> {
        let Some(home) = self.home() else {
            return Ok(None);
        };
        let visit = visit(self, home).await?;
        transaction
            .execute(
                "SELECT set_config('app.visiting_staff', $1, TRUE)",
                &[&visit.grants.to_string()],
            )
            .await?;
        Ok(Some(Vouched { _hold: visit.hold }))
    }

    /// The shard of the account of a visitor.
    pub(crate) fn home_shard_id(&self) -> Option<&str> {
        match &self.identity {
            Identity::Visitor { home, .. } => Some(&home.shard_id),
            Identity::Mcp { home, .. } | Identity::Approver { home, .. } => {
                home.as_ref().map(|home| home.shard_id.as_str())
            }
            _ => None,
        }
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
            .await
            .map(|_| ())
            .map_err(|cause| match cause.code() {
                // An account here has the same number. It is not that person.
                Some(code) if code.code() == "UV011" => {
                    StaffError::Conflict("number_on_two_shards")
                }
                _ => cause.into(),
            })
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
                home: None,
            },
            seen: None,
        }
    }

    fn mcp_for(&self, wanted: Purpose) -> Option<Self> {
        let mut actor = self.clone();
        match &mut actor.identity {
            Identity::Mcp { purpose, .. } => *purpose = wanted,
            _ => return None,
        }
        Some(actor)
    }

    /// The same token, to find out what a change would do. `staff_change` then
    /// answers with the change and undoes it. `None` for any other actor.
    pub fn rehearsing(&self) -> Option<Self> {
        self.mcp_for(Purpose::Rehearsal { by: None })
    }

    /// The same, and whether `by` could approve it.
    pub fn rehearsing_for(&self, by: Self) -> Option<Self> {
        self.mcp_for(Purpose::Rehearsal {
            by: Some(Box::new(by)),
        })
    }

    /// The same token, for one request that `by` approves. Both must have the
    /// rights when the change runs. `None` for any other actor.
    pub fn approved(&self, approval_id: i64, by: Self) -> Option<Self> {
        self.mcp_for(Purpose::Approved {
            approval_id,
            by: Box::new(by),
            elsewhere: None,
        })
    }

    /// The same for a request on another shard, which says "running" by now.
    pub fn approved_elsewhere(
        &self,
        approval_id: i64,
        by: Self,
        change: ChangeElsewhere,
    ) -> Option<Self> {
        self.mcp_for(Purpose::Approved {
            approval_id,
            by: Box::new(by),
            elsewhere: Some(change),
        })
    }

    pub fn is_mcp(&self) -> bool {
        matches!(self.identity, Identity::Mcp { .. })
    }

    pub fn is_rehearsal(&self) -> bool {
        matches!(
            self.identity,
            Identity::Mcp {
                purpose: Purpose::Rehearsal { .. },
                ..
            }
        )
    }

    /// The request this actor may carry out, and who approves it.
    pub fn approval(&self) -> Option<(i64, &Self)> {
        match &self.identity {
            Identity::Mcp {
                purpose:
                    Purpose::Approved {
                        approval_id, by, ..
                    },
                ..
            } => Some((*approval_id, by)),
            _ => None,
        }
    }

    /// Whoever approves what this actor does, or is about to.
    pub fn second_person(&self) -> Option<&Self> {
        match &self.identity {
            Identity::Mcp {
                purpose: Purpose::Rehearsal { by },
                ..
            } => by.as_deref(),
            _ => self.approval().map(|(_, by)| by),
        }
    }

    fn elsewhere(&self) -> Option<&ChangeElsewhere> {
        match &self.identity {
            Identity::Mcp {
                purpose: Purpose::Approved { elsewhere, .. },
                ..
            } => elsewhere.as_ref(),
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
            | Identity::Mcp { user_id, .. }
            | Identity::Approver { user_id, .. } => Some(*user_id),
            Identity::Host | Identity::Rule | Identity::Provider => None,
        }
    }

    pub fn address(&self) -> Option<&str> {
        match &self.identity {
            Identity::Session { address, .. }
            | Identity::Visitor { address, .. }
            | Identity::Mcp { address, .. } => address.as_deref(),
            Identity::Approver { .. } | Identity::Host | Identity::Rule | Identity::Provider => {
                None
            }
        }
    }

    /// Only a local browser session may request or review a self-grant.
    /// The caller supplies roles from the live staff access check.
    pub fn local_superadmin(&self, roles: &[String]) -> bool {
        matches!(self.identity, Identity::Session { .. })
            && roles.iter().any(|role| role == "superadmin")
    }

    pub async fn can_edit_own_player(&self, db: &Database) -> Result<bool, StaffError> {
        let Identity::Session { user_id, .. } = &self.identity else {
            return Ok(false);
        };
        let client = db.pool.get().await?;
        Ok(client
            .query_one(SELF_PLAYER_ADMIN, &[user_id])
            .await?
            .get(0))
    }

    pub(crate) fn session_id(&self) -> Option<&str> {
        match &self.identity {
            Identity::Session { session_id, .. } | Identity::Visitor { session_id, .. } => {
                Some(session_id)
            }
            Identity::Mcp { .. }
            | Identity::Approver { .. }
            | Identity::Host
            | Identity::Rule
            | Identity::Provider => None,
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
            Identity::Session { .. } | Identity::Visitor { .. } | Identity::Approver { .. } => {
                "admin"
            }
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
    /// The universe for the audit entry, if the one above is on another shard.
    /// Such an entry would be in the way when that universe moves here.
    pub(super) recorded_in: Option<i64>,
    /// The player gets something of value, so the household counts as well.
    pub(super) gets_something: bool,
    /// Derived from the typed grant and original requester, never the request body.
    pub(super) self_grant: bool,
}

impl StaffTarget {
    pub(crate) fn giving(self, self_grant: bool) -> Self {
        Self {
            gets_something: true,
            self_grant,
            ..self
        }
    }

    pub(crate) fn universe_id(&self) -> Option<i64> {
        self.universe_id
    }

    pub(crate) fn player_id(&self) -> Option<i32> {
        self.player_id
    }

    pub(crate) fn recorded_in(self, universe_id: Option<i64>) -> Self {
        Self {
            recorded_in: universe_id,
            ..self
        }
    }

    pub fn player(universe_id: i64, user_id: i32) -> Self {
        Self {
            kind: "player",
            id: user_id.to_string(),
            universe_id: Some(universe_id),
            player_id: Some(user_id),
            recorded_in: None,
            gets_something: false,
            self_grant: false,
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
            recorded_in: None,
            gets_something: false,
            self_grant: false,
        }
    }

    /// Something that belongs to no universe, such as a setting or a role.
    pub fn platform(kind: &'static str, id: impl ToString) -> Self {
        Self {
            kind,
            id: id.to_string(),
            universe_id: None,
            player_id: None,
            recorded_in: None,
            gets_something: false,
            self_grant: false,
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
    /// Hold the rights of visitors where they are, so that nobody takes them
    /// away while the action runs. The connections are closed with the action.
    holds: Vec<ClientWrapper>,
    /// Of a session: its last sign-in proof, as text.
    proof_at: Option<String>,
    /// Of the person who approves.
    approver_roles: Vec<String>,
}

/// What a person may do now in the open admin session they act with.
struct Standing {
    allowed: bool,
    proved: bool,
    roles: Vec<String>,
    proof_at: Option<String>,
}

/// The rights of a visitor stay as they are while this exists.
pub(crate) struct Vouched {
    _hold: ClientWrapper,
}

/// What a visitor may do, and the hold on it.
struct Visit {
    hold: ClientWrapper,
    roles: Vec<String>,
    proof: Proof,
    /// For `staff_permissions()` on this shard.
    grants: Value,
}

#[derive(Clone, Default)]
struct Proof {
    /// Recent enough. Never that of a token.
    recent: bool,
    at: Option<String>,
}

/// Looks at the session, the token or the earlier proof that somebody acts with,
/// on the shard of the account. The rows stay locked until the transaction ends:
/// a ban, a sign-out or the end of the token then waits for it.
async fn hold_proof(client: &impl GenericClient, actor: &StaffActor) -> Result<Proof, StaffError> {
    let user_id = actor.user_id().ok_or(StaffError::SessionRequired)?;
    client
        .execute("SELECT 1 FROM users WHERE id = $1 FOR SHARE", &[&user_id])
        .await?;
    if let Some(token_id) = actor.mcp_token_id() {
        client
            .execute(
                "SELECT 1 FROM mcp_tokens WHERE id = $1 FOR SHARE",
                &[&token_id],
            )
            .await?;
        return usable_staff_token(client, token_id, user_id, actor.address())
            .await?
            .filter(|token| token.address_allowed)
            .map(|_| Proof::default())
            .ok_or(StaffError::SessionRequired);
    }
    client
        .execute(
            "SELECT 1 FROM staff_sessions WHERE user_id = $1 FOR SHARE",
            &[&user_id],
        )
        .await?;
    let (session_id, approved_with) = match &actor.identity {
        Identity::Approver { proof_at, .. } => (None, Some(proof_at.as_str())),
        _ => (actor.session_id(), None),
    };
    // One of the two is given. An approval counts for as long as the session
    // lasts it was given in.
    client
        .query_opt(
            "SELECT ($3::TEXT IS NOT NULL
                     OR LEAST(session.authenticated_at, session.second_factor_at)
                        >= now() - make_interval(secs => settings.step_up_seconds))
                        AND session.authenticated_at IS NOT NULL
                        AND session.second_factor_at IS NOT NULL AS recent,
                    LEAST(session.authenticated_at, session.second_factor_at)::TEXT AS proof_at
             FROM auth_sessions AS session
             CROSS JOIN staff_security_settings AS settings
             JOIN users ON users.id = session.user_id
             WHERE session.user_id = $2
               AND ($1::TEXT IS NULL OR session.session_id = $1)
               AND ($3::TEXT IS NULL
                    OR session.second_factor_at IS NOT NULL
                       AND LEAST(session.authenticated_at, session.second_factor_at)
                       >= $3::TEXT::TIMESTAMPTZ)
               AND session.revoked_at IS NULL AND session.expires_at > now()
               AND staff_session_is_open(session.session_id)
               AND NOT users.is_banned AND NOT users.privacy_restriction_active
               AND NOT users.privacy_erasure_pending AND users.privacy_erased_at IS NULL
             ORDER BY session.session_id LIMIT 1
             FOR SHARE OF session",
            &[&session_id, &user_id, &approved_with],
        )
        .await?
        .map(|row| Proof {
            recent: row.get::<_, Option<bool>>("recent") == Some(true),
            at: row.get("proof_at"),
        })
        .ok_or(StaffError::SessionRequired)
}

async fn visit(actor: &StaffActor, home: &Database) -> Result<Visit, StaffError> {
    let hold = Object::take(home.pool.get().await?);
    hold.batch_execute("BEGIN; SET LOCAL lock_timeout = '5s'")
        .await?;
    hold.execute(
        "SELECT pg_advisory_xact_lock_shared($1)",
        &[&STAFF_RBAC_LOCK],
    )
    .await?;
    let proof = hold_proof(&*hold, actor).await?;
    let user_id = actor.user_id().ok_or(StaffError::SessionRequired)?;
    let grants: Vec<Value> = held_grants(&*hold, user_id)
        .await?
        .into_iter()
        .map(|(universe_id, permissions)| {
            json!({"universeId": universe_id, "permissions": permissions})
        })
        .collect();
    // Also until when, for those who give roles: see `require_covered`.
    let rights: Value = hold
        .query_one(
            "SELECT COALESCE(jsonb_agg(jsonb_build_object(
                        'universeId', held.universe_id,
                        'expiresAtUnix', EXTRACT(EPOCH FROM held.expires_at)::BIGINT,
                        'permissions', ARRAY(
                            SELECT permissions.name::TEXT FROM role_permissions
                            JOIN permissions ON permissions.id = role_permissions.permission_id
                            WHERE role_permissions.role_id = held.role_id))), '[]')
             FROM staff_role_grants AS held
             WHERE held.user_id = $1 AND (held.expires_at IS NULL OR held.expires_at > now())",
            &[&user_id],
        )
        .await?
        .get(0);
    Ok(Visit {
        roles: held_roles(&*hold, user_id).await?,
        hold,
        proof,
        grants: json!({"userId": user_id, "grants": grants, "rights": rights}),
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
            Some(home) => match visit(actor, home).await {
                // A token that ended is refused below, where that is recorded.
                Err(StaffError::SessionRequired) if actor.is_mcp() => None,
                visit => Some(visit?),
            },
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
        let mut action = Self {
            transaction,
            actor,
            roles: Vec::new(),
            spec,
            answer: None,
            holds: Vec::new(),
            proof_at: None,
            approver_roles: Vec::new(),
        };
        let checked = match visit {
            Some(visit) => {
                action.welcome(&visit.grants).await?;
                action.roles = visit.roles;
                action.holds.push(visit.hold);
                action.check(Some(visit.proof)).await
            }
            None => action.check(None).await,
        };
        match checked {
            Ok(()) => Ok(action),
            Err(error @ (StaffError::Busy(_) | StaffError::Database(_))) => Err(error),
            Err(refusal) => Err(action.refuse(refusal).await),
        }
    }

    /// Lets `staff_permissions()` know what a visitor holds on their own shard.
    /// One person at a time.
    async fn welcome(&self, grants: &Value) -> Result<(), StaffError> {
        self.transaction
            .execute(
                "SELECT set_config('app.visiting_staff', $1, TRUE)",
                &[&grants.to_string()],
            )
            .await?;
        Ok(())
    }

    /// `visitor`: what was found where the account is.
    async fn check(&mut self, visitor: Option<Proof>) -> Result<(), StaffError> {
        if let Some(token_id) = self.actor.mcp_token_id() {
            self.check_mcp_token(token_id, visitor.is_some()).await?;
        }
        if let (Some(user_id), Some(session_id)) = (self.actor.user_id(), self.actor.session_id()) {
            let standing = match visitor {
                Some(proof) => Standing {
                    allowed: self.can(user_id, self.spec.permission).await?,
                    proved: proof.recent,
                    roles: std::mem::take(&mut self.roles),
                    proof_at: proof.at,
                },
                None => self.standing(user_id, session_id).await?,
            };
            self.roles = standing.roles;
            self.proof_at = standing.proof_at;
            if !standing.allowed {
                return Err(StaffError::PermissionDenied);
            }
            if self.spec.destructive && !standing.proved {
                return Err(StaffError::StepUpRequired);
            }
            self.check_rank(user_id).await?;
        }
        if self.spec.permission == Permission::UserVerifyEmail
            && (self.actor.session_id().is_none() || !self.roles.iter().any(|r| r == "superadmin"))
        {
            return Err(StaffError::PermissionDenied);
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
                        LEAST(session.authenticated_at, session.second_factor_at)::TEXT
                            AS proof_at,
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
            proof_at: row.get("proof_at"),
        })
    }

    /// Only interactive, local administrators may edit their own gameplay.
    async fn check_rank(&self, user_id: i32) -> Result<(), StaffError> {
        let Some(player_id) = self.spec.target.player_id else {
            return Ok(());
        };
        let self_grant = self.spec.target.self_grant
            && self.spec.destructive
            && matches!(self.actor.identity, Identity::Session { .. })
            && self.actor.user_id() == Some(user_id)
            && self
                .transaction
                .query_one(SELF_PLAYER_ADMIN, &[&user_id])
                .await?
                .get::<_, bool>(0);
        if player_id == user_id {
            if self_grant {
                return Ok(());
            }
            // Removing a line is content moderation. Keep the author on the
            // audit target and all permission, scope and reason checks intact.
            if self.spec.name == "chat.delete_line"
                && self.spec.target.kind == "chat_line"
                && self.spec.permission == Permission::ContentModerate
                && !self.spec.target.gets_something
            {
                return Ok(());
            }
            return Err(StaffError::OwnAccount);
        }
        if self.spec.target.gets_something && self.shares_household(user_id, player_id).await? {
            return Err(StaffError::OwnHousehold);
        }
        // A peer Superadmin can review a self-grant, but cannot initiate
        // changes to another Superadmin. Household checks still apply.
        if self_grant && matches!(self.spec.name, "grant.approve" | "grant.refuse") {
            return Ok(());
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

    /// `user_id` is the one who acts or the one who approves.
    async fn shares_household(&self, user_id: i32, player_id: i32) -> Result<bool, StaffError> {
        let home = [Some(self.actor), self.actor.second_person()]
            .into_iter()
            .flatten()
            .find(|person| person.user_id() == Some(user_id))
            .and_then(StaffActor::home);
        let email: Option<String> = match home {
            Some(home) => home
                .pool
                .get()
                .await?
                .query_opt("SELECT email::TEXT FROM users WHERE id = $1", &[&user_id])
                .await?
                .and_then(|row| row.get(0)),
            None => None,
        };
        Ok(self
            .transaction
            .query_one(
                "SELECT same_household($1, $2, $3)",
                &[&user_id, &player_id, &email],
            )
            .await?
            .get(0))
    }

    /// Whether this person holds another right as well where the target is.
    pub(crate) async fn also_holds(&self, permission: Permission) -> Result<bool, StaffError> {
        match self.actor.user_id() {
            Some(user_id) => self.can(user_id, permission).await,
            None => Ok(false),
        }
    }

    /// The sign-in proof of the session that acts, as text.
    pub(crate) fn proof_at(&self) -> Option<&str> {
        self.proof_at.as_deref()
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
    /// `held`: whether the token was found to be good on the shard of its owner.
    async fn check_mcp_token(&mut self, token_id: i64, held: bool) -> Result<(), StaffError> {
        let user_id = self.actor.user_id().ok_or(StaffError::SessionRequired)?;
        let approval = self.actor.approval();
        let alone = approval.is_none() && !self.actor.is_rehearsal();
        if alone && (self.spec.destructive || !AT_ONCE.contains(&self.spec.name)) {
            return Err(StaffError::SessionRequired);
        }
        if NEVER_BY_TOKEN.contains(&self.spec.permission) {
            return Err(StaffError::PermissionDenied);
        }
        match (approval, self.actor.elsewhere()) {
            (Some(_), Some(change)) => self.check_change_elsewhere(change).await?,
            (Some((approval_id, _)), None) => self.check_approval(approval_id, user_id).await?,
            (None, _) => {}
        }
        if let Some(by) = self.actor.second_person() {
            self.check_second_person(user_id, by).await?;
        }
        // The person who approves cannot do anything about this one.
        let lost = |refusal| match self.actor.second_person() {
            Some(_) => StaffError::Conflict("requester_lost_access"),
            None => refusal,
        };
        if self.actor.home().is_none() && approval.is_some() {
            hold_proof(&*self.transaction, self.actor)
                .await
                .map_err(|refusal| match refusal {
                    StaffError::SessionRequired => lost(refusal),
                    other => other,
                })?;
            self.roles = held_roles(&*self.transaction, user_id).await?;
        } else if self.actor.home().is_none() {
            usable_staff_token(&*self.transaction, token_id, user_id, self.actor.address())
                .await?
                .filter(|token| token.address_allowed)
                .ok_or(lost(StaffError::SessionRequired))?;
            self.roles = held_roles(&*self.transaction, user_id).await?;
        } else if !held {
            return Err(lost(StaffError::SessionRequired));
        }
        if !self.can(user_id, self.spec.permission).await? {
            return Err(lost(StaffError::PermissionDenied));
        }
        match self.check_rank(user_id).await {
            Err(
                refusal @ (StaffError::OwnAccount
                | StaffError::OwnHousehold
                | StaffError::Outranked),
            ) => Err(lost(refusal)),
            result => result,
        }
    }

    /// Makes sure that there is no receipt for the change yet, and that nobody
    /// writes one until this has ended.
    async fn check_change_elsewhere(&self, change: &ChangeElsewhere) -> Result<(), StaffError> {
        self.transaction
            .batch_execute("SET LOCAL lock_timeout = '5s'")
            .await?;
        self.transaction
            .execute(LOCK_CHANGE, &[&change.change_id])
            .await?;
        // A statement of its own, because the lock may have taken a while. A
        // merge may have changed the universe since.
        let row = self
            .transaction
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM mcp_change_receipts
                                WHERE change_id = $1::TEXT::UUID) AS ended,
                        $2::BIGINT IS NOT DISTINCT FROM $3::BIGINT
                            OR COALESCE($2 = ANY (universe_with_merged($3)), FALSE) AS same_place",
                &[
                    &change.change_id,
                    &change.universe_id,
                    &self.spec.target.universe_id,
                ],
            )
            .await?;
        if row.get("ended") {
            return Err(StaffError::Conflict("approval_done"));
        }
        // The number stands for something else here.
        if !row.get::<_, bool>("same_place") {
            return Err(StaffError::NotFound);
        }
        Ok(())
    }

    /// Keeps the request locked until the change is done, so that it is done
    /// once.
    async fn check_approval(&self, approval_id: i64, user_id: i32) -> Result<(), StaffError> {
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
        Ok(())
    }

    /// The rights of the person who approves, wherever the account is.
    async fn check_second_person(
        &mut self,
        user_id: i32,
        by: &StaffActor,
    ) -> Result<(), StaffError> {
        let checked = self.look_at_second_person(user_id, by).await;
        match checked {
            // It has been approved already, so nobody else can step in.
            Err(refusal)
                if self.actor.elsewhere().is_some()
                    && !matches!(refusal, StaffError::Busy(_) | StaffError::Database(_)) =>
            {
                Err(StaffError::Conflict("approver_lost_access"))
            }
            checked => checked,
        }
    }

    async fn look_at_second_person(
        &mut self,
        user_id: i32,
        by: &StaffActor,
    ) -> Result<(), StaffError> {
        let approver = by.user_id().ok_or(StaffError::SessionRequired)?;
        if approver == user_id
            && (!matches!(by.identity, Identity::Session { .. })
                || self.actor.approval().is_none()
                || self.actor.elsewhere().is_some()
                || !self
                    .transaction
                    .query_one("SELECT sole_staff_admin($1)", &[&user_id])
                    .await?
                    .get::<_, bool>(0))
        {
            return Err(StaffError::Conflict("own_request"));
        }
        let (proof, before) = match by.home() {
            Some(home) => {
                let visit = visit(by, home).await?;
                let before: Option<String> = self
                    .transaction
                    .query_one("SELECT current_setting('app.visiting_staff', TRUE)", &[])
                    .await?
                    .get(0);
                self.welcome(&visit.grants).await?;
                self.holds.push(visit.hold);
                self.approver_roles = visit.roles;
                (visit.proof, Some(before.unwrap_or_default()))
            }
            None => {
                let proof = hold_proof(&*self.transaction, by).await?;
                self.approver_roles = held_roles(&*self.transaction, approver).await?;
                (proof, None)
            }
        };
        if !self.can(approver, self.spec.permission).await?
            || !self.can(approver, Permission::McpApprove).await?
        {
            return Err(StaffError::PermissionDenied);
        }
        if !proof.recent {
            return Err(StaffError::StepUpRequired);
        }
        self.check_rank(approver).await?;
        if let Some(before) = before {
            // Back to the person who asked.
            self.transaction
                .execute(
                    "SELECT set_config('app.visiting_staff', $1, TRUE)",
                    &[&before],
                )
                .await?;
        }
        Ok(())
    }

    pub fn transaction(&self) -> &Transaction<'a> {
        &self.transaction
    }

    /// Names the target once it is known, for example a row just created.
    pub fn set_target_id(&mut self, id: impl ToString) {
        self.spec.target.id = id.to_string();
    }

    /// For the entry, if something else came of it than was asked for.
    pub(crate) fn set_name(&mut self, name: &'static str) {
        self.spec.name = name;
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
        match (self.actor.approval(), self.actor.elsewhere()) {
            (Some((approval_id, by)), Some(change)) => {
                self.leave_receipt(approval_id, by, change).await?;
            }
            (Some((approval_id, by)), None) => self.close_approval(approval_id, by).await?,
            (None, _) => {}
        }
        // Without its server a hold is gone, and rights may be as well.
        for hold in &self.holds {
            hold.batch_execute("SELECT 1").await?;
        }
        Ok(self.transaction.commit().await?)
    }

    async fn leave_receipt(
        &self,
        approval_id: i64,
        by: &StaffActor,
        change: &ChangeElsewhere,
    ) -> Result<(), StaffError> {
        self.transaction
            .execute(
                "INSERT INTO mcp_change_receipts (change_id, home_shard_id, approval_id,
                    requested_by, approved_by, tool, done, answer)
                 VALUES ($1::TEXT::UUID, $2, $3, $4, $5, $6, TRUE, $7)",
                &[
                    &change.change_id,
                    &change.home_shard_id,
                    &approval_id,
                    &self.actor.user_id(),
                    &by.user_id(),
                    &change.tool,
                    &self.answer,
                ],
            )
            .await?;
        Ok(())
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
                      AND ($1::TEXT NOT IN ('setting', 'setting_category') OR universe_id IS NULL OR universe_id = $4)
                      AND ((target_type, target_id) = ($1::TEXT, $2::TEXT)
                           OR $1::TEXT = 'setting_category' AND target_type = 'setting'
                              AND target_id IN (SELECT setting.parameter_key
                                               FROM config_parameters AS setting
                                               JOIN config_categories AS category USING (category_id)
                                               WHERE category.category_name = $2::TEXT)
                           OR $1::TEXT = 'setting' AND target_type = 'setting_category'
                              AND target_id = (SELECT category.category_name
                                               FROM config_parameters AS setting
                                               JOIN config_categories AS category
                                                 USING (category_id)
                                               WHERE setting.parameter_key = $2::TEXT))
                 ) AS changed",
                &[&self.spec.target.kind, &self.spec.target.id, seen, &self.spec.target.universe_id],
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
                roles: &self.approver_roles,
                action: "mcp.approval_approved",
                target_type: "mcp_approval",
                target_id: &approval_id.to_string(),
                universe_id: self.spec.target.universe_id,
                reason: None,
                before: None,
                after: Some(json!({
                    "action": self.spec.name,
                    "requestedBy": self.actor.user_id(),
                    "soleAdmin": self.actor.user_id() == Some(approver),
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
            self.write(None, None, Some(error.recorded_code())).await?;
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
                if let Some(change) = self.actor.elsewhere() {
                    state.insert("approvalShardId".to_string(), json!(change.home_shard_id));
                }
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
                universe_id: (self.spec.target.recorded_in).or(self.spec.target.universe_id),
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

const SELF_PLAYER_ADMIN: &str = "SELECT EXISTS (
    SELECT 1 FROM staff_role_grants g JOIN roles r ON r.id = g.role_id
    WHERE g.user_id = $1 AND r.protected AND r.name IN ('superadmin','admin')
      AND g.universe_id IS NULL AND (g.expires_at IS NULL OR g.expires_at > now())
)";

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
