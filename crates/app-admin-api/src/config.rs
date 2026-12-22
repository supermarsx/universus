//! Settings and maintenance (ACT-013, ACT-014).

use axum::extract::{Path, Query, State};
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

fn setting_json(setting: &SettingRow) -> Value {
    json!({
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
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsQuery {
    category: Option<String>,
}

async fn settings(State(state): State<AppState>, Query(query): Query<SettingsQuery>) -> Response {
    let read = async {
        let categories = state.database.setting_categories().await?;
        let settings = state.database.settings(query.category.as_deref()).await?;
        Ok::<_, StaffError>((categories, settings))
    };
    match read.await {
        Ok((categories, settings)) => ok(json!({
            "categories": categories.iter().map(|category| json!({
                "category": category.category,
                "displayName": category.display_name,
                "description": category.description,
                "settings": category.setting_count,
                "modified": category.modified_count,
            })).collect::<Vec<_>>(),
            "settings": settings.iter().map(setting_json).collect::<Vec<_>>(),
        })),
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetBody {
    key: String,
    value: Value,
}

async fn set(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: SetBody| {
        Ok(StaffChange::SetSetting {
            key: body.key,
            value: match body.value {
                Value::Null => return Err(StaffError::Invalid("value_not_accepted")),
                Value::String(text) => text,
                other => other.to_string(),
            },
        })
    })
    .await
}

/// "Use Default" for one setting or a whole category.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetBody {
    key: Option<String>,
    category: Option<String>,
}

async fn reset(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: ResetBody| match (body.key, body.category) {
            (Some(key), None) => Ok(StaffChange::ResetSetting { key }),
            (None, Some(category)) => Ok(StaffChange::ResetSettingCategory { category }),
            _ => Err(StaffError::Invalid("key_or_category")),
        },
    )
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
