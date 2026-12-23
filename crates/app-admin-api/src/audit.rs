use axum::extract::{Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use platform_auth::Permission;
use platform_db::{StaffAuditFilter, StaffAuditRow};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::private_read(Permission::AuditRead);
/// Entries in one export. The next one goes on from `x-next-before-id`.
const EXPORT_LIMIT: usize = 10_000;
const PAGE: i64 = 200;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/audit", READ),
    RoutePolicy::new("GET", "/api/admin/audit/export", READ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/audit", get(search))
        .route("/api/admin/audit/export", get(export))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AuditQuery {
    actor_user_id: Option<i32>,
    action: Option<String>,
    target_type: Option<String>,
    target_id: Option<String>,
    from_unix: Option<i64>,
    until_unix: Option<i64>,
    result: Option<String>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

impl AuditQuery {
    fn filter(self) -> StaffAuditFilter {
        StaffAuditFilter {
            actor_user_id: self.actor_user_id,
            action: self.action,
            target_type: self.target_type,
            target_id: self.target_id,
            from_unix: self.from_unix,
            until_unix: self.until_unix,
            result: self.result,
            before_id: self.before_id,
            limit: self.limit.unwrap_or(50),
        }
    }
}

async fn search(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<AuditQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::AuditRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let filter = query.filter();
    match state.database.search_staff_audit(&scope, &filter).await {
        Ok(entries) => ok(json!({
            "entries": entries.iter().map(|entry| json!({
                "id": entry.id,
                "occurredAtUnix": entry.occurred_at_unix,
                "source": entry.source,
                "actorUserId": entry.actor_user_id,
                "actorUniverseId": entry.actor_universe_id,
                "actorName": entry.actor_name,
                "actorRoles": entry.actor_roles,
                "action": entry.action,
                "targetType": entry.target_type,
                "targetId": entry.target_id,
                "universeId": entry.universe_id,
                "reason": entry.reason,
                "before": entry.before,
                "after": entry.after,
                "result": entry.result,
                "refusal": entry.refusal,
                "clientAddress": entry.client_address,
            })).collect::<Vec<_>>()
        })),
        Err(refused) => staff_error(refused),
    }
}

/// One value in a CSV line. A text that a spreadsheet would take for a formula
/// gets an apostrophe in front.
fn cell(text: &str) -> String {
    let formula = text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    format!(
        "\"{}{}\"",
        if formula { "'" } else { "" },
        text.replace('"', "\"\"")
    )
}

fn line(entry: &StaffAuditRow) -> String {
    let number = |value: Option<i64>| value.map(|value| value.to_string()).unwrap_or_default();
    let state = |state: &Option<Value>| state.as_ref().map(Value::to_string).unwrap_or_default();
    let cells: [String; 17] = [
        entry.id.to_string(),
        entry.occurred_at_unix.to_string(),
        entry.source.clone(),
        number(entry.actor_user_id.map(i64::from)),
        number(entry.actor_universe_id),
        entry.actor_name.clone().unwrap_or_default(),
        entry.actor_roles.join(" "),
        entry.action.clone(),
        entry.target_type.clone().unwrap_or_default(),
        entry.target_id.clone().unwrap_or_default(),
        number(entry.universe_id),
        entry.reason.clone().unwrap_or_default(),
        state(&entry.before),
        state(&entry.after),
        entry.result.clone(),
        entry.refusal.clone().unwrap_or_default(),
        entry.client_address.clone().unwrap_or_default(),
    ];
    cells.map(|text| cell(&text)).join(",") + "\r\n"
}

/// The result of a search as CSV, newest first (ACT-016).
async fn export(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<AuditQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::AuditRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let mut filter = query.filter();
    filter.limit = PAGE;
    let mut csv = String::from(
        "id,occurredAtUnix,source,actorUserId,actorUniverseId,actorName,actorRoles,action,targetType,targetId,\
         universeId,reason,before,after,result,refusal,clientAddress\r\n",
    );
    let mut written = 0;
    let mut next = None;
    loop {
        let entries = match state.database.search_staff_audit(&scope, &filter).await {
            Ok(entries) => entries,
            Err(refused) => return staff_error(refused),
        };
        entries.iter().for_each(|entry| csv.push_str(&line(entry)));
        written += entries.len();
        filter.before_id = entries.last().map(|entry| entry.id);
        if (entries.len() as i64) < PAGE {
            break;
        }
        if written >= EXPORT_LIMIT {
            next = filter.before_id;
            break;
        }
    }
    let mut response = csv.into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"audit.csv\""),
    );
    if let Some(next) = next {
        headers.insert("x-next-before-id", HeaderValue::from(next));
    }
    response
}
