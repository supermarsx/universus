//! Promotion codes, sales, cosmetics and the Matrix (ACT-018, COS-004 to
//! COS-011).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    Cosmetic, MatrixLevel, MatrixSource, PromotionChange, PromotionCodeInput, PromotionGives,
    SaleInput, SaleTarget, StaffChange, StaffError,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{run, Nothing};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const CONFIGURE: AdminPolicy = AdminPolicy::destructive(Permission::ShopConfig);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/promotions",
        AdminPolicy::requires(Permission::ShopAnalytics),
    ),
    RoutePolicy::new("PUT", "/api/admin/promotions/codes/:code", CONFIGURE),
    RoutePolicy::new("POST", "/api/admin/promotions/sales", CONFIGURE),
    RoutePolicy::new("PUT", "/api/admin/promotions/sales/:id", CONFIGURE),
    RoutePolicy::new("PUT", "/api/admin/promotions/cosmetics/:code", CONFIGURE),
    RoutePolicy::new("PUT", "/api/admin/promotions/matrix", CONFIGURE),
    RoutePolicy::new("PUT", "/api/admin/promotions/attempts", CONFIGURE),
    RoutePolicy::new(
        "GET",
        "/api/admin/shop/purchases",
        AdminPolicy::private_read(Permission::PaymentsRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/shop/purchases/:id/refund",
        AdminPolicy::destructive(Permission::PaymentsRefund),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/promotions", get(configuration))
        .route("/api/admin/promotions/codes/:code", put(save_code))
        .route("/api/admin/promotions/sales", post(create_sale))
        .route("/api/admin/promotions/sales/:id", put(save_sale))
        .route("/api/admin/promotions/cosmetics/:code", put(save_cosmetic))
        .route("/api/admin/promotions/matrix", put(save_matrix))
        .route("/api/admin/promotions/attempts", put(save_attempts))
        .route("/api/admin/shop/purchases", get(purchases))
        .route("/api/admin/shop/purchases/:id/refund", post(refund))
}

async fn configuration(State(state): State<AppState>) -> Response {
    match state.database.promotion_configuration().await {
        Ok(found) => ok(found),
        Err(refused) => staff_error(refused),
    }
}

/// The same names as in the answer of `configuration`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodeBody {
    kind: String,
    area: Option<String>,
    percent: Option<i32>,
    amount: Option<i32>,
    currency: Option<String>,
    items: Option<Vec<String>>,
    reward: Option<String>,
    #[serde(default)]
    allow_free: bool,
    #[serde(default)]
    description: String,
    #[serde(default)]
    is_public: bool,
    starts_at: i64,
    ends_at: i64,
    max_uses: Option<i32>,
    #[serde(default = "once")]
    max_uses_per_player: i32,
    active: bool,
}

const fn once() -> i32 {
    1
}

impl CodeBody {
    fn into_change(self, code: String) -> Result<StaffChange, StaffError> {
        // Whatever does not belong to the kind is a mistake, not ignored.
        let extra = |is_extra: bool, name: &'static str| {
            if is_extra {
                Err(StaffError::Invalid(name))
            } else {
                Ok(())
            }
        };
        let is_discount = matches!(self.kind.as_str(), "percent" | "fixed");
        extra(self.kind != "percent" && self.percent.is_some(), "percent")?;
        extra(
            !matches!(self.kind.as_str(), "fixed" | "dark_matter") && self.amount.is_some(),
            "amount",
        )?;
        extra(self.kind != "fixed" && self.currency.is_some(), "currency")?;
        extra(
            !matches!(self.kind.as_str(), "cosmetic" | "booster") && self.reward.is_some(),
            "reward",
        )?;
        let is_for_payments = match (is_discount, self.area.as_deref()) {
            (true, Some("payment")) => true,
            (true, Some("shop")) | (false, None) => false,
            _ => return Err(StaffError::Invalid("area")),
        };
        let gives = match self.kind.as_str() {
            "percent" => {
                PromotionGives::Percent(self.percent.ok_or(StaffError::Invalid("percent"))?)
            }
            "fixed" => PromotionGives::Fixed {
                amount: self.amount.ok_or(StaffError::Invalid("amount"))?,
                currency: self.currency,
            },
            "cosmetic" => {
                PromotionGives::Cosmetic(self.reward.ok_or(StaffError::Invalid("reward"))?)
            }
            "booster" => PromotionGives::Booster(self.reward.ok_or(StaffError::Invalid("reward"))?),
            "dark_matter" => {
                PromotionGives::DarkMatter(self.amount.ok_or(StaffError::Invalid("amount"))?)
            }
            _ => return Err(StaffError::Invalid("kind")),
        };
        Ok(StaffChange::Promotion(PromotionChange::Code(
            PromotionCodeInput {
                code,
                gives,
                is_for_payments,
                items: self.items,
                allow_free: self.allow_free,
                description: self.description,
                is_public: self.is_public,
                starts_at_unix: self.starts_at,
                ends_at_unix: self.ends_at,
                max_uses: self.max_uses,
                max_uses_per_player: self.max_uses_per_player,
                active: self.active,
            },
        )))
    }
}

pub(crate) async fn save_code(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    // The audit names the code as it is stored.
    let code = code.trim().to_ascii_uppercase();
    run(&state.database, &staff.actor, body, |body: CodeBody| {
        body.into_change(code)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaleBody {
    /// item, cosmetic or pack.
    #[serde(rename = "type")]
    target: String,
    code: String,
    currency: Option<String>,
    price: i64,
    starts_at: i64,
    ends_at: i64,
    stock: Option<i32>,
    active: bool,
}

impl SaleBody {
    fn into_change(self, id: Option<i64>) -> Result<StaffChange, StaffError> {
        Ok(StaffChange::Promotion(PromotionChange::Sale {
            id,
            sale: SaleInput {
                target: SaleTarget::parse(&self.target).ok_or(StaffError::Invalid("type"))?,
                code: self.code,
                currency: self.currency,
                price: self.price,
                starts_at_unix: self.starts_at,
                ends_at_unix: self.ends_at,
                stock: self.stock,
                active: self.active,
            },
        }))
    }
}

pub(crate) async fn create_sale(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: SaleBody| {
        body.into_change(None)
    })
    .await
}

pub(crate) async fn save_sale(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: SaleBody| {
        body.into_change(Some(id))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CosmeticBody {
    kind: String,
    rarity: String,
    name: String,
    #[serde(default)]
    description: String,
    style: String,
    target: Option<String>,
    price: Option<i32>,
    matrix_level: Option<i32>,
    stock_limit: Option<i32>,
    active: bool,
}

async fn save_cosmetic(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: CosmeticBody| {
        Ok(StaffChange::Promotion(PromotionChange::Cosmetic(
            Cosmetic {
                code,
                kind: body.kind,
                rarity: body.rarity,
                name: body.name,
                description: body.description,
                style: body.style,
                target: body.target,
                price: body.price,
                matrix_level: body.matrix_level,
                stock_limit: body.stock_limit,
                stock_used: 0,
                active: body.active,
            },
        )))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceBody {
    source: String,
    points: i32,
    per: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelBody {
    level: i32,
    points: i64,
    cosmetic: Option<String>,
    booster: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatrixBody {
    sources: Vec<SourceBody>,
    levels: Vec<LevelBody>,
}

async fn save_matrix(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: MatrixBody| {
        Ok(StaffChange::Promotion(PromotionChange::Matrix {
            sources: body
                .sources
                .into_iter()
                .map(|source| MatrixSource {
                    source: source.source,
                    points: source.points,
                    per: source.per,
                })
                .collect(),
            levels: body
                .levels
                .into_iter()
                .map(|level| MatrixLevel {
                    level: level.level,
                    points: level.points,
                    cosmetic: level.cosmetic,
                    booster: level.booster,
                })
                .collect(),
        }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AttemptsBody {
    attempts_per_hour: i32,
    lock_threshold: Option<i32>,
    lock_hours: Option<i32>,
    max_lock_hours: Option<i32>,
    new_account_days: Option<i32>,
}

async fn save_attempts(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: AttemptsBody| {
        Ok(StaffChange::Promotion(PromotionChange::AttemptLimit {
            per_hour: body.attempts_per_hour,
            lock_threshold: body.lock_threshold,
            lock_hours: body.lock_hours,
            max_lock_hours: body.max_lock_hours,
            new_account_days: body.new_account_days,
        }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PurchasesQuery {
    user_id: i32,
    before: Option<i64>,
}

async fn purchases(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<PurchasesQuery>,
) -> Response {
    let universe_id = match state.database.player_universe(query.user_id).await {
        Ok(universe_id) => universe_id,
        Err(refused) => return staff_error(refused),
    };
    if !staff
        .access
        .allows_in(Permission::PaymentsRead, universe_id)
    {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    }
    match state
        .database
        .shop_purchases_of(query.user_id, query.before)
        .await
    {
        Ok(found) => ok(json!({ "purchases": found.iter().map(|bought| json!({
            "id": bought.id,
            "item": bought.item,
            "category": bought.category,
            "paid": bought.paid,
            "regularPrice": bought.regular_price,
            "promoCode": bought.promo_code,
            "isGift": bought.is_gift,
            "createdAt": bought.created_at_unix,
            "refundedAt": bought.refunded_at_unix,
            "refundable": bought.refundable,
        })).collect::<Vec<_>>() })),
        Err(refused) => staff_error(refused),
    }
}

async fn refund(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(purchase_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::Promotion(PromotionChange::RefundCosmetic {
            purchase_id,
        }))
    })
    .await
}
