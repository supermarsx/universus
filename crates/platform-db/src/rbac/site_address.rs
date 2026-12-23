//! The secret address of the admin site. It is an extra layer only: rights,
//! second factor and step-up protect the site also from those who know it.

use platform_auth::Permission;
use tokio_postgres::GenericClient;

use super::action::{StaffAction, StaffActionSpec, StaffActor, StaffTarget};
use super::StaffError;
use crate::Database;

/// 32 characters with 5 random bits each. The database makes them, because the
/// driver writes the parameters of a statement to the debug log. A version 4
/// UUID has 122 bits from the secure random source of the server.
const NEW_SLUG: &str = "
    SELECT string_agg(
        substr('abcdefghijklmnopqrstuvwxyz234567', get_byte(random.bytes, position) % 32 + 1, 1),
        '' ORDER BY position)
    FROM (SELECT sha256(uuid_send(gen_random_uuid()) || uuid_send(gen_random_uuid())) AS bytes)
             AS random,
         generate_series(0, 31) AS position";

impl Database {
    /// Makes the address if there is none yet. Several services may start at
    /// the same time; all get the same one.
    pub async fn ensure_admin_site_address(&self) -> Result<(), StaffError> {
        self.pool
            .get()
            .await?
            .execute(
                &format!("INSERT INTO admin_site_address (slug) {NEW_SLUG} ON CONFLICT DO NOTHING"),
                &[],
            )
            .await?;
        Ok(())
    }

    /// SHA-256 of the address. This is all that other services ever learn.
    pub async fn admin_site_address_digest(&self) -> Result<Option<[u8; 32]>, StaffError> {
        Ok(self
            .read_admin_site_address()
            .await?
            .map(|slug| platform_auth::site_slug_digest(&slug)))
    }

    /// The address itself, for the command on the host.
    pub async fn host_admin_site_address(&self) -> Result<String, StaffError> {
        self.ensure_admin_site_address().await?;
        self.read_admin_site_address()
            .await?
            .ok_or(StaffError::NotFound)
    }

    /// Replaces the address and signs everybody out of the admin site.
    pub async fn host_rotate_admin_site_address(&self) -> Result<String, StaffError> {
        self.replace_admin_site_address(&StaffActor::host(), "Local command")
            .await?;
        self.host_admin_site_address().await
    }

    /// The same for a superadmin. The new address is not returned: only the
    /// command on the host shows it.
    pub async fn rotate_admin_site_address(
        &self,
        actor: &StaffActor,
        reason: &str,
    ) -> Result<(), StaffError> {
        self.replace_admin_site_address(actor, reason).await
    }

    /// Signs out everybody on the admin site whose account is in this database.
    /// A change of the address does so where the address is kept; the caller
    /// does it on every other shard.
    pub async fn end_admin_site_sessions(&self) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        end_staff_sites(&*transaction).await?;
        Ok(transaction.commit().await?)
    }

    /// Whether an account holds a staff role that has not ended.
    pub async fn account_is_staff(&self, account_id: &str) -> Result<bool, StaffError> {
        let Ok(user_id) = account_id.parse::<i32>() else {
            return Ok(false);
        };
        Ok(self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM staff_role_grants
                    WHERE user_id = $1 AND (expires_at IS NULL OR expires_at > now()))",
                &[&user_id],
            )
            .await?
            .get(0))
    }

    async fn read_admin_site_address(&self) -> Result<Option<String>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_opt("SELECT slug FROM admin_site_address", &[])
            .await?
            .map(|row| row.get("slug")))
    }

    async fn replace_admin_site_address(
        &self,
        actor: &StaffActor,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            StaffActionSpec {
                name: "security.site_address_changed",
                permission: Permission::SecurityManage,
                destructive: true,
                target: StaffTarget::platform("security_settings", "site_address"),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        let transaction = action.transaction();
        transaction
            .execute(
                &format!(
                    "INSERT INTO admin_site_address (slug) {NEW_SLUG}
                     ON CONFLICT (singleton) DO UPDATE
                     SET slug = EXCLUDED.slug, created_at = now()"
                ),
                &[],
            )
            .await?;
        end_staff_sites(&**transaction).await?;
        // The entry says that it changed, never to what.
        action.finish(None, None).await
    }
}

async fn end_staff_sites(client: &impl GenericClient) -> Result<(), StaffError> {
    for statement in [
        "DELETE FROM staff_sessions",
        "UPDATE auth_refresh_tokens AS token SET revoked_at = now()
         FROM auth_sessions AS session
         WHERE session.staff_site AND token.session_id = session.session_id
           AND token.revoked_at IS NULL",
        "UPDATE auth_sessions
         SET revoked_at = now(), revoke_reason = 'site_address_changed'
         WHERE staff_site AND revoked_at IS NULL",
    ] {
        client.execute(statement, &[]).await?;
    }
    Ok(())
}
