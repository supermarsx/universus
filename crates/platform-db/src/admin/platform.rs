//! What the platform pages of the admin site set: which notices leave the game,
//! which groups of a sign-in provider give which role, and the passwords that
//! retired settings still hold (DLV-010, NOT-004, RBA-010).

use std::collections::BTreeMap;

use platform_auth::Permission;
use serde_json::{json, Value};

use crate::rbac::{check_mapped_roles, refuse_staff_action};
use crate::{Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffTarget};

const LARGEST_ROLE_MAP: usize = 100;

/// One kind of notification, and where it may go if the player wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeKind {
    pub type_name: String,
    pub category: String,
    pub description: Option<String>,
    /// Cannot be switched off in the game.
    pub mandatory: bool,
    /// `None`: this kind never leaves the game. `transactional`: always sent.
    pub outbound: Option<String>,
    pub channels: NoticeChannels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticeChannels {
    pub in_game: bool,
    pub email: bool,
    pub sms: bool,
}

impl NoticeChannels {
    fn describe(self) -> Value {
        json!({"inGame": self.in_game, "email": self.email, "sms": self.sms})
    }
}

impl NoticeKind {
    /// The channels staff can switch for this kind.
    pub fn switchable(&self) -> NoticeChannels {
        let leaves = self.outbound.as_deref() == Some("gameplay_digest");
        NoticeChannels {
            in_game: !self.mandatory,
            email: leaves,
            sms: leaves,
        }
    }
}

/// A sign-in provider as the API gateway reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInProvider {
    pub id: String,
    pub label: String,
    /// It tells the groups of a person.
    pub has_groups: bool,
    /// Group to role, from the settings of the server.
    pub configured: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInProviderRoles {
    pub provider: SignInProvider,
    /// The gateway offered it when it started last.
    pub offered: bool,
    /// Set by staff. Counts instead of `configured`.
    pub chosen: Option<BTreeMap<String, String>>,
    pub reported_at_unix: i64,
}

const KINDS: &str = "SELECT type_name::TEXT, category::TEXT, description, is_mandatory,
        outbound_category, COALESCE(is_active, TRUE) AS is_active, email_allowed, sms_allowed
 FROM notification_types";

fn read_kind(row: &tokio_postgres::Row) -> NoticeKind {
    NoticeKind {
        type_name: row.get("type_name"),
        category: row.get("category"),
        description: row.get("description"),
        mandatory: row.get("is_mandatory"),
        outbound: row.get("outbound_category"),
        channels: NoticeChannels {
            in_game: row.get("is_active"),
            email: row.get("email_allowed"),
            sms: row.get("sms_allowed"),
        },
    }
}

fn read_map(value: Value) -> Result<BTreeMap<String, String>, StaffError> {
    serde_json::from_value(value).map_err(|error| StaffError::Database(error.to_string()))
}

/// The retired settings that held access to a mail provider.
const OLD_SECRETS: &str = "retired_at IS NOT NULL AND parameter_key LIKE 'notifications.%'
    AND (is_secret OR parameter_key = 'notifications.smtp_username')";

fn spec(
    name: &'static str,
    permission: Permission,
    target: StaffTarget,
    reason: &str,
) -> StaffActionSpec {
    StaffActionSpec {
        name,
        permission,
        destructive: true,
        target,
        reason: Some(reason.to_string()),
    }
}

impl Database {
    /// Names beside account numbers in a list. Erased accounts have none.
    pub async fn player_names(&self, ids: &[i32]) -> Result<BTreeMap<i32, String>, StaffError> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok(self
            .pool
            .get()
            .await?
            .query(
                "SELECT id, username FROM users
                 WHERE id = ANY($1) AND privacy_erased_at IS NULL",
                &[&ids],
            )
            .await?
            .iter()
            .map(|row| (row.get("id"), row.get("username")))
            .collect())
    }

    pub async fn notice_kinds(&self) -> Result<Vec<NoticeKind>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query(&format!("{KINDS} ORDER BY category, type_name"), &[])
            .await?
            .iter()
            .map(read_kind)
            .collect())
    }

    /// Whether game notices leave by email at all.
    pub async fn email_notices_enabled(&self) -> Result<bool, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT notices_enabled FROM communication_email_settings",
                &[],
            )
            .await?
            .get(0))
    }

    pub async fn set_email_notices(
        &self,
        actor: &StaffActor,
        enabled: bool,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            spec(
                "communication.email_notices",
                Permission::ConfigWrite,
                StaffTarget::platform("setting", "email"),
                reason,
            ),
        )
        .await?;
        let changed = action
            .transaction()
            .execute(
                "UPDATE communication_email_settings SET notices_enabled = $1, updated_at = now()
                 WHERE notices_enabled <> $1",
                &[&enabled],
            )
            .await?;
        if changed == 0 {
            return Err(action.refuse(StaffError::Conflict("no_change")).await);
        }
        action
            .finish(
                Some(json!({"notices": !enabled})),
                Some(json!({"notices": enabled})),
            )
            .await
    }

    /// Where one kind of notice may go. Messages that wait already are checked
    /// again before they are sent.
    pub async fn set_notice_channels(
        &self,
        actor: &StaffActor,
        type_name: &str,
        channels: NoticeChannels,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            spec(
                "communication.notice_channels",
                Permission::ConfigWrite,
                StaffTarget::platform("notice", type_name),
                reason,
            ),
        )
        .await?;
        let found = action
            .transaction()
            .query_opt(
                &format!("{KINDS} WHERE type_name = $1 FOR UPDATE"),
                &[&type_name],
            )
            .await?;
        let Some(kind) = found.as_ref().map(read_kind) else {
            return Err(action.refuse(StaffError::NotFound).await);
        };
        let (old, may) = (kind.channels, kind.switchable());
        if old == channels {
            return Err(action.refuse(StaffError::Conflict("no_change")).await);
        }
        if (old.in_game != channels.in_game && !may.in_game)
            || (old.email != channels.email && !may.email)
            || (old.sms != channels.sms && !may.sms)
        {
            return Err(action
                .refuse(StaffError::Conflict("channel_not_switchable"))
                .await);
        }
        action
            .transaction()
            .execute(
                "UPDATE notification_types
                 SET is_active = $2, email_allowed = $3, sms_allowed = $4 WHERE type_name = $1",
                &[
                    &type_name,
                    &channels.in_game,
                    &channels.email,
                    &channels.sms,
                ],
            )
            .await?;
        action
            .finish(Some(old.describe()), Some(channels.describe()))
            .await
    }

    /// What the settings of the API gateway say, written when it starts.
    pub async fn report_sign_in_providers(
        &self,
        providers: &[SignInProvider],
    ) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let ids: Vec<&str> = providers.iter().map(|one| one.id.as_str()).collect();
        // Before the others, so that two gateways that start together wait.
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtextextended('sign_in_provider_roles', 0))",
                &[],
            )
            .await?;
        transaction
            .execute(
                "UPDATE sign_in_provider_roles SET offered = FALSE
                 WHERE offered AND NOT provider = ANY ($1)",
                &[&ids],
            )
            .await?;
        for provider in providers {
            transaction
                .execute(
                    "INSERT INTO sign_in_provider_roles (provider, label, has_groups, configured)
                     VALUES ($1, $2, $3, $4)
                     ON CONFLICT (provider) DO UPDATE
                     SET label = EXCLUDED.label, has_groups = EXCLUDED.has_groups,
                         configured = EXCLUDED.configured, offered = TRUE, reported_at = now()",
                    &[
                        &provider.id,
                        &provider.label,
                        &provider.has_groups,
                        &json!(provider.configured),
                    ],
                )
                .await?;
        }
        Ok(transaction.commit().await?)
    }

    pub async fn sign_in_provider_roles(&self) -> Result<Vec<SignInProviderRoles>, StaffError> {
        self.pool
            .get()
            .await?
            .query(
                "SELECT provider, label, has_groups, offered, configured, chosen,
                        EXTRACT(EPOCH FROM reported_at)::BIGINT AS reported_at_unix
                 FROM sign_in_provider_roles ORDER BY offered DESC, label",
                &[],
            )
            .await?
            .iter()
            .map(|row| {
                Ok(SignInProviderRoles {
                    provider: SignInProvider {
                        id: row.get("provider"),
                        label: row.get("label"),
                        has_groups: row.get("has_groups"),
                        configured: read_map(row.get("configured"))?,
                    },
                    offered: row.get("offered"),
                    chosen: row
                        .get::<_, Option<Value>>("chosen")
                        .map(read_map)
                        .transpose()?,
                    reported_at_unix: row.get("reported_at_unix"),
                })
            })
            .collect()
    }

    /// The map that staff set for a provider, if any.
    pub async fn chosen_provider_roles(
        &self,
        provider: &str,
    ) -> Result<Option<BTreeMap<String, String>>, StaffError> {
        self.pool
            .get()
            .await?
            .query_opt(
                "SELECT chosen FROM sign_in_provider_roles
                 WHERE provider = $1 AND chosen IS NOT NULL",
                &[&provider],
            )
            .await?
            .map(|row| read_map(row.get("chosen")))
            .transpose()
    }

    /// `None` goes back to the settings of the server. Counts from the next
    /// sign-in of a person on; roles that a provider gave end after a day.
    pub async fn set_provider_roles(
        &self,
        actor: &StaffActor,
        provider: &str,
        roles: Option<&BTreeMap<String, String>>,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin_exclusive(
            &mut client,
            actor,
            spec(
                "staff.provider_role_map",
                Permission::AdminManage,
                StaffTarget::platform("sign_in_provider", provider),
                reason,
            ),
        )
        .await?;
        let found = action
            .transaction()
            .query_opt(
                "SELECT chosen, has_groups FROM sign_in_provider_roles
                 WHERE provider = $1 FOR UPDATE",
                &[&provider],
            )
            .await?;
        let Some(found) = found else {
            return Err(action.refuse(StaffError::NotFound).await);
        };
        let before: Option<Value> = found.get("chosen");
        let after = roles.map(|roles| json!(roles));
        if before == after {
            return Err(action.refuse(StaffError::Conflict("no_change")).await);
        }
        if let Some(roles) = roles {
            let checked = if !found.get::<_, bool>("has_groups") {
                Err(StaffError::Conflict("provider_has_no_groups"))
            } else if roles.len() > LARGEST_ROLE_MAP
                || roles.keys().any(|group| {
                    group.trim() != group
                        || !(1..=200).contains(&group.chars().count())
                        || group.chars().any(char::is_control)
                })
            {
                Err(StaffError::Invalid("groups"))
            } else {
                let names: Vec<String> = roles.values().cloned().collect();
                check_mapped_roles(action.transaction(), actor, &names).await
            };
            if let Err(error) = checked {
                return Err(refuse_staff_action(action, error).await);
            }
        }
        action
            .transaction()
            .execute(
                "UPDATE sign_in_provider_roles SET chosen = $2, changed_at = now()
                 WHERE provider = $1",
                &[&provider, &after],
            )
            .await?;
        action
            .finish(
                Some(json!({"roles": before})),
                Some(json!({"roles": after})),
            )
            .await
    }

    /// The names of the retired mail settings and whether they still hold
    /// something. Never the values.
    pub async fn old_mail_secrets(&self) -> Result<Vec<(String, bool)>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT parameter_key::TEXT AS key, current_value <> '' AS filled
                     FROM config_parameters WHERE {OLD_SECRETS} ORDER BY parameter_key"
                ),
                &[],
            )
            .await?
            .iter()
            .map(|row| (row.get("key"), row.get("filled")))
            .collect())
    }

    /// Empties them for good, also in their history. The audit log names the
    /// settings only.
    pub async fn erase_old_mail_secrets(
        &self,
        actor: &StaffActor,
        reason: &str,
    ) -> Result<Vec<String>, StaffError> {
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            spec(
                "setting.erase_old_secrets",
                Permission::SecurityManage,
                StaffTarget::platform("setting", "notifications"),
                reason,
            ),
        )
        .await?;
        let transaction = action.transaction();
        let mut erased: Vec<String> = transaction
            .query(
                &format!(
                    "UPDATE config_parameters SET current_value = ''
                     WHERE {OLD_SECRETS} AND current_value <> ''
                     RETURNING parameter_key::TEXT AS key"
                ),
                &[],
            )
            .await?
            .iter()
            .map(|row| row.get("key"))
            .collect();
        let history = transaction
            .execute(
                &format!(
                    "UPDATE config_change_history SET old_value = NULL, new_value = NULL
                     WHERE (COALESCE(old_value, '') <> '' OR COALESCE(new_value, '') <> '')
                       AND parameter_id IN (SELECT parameter_id FROM config_parameters
                                            WHERE {OLD_SECRETS})"
                ),
                &[],
            )
            .await?;
        if erased.is_empty() && history == 0 {
            return Err(action.refuse(StaffError::Conflict("no_change")).await);
        }
        erased.sort();
        action
            .finish(
                Some(json!({"filled": erased})),
                Some(json!({"filled": [], "historyEntries": history})),
            )
            .await?;
        Ok(erased)
    }
}
