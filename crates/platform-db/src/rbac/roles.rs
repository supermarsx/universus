//! Roles, who holds them, and the rules against raising anybody too far.

use deadpool_postgres::Transaction;
use platform_auth::{Permission, EVERY_PERMISSION};
use serde_json::{json, Value};
use tokio_postgres::GenericClient;

use super::action::{StaffAction, StaffActionSpec, StaffActor, StaffTarget};
use super::StaffError;
use crate::Database;

/// Life of a code that approves a second factor.
const ACTIVATION_CODE_SECONDS: i64 = 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffRole {
    pub id: i32,
    pub name: String,
    pub description: Option<String>,
    /// A default role: it can be copied, but not changed or deleted.
    pub is_default: bool,
    pub permissions: Vec<String>,
    pub holders: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffRoleInput {
    pub name: String,
    pub description: Option<String>,
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffGrantInput {
    pub user_id: i32,
    pub role_id: i32,
    /// `None` for every universe.
    pub universe_id: Option<i64>,
    /// `None` until it is removed.
    pub expires_at_unix: Option<i64>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffGrant {
    pub id: i64,
    pub user_id: i32,
    pub username: String,
    pub role_id: i32,
    pub role: String,
    pub universe_id: Option<i64>,
    pub expires_at_unix: Option<i64>,
    pub expired: bool,
    pub granted_by: Option<i32>,
    pub granted_at_unix: i64,
    pub reason: String,
    /// The holder has a second factor that was approved for staff use.
    pub factor_approved: bool,
}

impl Database {
    pub async fn list_staff_roles(&self) -> Result<Vec<StaffRole>, StaffError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT roles.id, roles.name::TEXT AS name, roles.description, roles.protected,
                        ARRAY(SELECT permissions.name::TEXT FROM role_permissions
                              JOIN permissions ON permissions.id = role_permissions.permission_id
                              WHERE role_permissions.role_id = roles.id ORDER BY 1) AS permissions,
                        (SELECT COUNT(DISTINCT user_id) FROM staff_role_grants
                         WHERE role_id = roles.id) AS holders
                 FROM roles ORDER BY roles.id",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| StaffRole {
                id: row.get("id"),
                name: row.get("name"),
                description: row.get("description"),
                is_default: row.get("protected"),
                permissions: row.get("permissions"),
                holders: row.get("holders"),
            })
            .collect())
    }

    pub async fn list_staff_grants(&self) -> Result<Vec<StaffGrant>, StaffError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT held.id, held.user_id, users.username::TEXT AS username, held.role_id,
                        roles.name::TEXT AS role, held.universe_id,
                        EXTRACT(EPOCH FROM held.expires_at)::BIGINT AS expires_at_unix,
                        COALESCE(held.expires_at <= now(), FALSE) AS expired, held.granted_by,
                        EXTRACT(EPOCH FROM held.granted_at)::BIGINT AS granted_at_unix, held.reason,
                        COALESCE(approval.factor_confirmed_at = factor.confirmed_at, FALSE)
                            AS factor_approved
                 FROM staff_role_grants AS held
                 JOIN users ON users.id = held.user_id
                 JOIN roles ON roles.id = held.role_id
                 LEFT JOIN auth_second_factors AS factor ON factor.user_id = held.user_id
                 LEFT JOIN staff_factor_approvals AS approval ON approval.user_id = held.user_id
                 ORDER BY users.username, held.id",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| StaffGrant {
                id: row.get("id"),
                user_id: row.get("user_id"),
                username: row.get("username"),
                role_id: row.get("role_id"),
                role: row.get("role"),
                universe_id: row.get("universe_id"),
                expires_at_unix: row.get("expires_at_unix"),
                expired: row.get("expired"),
                granted_by: row.get("granted_by"),
                granted_at_unix: row.get("granted_at_unix"),
                reason: row.get("reason"),
                factor_approved: row.get("factor_approved"),
            })
            .collect())
    }

    pub async fn create_staff_role(
        &self,
        actor: &StaffActor,
        input: &StaffRoleInput,
        reason: &str,
    ) -> Result<i32, StaffError> {
        let mut client = self.pool.get().await?;
        let mut action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            role_change("role.created", &input.name, reason),
        )
        .await?;
        if let Err(error) = check_role(action.transaction(), actor, input).await {
            return Err(refuse_staff_action(action, error).await);
        }
        let Some(row) = action
            .transaction()
            .query_opt(
                "INSERT INTO roles (name, description, protected) VALUES ($1, $2, FALSE)
                 ON CONFLICT (name) DO NOTHING RETURNING id",
                &[&input.name, &input.description],
            )
            .await?
        else {
            return Err(action.refuse(StaffError::Conflict("role_name_taken")).await);
        };
        let role_id: i32 = row.get("id");
        set_permissions(action.transaction(), role_id, &input.permissions).await?;
        action.set_target_id(role_id);
        action.finish(None, Some(role_json(input))).await?;
        Ok(role_id)
    }

    pub async fn update_staff_role(
        &self,
        actor: &StaffActor,
        role_id: i32,
        input: &StaffRoleInput,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            role_change("role.changed", role_id, reason),
        )
        .await?;
        let checked = async {
            let old = custom_role(action.transaction(), actor, role_id).await?;
            check_role(action.transaction(), actor, input).await?;
            Ok(old)
        };
        let old = match checked.await {
            Ok(old) => old,
            Err(error) => return Err(refuse_staff_action(action, error).await),
        };
        let renamed = action
            .transaction()
            .execute(
                "UPDATE roles SET name = $2, description = $3
                 WHERE id = $1
                   AND NOT EXISTS (SELECT 1 FROM roles AS other
                                   WHERE other.name = $2 AND other.id <> $1)",
                &[&role_id, &input.name, &input.description],
            )
            .await?;
        if renamed == 0 {
            return Err(action.refuse(StaffError::Conflict("role_name_taken")).await);
        }
        set_permissions(action.transaction(), role_id, &input.permissions).await?;
        action
            .finish(Some(role_json(&old)), Some(role_json(input)))
            .await
    }

    pub async fn delete_staff_role(
        &self,
        actor: &StaffActor,
        role_id: i32,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            role_change("role.deleted", role_id, reason),
        )
        .await?;
        let old = match custom_role(action.transaction(), actor, role_id).await {
            Ok(old) => old,
            Err(error) => return Err(refuse_staff_action(action, error).await),
        };
        let deleted = action
            .transaction()
            .execute(
                "DELETE FROM roles WHERE id = $1
                   AND NOT EXISTS (SELECT 1 FROM staff_role_grants WHERE role_id = $1)
                   AND NOT EXISTS (SELECT 1 FROM admin_users WHERE role_id = $1)",
                &[&role_id],
            )
            .await?;
        if deleted == 0 {
            return Err(action.refuse(StaffError::Conflict("role_in_use")).await);
        }
        action.finish(Some(role_json(&old)), None).await
    }

    /// Gives an account a role. Nobody can give one to themselves, nor one with
    /// a permission that they do not hold themselves in the same universe and
    /// for at least as long.
    pub async fn grant_staff_role(
        &self,
        actor: &StaffActor,
        input: &StaffGrantInput,
    ) -> Result<i64, StaffError> {
        self.grant_staff_role_for(actor, input, false).await
    }

    /// The same. `elsewhere`: the caller knows from the directory that the
    /// universe is on another shard. The right is kept with the account.
    pub async fn grant_staff_role_for(
        &self,
        actor: &StaffActor,
        input: &StaffGrantInput,
        elsewhere: bool,
    ) -> Result<i64, StaffError> {
        let mut client = self.pool.get().await?;
        let mut target = staff_target(input.universe_id, input.user_id);
        target.player_id = Some(input.user_id);
        if elsewhere {
            target.recorded_in = universe_of(&**client, input.user_id).await?;
        }
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            StaffActionSpec {
                name: "staff.role_granted",
                permission: Permission::AdminManage,
                destructive: true,
                target,
                reason: Some(input.reason.clone()),
            },
        )
        .await?;
        let checked = async {
            let transaction = action.transaction();
            let role = role_by_id(transaction, input.role_id).await?;
            let valid = transaction
                .query_one(
                    "SELECT ($1::BIGINT IS NULL OR to_timestamp($1::BIGINT) > now()) AS in_future,
                            ($2::BIGINT IS NULL
                             OR EXISTS (SELECT 1 FROM universes WHERE id = $2)) AS universe_exists",
                    &[&input.expires_at_unix, &input.universe_id],
                )
                .await?;
            if !valid.get::<_, bool>("in_future") {
                return Err(StaffError::Invalid("expires_at"));
            }
            if !elsewhere && !valid.get::<_, bool>("universe_exists") {
                return Err(StaffError::Invalid("universe_id"));
            }
            let limited = input.expires_at_unix.is_some() || input.universe_id.is_some();
            if limited && role.permissions.iter().any(|name| name == EVERY_PERMISSION) {
                return Err(StaffError::Invalid("superadmin_cannot_be_limited"));
            }
            require_covered(
                transaction,
                actor,
                &role.permissions,
                input.universe_id,
                input.expires_at_unix,
            )
            .await?;
            require_eligible(transaction, input.user_id).await?;
            Ok(role.name)
        };
        let role = match checked.await {
            Ok(role) => role,
            Err(error) => return Err(refuse_staff_action(action, error).await),
        };
        let Some(row) = action
            .transaction()
            .query_opt(
                "INSERT INTO staff_role_grants (
                    user_id, role_id, universe_id, expires_at, granted_by, reason
                 ) VALUES ($1, $2, $3, to_timestamp($4::BIGINT), $5, $6)
                 ON CONFLICT DO NOTHING RETURNING id",
                &[
                    &input.user_id,
                    &input.role_id,
                    &input.universe_id,
                    &input.expires_at_unix,
                    &actor.user_id(),
                    &input.reason.trim(),
                ],
            )
            .await?
        else {
            return Err(action
                .refuse(StaffError::Conflict("role_already_held"))
                .await);
        };
        let grant_id: i64 = row.get("id");
        let after = json!({
            "grantId": grant_id,
            "role": role,
            "universeId": input.universe_id,
            "expiresAtUnix": input.expires_at_unix,
        });
        action.finish(None, Some(after)).await?;
        Ok(grant_id)
    }

    /// Takes a role away. The person needs every permission of that role, so
    /// nobody can demote someone above them. The last superadmin stays.
    pub async fn revoke_staff_role(
        &self,
        actor: &StaffActor,
        user_id: i32,
        grant_id: i64,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        // Read first, because the permission has to cover this universe. The
        // grant never changes, and it is locked again below.
        let found = client
            .query_opt(
                "SELECT universe_id, universe_id IS NOT NULL AND NOT EXISTS (
                            SELECT 1 FROM universes WHERE id = universe_id) AS elsewhere
                 FROM staff_role_grants WHERE id = $1 AND user_id = $2",
                &[&grant_id, &user_id],
            )
            .await?;
        let universe_id: Option<i64> = found.as_ref().and_then(|row| row.get("universe_id"));
        let mut target = staff_target(universe_id, user_id);
        if found.is_some_and(|row| row.get("elsewhere")) {
            target.recorded_in = universe_of(&**client, user_id).await?;
        }
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            StaffActionSpec {
                name: "staff.role_revoked",
                permission: Permission::AdminManage,
                destructive: true,
                target,
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        let checked = async {
            let transaction = action.transaction();
            let grant = transaction
                .query_opt(
                    "SELECT role_id, universe_id,
                            EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at_unix
                     FROM staff_role_grants WHERE id = $1 AND user_id = $2 FOR UPDATE",
                    &[&grant_id, &user_id],
                )
                .await?
                .ok_or(StaffError::NotFound)?;
            let expires_at_unix: Option<i64> = grant.get("expires_at_unix");
            let role = role_by_id(transaction, grant.get("role_id")).await?;
            // Giving up one's own role needs no such cover.
            if actor.user_id() != Some(user_id) {
                require_covered(transaction, actor, &role.permissions, universe_id, None).await?;
            }
            transaction
                .execute("DELETE FROM staff_role_grants WHERE id = $1", &[&grant_id])
                .await?;
            Ok(json!({
                "grantId": grant_id,
                "role": role.name,
                "universeId": universe_id,
                "expiresAtUnix": expires_at_unix,
            }))
        };
        match checked.await {
            Ok(before) => action.finish(Some(before), None).await,
            Err(error) => Err(refuse_staff_action(action, error).await),
        }
    }

    /// Issues the one-time code with which a staff member confirms a second
    /// factor. It is returned once and stored only as a digest.
    pub async fn issue_staff_activation_code(
        &self,
        actor: &StaffActor,
        user_id: i32,
        reason: &str,
    ) -> Result<String, StaffError> {
        let mut client = self.pool.get().await?;
        let mut target = staff_target(None, user_id);
        target.player_id = Some(user_id);
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            StaffActionSpec {
                name: "staff.activation_code_issued",
                permission: Permission::AdminManage,
                destructive: true,
                target,
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        let checked = async {
            let held: Vec<String> = action
                .transaction()
                .query_one(
                    "SELECT ARRAY(SELECT DISTINCT permissions.name::TEXT
                                  FROM staff_role_grants AS held
                                  JOIN role_permissions ON role_permissions.role_id = held.role_id
                                  JOIN permissions ON permissions.id = role_permissions.permission_id
                                  WHERE held.user_id = $1) AS held",
                    &[&user_id],
                )
                .await?
                .get("held");
            if held.is_empty() {
                return Err(StaffError::NotFound);
            }
            // Otherwise a stolen password plus a helpful junior admin would
            // open a superadmin account.
            require_covered(action.transaction(), actor, &held, None, None).await?;
            store_activation_code(action.transaction(), actor, user_id).await
        };
        match checked.await {
            Ok(code) => {
                action.finish(None, None).await?;
                Ok(code)
            }
            Err(error) => Err(refuse_staff_action(action, error).await),
        }
    }
}

pub(super) async fn store_activation_code(
    transaction: &Transaction<'_>,
    actor: &StaffActor,
    user_id: i32,
) -> Result<String, StaffError> {
    let code = platform_auth::generate_secure_id();
    transaction
        .execute(
            "INSERT INTO staff_activation_codes (user_id, code_digest, issued_by, expires_at)
             VALUES ($1, $2, $3, now() + ($4::BIGINT * interval '1 second'))
             ON CONFLICT (user_id) DO UPDATE
             SET code_digest = EXCLUDED.code_digest, issued_by = EXCLUDED.issued_by,
                 issued_at = now(), expires_at = EXCLUDED.expires_at",
            &[
                &user_id,
                &platform_auth::refresh_token_digest(&code).to_vec(),
                &actor.user_id(),
                &ACTIVATION_CODE_SECONDS,
            ],
        )
        .await?;
    Ok(code)
}

/// Records a refusal, but not an outage.
pub(crate) async fn refuse_staff_action(action: StaffAction<'_>, error: StaffError) -> StaffError {
    match error {
        StaffError::Database(_) => error,
        refusal => action.refuse(refusal).await,
    }
}

fn role_change(name: &'static str, id: impl ToString, reason: &str) -> StaffActionSpec {
    StaffActionSpec {
        name,
        permission: Permission::AdminManage,
        destructive: true,
        target: StaffTarget::platform("role", id),
        reason: Some(reason.to_string()),
    }
}

/// The universe of an account, which is on this shard for certain.
pub(super) async fn universe_of(
    client: &impl GenericClient,
    user_id: i32,
) -> Result<Option<i64>, StaffError> {
    Ok(client
        .query_opt("SELECT universe_id FROM users WHERE id = $1", &[&user_id])
        .await?
        .and_then(|row| row.get(0)))
}

fn staff_target(universe_id: Option<i64>, user_id: i32) -> StaffTarget {
    StaffTarget {
        kind: super::action::STAFF_KIND,
        id: user_id.to_string(),
        universe_id,
        player_id: None,
        recorded_in: None,
        gets_something: false,
        self_grant: false,
    }
}

fn role_json(role: &StaffRoleInput) -> Value {
    json!({
        "name": role.name,
        "description": role.description,
        "permissions": role.permissions,
    })
}

async fn role_by_id(
    transaction: &Transaction<'_>,
    role_id: i32,
) -> Result<StaffRoleInput, StaffError> {
    let row = transaction
        .query_opt(
            "SELECT roles.name::TEXT AS name, roles.description,
                    ARRAY(SELECT permissions.name::TEXT FROM role_permissions
                          JOIN permissions ON permissions.id = role_permissions.permission_id
                          WHERE role_permissions.role_id = roles.id ORDER BY 1) AS permissions
             FROM roles WHERE roles.id = $1 FOR SHARE OF roles",
            &[&role_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    Ok(StaffRoleInput {
        name: row.get("name"),
        description: row.get("description"),
        permissions: row.get("permissions"),
    })
}

/// A role that may be changed, by someone who holds all of it.
async fn custom_role(
    transaction: &Transaction<'_>,
    actor: &StaffActor,
    role_id: i32,
) -> Result<StaffRoleInput, StaffError> {
    let role = role_by_id(transaction, role_id).await?;
    let is_default: bool = transaction
        .query_one("SELECT protected FROM roles WHERE id = $1", &[&role_id])
        .await?
        .get("protected");
    if is_default {
        return Err(StaffError::Conflict("default_role"));
    }
    require_covered(transaction, actor, &role.permissions, None, None).await?;
    Ok(role)
}

async fn check_role(
    transaction: &Transaction<'_>,
    actor: &StaffActor,
    input: &StaffRoleInput,
) -> Result<(), StaffError> {
    let name = input.name.as_bytes();
    let valid_name = (3..=50).contains(&name.len())
        && name[0].is_ascii_lowercase()
        && name
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_');
    if !valid_name {
        return Err(StaffError::Invalid("role_name"));
    }
    if input
        .description
        .as_ref()
        .is_some_and(|text| text.chars().count() > 500)
    {
        return Err(StaffError::Invalid("role_description"));
    }
    // This also refuses `*`, which belongs to superadmin alone.
    if input.permissions.iter().any(|name| {
        Permission::parse(name).is_none() || name == Permission::UserVerifyEmail.as_str()
    }) {
        return Err(StaffError::Invalid("unknown_permission"));
    }
    require_covered(transaction, actor, &input.permissions, None, None).await
}

/// Every named permission must be held by the actor, in the given universe
/// (`None`: in all of them) and at least until the given time (`None`: without
/// an end).
async fn require_covered(
    transaction: &Transaction<'_>,
    actor: &StaffActor,
    permissions: &[String],
    universe_id: Option<i64>,
    until_unix: Option<i64>,
) -> Result<(), StaffError> {
    let Some(user_id) = actor.user_id() else {
        return Ok(());
    };
    // Somebody whose account is on another shard has no grants here. What they
    // hold there came along when the action began.
    let missing: bool = transaction
        .query_one(
            "WITH visitor AS (
                SELECT NULLIF(current_setting('app.visiting_staff', TRUE), '')::JSONB AS staff
             )
             SELECT EXISTS (
                SELECT 1 FROM unnest($2::TEXT[]) AS wanted (name)
                WHERE NOT EXISTS (
                    SELECT 1 FROM visitor, jsonb_array_elements(visitor.staff->'rights') AS held
                    WHERE (visitor.staff->>'userId')::INTEGER = $1
                      AND held.value->'permissions' ?| ARRAY['*', wanted.name]
                      AND (held.value->>'universeId' IS NULL
                           OR (held.value->>'universeId')::BIGINT = $3)
                      AND (held.value->>'expiresAtUnix' IS NULL
                           OR (held.value->>'expiresAtUnix')::BIGINT >= $4)
                ) AND NOT EXISTS (
                    SELECT 1 FROM staff_role_grants AS held
                    JOIN role_permissions ON role_permissions.role_id = held.role_id
                    JOIN permissions ON permissions.id = role_permissions.permission_id
                    WHERE held.user_id = $1
                      AND permissions.name IN ('*', wanted.name)
                      AND (held.universe_id IS NULL OR held.universe_id = $3)
                      AND (held.expires_at IS NULL
                           OR (held.expires_at > now()
                               AND held.expires_at >= to_timestamp($4::BIGINT)))
                )
             ) AS missing",
            &[&user_id, &permissions, &universe_id, &until_unix],
        )
        .await?
        .get("missing");
    if missing {
        Err(StaffError::Escalation)
    } else {
        Ok(())
    }
}

/// The roles that the groups of a sign-in provider may give: existing ones,
/// never superadmin, and only what the person who sets it holds.
pub(crate) async fn check_mapped_roles(
    transaction: &Transaction<'_>,
    actor: &StaffActor,
    names: &[String],
) -> Result<(), StaffError> {
    for name in names {
        let role_id: i32 = transaction
            .query_opt("SELECT id FROM roles WHERE name = $1", &[name])
            .await?
            .ok_or(StaffError::Invalid("unknown_role"))?
            .get("id");
        let role = role_by_id(transaction, role_id).await?;
        if role.permissions.iter().any(|name| name == EVERY_PERMISSION) {
            return Err(StaffError::Conflict("superadmin_from_provider"));
        }
        require_covered(transaction, actor, &role.permissions, None, None).await?;
    }
    Ok(())
}

pub(super) async fn require_eligible(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), StaffError> {
    let row = transaction
        .query_opt(
            "SELECT is_banned OR privacy_restriction_active OR privacy_erasure_pending
                    OR privacy_erased_at IS NOT NULL AS disabled, is_bot
             FROM users WHERE id = $1 FOR UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    if row.get("is_bot") {
        Err(StaffError::Conflict("account_is_a_bot"))
    } else if row.get("disabled") {
        Err(StaffError::Conflict("account_disabled"))
    } else {
        Ok(())
    }
}

async fn set_permissions(
    transaction: &Transaction<'_>,
    role_id: i32,
    permissions: &[String],
) -> Result<(), StaffError> {
    transaction
        .execute(
            "DELETE FROM role_permissions WHERE role_id = $1",
            &[&role_id],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO role_permissions (role_id, permission_id)
             SELECT $1, id FROM permissions WHERE name = ANY ($2::TEXT[])",
            &[&role_id, &permissions],
        )
        .await?;
    Ok(())
}
