//! What a signed-in account may do as staff right now, and its admin session.

use platform_auth::Permission;
use serde_json::json;
use tokio_postgres::{GenericClient, IsolationLevel};

use super::action::{StaffAction, StaffActionSpec, StaffActor, StaffTarget};
use super::audit_log::{insert_entry, AuditEntry};
use super::StaffError;
use crate::mcp::usable_staff_token;
use crate::Database;

/// Where a permission applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaffScope {
    Everywhere,
    Universes(Vec<i64>),
}

/// The second factor of a staff account, as the admin site sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffFactor {
    NotEnrolled,
    /// Enrolled, but not confirmed with a one-time activation code.
    NotApproved,
    /// Approved, but not used in this session.
    NotVerified,
    Verified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffSessionState {
    NotOpened,
    Expired,
    Open,
}

/// Read from the database for every request, so a change of roles or a ban
/// counts from the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffAccess {
    pub user_id: i32,
    pub universe_id: i64,
    pub roles: Vec<String>,
    grants: Vec<(Option<i64>, Vec<String>)>,
    pub factor: StaffFactor,
    pub session: StaffSessionState,
    /// Both the password and the second factor were given recently enough.
    pub recently_proved: bool,
    // Opening the admin site never substitutes for a sensitive action proof.
    pub may_open: bool,
    pub address_allowed: bool,
    /// Only of an open session, so not for a staff token.
    pub times: Option<StaffSessionTimes>,
}

/// When an open admin session ends, for the warning before it (A11-012).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaffSessionTimes {
    /// It ends this long after the last use.
    pub idle_seconds: i64,
    /// It ends then at the latest, however much it is used.
    pub ends_in_seconds: i64,
}

impl StaffAccess {
    /// Whether the account holds any staff role that has not ended.
    pub fn is_staff(&self) -> bool {
        self.grants.iter().any(|(_, held)| !held.is_empty())
    }

    /// Where the permission applies; `None` if nowhere.
    pub fn scope(&self, permission: Permission) -> Option<StaffScope> {
        let mut universes = Vec::new();
        for (universe, held) in &self.grants {
            if permission.granted_by(held) {
                match universe {
                    None => return Some(StaffScope::Everywhere),
                    Some(id) => universes.push(*id),
                }
            }
        }
        (!universes.is_empty()).then_some(StaffScope::Universes(universes))
    }

    pub fn allows_in(&self, permission: Permission, universe_id: i64) -> bool {
        match self.scope(permission) {
            Some(StaffScope::Everywhere) => true,
            Some(StaffScope::Universes(ids)) => ids.contains(&universe_id),
            None => false,
        }
    }

    /// Names of the permissions held in at least one universe. `*` is every one.
    pub fn permission_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .grants
            .iter()
            .flat_map(|(_, held)| held.iter().cloned())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffSecuritySettings {
    pub idle_minutes: i32,
    pub absolute_minutes: i32,
    pub step_up_seconds: i32,
    /// Networks such as `203.0.113.0/24`. Empty allows every address.
    pub allowed_networks: Vec<String>,
    /// Dark Matter that one person gives within 24 hours without a second one.
    pub daily_grant_limit: i32,
}

impl Database {
    pub async fn staff_repository_ready(&self) -> Result<(), StaffError> {
        let ready: bool = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT to_regclass('public.staff_audit_log') IS NOT NULL
                    AND to_regclass('public.staff_role_grants') IS NOT NULL
                    AND to_regclass('public.staff_sessions') IS NOT NULL
                    AND EXISTS (SELECT 1 FROM pg_trigger
                                WHERE tgname = 'a_staff_admin_flag_is_derived'
                                  AND tgenabled <> 'D')
                    AND EXISTS (SELECT 1 FROM pg_trigger
                                WHERE tgname = 'staff_audit_log_append_only'
                                  AND tgenabled <> 'D')",
                &[],
            )
            .await?
            .get(0);
        if ready {
            Ok(())
        } else {
            Err(StaffError::Database(
                "the staff schema is missing; run the database migrations up to step 139"
                    .to_string(),
            ))
        }
    }

    /// `None` when the session itself is over.
    pub async fn staff_access(
        &self,
        actor: &StaffActor,
    ) -> Result<Option<StaffAccess>, StaffError> {
        if let (Some(user_id), Some(token_id)) = (actor.user_id(), actor.mcp_token_id()) {
            return self.mcp_staff_access(user_id, token_id, actor).await;
        }
        let (Some(user_id), Some(session_id)) = (actor.user_id(), actor.session_id()) else {
            return Ok(None);
        };
        let mut client = self.pool.get().await?;
        let look = one_look(&mut client).await?;
        let Some(row) = look
            .query_opt(
                "SELECT session.universe_id,
                        factor.confirmed_at IS NOT NULL AS enrolled,
                        COALESCE(session.second_factor_at >= factor.confirmed_at, FALSE) AS verified,
                        COALESCE(approval.factor_confirmed_at = factor.confirmed_at, FALSE)
                            AS approved,
                        staff.session_id IS NOT NULL AS opened,
                        staff_session_is_open(session.session_id) AS open,
                        COALESCE(staff.last_used_at < now() - interval '15 seconds', FALSE) AS touch,
                        COALESCE(
                            LEAST(session.authenticated_at, session.second_factor_at)
                                >= now() - make_interval(secs => settings.step_up_seconds)
                            AND session.authenticated_at IS NOT NULL
                            AND session.second_factor_at IS NOT NULL,
                            FALSE) AS proved,
                        COALESCE(session.authenticated_at >= now() - interval '30 minutes'
                             AND session.second_factor_at >= now() - interval '30 minutes'
                             AND LEAST(session.authenticated_at, session.second_factor_at)
                                 > COALESCE(session.staff_locked_at, '-infinity'), FALSE)
                             AS may_open,
                        settings.idle_minutes * 60::BIGINT AS idle_seconds,
                        EXTRACT(EPOCH FROM LEAST(
                            staff.opened_at + make_interval(mins => settings.absolute_minutes),
                            session.expires_at) - now())::BIGINT AS ends_in_seconds,
                        cardinality(settings.allowed_networks) = 0
                            OR COALESCE($3::TEXT::INET <<= ANY (settings.allowed_networks::INET[]),
                                        FALSE) AS address_allowed
                 FROM auth_sessions AS session
                 JOIN users ON users.id = session.user_id
                           AND users.universe_id = session.universe_id
                 CROSS JOIN staff_security_settings AS settings
                 LEFT JOIN auth_second_factors AS factor
                        ON factor.user_id = users.id AND factor.confirmed_at IS NOT NULL
                 LEFT JOIN staff_factor_approvals AS approval ON approval.user_id = users.id
                 LEFT JOIN staff_sessions AS staff ON staff.session_id = session.session_id
                 WHERE session.session_id = $1 AND session.user_id = $2
                   AND session.auth_epoch_at_issue = users.auth_epoch
                   AND session.revoked_at IS NULL AND session.expires_at > now()
                   AND NOT users.is_banned",
                &[&session_id, &user_id, &actor.address()],
            )
            .await?
        else {
            return Ok(None);
        };
        let roles = held_roles(&*look, user_id).await?;
        let grants = held_grants(&*look, user_id).await?;
        look.commit().await?;
        let open: bool = row.get("open");
        if open && row.get::<_, bool>("touch") {
            client
                .execute(
                    "UPDATE staff_sessions SET last_used_at = now() WHERE session_id = $1",
                    &[&session_id],
                )
                .await?;
        }
        Ok(Some(StaffAccess {
            user_id,
            universe_id: row.get("universe_id"),
            roles,
            grants,
            factor: match (
                row.get::<_, bool>("enrolled"),
                row.get::<_, bool>("approved"),
                row.get::<_, bool>("verified"),
            ) {
                (false, _, _) => StaffFactor::NotEnrolled,
                (true, false, _) => StaffFactor::NotApproved,
                (true, true, false) => StaffFactor::NotVerified,
                (true, true, true) => StaffFactor::Verified,
            },
            session: match (row.get::<_, bool>("opened"), open) {
                (false, _) => StaffSessionState::NotOpened,
                (true, false) => StaffSessionState::Expired,
                (true, true) => StaffSessionState::Open,
            },
            recently_proved: row.get("proved"),
            may_open: row.get("may_open"),
            address_allowed: row.get("address_allowed"),
            times: open.then(|| StaffSessionTimes {
                idle_seconds: row.get("idle_seconds"),
                ends_in_seconds: row.get("ends_in_seconds"),
            }),
        }))
    }

    /// What the holder of a staff MCP token may do. The second factor must be
    /// the approved one of the moment the token was made, and there is never a
    /// recent proof, because nobody typed anything.
    async fn mcp_staff_access(
        &self,
        user_id: i32,
        token_id: i64,
        actor: &StaffActor,
    ) -> Result<Option<StaffAccess>, StaffError> {
        let mut client = self.pool.get().await?;
        let look = one_look(&mut client).await?;
        let Some(token) = usable_staff_token(&*look, token_id, user_id, actor.address()).await?
        else {
            return Ok(None);
        };
        Ok(Some(StaffAccess {
            user_id,
            universe_id: token.universe_id,
            roles: held_roles(&*look, user_id).await?,
            grants: held_grants(&*look, user_id).await?,
            factor: StaffFactor::Verified,
            session: StaffSessionState::Open,
            recently_proved: false,
            may_open: false,
            address_allowed: token.address_allowed,
            times: None,
        }))
    }

    /// A right for a universe that was merged into another one here counts there.
    /// The merge changed the rights in this database; those of `access` are kept
    /// on another shard.
    pub async fn follow_merges(&self, access: &mut StaffAccess) -> Result<(), StaffError> {
        let limited: Vec<i64> = access.grants.iter().filter_map(|(id, _)| *id).collect();
        if limited.is_empty() {
            return Ok(());
        }
        let merged = self
            .pool
            .get()
            .await?
            .query(
                "SELECT held.id, joined.id FROM unnest($1::BIGINT[]) AS held (id)
                 JOIN universes AS joined
                   ON joined.merged_into IS NULL AND joined.id <> held.id
                      AND held.id = ANY (universe_with_merged(joined.id))",
                &[&limited],
            )
            .await?;
        for row in &merged {
            let (old, new): (i64, i64) = (row.get(0), row.get(1));
            let held: Vec<_> = access
                .grants
                .iter()
                .filter(|(id, _)| *id == Some(old))
                .map(|(_, permissions)| (Some(new), permissions.clone()))
                .collect();
            access.grants.extend(held);
        }
        Ok(())
    }

    /// What an account could do with a staff MCP token, for the policy test.
    pub async fn staff_rights(&self, user_id: i32) -> Result<Option<StaffAccess>, StaffError> {
        let mut client = self.pool.get().await?;
        let look = one_look(&mut client).await?;
        let Some(row) = look
            .query_opt(
                "SELECT universe_id FROM users
                 WHERE id = $1 AND universe_id IS NOT NULL AND NOT is_banned",
                &[&user_id],
            )
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(StaffAccess {
            user_id,
            universe_id: row.get("universe_id"),
            roles: held_roles(&*look, user_id).await?,
            grants: held_grants(&*look, user_id).await?,
            factor: StaffFactor::Verified,
            session: StaffSessionState::Open,
            recently_proved: false,
            may_open: false,
            address_allowed: true,
            times: None,
        }))
    }

    /// Opens the admin site for a session. Call it only after
    /// [`staff_access`](Self::staff_access) showed a staff account with a
    /// verified factor and a recent proof; that is checked again here.
    pub async fn open_staff_session(&self, actor: &StaffActor) -> Result<(), StaffError> {
        let access = self
            .staff_access(actor)
            .await?
            .filter(StaffAccess::is_staff)
            .ok_or(StaffError::PermissionDenied)?;
        if access.factor != StaffFactor::Verified || !access.may_open {
            return Err(StaffError::StepUpRequired);
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // Serialize opening with an explicit lock and check the same session's
        // proof under that lock. Reopening does not advance either timestamp.
        let allowed = transaction.query_opt(
            "SELECT 1 FROM auth_sessions
             WHERE session_id = $1 AND user_id = $2 AND revoked_at IS NULL AND expires_at > now()
               AND authenticated_at >= now() - interval '30 minutes'
               AND second_factor_at >= now() - interval '30 minutes'
               AND LEAST(authenticated_at, second_factor_at) > COALESCE(staff_locked_at, '-infinity')
             FOR UPDATE", &[&actor.session_id(), &access.user_id]
        ).await?;
        if allowed.is_none() {
            return Err(StaffError::StepUpRequired);
        }
        transaction
            .execute(
                "INSERT INTO staff_sessions (session_id, user_id) VALUES ($1, $2)
                 ON CONFLICT (session_id) DO UPDATE SET opened_at = now(), last_used_at = now()",
                &[&actor.session_id(), &access.user_id],
            )
            .await?;
        note(
            &*transaction,
            actor,
            &access.roles,
            "session.opened",
            &access.user_id.to_string(),
        )
        .await?;
        Ok(transaction.commit().await?)
    }

    /// Closes the admin site for a session. The player session goes on.
    pub async fn close_staff_session(&self, actor: &StaffActor) -> Result<bool, StaffError> {
        let (Some(user_id), Some(session_id)) = (actor.user_id(), actor.session_id()) else {
            return Ok(false);
        };
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        transaction.execute("UPDATE auth_sessions SET staff_locked_at = clock_timestamp() WHERE session_id = $1 AND user_id = $2", &[&session_id, &user_id]).await?;
        let closed = transaction
            .execute(
                "DELETE FROM staff_sessions WHERE session_id = $1 AND user_id = $2",
                &[&session_id, &user_id],
            )
            .await?;
        if closed == 1 {
            let roles = held_roles(&*transaction, user_id).await?;
            note(
                &*transaction,
                actor,
                &roles,
                "session.closed",
                &user_id.to_string(),
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(closed == 1)
    }

    /// Accepts the second factor that this session has just verified, if the
    /// one-time code is right. The code is used up.
    pub async fn approve_staff_factor(
        &self,
        actor: &StaffActor,
        code: &str,
    ) -> Result<(), StaffError> {
        let access = self
            .staff_access(actor)
            .await?
            .filter(StaffAccess::is_staff)
            .ok_or(StaffError::PermissionDenied)?;
        let digest = platform_auth::refresh_token_digest(code.trim()).to_vec();
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let approved = transaction
            .execute(
                "WITH used AS (
                    DELETE FROM staff_activation_codes
                    WHERE user_id = $1 AND code_digest = $2 AND expires_at > now()
                      AND EXISTS (
                        SELECT 1 FROM auth_sessions AS session
                        JOIN auth_second_factors AS factor ON factor.user_id = session.user_id
                        WHERE session.session_id = $3 AND session.user_id = $1
                          AND session.second_factor_at >= factor.confirmed_at)
                    RETURNING user_id
                 )
                 INSERT INTO staff_factor_approvals (user_id, factor_confirmed_at)
                 SELECT used.user_id, factor.confirmed_at
                 FROM used JOIN auth_second_factors AS factor ON factor.user_id = used.user_id
                 ON CONFLICT (user_id) DO UPDATE
                 SET factor_confirmed_at = EXCLUDED.factor_confirmed_at, approved_at = now()",
                &[&access.user_id, &digest, &actor.session_id()],
            )
            .await?;
        let refusal = (approved == 0).then_some("activation_code_invalid");
        insert_entry(
            &*transaction,
            AuditEntry {
                actor,
                roles: &access.roles,
                action: "session.factor_approved",
                target_type: "staff",
                target_id: &access.user_id.to_string(),
                universe_id: None,
                reason: None,
                before: None,
                after: None,
                refusal,
            },
        )
        .await?;
        transaction.commit().await?;
        match refusal {
            None => Ok(()),
            Some(code) => Err(StaffError::Conflict(code)),
        }
    }

    pub async fn staff_security_settings(&self) -> Result<StaffSecuritySettings, StaffError> {
        read_settings(&**self.pool.get().await?).await
    }

    /// Refuses a list that does not contain the address the change comes from.
    pub async fn set_staff_security_settings(
        &self,
        actor: &StaffActor,
        settings: &StaffSecuritySettings,
        reason: &str,
    ) -> Result<StaffSecuritySettings, StaffError> {
        if !(5..=60).contains(&settings.idle_minutes)
            || !(15..=1440).contains(&settings.absolute_minutes)
            || settings.absolute_minutes < settings.idle_minutes
            || !(60..=900).contains(&settings.step_up_seconds)
        {
            return Err(StaffError::Invalid("session_limits"));
        }
        if !(0..=1_000_000).contains(&settings.daily_grant_limit) {
            return Err(StaffError::Invalid("daily_grant_limit"));
        }
        if settings.allowed_networks.len() > 100 {
            return Err(StaffError::Invalid("allowed_networks"));
        }
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            StaffActionSpec {
                name: "security.settings_changed",
                permission: Permission::SecurityManage,
                destructive: true,
                target: StaffTarget::platform("security_settings", "admin"),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        let before = read_settings(&**action.transaction()).await?;
        let updated = action
            .transaction()
            .query_one(
                "UPDATE staff_security_settings
                 SET idle_minutes = $1, absolute_minutes = $2, step_up_seconds = $3,
                     allowed_networks = $4::TEXT[]::CIDR[], daily_grant_limit = $6,
                     updated_at = now()
                 RETURNING cardinality(allowed_networks) = 0
                    OR COALESCE($5::TEXT::INET <<= ANY (allowed_networks::INET[]), FALSE)
                    AS keeps_access",
                &[
                    &settings.idle_minutes,
                    &settings.absolute_minutes,
                    &settings.step_up_seconds,
                    &settings.allowed_networks,
                    &actor.address(),
                    &settings.daily_grant_limit,
                ],
            )
            .await;
        let row = match updated {
            Ok(row) => row,
            // The list contains something that is not a network.
            Err(error)
                if error.code()
                    == Some(&tokio_postgres::error::SqlState::INVALID_TEXT_REPRESENTATION) =>
            {
                return Err(action.refuse(StaffError::Invalid("allowed_networks")).await);
            }
            Err(error) => return Err(error.into()),
        };
        if !row.get::<_, bool>("keeps_access") {
            return Err(action
                .refuse(StaffError::Conflict("would_lock_you_out"))
                .await);
        }
        let after = read_settings(&**action.transaction()).await?;
        action
            .finish(Some(settings_json(&before)), Some(settings_json(&after)))
            .await?;
        Ok(after)
    }
}

pub(super) fn settings_json(settings: &StaffSecuritySettings) -> serde_json::Value {
    json!({
        "idleMinutes": settings.idle_minutes,
        "absoluteMinutes": settings.absolute_minutes,
        "stepUpSeconds": settings.step_up_seconds,
        "allowedNetworks": settings.allowed_networks,
        "dailyGrantLimit": settings.daily_grant_limit,
    })
}

pub(super) async fn read_settings(
    client: &impl GenericClient,
) -> Result<StaffSecuritySettings, StaffError> {
    let row = client
        .query_one(
            "SELECT idle_minutes, absolute_minutes, step_up_seconds, daily_grant_limit,
                    allowed_networks::TEXT[] AS allowed_networks
             FROM staff_security_settings",
            &[],
        )
        .await?;
    Ok(StaffSecuritySettings {
        idle_minutes: row.get("idle_minutes"),
        absolute_minutes: row.get("absolute_minutes"),
        step_up_seconds: row.get("step_up_seconds"),
        allowed_networks: row.get("allowed_networks"),
        daily_grant_limit: row.get("daily_grant_limit"),
    })
}

/// Everything read in it is of one moment and one state. With a statement each,
/// a role could end, or the clock step back, between roles and permissions.
async fn one_look(
    client: &mut deadpool_postgres::Client,
) -> Result<deadpool_postgres::Transaction<'_>, StaffError> {
    Ok(client
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .read_only(true)
        .start()
        .await?)
}

/// The permissions of each grant, by universe. `None` is everywhere.
pub(super) async fn held_grants(
    client: &impl GenericClient,
    user_id: i32,
) -> Result<Vec<(Option<i64>, Vec<String>)>, StaffError> {
    Ok(client
        .query(
            "SELECT universe_id, staff_permissions(user_id, universe_id) AS permissions
             FROM staff_role_grants WHERE user_id = $1
             GROUP BY user_id, universe_id",
            &[&user_id],
        )
        .await?
        .iter()
        .map(|grant| (grant.get("universe_id"), grant.get("permissions")))
        .collect())
}

pub(super) async fn held_roles(
    client: &impl GenericClient,
    user_id: i32,
) -> Result<Vec<String>, StaffError> {
    Ok(client
        .query_one(
            "SELECT ARRAY(SELECT DISTINCT roles.name::TEXT FROM staff_role_grants AS held
                          JOIN roles ON roles.id = held.role_id
                          WHERE held.user_id = $1
                            AND (held.expires_at IS NULL OR held.expires_at > now())
                          ORDER BY 1) AS roles",
            &[&user_id],
        )
        .await?
        .get("roles"))
}

async fn note(
    client: &impl GenericClient,
    actor: &StaffActor,
    roles: &[String],
    action: &str,
    user_id: &str,
) -> Result<(), StaffError> {
    insert_entry(
        client,
        AuditEntry {
            actor,
            roles,
            action,
            target_type: "staff",
            target_id: user_id,
            universe_id: None,
            reason: None,
            before: None,
            after: None,
            refusal: None,
        },
    )
    .await
}
