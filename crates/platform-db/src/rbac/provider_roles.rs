//! Staff roles that follow the groups of a sign-in provider (IDN-028).
//!
//! They differ from roles given by staff in two ways: they end after a day
//! unless the person signs in there again, and they go with the group. They open
//! nothing by themselves: the admin site still needs a second factor that
//! somebody else has approved.

use deadpool_postgres::Transaction;
use platform_auth::Permission;
use serde_json::json;

use super::action::{StaffAction, StaffActionSpec, StaffActor, StaffTarget};
use super::audit_log::{insert_entry, AuditEntry};
use super::roles::require_eligible;
use super::StaffError;
use crate::Database;

/// How long such a role lasts after the last sign-in at the provider.
pub const PROVIDER_ROLE_HOURS: i32 = 24;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderRoles {
    pub held: Vec<String>,
    /// Roles in the settings that do not exist here.
    pub unknown: Vec<String>,
}

impl Database {
    /// Makes the roles an account has from a provider those of its groups now.
    /// Roles that staff gave stay as they are. Call after the second factor.
    pub async fn sync_provider_roles(
        &self,
        user_id: i32,
        provider: &str,
        wanted: &[String],
    ) -> Result<ProviderRoles, StaffError> {
        let mut client = self.pool.get().await?;
        let before = held_from(&**client, user_id, provider).await?;
        if before.is_empty() && wanted.is_empty() {
            return Ok(ProviderRoles::default());
        }
        let actor = StaffActor::provider();
        let action = StaffAction::begin_exclusive(
            &mut client,
            &actor,
            StaffActionSpec {
                name: "staff.provider_roles",
                permission: Permission::AdminManage,
                destructive: false,
                target: StaffTarget::platform("staff", user_id),
                reason: Some(format!("Groups at {provider}")),
            },
        )
        .await?;
        let transaction = action.transaction();
        let before = held_from(&**transaction, user_id, provider).await?;
        if !wanted.is_empty() {
            match require_eligible(transaction, user_id).await {
                Ok(()) => {}
                Err(error @ StaffError::Database(_)) => return Err(error),
                Err(error) => return Err(action.refuse(error).await),
            }
        }
        transaction
            .execute(
                "DELETE FROM staff_role_grants WHERE user_id = $1 AND provider = $2",
                &[&user_id, &provider],
            )
            .await?;
        // Step 138 refuses superadmin with an end as well; it is left out here so
        // that a wrong setting does not keep the other roles away.
        transaction
            .execute(
                "INSERT INTO staff_role_grants (user_id, role_id, expires_at, reason, provider)
                 SELECT $1, id, now() + make_interval(hours => $4), $5, $2
                 FROM roles WHERE name = ANY ($3) AND name <> 'superadmin'
                 ON CONFLICT DO NOTHING",
                &[
                    &user_id,
                    &provider,
                    &wanted,
                    &PROVIDER_ROLE_HOURS,
                    &format!("Groups at {provider}"),
                ],
            )
            .await?;
        let known: Vec<String> = transaction
            .query(
                "SELECT name::TEXT FROM roles WHERE name = ANY ($1) AND name <> 'superadmin'",
                &[&wanted],
            )
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect();
        let roles = ProviderRoles {
            held: held_from(&**transaction, user_id, provider).await?,
            unknown: wanted
                .iter()
                .filter(|role| !known.contains(role))
                .cloned()
                .collect(),
        };
        let after = json!({ "roles": roles.held, "unknownRoles": roles.unknown });
        action
            .finish(Some(json!({ "roles": before })), Some(after))
            .await?;
        Ok(roles)
    }
}

/// Unlinking ends what came with the provider.
pub(crate) async fn remove_provider_roles(
    transaction: &Transaction<'_>,
    user_id: i32,
    provider: &str,
) -> Result<(), StaffError> {
    let before = held_from(&**transaction, user_id, provider).await?;
    if before.is_empty() {
        return Ok(());
    }
    transaction
        .execute("SELECT set_config('app.staff_audited', 'yes', TRUE)", &[])
        .await?;
    transaction
        .execute(
            "DELETE FROM staff_role_grants WHERE user_id = $1 AND provider = $2",
            &[&user_id, &provider],
        )
        .await?;
    insert_entry(
        &**transaction,
        AuditEntry {
            actor: &StaffActor::provider(),
            roles: &[],
            action: "staff.provider_roles",
            target_type: "staff",
            target_id: &user_id.to_string(),
            universe_id: None,
            reason: Some("The provider was unlinked"),
            before: Some(json!({ "roles": before })),
            after: Some(json!({ "roles": [] })),
            refusal: None,
        },
    )
    .await
}

/// Also those that ended meanwhile, so that they are cleared away.
async fn held_from(
    client: &impl tokio_postgres::GenericClient,
    user_id: i32,
    provider: &str,
) -> Result<Vec<String>, StaffError> {
    Ok(client
        .query(
            "SELECT roles.name::TEXT FROM staff_role_grants AS held
             JOIN roles ON roles.id = held.role_id
             WHERE held.user_id = $1 AND held.provider = $2 ORDER BY 1",
            &[&user_id, &provider],
        )
        .await?
        .iter()
        .map(|row| row.get(0))
        .collect())
}
