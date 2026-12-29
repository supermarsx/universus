//! Settings, universes and incidents (ACT-013 to ACT-015).

use game_universe::UniverseState;
use platform_auth::Permission;
use serde_json::{json, Value};
use tokio_postgres::types::Json;

use super::{Done, Work};
use crate::config::{apply_setting_change, SettingChange};
use crate::universes::{apply_universe_change, apply_universe_creation};
use crate::{
    Database, SettingChangeError, SettingRow, StaffError, UniverseActor, UniverseChange,
    UniverseCreateInput, UniverseRow, UniverseWriteError,
};

impl From<SettingChangeError> for StaffError {
    fn from(error: SettingChangeError) -> Self {
        match error {
            SettingChangeError::NotFound => Self::NotFound,
            // The setting names its own type and bounds, which the page shows.
            SettingChangeError::Invalid(_) => Self::Invalid("value_not_accepted"),
            SettingChangeError::NotEditable => Self::Conflict("setting_not_editable"),
            SettingChangeError::Database(cause) => Self::Database(cause),
        }
    }
}

impl From<UniverseWriteError> for StaffError {
    fn from(error: UniverseWriteError) -> Self {
        match error {
            UniverseWriteError::NotFound => Self::NotFound,
            UniverseWriteError::Invalid(ref key) if key == "play_hours" => {
                Self::Invalid("play_hours")
            }
            UniverseWriteError::Invalid(_) => Self::Invalid("input"),
            UniverseWriteError::Conflict(_) => Self::Conflict("universe_state"),
            UniverseWriteError::Busy => Self::Busy("universe".to_string()),
            UniverseWriteError::Database(cause) => Self::Database(cause),
        }
    }
}

/// How a request names the settings it is about.
#[derive(Debug, Clone, Copy)]
pub(super) enum SettingOf<'a> {
    Key(&'a str),
    Category(&'a str),
    Change(i64),
}

/// The right that covers a category. Whoever adds a category decides here who
/// may change it; until then only holders of the general right can.
pub(super) fn category_permission(category: &str) -> Permission {
    match category {
        "flex_shop" => Permission::ShopConfig,
        "ai" => Permission::SecurityManage,
        "economy" | "resources" | "buildings" | "research" => Permission::GameConfigEconomy,
        "combat" | "defense" | "ships" | "acs" => Permission::GameConfigCombat,
        "universe" | "planets" | "fair_play" => Permission::GameConfigUniverse,
        "alliances" | "events" | "gameplay" | "leaderboards" | "moderation" => {
            Permission::GameConfigFeatures
        }
        "notifications" | "legal" => Permission::ConfigWrite,
        "funding" | "branding" | "content" => Permission::AdminManage,
        _ => Permission::GameConfigWrite,
    }
}

/// Protection of accounts sits among the settings of the game, but is not for
/// everybody who balances it.
const PROTECTION: &str =
    "^(gameplay[.])?(auth|security|login|captcha|bot_protection|anticheat)[._]";

/// Secrets have no value here, so none reaches the audit log.
fn values(settings: &[SettingRow]) -> Value {
    settings
        .iter()
        .map(|setting| (setting.key.clone(), json!(setting.value)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

pub(super) async fn scoped(
    work: &Work<'_>,
    id: i64,
    category: Option<&str>,
    key: Option<&str>,
    change: SettingChange<'_>,
) -> Result<Done, StaffError> {
    let (before, after) =
        crate::config::apply_universe_setting(work.transaction, id, category, key, change).await?;
    Ok(Done::new(before, after))
}

async fn change(
    work: &Work<'_>,
    category: Option<&str>,
    key: Option<&str>,
    change: SettingChange<'_>,
) -> Result<Done, StaffError> {
    if (matches!(category,Some("branding"|"content")) || key.is_some_and(|k|k.starts_with("branding.") || k.starts_with("content.")))
        && (work.actor.session_id().is_none() || work.actor.is_mcp() || !work.transaction.query_one(
            "SELECT EXISTS (SELECT 1 FROM staff_role_grants g JOIN roles r ON r.id=g.role_id
                WHERE g.user_id=$1 AND r.protected AND r.name='superadmin' AND g.universe_id IS NULL
                  AND (g.expires_at IS NULL OR g.expires_at>now()))",
            &[&work.staff_id]).await?.get::<_,bool>(0))
    {
        return Err(StaffError::PermissionDenied);
    }
    let before = crate::config::read_settings(&**work.transaction, category, key).await?;
    let old_revision = revision(work).await?;
    let after = apply_setting_change(
        work.transaction,
        category,
        key,
        change,
        work.staff_id,
        Some(work.reason),
    )
    .await?;
    if revision(work).await? == old_revision {
        return Err(StaffError::Conflict("no_change"));
    }
    let changed = |rows: &[SettingRow], other: &[SettingRow]| {
        let rows: Vec<SettingRow> = rows
            .iter()
            .filter(|row| {
                row.is_secret
                    || other
                        .iter()
                        .any(|other| other.key == row.key && other.value != row.value)
            })
            .cloned()
            .collect();
        values(&rows)
    };
    Ok(Done::new(
        changed(&before, &after),
        changed(&after, &before),
    ))
}

async fn revision(work: &Work<'_>) -> Result<i64, StaffError> {
    Ok(work
        .transaction
        .query_one(
            "SELECT COALESCE(MAX(change_id), 0)::BIGINT AS revision FROM config_change_history",
            &[],
        )
        .await?
        .get("revision"))
}

pub(super) async fn set(work: &Work<'_>, key: &str, value: &str) -> Result<Done, StaffError> {
    change(work, None, Some(key), SettingChange::Set(value)).await
}

pub(super) async fn reset(work: &Work<'_>, key: &str) -> Result<Done, StaffError> {
    change(work, None, Some(key), SettingChange::Reset).await
}

pub(super) async fn reset_category(work: &Work<'_>, category: &str) -> Result<Done, StaffError> {
    change(work, Some(category), None, SettingChange::Reset).await
}

/// The value goes through the same checks as a new one: bounds may have changed.
pub(super) async fn restore(work: &Work<'_>, change_id: i64) -> Result<Done, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "SELECT setting.parameter_key, history.old_value
             FROM config_change_history AS history
             JOIN config_parameters AS setting USING (parameter_id)
             WHERE history.change_id = $1::BIGINT",
            &[&change_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let Some(old_value) = row.get::<_, Option<String>>("old_value") else {
        return Err(StaffError::Conflict("secret_cannot_be_restored"));
    };
    set(work, &row.get::<_, String>("parameter_key"), &old_value).await
}

fn describe(row: &UniverseRow) -> Value {
    json!({
        "name": row.name,
        "description": row.description,
        "state": row.state.as_str(),
        "speed": row.speed,
        "fleetSpeedMultiplierMilli": row.fleet_speed_multiplier_milli,
        "registrationOpen": row.registration_open,
        "preregistrationOpen":row.preregistration_open,
        "launchAt":row.launch_at,
        "playHours":row.play_hours,
        "signupAnnouncement":row.signup_announcement,
        "approvalRequired":row.approval_required,
        "invitationOnly":row.invitation_only,
        "showSelectorWhenSingle":row.show_selector_when_single,
        "seed": row.seed,
        "announcement": row.announcement,
        "maintenanceNotice": row.maintenance_notice,
    })
}

async fn universe_actor(work: &Work<'_>) -> Result<UniverseActor, StaffError> {
    Ok(UniverseActor {
        user_id: work.staff_id,
        universe_id: work
            .transaction
            .query_one(
                "SELECT universe_id FROM users WHERE id = $1",
                &[&work.staff_id],
            )
            .await?
            .get("universe_id"),
    })
}

pub(super) async fn create_universe(
    work: &Work<'_>,
    input: &UniverseCreateInput,
    description: &str,
    play_hours: &Value,
) -> Result<Done, StaffError> {
    let actor = universe_actor(work).await?;
    let row =
        apply_universe_creation(work.transaction, input, description, play_hours, actor).await?;
    let mut after = describe(&row);
    after["createdUniverseId"] = row.id.into();
    Ok(Done::new(json!({}), after))
}

pub(super) async fn change_universe(
    work: &Work<'_>,
    universe_id: i64,
    change: &UniverseChange,
) -> Result<Done, StaffError> {
    let before = crate::universes::one_universe(work.transaction, universe_id).await?;
    let actor = universe_actor(work).await?;
    let after = apply_universe_change(work.transaction, universe_id, change, actor).await?;
    match change {
        UniverseChange::RegistrationReview { user_id, approve } => {
            return Ok(Done::new(
                json!({"userId":user_id,"status":"pending"}),
                json!({"userId":user_id,"status":if *approve { "approved" } else { "rejected" }}),
            ))
        }
        UniverseChange::IssueInvitation {
            token_hash,
            expires_at,
            max_uses,
        } => {
            let id: i64 = work
                .transaction
                .query_one(
                    "SELECT id FROM universe_invitations WHERE universe_id=$1 AND token_hash=$2",
                    &[&universe_id, token_hash],
                )
                .await?
                .get(0);
            return Ok(Done::new(
                json!({}),
                json!({"issuedInvitationId":id,"expiresAt":expires_at,"maxUses":max_uses}),
            ));
        }
        UniverseChange::RevokeInvitation { id } => {
            return Ok(Done::new(
                json!({"invitationId":id,"revoked":false}),
                json!({"invitationId":id,"revoked":true}),
            ))
        }
        _ => {}
    }
    if before == after {
        return Err(StaffError::Conflict("no_change"));
    }
    Ok(Done::new(describe(&before), describe(&after)))
}

pub(super) async fn end_maintenance(work: &Work<'_>, universe_id: i64) -> Result<Done, StaffError> {
    let locked = work
        .transaction
        .query_opt(
            "SELECT state FROM universes WHERE id = $1 FOR UPDATE",
            &[&universe_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    if locked.get::<_, String>("state") != UniverseState::Maintenance.as_str() {
        return Err(StaffError::Conflict("not_in_maintenance"));
    }
    let change = UniverseChange::State {
        next: UniverseState::Online,
        notice: Default::default(),
    };
    change_universe(work, universe_id, &change).await
}

/// What the status page says about a disturbance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentInput {
    pub title: String,
    pub description: String,
    pub status: String,
    pub severity: String,
    pub components: Vec<String>,
}

pub const INCIDENT_STATES: &[&str] = &["detected", "investigating", "monitoring", "resolved"];
pub const INCIDENT_SEVERITIES: &[&str] = &["low", "medium", "high", "critical"];

impl IncidentInput {
    fn check(&self) -> Result<(), StaffError> {
        let within = |text: &str, limit: usize| text.chars().count() <= limit;
        if self.title.trim().is_empty() || !within(&self.title, 200) {
            return Err(StaffError::Invalid("title"));
        }
        if !within(&self.description, 4_000) {
            return Err(StaffError::Invalid("description"));
        }
        if !INCIDENT_STATES.contains(&self.status.as_str()) {
            return Err(StaffError::Invalid("status"));
        }
        if !INCIDENT_SEVERITIES.contains(&self.severity.as_str()) {
            return Err(StaffError::Invalid("severity"));
        }
        if self.components.len() > 20 || self.components.iter().any(|name| !within(name, 50)) {
            return Err(StaffError::Invalid("components"));
        }
        Ok(())
    }

    fn describe(&self) -> Value {
        json!({"title": self.title, "description": self.description, "status": self.status,
               "severity": self.severity, "components": self.components})
    }
}

pub(super) async fn open_incident(
    work: &Work<'_>,
    incident: &IncidentInput,
) -> Result<Done, StaffError> {
    incident.check()?;
    let id: i32 = work
        .transaction
        .query_one(
            "INSERT INTO status_incidents
                (title, description, status, severity, affected_components, created_by, end_time)
             VALUES ($1, $2, $3::TEXT, $4, $5, $6, CASE WHEN $3::TEXT = 'resolved' THEN now() END)
             RETURNING id",
            &[
                &incident.title,
                &incident.description,
                &incident.status,
                &incident.severity,
                &Json(json!(incident.components)),
                &work.staff_id,
            ],
        )
        .await?
        .get("id");
    let mut after = incident.describe();
    after["incidentId"] = id.into();
    Ok(Done::new(json!({}), after))
}

pub(super) async fn update_incident(
    work: &Work<'_>,
    incident_id: i32,
    incident: &IncidentInput,
) -> Result<Done, StaffError> {
    incident.check()?;
    let row = work
        .transaction
        .query_opt(
            "SELECT title, COALESCE(description, '') AS description, status, severity,
                    affected_components
             FROM status_incidents WHERE id = $1 FOR UPDATE",
            &[&incident_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let before = IncidentInput {
        title: row.get("title"),
        description: row.get("description"),
        status: row.get("status"),
        severity: row.get("severity"),
        components: serde_json::from_value(row.get("affected_components")).unwrap_or_default(),
    };
    if before == *incident {
        return Err(StaffError::Conflict("no_change"));
    }
    work.transaction
        .execute(
            "UPDATE status_incidents
             SET title = $2, description = $3, status = $4::TEXT, severity = $5,
                 affected_components = $6, updated_at = now(),
                 end_time = CASE WHEN $4::TEXT = 'resolved' THEN COALESCE(end_time, now()) END
             WHERE id = $1",
            &[
                &incident_id,
                &incident.title,
                &incident.description,
                &incident.status,
                &incident.severity,
                &Json(json!(incident.components)),
            ],
        )
        .await?;
    Ok(Done::new(before.describe(), incident.describe()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentRow {
    pub id: i32,
    pub incident: IncidentInput,
    pub started_at_unix: i64,
    pub ended_at_unix: Option<i64>,
}

/// What everybody may read about an incident (ACT-026), and nothing more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicIncident {
    pub title: String,
    pub text: String,
    pub state: String,
    pub started_at_unix: i64,
    pub ended_at_unix: Option<i64>,
}

/// Audience changes are serialized with other universe edits. Store only the
/// audience size in history, so a withdrawn notice leaves no recipient list.
pub(super) async fn notices(
    work: &Work<'_>,
    universe_id: i64,
    change: &super::StaffChange,
) -> Result<Done, StaffError> {
    use super::StaffChange;
    let tx = work.transaction;
    crate::universes::lock_editable_universe(tx, universe_id).await?;
    let mut notices: Value = tx
        .query_one(
            "SELECT player_notices FROM universes WHERE id=$1",
            &[&universe_id],
        )
        .await?
        .get(0);
    let entries = notices
        .as_array_mut()
        .ok_or(StaffError::Conflict("universe_state"))?;
    let (action, notice) = match change {
        StaffChange::PublishNotice {
            text,
            player_ids,
            mode,
            ..
        } => {
            if entries.len() >= 20 {
                return Err(StaffError::Conflict("notice_limit"));
            }
            let text = game_universe::validate_notice(text.clone())
                .map_err(|_| StaffError::Invalid("text"))?
                .ok_or(StaffError::Invalid("text"))?;
            if !matches!(mode.as_str(), "dismissible" | "fixed" | "feed") {
                return Err(StaffError::Invalid("mode"));
            }
            if player_ids.len()>100 || (!player_ids.is_empty() && tx.query(
                "SELECT id FROM users WHERE universe_id=$1 AND id=ANY($2) AND NOT is_bot
                 AND deleted_at IS NULL AND account_status IS DISTINCT FROM 'deleted'
                 AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
                 AND NOT privacy_restriction_active AND NOT is_banned ORDER BY id FOR SHARE",
                &[&universe_id,player_ids],
            ).await?.len()!=player_ids.len()) {
                return Err(StaffError::Invalid("playerIds"));
            }
            let row = tx
                .query_one(
                    "SELECT nextval('universe_notice_id_seq'), unix_seconds(clock_timestamp())",
                    &[],
                )
                .await?;
            let notice = json!({"id":row.get::<_,i64>(0), "createdAt":row.get::<_,i64>(1),
                "text":text,"mode":mode,"playerIds":player_ids});
            entries.insert(0, notice.clone());
            ("publish", notice)
        }
        StaffChange::WithdrawNotice { notice_id, .. } => {
            let at = entries
                .iter()
                .position(|entry| entry["id"].as_i64() == Some(*notice_id))
                .ok_or(StaffError::NotFound)?;
            ("withdraw", entries.remove(at))
        }
        _ => return Err(StaffError::Invalid("change")),
    };
    tx.execute(
        "UPDATE universes SET player_notices=$2, updated_at=now() WHERE id=$1",
        &[&universe_id, &Json(&notices)],
    )
    .await?;
    let summary = json!({"id":notice["id"], "mode":notice["mode"], "createdAt":notice["createdAt"],
        "playerCount":notice["playerIds"].as_array().map(Vec::len), "text":notice["text"]});
    let (before, after) = if action == "publish" {
        (json!({}), summary)
    } else {
        (summary, json!({}))
    };
    crate::universes::record_change(
        tx,
        universe_id,
        action,
        universe_actor(work).await?,
        Some(before.clone()),
        Some(after.clone()),
    )
    .await?;
    Ok(Done::new(before, after))
}

impl Database {
    /// Only requested after checking UniverseManage in the admin universe list.
    /// Deliberately separate from UniverseRow, which also serves public routes.
    pub async fn staff_universe_notices(&self, universe_id: i64) -> Result<Value, StaffError> {
        let client = self.pool.get().await?;
        Ok(client
            .query_one(
                "SELECT player_notices FROM universes WHERE id=$1",
                &[&universe_id],
            )
            .await?
            .get(0))
    }

    /// A category with protective settings in it needs the right for those.
    pub(super) async fn setting_permission(
        &self,
        setting: SettingOf<'_>,
    ) -> Result<Permission, StaffError> {
        let (key, category, change) = match setting {
            SettingOf::Key(key) => (Some(key), None, None),
            SettingOf::Category(category) => (None, Some(category), None),
            SettingOf::Change(change) => (None, None, Some(change)),
        };
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT category.category_name,
                        BOOL_OR(setting.is_secret OR setting.parameter_key ~ $4) AS protective
                 FROM config_parameters AS setting
                 JOIN config_categories AS category USING (category_id)
                 WHERE ($1::TEXT IS NULL OR setting.parameter_key = $1)
                   AND ($2::TEXT IS NULL OR category.category_name = $2)
                   AND ($3::BIGINT IS NULL OR setting.parameter_id = (
                        SELECT parameter_id FROM config_change_history WHERE change_id = $3))
                 GROUP BY category.category_name LIMIT 1",
                &[&key, &category, &change, &PROTECTION],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        Ok(if row.get("protective") {
            Permission::SecurityManage
        } else {
            category_permission(row.get("category_name"))
        })
    }

    /// Whether it touches the limits of the MCP servers themselves or of the
    /// requests that everybody may make, or the funding policy that gates player access.
    /// No token changes those.
    pub(super) async fn setting_limits_assistants(
        &self,
        setting: SettingOf<'_>,
    ) -> Result<bool, StaffError> {
        let (key, category, change) = match setting {
            SettingOf::Key(key) => (Some(key), None, None),
            SettingOf::Category(category) => (None, Some(category), None),
            SettingOf::Change(change) => (None, None, Some(change)),
        };
        Ok(self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM config_parameters AS setting
                    JOIN config_categories AS category USING (category_id)
                    WHERE (setting.is_secret OR setting.parameter_key ~ '^(mcp|limits|funding|branding|content)[.]')
                      AND ($1::TEXT IS NULL OR setting.parameter_key = $1)
                      AND ($2::TEXT IS NULL OR category.category_name = $2)
                      AND ($3::BIGINT IS NULL OR setting.parameter_id = (
                            SELECT parameter_id FROM config_change_history WHERE change_id = $3))
                 ) AS found",
                &[&key, &category, &change],
            )
            .await?
            .get("found"))
    }

    /// Open incidents, then those that ended in the last 30 days.
    pub async fn public_incidents(&self) -> Result<Vec<PublicIncident>, StaffError> {
        let client = self.pool.get().await?;
        Ok(client
            .query(
                "SELECT title, COALESCE(description, '') AS text, status,
                        EXTRACT(EPOCH FROM start_time)::BIGINT AS started_at,
                        EXTRACT(EPOCH FROM end_time)::BIGINT AS ended_at
                 FROM status_incidents
                 WHERE status <> 'resolved' OR end_time >= now() - INTERVAL '30 days'
                 ORDER BY status = 'resolved', start_time DESC, id DESC LIMIT 100",
                &[],
            )
            .await?
            .iter()
            .map(|row| PublicIncident {
                title: row.get("title"),
                text: row.get("text"),
                state: row.get("status"),
                started_at_unix: row.get("started_at"),
                ended_at_unix: row.get("ended_at"),
            })
            .collect())
    }

    /// Open incidents first, then the latest resolved ones.
    pub async fn incidents(&self, limit: i64) -> Result<Vec<IncidentRow>, StaffError> {
        let client = self.pool.get().await?;
        Ok(client
            .query(
                "SELECT id, title, COALESCE(description, '') AS description, status, severity,
                        affected_components,
                        EXTRACT(EPOCH FROM start_time)::BIGINT AS started_at,
                        EXTRACT(EPOCH FROM end_time)::BIGINT AS ended_at
                 FROM status_incidents
                 ORDER BY status = 'resolved', start_time DESC, id DESC LIMIT $1",
                &[&limit.clamp(1, 200)],
            )
            .await?
            .iter()
            .map(|row| IncidentRow {
                id: row.get("id"),
                incident: IncidentInput {
                    title: row.get("title"),
                    description: row.get("description"),
                    status: row.get("status"),
                    severity: row.get("severity"),
                    components: serde_json::from_value(row.get("affected_components"))
                        .unwrap_or_default(),
                },
                started_at_unix: row.get("started_at"),
                ended_at_unix: row.get("ended_at"),
            })
            .collect())
    }
}
