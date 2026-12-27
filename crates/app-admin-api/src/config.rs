//! Settings and maintenance (ACT-013, ACT-014).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_universe::{LocalizedText, UniverseState};
use platform_auth::Permission;
use platform_db::{SettingRow, StaffChange, StaffError, UniverseChange};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{run, Nothing};
use crate::response::{ok, staff_error};
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::requires(Permission::GameConfigRead);
/// The category of the setting asks for its own right on top.
const CHANGE: AdminPolicy = AdminPolicy::requires(Permission::GameConfig);
const MAINTAIN: AdminPolicy = AdminPolicy::requires(Permission::UniverseManage);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/settings", READ),
    RoutePolicy::new("POST", "/api/admin/settings", CHANGE),
    RoutePolicy::new("PATCH", "/api/admin/settings", CHANGE),
    RoutePolicy::new("POST", "/api/admin/settings/reset", CHANGE),
    RoutePolicy::new("GET", "/api/admin/settings/history", READ),
    RoutePolicy::new("POST", "/api/admin/settings/history/:id/restore", CHANGE),
    RoutePolicy::new("GET", "/api/admin/maintenance", READ),
    RoutePolicy::new("POST", "/api/admin/maintenance/start", MAINTAIN),
    RoutePolicy::new("POST", "/api/admin/maintenance/stop", MAINTAIN),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/settings", get(settings).post(set).patch(set))
        .route("/api/admin/settings/reset", post(reset))
        .route("/api/admin/settings/history", get(history))
        .route("/api/admin/settings/history/:id/restore", post(restore))
        .route("/api/admin/maintenance", get(maintenance))
        .route("/api/admin/maintenance/start", post(start_maintenance))
        .route("/api/admin/maintenance/stop", post(stop_maintenance))
}

fn setting_json(setting: &SettingRow, scope: Option<i64>) -> Value {
    let mut result = json!({
        "key": setting.key,
        "category": setting.category,
        "name": setting.name,
        "description": setting.description,
        "dataType": setting.data_type,
        // Both are null for a secret.
        "value": setting.value,
        "defaultValue": setting.default_value,
        "minValue": setting.min_value,
        "maxValue": setting.max_value,
        "integer": setting.is_integer,
        "modified": setting.is_modified,
        "editable": setting.is_editable,
        "public": setting.is_public,
        "secret": setting.is_secret,
    });
    if let Some(id) = scope {
        result["universeId"] = json!(id);
        result["globalValue"] = json!(setting.default_value);
        result["inherited"] = json!(!setting.is_modified);
    }
    result
}

// Omission requests the platform. Explicit null must never silently select it.
fn universe_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    i64::deserialize(d).map(Some)
}

fn check_scope(headers: &HeaderMap, scope: Option<i64>) -> Result<(), StaffError> {
    if let Some(header) = headers.get(crate::routing::UNIVERSE_HEADER) {
        let id = header
            .to_str()
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok());
        if id.is_none() || id != scope {
            return Err(StaffError::Invalid("universe_id"));
        }
    }
    if let Some(id) = scope {
        platform_observability::http::note_universe(id);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsQuery {
    #[serde(default, rename = "universeId", deserialize_with = "universe_id")]
    universe_id: Option<i64>,
    category: Option<String>,
}

// Read only the fixed scanner series on the internal metrics port. No raw
// request data, client addresses or arbitrary metric names reach the browser.
async fn scanner_counts() -> Option<Value> {
    let url = std::env::var("PLAYER_METRICS_INTERNAL_URL").ok()?;
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .ok()?
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let body = response.text().await.ok()?;
    let mut result = json!({});
    for kind in ["path", "agent", "anonymous", "denied", "blocks"] {
        let prefix = format!("universus_scanner_events_total{{kind=\"{kind}\"}} ");
        let count = body.lines().find_map(|line| line.strip_prefix(&prefix))?;
        result[kind] = json!(count.trim().parse::<u64>().ok()?);
    }
    Some(result)
}

async fn settings(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    headers: HeaderMap,
    Query(query): Query<SettingsQuery>,
) -> Response {
    let read = async {
        check_scope(&headers, query.universe_id)?;
        if query
            .universe_id
            .is_some_and(|id| !staff.access.allows_in(Permission::GameConfigRead, id))
        {
            return Err(StaffError::PermissionDenied);
        }
        let mut categories = state.database.setting_categories().await?;
        let settings = if let Some(id) = query.universe_id {
            let mut rows = state.database.universe_settings(id).await?;
            categories.retain_mut(|category| {
                let matching = rows.iter().filter(|row| row.category == category.category);
                category.setting_count = matching.clone().count() as i64;
                category.modified_count = matching.filter(|row| row.is_modified).count() as i64;
                category.setting_count > 0
            });
            if let Some(category) = &query.category {
                rows.retain(|row| &row.category == category);
            }
            rows
        } else {
            state.database.settings(query.category.as_deref()).await?
        };
        Ok::<_, StaffError>((categories, settings))
    };
    match read.await {
        Ok((categories, settings)) => {
            let mut answer = json!({
            "categories": categories.iter().map(|category| json!({
                "category": category.category,
                "displayName": category.display_name,
                "description": category.description,
                "settings": category.setting_count,
                "modified": category.modified_count,
            })).collect::<Vec<_>>(),
            "settings": settings.iter().map(|row| setting_json(row,query.universe_id)).collect::<Vec<_>>(),
            });
            if query.category.as_deref() == Some("scanner_guard")
                && query.universe_id.is_none()
                && staff.access.scope(Permission::SecurityManage)
                    == Some(platform_db::StaffScope::Everywhere)
            {
                answer["scanner"] = json!(scanner_counts().await);
            }
            ok(answer)
        }
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetBody {
    #[serde(default, rename = "universeId", deserialize_with = "universe_id")]
    universe_id: Option<i64>,
    key: String,
    value: Value,
}

async fn set(
    headers: HeaderMap,
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: SetBody| {
        check_scope(&headers, body.universe_id)?;
        let value = match body.value {
            Value::Null => return Err(StaffError::Invalid("value_not_accepted")),
            Value::String(text) => text,
            other => other.to_string(),
        };
        let key = body.key;
        Ok(match body.universe_id {
            Some(universe_id) => StaffChange::SetUniverseSetting {
                universe_id,
                key,
                value,
            },
            None => StaffChange::SetSetting { key, value },
        })
    })
    .await
}

/// "Use Default" for one setting or a whole category.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetBody {
    #[serde(default, rename = "universeId", deserialize_with = "universe_id")]
    universe_id: Option<i64>,
    key: Option<String>,
    category: Option<String>,
}

async fn reset(
    headers: HeaderMap,
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ResetBody| {
        check_scope(&headers, body.universe_id)?;
        match (body.universe_id, body.key, body.category) {
            (Some(universe_id), Some(key), None) => {
                Ok(StaffChange::ResetUniverseSetting { universe_id, key })
            }
            (Some(universe_id), None, Some(category)) => {
                Ok(StaffChange::ResetUniverseSettingCategory {
                    universe_id,
                    category,
                })
            }
            (None, Some(key), None) => Ok(StaffChange::ResetSetting { key }),
            (None, None, Some(category)) => Ok(StaffChange::ResetSettingCategory { category }),
            _ => Err(StaffError::Invalid("key_or_category")),
        }
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    key: Option<String>,
    limit: Option<i64>,
}

async fn history(State(state): State<AppState>, Query(query): Query<HistoryQuery>) -> Response {
    let read = state
        .database
        .setting_history(query.key.as_deref(), query.limit.unwrap_or(100))
        .await;
    match read {
        Ok(changes) => ok(json!({"changes": changes.iter().map(|change| json!({
            "changeId": change.change_id,
            "key": change.key,
            "kind": change.kind,
            "oldValue": change.old_value,
            "newValue": change.new_value,
            "changedBy": change.changed_by,
            "changedByUsername": change.changed_by_username,
            "reason": change.reason,
            "changedAtUnix": change.changed_at_unix,
        })).collect::<Vec<_>>()})),
        Err(cause) => staff_error(cause.into()),
    }
}

async fn restore(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(change_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::RestoreSetting { change_id })
    })
    .await
}

async fn maintenance(State(state): State<AppState>) -> Response {
    match state.database.list_universes().await {
        Ok(universes) => ok(json!({"universes": universes.iter().map(|universe| json!({
            "universeId": universe.id,
            "name": universe.name,
            "state": universe.state.as_str(),
            "inMaintenance": universe.state == UniverseState::Maintenance,
            "notice": universe.maintenance_notice,
            "startedAtUnix": universe.maintenance_started_at_unix,
        })).collect::<Vec<_>>()})),
        Err(cause) => staff_error(StaffError::Database(cause)),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartBody {
    universe_id: i64,
    /// Text by language. `en-US` is needed if there is any.
    #[serde(default)]
    text: LocalizedText,
}

async fn start_maintenance(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: StartBody| {
        Ok(StaffChange::ChangeUniverse {
            universe_id: body.universe_id,
            change: UniverseChange::State {
                next: UniverseState::Maintenance,
                notice: body.text,
            },
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopBody {
    universe_id: i64,
}

async fn stop_maintenance(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: StopBody| {
        Ok(StaffChange::EndMaintenance {
            universe_id: body.universe_id,
        })
    })
    .await
}
