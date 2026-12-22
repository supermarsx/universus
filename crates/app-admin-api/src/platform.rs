//! What leaves the game by email and SMS, the roles that sign-in providers
//! give, and the passwords that retired settings still hold (DLV-010, NOT-004,
//! RBA-010).

use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{CommunicationError, NoticeChannels, SmsSettings, StaffError};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::response::{ok, staff_error};
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/communications",
        AdminPolicy::requires(Permission::ConfigRead),
    ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/communications/email",
        AdminPolicy::destructive(Permission::ConfigWrite),
    ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/communications/kinds/:type_name",
        AdminPolicy::destructive(Permission::ConfigWrite),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/communications/sms",
        AdminPolicy::requires(Permission::SmsRead),
    ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/communications/sms",
        AdminPolicy::destructive(Permission::SmsWrite),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/sign-in-providers",
        AdminPolicy::requires(Permission::AdminManage),
    ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/sign-in-providers/:provider/roles",
        AdminPolicy::destructive(Permission::AdminManage),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/settings/old-secrets",
        AdminPolicy::requires(Permission::SecurityManage),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/settings/old-secrets/erasure",
        AdminPolicy::destructive(Permission::SecurityManage),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/communications", get(channels))
        .route("/api/admin/communications/email", put(change_email))
        .route(
            "/api/admin/communications/kinds/:type_name",
            put(change_kind),
        )
        .route(
            "/api/admin/communications/sms",
            get(sms_settings).put(change_sms),
        )
        .route("/api/admin/sign-in-providers", get(providers))
        .route(
            "/api/admin/sign-in-providers/:provider/roles",
            put(change_provider_roles),
        )
        .route("/api/admin/settings/old-secrets", get(old_secrets))
        .route(
            "/api/admin/settings/old-secrets/erasure",
            post(erase_old_secrets),
        )
}

fn unavailable(error: CommunicationError) -> StaffError {
    StaffError::Database(error.to_string())
}

fn answer(result: Result<Value, StaffError>) -> Response {
    match result {
        Ok(data) => ok(data),
        Err(refused) => staff_error(refused),
    }
}

fn channels_json(channels: NoticeChannels) -> Value {
    json!({"inGame": channels.in_game, "email": channels.email, "sms": channels.sms})
}

async fn channels(State(state): State<AppState>) -> Response {
    let read = async {
        let statuses = state
            .database
            .communication_channel_statuses()
            .await
            .map_err(unavailable)?;
        let email_notices = state.database.email_notices_enabled().await?;
        let kinds = state.database.notice_kinds().await?;
        Ok(json!({
            "channels": statuses.iter().map(|status| json!({
                "channel": status.channel.as_str(),
                "state": status.state,
                "reason": status.reason,
                "provider": status.provider_key,
                "lastSentAtUnix": status.last_sent_at_unix,
                "updatedAtUnix": status.updated_at_unix,
                // A service that stopped reports nothing any more.
                "current": status.current,
            })).collect::<Vec<_>>(),
            "emailNotices": email_notices,
            "kinds": kinds.iter().map(|kind| json!({
                "type": kind.type_name,
                "category": kind.category,
                "description": kind.description,
                "mandatory": kind.mandatory,
                "outbound": kind.outbound,
                "channels": channels_json(kind.channels),
                "switchable": channels_json(kind.switchable()),
            })).collect::<Vec<_>>(),
        }))
    };
    answer(read.await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EmailBody {
    notices: bool,
    reason: String,
}

async fn change_email(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<EmailBody>,
) -> Response {
    answer(
        state
            .database
            .set_email_notices(&staff.actor, body.notices, &body.reason)
            .await
            .map(|()| json!({"notices": body.notices})),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct KindBody {
    in_game: bool,
    email: bool,
    sms: bool,
    reason: String,
}

async fn change_kind(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(type_name): Path<String>,
    Json(body): Json<KindBody>,
) -> Response {
    let channels = NoticeChannels {
        in_game: body.in_game,
        email: body.email,
        sms: body.sms,
    };
    answer(
        state
            .database
            .set_notice_channels(&staff.actor, &type_name, channels, &body.reason)
            .await
            .map(|()| channels_json(channels)),
    )
}

/// Amounts are millionths of the currency of the provider's account.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SmsBody {
    enabled: bool,
    part_price_micros: i64,
    player_daily_micros: i64,
    player_monthly_micros: i64,
    total_daily_micros: i64,
    total_monthly_micros: i64,
    allowed_prefixes: Vec<String>,
    reason: String,
}

fn sms_json(settings: &SmsSettings) -> Value {
    json!({
        "enabled": settings.enabled,
        "partPriceMicros": settings.part_price_micros,
        "playerDailyMicros": settings.player_daily_micros,
        "playerMonthlyMicros": settings.player_monthly_micros,
        "totalDailyMicros": settings.total_daily_micros,
        "totalMonthlyMicros": settings.total_monthly_micros,
        "allowedPrefixes": settings.allowed_prefixes,
    })
}

async fn sms_settings(State(state): State<AppState>) -> Response {
    answer(
        state
            .database
            .sms_settings()
            .await
            .map(|settings| sms_json(&settings))
            .map_err(unavailable),
    )
}

async fn change_sms(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<SmsBody>,
) -> Response {
    let settings = SmsSettings {
        enabled: body.enabled,
        part_price_micros: body.part_price_micros,
        player_daily_micros: body.player_daily_micros,
        player_monthly_micros: body.player_monthly_micros,
        total_daily_micros: body.total_daily_micros,
        total_monthly_micros: body.total_monthly_micros,
        allowed_prefixes: body.allowed_prefixes,
    };
    answer(
        state
            .database
            .set_sms_settings(&staff.actor, &settings, &body.reason)
            .await
            .map(|()| sms_json(&settings)),
    )
}

async fn providers(State(state): State<AppState>) -> Response {
    answer(state.database.sign_in_provider_roles().await.map(|found| {
        json!({
            "roleHours": platform_db::PROVIDER_ROLE_HOURS,
            "providers": found.iter().map(|one| json!({
                "id": one.provider.id,
                "label": one.provider.label,
                "hasGroups": one.provider.has_groups,
                "offered": one.offered,
                "configured": one.provider.configured,
                "chosen": one.chosen,
                "reportedAtUnix": one.reported_at_unix,
            })).collect::<Vec<_>>(),
        })
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderRolesBody {
    /// Group to role. `null` goes back to the settings of the server.
    roles: Option<BTreeMap<String, String>>,
    reason: String,
}

async fn change_provider_roles(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(provider): Path<String>,
    Json(body): Json<ProviderRolesBody>,
) -> Response {
    answer(
        state
            .database
            .set_provider_roles(&staff.actor, &provider, body.roles.as_ref(), &body.reason)
            .await
            .map(|()| json!({"chosen": body.roles})),
    )
}

async fn old_secrets(State(state): State<AppState>) -> Response {
    answer(state.database.old_mail_secrets().await.map(|found| {
        json!({
            "settings": found
                .iter()
                .map(|(key, filled)| json!({"key": key, "filled": filled}))
                .collect::<Vec<_>>()
        })
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reason {
    reason: String,
}

async fn erase_old_secrets(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Reason>,
) -> Response {
    answer(
        state
            .database
            .erase_old_mail_secrets(&staff.actor, &body.reason)
            .await
            .map(|erased| json!({"erased": erased})),
    )
}
