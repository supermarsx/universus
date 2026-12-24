//! What can be done only with a shell on the server: the first superadmin, and
//! the ways back in after a mistake.

use platform_auth::Permission;
use serde_json::json;

use super::access::{read_settings, settings_json};
use super::action::{StaffAction, StaffActionSpec, StaffActor, StaffTarget};
use super::roles::{require_eligible, store_activation_code};
use super::StaffError;
use crate::{Database, ShardRouter};

impl Database {
    /// Makes an existing account superadmin and returns the one-time code that
    /// approves its second factor. Repeating it only issues a new code.
    pub async fn host_make_superadmin(&self, username: &str) -> Result<String, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        let actor = StaffActor::host();
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin_exclusive(
            &mut client,
            &actor,
            host_change("staff.role_granted", Permission::AdminManage, user_id),
        )
        .await?;
        require_eligible(action.transaction(), user_id).await?;
        action
            .transaction()
            .execute(
                "INSERT INTO staff_role_grants (user_id, role_id, reason)
                 SELECT $1, id, 'Local command' FROM roles WHERE name = 'superadmin'
                 ON CONFLICT DO NOTHING",
                &[&user_id],
            )
            .await?;
        let code = store_activation_code(action.transaction(), &actor, user_id).await?;
        action
            .finish(
                None,
                Some(json!({"role": "superadmin", "activationIssued": true})),
            )
            .await?;
        Ok(code)
    }

    /// A new code for a staff account of any role.
    pub async fn host_issue_activation_code(&self, username: &str) -> Result<String, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        self.issue_staff_activation_code(&StaffActor::host(), user_id, "Local command")
            .await
    }

    /// Removes the second factor of a staff account that lost it, ends its
    /// sessions and returns a code for the next factor.
    pub async fn host_reset_second_factor(&self, username: &str) -> Result<String, StaffError> {
        let user_id = self.staff_account_id(username).await?;
        let actor = StaffActor::host();
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin_exclusive(
            &mut client,
            &actor,
            host_change(
                "staff.second_factor_reset",
                Permission::AdminManage,
                user_id,
            ),
        )
        .await?;
        let is_staff: bool = action
            .transaction()
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM staff_role_grants WHERE user_id = $1)",
                &[&user_id],
            )
            .await?
            .get(0);
        if !is_staff {
            return Err(action.refuse(StaffError::Conflict("not_staff")).await);
        }
        action
            .transaction()
            .execute(
                "DELETE FROM auth_second_factors WHERE user_id = $1",
                &[&user_id],
            )
            .await?;
        action
            .transaction()
            .execute(
                "UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = $1",
                &[&user_id],
            )
            .await?;
        let code = store_activation_code(action.transaction(), &actor, user_id).await?;
        action.finish(None, None).await?;
        Ok(code)
    }

    /// Allows every address again.
    pub async fn host_clear_allowed_networks(&self) -> Result<(), StaffError> {
        let actor = StaffActor::host();
        let mut client = self.pool.get().await?;
        let mut change = host_change("security.settings_changed", Permission::SecurityManage, 0);
        change.target = StaffTarget::platform("security_settings", "admin");
        let action = StaffAction::begin_exclusive(&mut client, &actor, change).await?;
        let before = read_settings(&**action.transaction()).await?;
        action
            .transaction()
            .execute(
                "UPDATE staff_security_settings
                 SET allowed_networks = ARRAY[]::CIDR[], updated_at = now()",
                &[],
            )
            .await?;
        let after = read_settings(&**action.transaction()).await?;
        action
            .finish(Some(settings_json(&before)), Some(settings_json(&after)))
            .await
    }

    pub(super) async fn staff_account_id(&self, username: &str) -> Result<i32, StaffError> {
        match self.staff_accounts_named(username).await?.as_slice() {
            [id] => Ok(*id),
            [] => Err(StaffError::NotFound),
            _ => Err(StaffError::Conflict("username_is_not_unique")),
        }
    }

    /// The accounts of this database that a command may mean: by name, or by
    /// number as `id:7`. An entry that only stands for an account on another
    /// shard is none.
    async fn staff_accounts_named(&self, username: &str) -> Result<Vec<i32>, StaffError> {
        let username = username.trim();
        let number = username
            .strip_prefix("id:")
            .and_then(|id| id.parse::<i32>().ok());
        Ok(self
            .pool
            .get()
            .await?
            .query(
                "SELECT id FROM users
                 WHERE CASE WHEN $2::INTEGER IS NULL THEN lower(username) = lower($1::TEXT)
                            ELSE id = $2 END
                   AND universe_id <> 0
                 ORDER BY id LIMIT 2",
                &[&username, &number],
            )
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect())
    }
}

impl ShardRouter {
    /// The database with the account that a local command names. All shards must
    /// answer, because another one could have an account of that name as well.
    pub async fn host_database_of(&self, username: &str) -> Result<Database, StaffError> {
        let mut found = Vec::new();
        for shard in self.shards() {
            for _ in shard.database().staff_accounts_named(username).await? {
                found.push(shard.database().clone());
            }
        }
        match found.len() {
            0 => Err(StaffError::NotFound),
            1 => Ok(found.remove(0)),
            _ => Err(StaffError::Conflict("username_is_not_unique")),
        }
    }
}

fn host_change(name: &'static str, permission: Permission, user_id: i32) -> StaffActionSpec {
    StaffActionSpec {
        name,
        permission,
        destructive: true,
        target: StaffTarget::platform("staff", user_id),
        reason: Some("Local command".to_string()),
    }
}
