//! Orders, refunds, the comparison with the gateways, and the shop's settings
//! (PAY-013 to PAY-016, PRM-007).

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use adapter_provider_payments::{environment_setting, Gateways, Provider, Update};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    payment_gateway_states, Numbered, PaymentChange, PaymentLimit, PaymentOrderFilter,
    PaymentOrderRow, PaymentPack, PaymentReport, PaymentSettings, PurchaseError, StaffChange,
    StaffError, StaffScope,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{change, run, Nothing};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::requires(Permission::PaymentsRead);
const REFUND: AdminPolicy = AdminPolicy::destructive(Permission::PaymentsRefund);
const RECONCILE: AdminPolicy = AdminPolicy::requires(Permission::PaymentsReconcile);
/// What costs real money. Finance and superadmins only (ACT-021).
const PRICES: AdminPolicy = AdminPolicy::destructive(Permission::PaymentsPrices);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/payments/orders", READ),
    RoutePolicy::new(
        "GET",
        "/api/admin/payments/orders/:id",
        AdminPolicy::private_read(Permission::PaymentsRead),
    ),
    RoutePolicy::new("POST", "/api/admin/payments/orders/:id/refund", REFUND),
    RoutePolicy::new("POST", "/api/admin/payments/orders/:id/review", REFUND),
    RoutePolicy::new("POST", "/api/admin/payments/orders/:id/check", RECONCILE),
    RoutePolicy::new("GET", "/api/admin/payments/reconciliation", RECONCILE),
    RoutePolicy::new(
        "POST",
        "/api/admin/payments/differences/:id/resolve",
        RECONCILE,
    ),
    RoutePolicy::new("POST", "/api/admin/payments/reports", RECONCILE),
    RoutePolicy::new("GET", "/api/admin/payments/settings", READ),
    RoutePolicy::new(
        "PUT",
        "/api/admin/payments/settings",
        AdminPolicy::destructive(Permission::PaymentsRetention),
    ),
    RoutePolicy::new("PUT", "/api/admin/payments/packs/:code", PRICES),
    RoutePolicy::new("PUT", "/api/admin/payments/limits/:currency", PRICES),
    // Codes and sales of the shop have the same form under /promotions. The
    // change itself asks for the right that belongs to what is lowered.
    RoutePolicy::new("PUT", "/api/admin/payments/codes/:code", PRICES),
    RoutePolicy::new("POST", "/api/admin/payments/sales", PRICES),
    RoutePolicy::new("PUT", "/api/admin/payments/sales/:id", PRICES),
    RoutePolicy::new(
        "PATCH",
        "/api/admin/shop/items/:code",
        AdminPolicy::destructive(Permission::GameConfig),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/payments/orders", get(orders))
        .route("/api/admin/payments/orders/:id", get(order))
        .route("/api/admin/payments/orders/:id/refund", post(refund))
        .route("/api/admin/payments/orders/:id/review", post(review))
        .route("/api/admin/payments/orders/:id/check", post(check))
        .route("/api/admin/payments/reconciliation", get(reconciliation))
        .route(
            "/api/admin/payments/differences/:id/resolve",
            post(resolve_difference),
        )
        .route("/api/admin/payments/reports", post(import_report))
        .route(
            "/api/admin/payments/settings",
            get(configuration).put(save_settings),
        )
        .route(
            "/api/admin/payments/packs/:code",
            axum::routing::put(save_pack),
        )
        .route(
            "/api/admin/payments/limits/:currency",
            axum::routing::put(save_limit),
        )
        .route(
            "/api/admin/payments/codes/:code",
            axum::routing::put(crate::promotions::save_code),
        )
        .route(
            "/api/admin/payments/sales",
            post(crate::promotions::create_sale),
        )
        .route(
            "/api/admin/payments/sales/:id",
            axum::routing::put(crate::promotions::save_sale),
        )
        .route(
            "/api/admin/shop/items/:code",
            axum::routing::patch(save_item),
        )
}

/// Tests hand in local gateways. Otherwise those of the environment serve.
type Configured = Option<Extension<Arc<Gateways>>>;

fn gateways(configured: Configured) -> Arc<Gateways> {
    static SHARED: OnceLock<Arc<Gateways>> = OnceLock::new();
    configured.map_or_else(
        || {
            SHARED
                .get_or_init(|| {
                    Arc::new(Gateways::from_settings(
                        environment_setting,
                        &platform_auth::runtime_environment(),
                    ))
                })
                .clone()
        },
        |Extension(gateways)| gateways,
    )
}

fn denied() -> Response {
    error(StatusCode::FORBIDDEN, "permission_denied")
}

fn failed(cause: PurchaseError) -> Response {
    match cause {
        PurchaseError::NotFound => staff_error(StaffError::NotFound),
        PurchaseError::Invalid(what) => staff_error(StaffError::Invalid(what)),
        PurchaseError::Refused(code) => staff_error(StaffError::Conflict(code)),
        PurchaseError::EmailUnverified => staff_error(StaffError::Conflict("email_unverified")),
        PurchaseError::Gateway(cause) => {
            tracing::warn!(%cause, "a payment gateway did not do what staff asked");
            error(StatusCode::BAD_GATEWAY, "provider_error")
        }
        PurchaseError::Database(cause) => staff_error(StaffError::Database(cause)),
    }
}

/// Who placed these orders, where this member of staff may read players.
async fn buyer_names(
    state: &AppState,
    staff: &Staff,
    orders: &[PaymentOrderRow],
) -> Result<BTreeMap<i32, String>, Response> {
    let wanted: Vec<i32> = orders
        .iter()
        .filter(|order| {
            staff
                .access
                .allows_in(Permission::UserRead, order.universe_id)
        })
        .map(|order| order.user_id)
        .collect();
    state
        .database
        .player_names(&wanted)
        .await
        .map_err(staff_error)
}

fn order_json(order: &PaymentOrderRow, names: &BTreeMap<i32, String>) -> Value {
    json!({
        "id": order.id,
        "reference": order.reference,
        "universeId": order.universe_id,
        "userId": order.user_id,
        "username": names.get(&order.user_id),
        "pack": order.pack,
        "darkMatter": order.dark_matter,
        "amountMinor": order.amount_minor,
        "currency": order.currency,
        "provider": order.provider,
        "isTest": !order.is_live,
        "status": order.status,
        "review": order.review,
        "credited": order.credited,
        "attention": order.attention,
        "createdAt": order.created_at_unix,
        "paidAt": order.paid_at_unix,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OrdersQuery {
    user_id: Option<i32>,
    status: Option<String>,
    review: Option<String>,
    provider: Option<String>,
    reference: Option<String>,
    #[serde(default)]
    attention: bool,
    before: Option<i64>,
    limit: Option<i64>,
}

async fn orders(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<OrdersQuery>,
) -> Response {
    let universes = match staff.access.scope(Permission::PaymentsRead) {
        None => return denied(),
        Some(StaffScope::Everywhere) => None,
        Some(StaffScope::Universes(universes)) => Some(universes),
    };
    let filter = PaymentOrderFilter {
        universes,
        user_id: query.user_id,
        status: query.status,
        review: query.review,
        provider: query.provider,
        reference: query.reference,
        attention: query.attention,
        before: query.before,
        limit: query.limit.unwrap_or(50),
    };
    let orders = match state.database.payment_orders(&filter).await {
        Ok(orders) => orders,
        Err(cause) => return failed(cause),
    };
    match buyer_names(&state, &staff, &orders).await {
        Ok(names) => ok(json!({
            "orders": orders.iter().map(|order| order_json(order, &names)).collect::<Vec<_>>()
        })),
        Err(refused) => refused,
    }
}

/// The order, if this member of staff may use `permission` where it is.
async fn visible_order(
    state: &AppState,
    staff: &Staff,
    id: i64,
    permission: Permission,
) -> Result<Value, Response> {
    let (order, mut detail) = state
        .database
        .payment_order_detail(id)
        .await
        .map_err(failed)?;
    if !staff.access.allows_in(permission, order.universe_id) {
        return Err(denied());
    }
    let names = buyer_names(state, staff, std::slice::from_ref(&order)).await?;
    // A finance role can follow the recipient's ledger without reading player names.
    if detail["gift"].is_object()
        && !staff
            .access
            .allows_in(Permission::UserRead, order.universe_id)
    {
        detail["gift"]["username"] = Value::Null;
    }
    detail["order"] = order_json(&order, &names);
    Ok(detail)
}

async fn order(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
) -> Response {
    visible_order(&state, &staff, id, Permission::PaymentsRead)
        .await
        .map_or_else(|refused| refused, ok)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RefundBody {
    amount_minor: i64,
}

/// The answer says whether the gateway has accepted the refund already. If
/// not, the scheduler asks again.
async fn refund(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(order_id): Path<i64>,
    configured: Configured,
    Json(body): Json<Value>,
) -> Response {
    let stored = change(&state.database, &staff.actor, body, |body: RefundBody| {
        Ok(StaffChange::Payment(PaymentChange::Refund {
            order_id,
            amount_minor: body.amount_minor,
        }))
    })
    .await;
    let mut answer = match stored {
        Ok(answer) => answer,
        Err(refused) => return staff_error(refused),
    };
    let sent = match answer["refundId"].as_i64() {
        Some(refund) => {
            state
                .database
                .send_payment_refund(&gateways(configured), refund)
                .await
        }
        None => Err(PurchaseError::Database("a refund without an id".into())),
    };
    if let Err(cause) = &sent {
        tracing::warn!(%cause, order_id, "a refund was not sent yet");
    }
    answer["sent"] = sent.is_ok().into();
    ok(answer)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewBody {
    approve: bool,
}

async fn review(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(order_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ReviewBody| {
        Ok(StaffChange::Payment(PaymentChange::Review {
            order_id,
            approve: body.approve,
        }))
    })
    .await
}

/// Asks the gateway now.
async fn check(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
    configured: Configured,
) -> Response {
    let permission = Permission::PaymentsReconcile;
    if let Err(refused) = visible_order(&state, &staff, id, permission).await {
        return refused;
    }
    if let Err(cause) = state
        .database
        .check_payment_order(&gateways(configured), id)
        .await
    {
        return failed(cause);
    }
    visible_order(&state, &staff, id, permission)
        .await
        .map_or_else(|refused| refused, ok)
}

/// Differences are about all universes together.
fn reconciles_everywhere(staff: &Staff) -> bool {
    staff.access.scope(Permission::PaymentsReconcile) == Some(StaffScope::Everywhere)
}

async fn reconciliation(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
) -> Response {
    if !reconciles_everywhere(&staff) {
        return denied();
    }
    match state.database.payment_reconciliation().await {
        Ok(found) => ok(found),
        Err(cause) => failed(cause),
    }
}

async fn resolve_difference(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(difference_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::Payment(PaymentChange::ResolveDifference {
            difference_id,
        }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportBody {
    provider: String,
    name: String,
}

/// Gives every shard the lines of its own orders. Those that nobody knows go to
/// the first, so that they are counted once.
async fn import_on_all_shards(
    state: &AppState,
    lines: Vec<Update>,
    provider: Provider,
    name: &str,
    staff: &Staff,
) -> Result<PaymentReport, PurchaseError> {
    let shards = state.router.shards();
    if state.router.only_shard().is_some() {
        return state
            .database
            .import_payment_report(lines, provider, name, staff.actor.user_id())
            .await;
    }
    for shard in shards {
        // None is left out: its orders would count as unknown.
        state
            .router
            .usable(shard)
            .await
            .map_err(|cause| PurchaseError::Database(cause.to_string()))?;
    }
    let mut parts: Vec<Vec<Update>> = shards.iter().map(|_| Vec::new()).collect();
    for line in lines {
        let mut place = 0;
        for (index, shard) in shards.iter().enumerate() {
            let known = shard
                .database()
                .find_payment_order(provider, line.lookup())
                .await?;
            if known.is_some() {
                place = index;
                break;
            }
        }
        parts[place].push(line);
    }
    let mut sum = PaymentReport {
        lines: 0,
        changed: 0,
        unknown: 0,
    };
    for (index, (shard, part)) in shards.iter().zip(parts).enumerate() {
        if part.is_empty() && index > 0 {
            continue;
        }
        // The record names an account of its own shard.
        let mut person = staff.actor.user_id();
        if let Some(id) = person {
            let here = shard
                .database()
                .has_number(Numbered::Account, i64::from(id))
                .await
                .map_err(|cause| PurchaseError::Database(cause.to_string()))?;
            person = here.then_some(id);
        }
        let report = shard
            .database()
            .import_payment_report(part, provider, name, person)
            .await?;
        sum.lines += report.lines;
        sum.changed += report.changed;
        sum.unknown += report.unknown;
    }
    Ok(sum)
}

/// Fetches a report of the gateway again, for one whose notice was lost. It
/// only tells what the gateway knows, so repeating it changes nothing.
async fn import_report(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    configured: Configured,
    Json(body): Json<ReportBody>,
) -> Response {
    if !reconciles_everywhere(&staff) {
        return denied();
    }
    let Ok(provider) = body.provider.parse::<Provider>() else {
        return staff_error(StaffError::Invalid("provider"));
    };
    let gateways = gateways(configured);
    let Ok(gateway) = gateways.get(provider) else {
        return staff_error(StaffError::Conflict("provider_unavailable"));
    };
    let lines = match gateway.report(&body.name).await {
        Ok(lines) => lines,
        Err(cause) => return failed(cause.into()),
    };
    match import_on_all_shards(&state, lines, provider, &body.name, &staff).await {
        Ok(report) => ok(json!({
            "lines": report.lines, "changed": report.changed, "unknown": report.unknown,
        })),
        Err(cause) => failed(cause),
    }
}

async fn configuration(State(state): State<AppState>, configured: Configured) -> Response {
    let found = match state.database.payment_configuration().await {
        Ok(found) => found,
        Err(cause) => return failed(cause),
    };
    let settings = &found.settings;
    ok(json!({
        "gateways": payment_gateway_states(&gateways(configured)),
        "missingForLive": settings.missing_for_live(),
        "settings": {
            "financialRetentionMonths": settings.financial_retention_months,
            "sellerName": settings.seller_name,
            "sellerAddress": settings.seller_address,
            "sellerContact": settings.seller_contact,
            "sellerTaxId": settings.seller_tax_id,
            "allowedCountries": settings.allowed_countries,
            "minimumAge": settings.minimum_age,
            "termsVersion": settings.terms_version,
        },
        "packs": found.packs.iter().map(|pack| json!({
            "code": pack.code,
            "darkMatter": pack.dark_matter,
            "active": pack.active,
            "prices": pack.prices.iter().cloned().collect::<BTreeMap<_, _>>(),
        })).collect::<Vec<_>>(),
        "limits": found.limits.iter().map(|limit| json!({
            "currency": limit.currency,
            "dailyMinor": limit.daily_minor,
            "monthlyMinor": limit.monthly_minor,
            "reviewAboveMinor": limit.review_above_minor,
        })).collect::<Vec<_>>(),
        "items": found.items.iter().map(|item| {
            let mut shown = item.as_json();
            shown["active"] = item.active.into();
            shown
        }).collect::<Vec<_>>(),
    }))
}

/// All of them; what is left out is not set.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsBody {
    financial_retention_months: Option<i32>,
    seller_name: Option<String>,
    seller_address: Option<String>,
    seller_contact: Option<String>,
    seller_tax_id: Option<String>,
    allowed_countries: Option<Vec<String>>,
    minimum_age: Option<i32>,
    terms_version: Option<String>,
}

async fn save_settings(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: SettingsBody| {
        Ok(StaffChange::Payment(PaymentChange::Settings(
            PaymentSettings {
                financial_retention_months: body.financial_retention_months,
                seller_name: body.seller_name,
                seller_address: body.seller_address,
                seller_contact: body.seller_contact,
                seller_tax_id: body.seller_tax_id,
                allowed_countries: body.allowed_countries,
                minimum_age: body.minimum_age,
                terms_version: body.terms_version,
            },
        )))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PackBody {
    dark_matter: i32,
    active: bool,
    prices: BTreeMap<String, i64>,
}

async fn save_pack(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: PackBody| {
        Ok(StaffChange::Payment(PaymentChange::Pack(PaymentPack {
            code,
            dark_matter: body.dark_matter,
            active: body.active,
            prices: body.prices.into_iter().collect(),
        })))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LimitBody {
    daily_minor: i64,
    monthly_minor: i64,
    review_above_minor: i64,
}

async fn save_limit(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(currency): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: LimitBody| {
        Ok(StaffChange::Payment(PaymentChange::Limit(PaymentLimit {
            currency,
            daily_minor: body.daily_minor,
            monthly_minor: body.monthly_minor,
            review_above_minor: body.review_above_minor,
        })))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ItemBody {
    price: Option<i32>,
    duration_hours: Option<i32>,
    effects: Option<BTreeMap<String, f64>>,
    active: Option<bool>,
}

async fn save_item(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ItemBody| {
        Ok(StaffChange::Payment(PaymentChange::PremiumItem {
            code,
            price: body.price,
            duration_hours: body.duration_hours,
            effects: body.effects,
            active: body.active,
        }))
    })
    .await
}
