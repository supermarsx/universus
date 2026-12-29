use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use platform_db::{Database, SettingChangeError, SettingRow};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success, Rejection};

#[derive(Debug, Deserialize)]
struct ParametersQuery {
    category: Option<String>,
    search: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HistoryQuery {
    key: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct UpdateParameterRequest {
    value: Value,
    reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ResetRequest {
    reason: Option<String>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/branding", ActorPolicy::Public),
    rule!("GET", "/api/config/categories", ActorPolicy::Admin),
    rule!(
        "GET",
        "/api/config/categories/:category",
        ActorPolicy::Admin
    ),
    rule!(
        "POST",
        "/api/config/categories/:category/reset",
        ActorPolicy::Admin
    ),
    rule!("GET", "/api/config/game-config", ActorPolicy::Admin),
    rule!(
        "POST",
        "/api/config/game-config/refresh",
        ActorPolicy::Admin
    ),
    rule!("GET", "/api/config/history", ActorPolicy::Admin),
    rule!("GET", "/api/config/parameters", ActorPolicy::Admin),
    rule!("GET", "/api/config/parameters/:key", ActorPolicy::Admin),
    rule!("PUT", "/api/config/parameters/:key", ActorPolicy::Admin),
    rule!(
        "POST",
        "/api/config/parameters/:key/reset",
        ActorPolicy::Admin
    ),
    rule!("GET", "/api/meta/balance", ActorPolicy::Player),
    rule!("GET", "/meta/balance", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/branding", get(branding))
        .route("/api/config/categories", get(list_categories_handler))
        .route(
            "/api/config/categories/:category",
            get(category_parameters_handler),
        )
        .route(
            "/api/config/categories/:category/reset",
            post(reset_category_handler),
        )
        .route("/api/config/parameters", get(parameters_handler))
        .route("/api/config/parameters/:key", get(parameter_handler))
        .route("/api/config/parameters/:key", put(update_parameter_handler))
        .route(
            "/api/config/parameters/:key/reset",
            post(reset_parameter_handler),
        )
        .route("/api/config/game-config", get(game_config_handler))
        .route("/api/config/history", get(config_history_handler))
        .route(
            "/api/config/game-config/refresh",
            post(game_config_refresh_handler),
        )
        .route("/api/meta/balance", get(public_balance_handler))
        .route("/meta/balance", get(public_balance_handler))
}

type Handled = Result<Response, Rejection>;

async fn branding(Extension(database): Extension<Option<Database>>) -> Handled {
    let settings = connected(database)?
        .branding()
        .await
        .map_err(|_| service_unavailable("Settings are unavailable"))?;
    let mut result = success(settings);
    result.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    Ok(result)
}

fn connected(database: Option<Database>) -> Result<Database, Rejection> {
    database.ok_or_else(|| service_unavailable("Settings are unavailable").into())
}

/// Changes are recorded under the signed-in account.
fn administrator(user: &AuthUser) -> Result<i32, Rejection> {
    user.0.user_id.parse().map_err(|_| {
        let body = json!({
            "success": false,
            "error": "Settings can only be changed from an account",
        });
        (StatusCode::FORBIDDEN, Json(body)).into_response().into()
    })
}

fn refusal(error: SettingChangeError) -> Rejection {
    match error {
        SettingChangeError::NotFound => not_found("Setting not found"),
        SettingChangeError::Invalid(message) => bad_request(&message),
        SettingChangeError::NotEditable => conflict("This setting cannot be changed"),
        SettingChangeError::Database(message) => {
            tracing::error!(error = %message, "settings query failed");
            service_unavailable("Settings are unavailable")
        }
    }
    .into()
}

async fn list_categories_handler(Extension(database): Extension<Option<Database>>) -> Handled {
    let categories = connected(database)?
        .setting_categories()
        .await
        .map_err(refusal)?;
    Ok(success(
        categories
            .into_iter()
            .map(|category| {
                json!({
                    "category": category.category,
                    "displayName": category.display_name,
                    "description": category.description,
                    "parameterCount": category.setting_count,
                    "modifiedCount": category.modified_count,
                })
            })
            .collect::<Vec<_>>(),
    ))
}

async fn category_parameters_handler(
    Extension(database): Extension<Option<Database>>,
    Path(category): Path<String>,
) -> Handled {
    let settings = connected(database)?
        .settings(Some(&category))
        .await
        .map_err(refusal)?;
    Ok(success(parameter_payloads(settings)))
}

async fn reset_category_handler(
    user: AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(category): Path<String>,
    payload: Option<Json<ResetRequest>>,
) -> Handled {
    let database = connected(database)?;
    let changed_by = administrator(&user)?;
    let reason = payload.and_then(|Json(payload)| payload.reason);
    let settings = database
        .reset_setting_category(&category, changed_by, reason.as_deref())
        .await
        .map_err(refusal)?;
    Ok(success(parameter_payloads(settings)))
}

async fn parameters_handler(
    Extension(database): Extension<Option<Database>>,
    Query(query): Query<ParametersQuery>,
) -> Handled {
    let mut settings = connected(database)?
        .settings(query.category.as_deref())
        .await
        .map_err(refusal)?;
    if let Some(search) = query.search {
        let needle = search.to_lowercase();
        settings.retain(|setting| {
            [&setting.key, &setting.name, &setting.description]
                .iter()
                .any(|text| text.to_lowercase().contains(&needle))
        });
    }
    Ok(success(parameter_payloads(settings)))
}

async fn parameter_handler(
    Extension(database): Extension<Option<Database>>,
    Path(key): Path<String>,
) -> Handled {
    let setting = connected(database)?.setting(&key).await.map_err(refusal)?;
    Ok(success(parameter_payload(setting)))
}

async fn update_parameter_handler(
    user: AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(key): Path<String>,
    Json(payload): Json<UpdateParameterRequest>,
) -> Handled {
    let database = connected(database)?;
    let changed_by = administrator(&user)?;
    let value = match payload.value {
        Value::Null => return Err(bad_request("value is required").into()),
        Value::String(value) => value,
        value => value.to_string(),
    };
    let setting = database
        .set_setting(&key, &value, changed_by, payload.reason.as_deref())
        .await
        .map_err(refusal)?;
    Ok(success(parameter_payload(setting)))
}

async fn reset_parameter_handler(
    user: AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(key): Path<String>,
    payload: Option<Json<ResetRequest>>,
) -> Handled {
    let database = connected(database)?;
    let changed_by = administrator(&user)?;
    let reason = payload.and_then(|Json(payload)| payload.reason);
    let setting = database
        .reset_setting(&key, changed_by, reason.as_deref())
        .await
        .map_err(refusal)?;
    Ok(success(parameter_payload(setting)))
}

async fn game_config_handler(Extension(database): Extension<Option<Database>>) -> Handled {
    let database = connected(database)?;
    // Read first: a change in between makes the revision too old, never too new.
    let revision = database.settings_revision().await.map_err(refusal)?;
    let settings = database.settings(None).await.map_err(refusal)?;
    Ok(success(json!({
        "revision": revision,
        "parameters": parameter_payloads(settings),
    })))
}

/// Services read settings when they use them, so there is nothing to reload.
/// Answers with the revision in force.
async fn game_config_refresh_handler(Extension(database): Extension<Option<Database>>) -> Handled {
    let revision = connected(database)?
        .settings_revision()
        .await
        .map_err(refusal)?;
    Ok(success(json!({ "revision": revision, "cached": false })))
}

async fn config_history_handler(
    Extension(database): Extension<Option<Database>>,
    Query(query): Query<HistoryQuery>,
) -> Handled {
    let history = connected(database)?
        .setting_history(query.key.as_deref(), query.limit.unwrap_or(100))
        .await
        .map_err(refusal)?;
    Ok(success(
        history
            .into_iter()
            .map(|change| {
                json!({
                    "changeId": change.change_id,
                    "parameterKey": change.key,
                    "kind": change.kind,
                    "oldValue": change.old_value,
                    "newValue": change.new_value,
                    "changedBy": change.changed_by,
                    "changedByUsername": change.changed_by_username,
                    "reason": change.reason,
                    "changedAt": change.changed_at_unix,
                })
            })
            .collect::<Vec<_>>(),
    ))
}

/// The values in force that players may see, typed, for tooltips.
async fn public_balance_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let database = connected(database)?;
    let (revision, settings) = if let Some(id) = user.universe_id {
        database.public_settings_for(id).await.map_err(refusal)?
    } else {
        (
            database.settings_revision().await.map_err(refusal)?,
            database.public_settings().await.map_err(refusal)?,
        )
    };
    let values = settings
        .into_iter()
        .map(|setting| {
            let value = typed_value(&setting);
            (setting.key, value)
        })
        .collect::<serde_json::Map<_, _>>();
    Ok(success(json!({ "revision": revision, "settings": values })))
}

fn typed_value(setting: &SettingRow) -> Value {
    let Some(value) = &setting.value else {
        return Value::Null;
    };
    match setting.data_type.as_str() {
        "number" | "boolean" | "json" => {
            serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.clone()))
        }
        _ => Value::String(value.clone()),
    }
}

fn parameter_payloads(settings: Vec<SettingRow>) -> Vec<Value> {
    settings.into_iter().map(parameter_payload).collect()
}

/// `value` and `defaultValue` are null for a secret.
fn parameter_payload(setting: SettingRow) -> Value {
    json!({
        "key": setting.key,
        "category": setting.category,
        "name": setting.name,
        "description": setting.description,
        "dataType": setting.data_type,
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
