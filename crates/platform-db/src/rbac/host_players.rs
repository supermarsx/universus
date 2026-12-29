//! What the command `universus` does on the server besides the first superadmin:
//! roles, the address and the sign-in of a player, and new universes. Everything is
//! in the audit log with the source "host".

use platform_auth::Permission;
use serde_json::{json, Value};

use super::action::{StaffAction, StaffActionSpec, StaffActor, StaffTarget};
use super::roles::{universe_of, StaffGrantInput};
use super::StaffError;
use crate::auth::{mark_address_verified, mask_email, AuthAttemptScope, AuthSessionError, BY_HOST};
use crate::communication::CommunicationEvidenceKey;
use crate::universes::{apply_universe_change, apply_universe_creation};
use crate::{Database, UniverseActor, UniverseChange, UniverseCreateInput, UniverseRow};

const REASON: &str = "Local command";

/// A player as the person at the server sees them. The address is shortened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPlayer {
    pub user_id: i32,
    pub username: String,
    pub universe_id: i64,
    pub masked_email: String,
    pub email_verified: bool,
    /// Without a verified address the account stops working then.
    pub verification_due_at_unix: i64,
    pub is_banned: bool,
    pub is_bot: bool,
    pub registered_at_unix: Option<i64>,
    pub roles: Vec<String>,
}

fn player_change(
    name: &'static str,
    permission: Permission,
    universe_id: i64,
    user_id: i32,
) -> StaffActionSpec {
    StaffActionSpec {
        name,
        permission,
        destructive: true,
        target: StaffTarget::player(universe_id, user_id),
        reason: Some(REASON.to_string()),
    }
}

fn from_account(error: AuthSessionError) -> StaffError {
    match error {
        AuthSessionError::Database(cause) => StaffError::Database(cause),
        _ => StaffError::Invalid("input"),
    }
}

impl Database {
    /// Shows one player, and records that it was looked at.
    pub async fn host_player(&self, username: &str) -> Result<HostPlayer, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        let actor = StaffActor::host();
        let mut client = self.pool.get().await?;
        let universe_id = home_of(&client, user_id).await?;
        let action = StaffAction::begin(
            &mut client,
            &actor,
            player_change(
                "player.looked_up",
                Permission::UserRead,
                universe_id,
                user_id,
            ),
        )
        .await?;
        let row = action
            .transaction()
            .query_one(
                "SELECT username::TEXT AS username, universe_id, COALESCE(email, '')::TEXT AS email,
                        COALESCE(email_verified, FALSE) AS email_verified,
                        EXTRACT(EPOCH FROM verification_due_at)::BIGINT AS due,
                        is_banned, is_bot,
                        EXTRACT(EPOCH FROM created_at)::BIGINT AS registered,
                        ARRAY(SELECT roles.name::TEXT FROM staff_role_grants AS held
                              JOIN roles ON roles.id = held.role_id
                              WHERE held.user_id = users.id ORDER BY 1) AS roles
                 FROM users WHERE id = $1",
                &[&user_id],
            )
            .await?;
        let player = HostPlayer {
            user_id,
            username: row.get("username"),
            universe_id: row.get("universe_id"),
            masked_email: mask_email(row.get("email")),
            email_verified: row.get("email_verified"),
            verification_due_at_unix: row.get("due"),
            is_banned: row.get("is_banned"),
            is_bot: row.get("is_bot"),
            registered_at_unix: row.get("registered"),
            roles: row.get("roles"),
        };
        action.finish(None, None).await?;
        Ok(player)
    }

    /// Confirms the address of a player who gets no mail. `false` if it was
    /// confirmed already.
    pub async fn host_verify_email(
        &self,
        username: &str,
        key: &CommunicationEvidenceKey,
    ) -> Result<bool, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        let actor = StaffActor::host();
        let mut client = self.pool.get().await?;
        let universe_id = home_of(&client, user_id).await?;
        let action = StaffAction::begin(
            &mut client,
            &actor,
            player_change(
                "player.email_verified",
                Permission::UserWrite,
                universe_id,
                user_id,
            ),
        )
        .await?;
        let row = action
            .transaction()
            .query_one(
                "SELECT email::TEXT AS email, COALESCE(email_verified, FALSE) AS verified,
                        is_bot OR privacy_erased_at IS NOT NULL OR privacy_erasure_pending
                            OR COALESCE(btrim(email), '') = '' AS impossible
                 FROM users WHERE id = $1 FOR UPDATE",
                &[&user_id],
            )
            .await?;
        if row.get("impossible") {
            return Err(action
                .refuse(StaffError::Conflict("account_has_no_address"))
                .await);
        }
        if row.get("verified") {
            return Ok(false);
        }
        let email: String = row.get("email");
        mark_address_verified(
            action.transaction(),
            universe_id,
            user_id,
            &email,
            key,
            BY_HOST,
        )
        .await
        .map_err(from_account)?;
        action
            .finish(
                Some(json!({"emailVerified": false})),
                Some(json!({"emailVerified": true})),
            )
            .await?;
        Ok(true)
    }

    /// Forgets the failed sign-ins of a player, who can try again at once. The
    /// caller has the key that makes the digests; see
    /// `app-api-gateway player unlock`. Returns how many counts there were here.
    pub async fn host_unlock_player(
        &self,
        username: &str,
        digests: impl FnOnce(i32, &str) -> Vec<(AuthAttemptScope, Vec<u8>)>,
    ) -> Result<u64, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        let actor = StaffActor::host();
        let mut client = self.pool.get().await?;
        let universe_id = home_of(&client, user_id).await?;
        let action = StaffAction::begin(
            &mut client,
            &actor,
            player_change(
                "player.sign_in_unlocked",
                Permission::UserWrite,
                universe_id,
                user_id,
            ),
        )
        .await?;
        let email: String = action
            .transaction()
            .query_one(
                "SELECT COALESCE(email, '')::TEXT FROM users WHERE id = $1",
                &[&user_id],
            )
            .await?
            .get(0);
        let mut forgotten = 0;
        for (scope, digest) in digests(user_id, &email) {
            forgotten += action
                .transaction()
                .execute(
                    "DELETE FROM auth_login_throttles
                     WHERE scope = $1 AND subject_digest = $2",
                    &[&scope.as_str(), &digest],
                )
                .await?;
        }
        action
            .finish(None, Some(json!({"countsForgotten": forgotten})))
            .await?;
        Ok(forgotten)
    }

    /// Gives a role, everywhere or in one universe. Superadmins get the code that
    /// approves their second factor from [`Self::host_issue_activation_code`].
    pub async fn host_grant_role(
        &self,
        username: &str,
        role: &str,
        universe_id: Option<i64>,
    ) -> Result<i64, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        let role_id = self
            .list_staff_roles()
            .await?
            .into_iter()
            .find(|known| known.name == role)
            .ok_or(StaffError::Invalid("unknown_role"))?
            .id;
        self.grant_staff_role(
            &StaffActor::host(),
            &StaffGrantInput {
                user_id,
                role_id,
                universe_id,
                expires_at_unix: None,
                reason: REASON.to_string(),
            },
        )
        .await
    }

    /// Takes a role away, in every universe where the person holds it.
    pub async fn host_revoke_role(&self, username: &str, role: &str) -> Result<u32, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        let mut taken = 0;
        for grant in self.list_staff_grants().await? {
            if grant.user_id == user_id && grant.role == role {
                self.revoke_staff_role(&StaffActor::host(), user_id, grant.id, REASON)
                    .await?;
                taken += 1;
            }
        }
        if taken == 0 {
            return Err(StaffError::Conflict("role_not_held"));
        }
        Ok(taken)
    }

    /// Makes a universe. It takes no players until it is online.
    pub async fn host_create_universe(
        &self,
        input: &UniverseCreateInput,
        online: bool,
    ) -> Result<UniverseRow, StaffError> {
        let actor = StaffActor::host();
        let mut client = self.pool.get().await?;
        let mut action = StaffAction::begin(
            &mut client,
            &actor,
            StaffActionSpec {
                name: "universe.create",
                permission: Permission::UniverseManage,
                destructive: false,
                target: StaffTarget::platform("universe", ""),
                reason: Some(REASON.to_string()),
            },
        )
        .await?;
        let created = async {
            let row = apply_universe_creation(
                action.transaction(),
                input,
                "",
                &serde_json::Value::Null,
                UniverseActor::HOST,
            )
            .await?;
            if !online {
                return Ok(row);
            }
            let change = UniverseChange::State {
                next: game_universe::UniverseState::Online,
                notice: Default::default(),
            };
            apply_universe_change(action.transaction(), row.id, &change, UniverseActor::HOST).await
        }
        .await;
        let row = match created {
            Ok(row) => row,
            Err(error) => {
                let refused = StaffError::from(error);
                return Err(super::refuse_staff_action(action, refused).await);
            }
        };
        action.set_target_id(row.id);
        let after: Value = json!({
            "name": row.name, "speed": row.speed, "state": row.state.as_str(),
            "registrationOpen": row.registration_open,
        });
        action.finish(None, Some(after)).await?;
        Ok(row)
    }
}

/// What an action on a player starts from.
async fn home_of(client: &deadpool_postgres::Client, user_id: i32) -> Result<i64, StaffError> {
    universe_of(&***client, user_id)
        .await?
        .ok_or(StaffError::NotFound)
}
