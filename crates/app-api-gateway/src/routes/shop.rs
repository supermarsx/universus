//! What Dark Matter buys: boosters, officers and resource packs, also as
//! gifts. The player's own entries of the ledger too.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_db::{Database, PremiumPurchaseInput, PremiumShopError};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, service_unavailable, success, Rejection};

const UNAVAILABLE: &str = "The shop is unavailable";
/// Staff only (ACT-023).
pub(super) const OWN_PRICE: &str =
    "You or somebody of your household set this price, so you cannot use it";
const PAGE: i64 = 50;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/shop", ActorPolicy::Player),
    rule!("GET", "/api/shop/dark-matter", ActorPolicy::Player),
    rule!("POST", "/api/shop/quote", ActorPolicy::Player),
    rule!("POST", "/api/shop/custom-purchases", ActorPolicy::Player),
    rule!("POST", "/api/shop/purchases", ActorPolicy::Player),
    rule!("GET", "/api/shop/gifts", ActorPolicy::Player),
    rule!("POST", "/api/shop/gifts/:id", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/shop", get(shop_handler))
        .route("/api/shop/dark-matter", get(ledger_handler))
        .route("/api/shop/quote", post(custom_quote))
        .route("/api/shop/custom-purchases", post(custom_purchase))
        .route("/api/shop/purchases", post(purchase_handler))
        .route("/api/shop/gifts", get(gifts_handler))
        .route("/api/shop/gifts/:id", post(answer_gift_handler))
        .route_layer(axum::middleware::from_fn(purchase_session))
}

type Handled = Result<Response, Rejection>;

fn connected(database: Option<Database>) -> Result<Database, Rejection> {
    database.ok_or_else(|| service_unavailable(UNAVAILABLE).into())
}

pub(super) fn player(user: &platform_auth::AuthUser) -> Result<i32, Rejection> {
    user.user_id
        .parse()
        .map_err(|_| bad_request("The account id is not valid").into())
}

pub(super) async fn purchase_session(
    request: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next<axum::body::Body>,
) -> Response {
    let sid = request
        .extensions()
        .get::<platform_auth::Claims>()
        .and_then(|claims| claims.sid.clone());
    platform_db::with_purchase_session(sid, next.run(request)).await
}

pub(super) fn purchase_factor_required() -> Rejection {
    refusal(
        StatusCode::FORBIDDEN,
        platform_db::PURCHASE_2FA_REQUIRED,
        "Enable two-factor authentication and sign in with it to buy or activate paid products.",
    )
    .into()
}

pub(super) fn email_unverified() -> Rejection {
    refusal(
        StatusCode::FORBIDDEN,
        "email_unverified",
        "Confirm your email address first",
    )
    .into()
}

pub(super) fn failed(error: PremiumShopError) -> Rejection {
    let message = error.to_string();
    match error {
        PremiumShopError::UniverseMerging(merge) => {
            super::universe::merging_refusal(&merge, &message)
        }
        PremiumShopError::UniverseNotOnline(access) => super::universe::not_playable(*access),
        PremiumShopError::Invalid(what) => bad_request(&format!("Invalid {what}")),
        PremiumShopError::NotFound(what) => not_found(&format!("Unknown {what}")),
        PremiumShopError::Conflict(platform_db::PURCHASE_2FA_REQUIRED) => {
            return purchase_factor_required()
        }
        PremiumShopError::EmailUnverified => return email_unverified(),
        PremiumShopError::InsufficientFunds { balance, price } => (
            StatusCode::CONFLICT,
            Json(json!({
                "success": false,
                "code": "insufficient_funds",
                "error": "Not enough Dark Matter",
                "price": price,
                "balance": balance,
            })),
        )
            .into_response(),
        PremiumShopError::Conflict("shop_codes_locked") => refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "shop_codes_locked",
            "Shop codes temporarily locked after repeated attempts",
        ),
        PremiumShopError::Conflict("too_many_attempts") => refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_attempts",
            "Too many codes were tried; wait an hour",
        ),
        PremiumShopError::Conflict(code) => refusal(
            StatusCode::CONFLICT,
            code,
            match code {
                "price_changed" => "The price has changed",
                "once_per_day" => "This pack can be bought once in 24 hours",
                "no_effect" => "Something stronger is already active for that time",
                "too_long" => "It is already active for the longest time possible",
                "not_as_a_gift" => "This cannot be a gift",
                "too_many_gifts" => "Too many gifts are waiting for an answer",
                "already_owned" => "You own this already",
                "cosmetic_sold_out" => "This avatar is sold out",
                "matrix_level_too_low" => "Your Matrix level is too low for this",
                "level_not_reached" => "This level is not reached yet",
                "own_price" => OWN_PRICE,
                other if other.starts_with("code_") => code_message(other),
                "discount_needs_a_purchase" => "Enter this code when you buy something",
                "gift_closed" => "This gift was already answered or has expired",
                _ => "This is not possible now",
            },
        ),
        PremiumShopError::Database(error) => {
            tracing::error!(%error, "a request of the shop failed");
            service_unavailable(UNAVAILABLE)
        }
    }
    .into()
}

/// Why a promotion code was refused, for purchases in Dark Matter and money.
pub(super) fn code_message(code: &str) -> &'static str {
    match code {
        "code_expired" => "This code has expired",
        "code_used_up" => "This code has been used up",
        "code_already_used" => "You have used this code already",
        "code_not_applicable" => "This code is not for this purchase",
        _ => "This code is not valid",
    }
}

async fn shop_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let database = connected(database)?;
    let id = player(&user)?;
    let policy = database.shop_code_policy(id).await.map_err(failed)?;
    let view = database.premium_shop(id).await.map_err(failed)?;
    Ok(success(json!({
        "codePolicy":policy,
        "balance": view.balance,
        "paidBoosts": view.paid_boosts,
        "flexShop": view.flex_shop,
        "travel": view.travel.map(|(speed, milli)| json!({
            "universeSpeed": speed, "fleetSpeedMilli": milli
        })),
        "requiresTwoFactor": view.requires_two_factor,
        "needsTwoFactor": view.needs_two_factor,
        "items": view.items.iter().map(|item| {
            let mut shown = item.as_json();
            if let Some(sale) = view.sales.iter().find(|sale| sale.code == item.code) {
                shown["regularPrice"] = sale.regular_price.into();
                shown["saleEndsAt"] = sale.ends_at_unix.into();
                shown["stockLeft"] = json!(sale.stock_left);
            }
            shown
        }).collect::<Vec<_>>(),
        "effects": view.effects.iter().map(|effect| json!({
            "item": effect.item_code,
            "group": effect.group,
            "effects": effect.effects,
            "startsAt": effect.starts_at_unix,
            "endsAt": effect.ends_at_unix,
        })).collect::<Vec<_>>(),
        "resourcePacks": view.resource_packs.iter().map(|(code, next)| json!({
            "item": code,
            "availableAt": next,
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub(super) struct Page {
    /// The lowest id of the page before.
    pub before: Option<i64>,
}

async fn ledger_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Query(page): Query<Page>,
) -> Handled {
    let entries = connected(database)?
        .dark_matter_entries(player(&user)?, page.before, PAGE)
        .await
        .map_err(failed)?;
    Ok(success(
        entries
            .iter()
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "amount": entry.amount,
                    "balanceAfter": entry.balance_after,
                    "kind": entry.kind,
                    "origin": entry.origin,
                    "createdAt": entry.created_at_unix,
                })
            })
            .collect::<Vec<_>>(),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PurchaseRequest {
    command_id: String,
    item: String,
    price: i32,
    planet_id: Option<i32>,
    gift_to: Option<String>,
    promo_code: Option<String>,
}

async fn purchase_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<PurchaseRequest>, JsonRejection>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid purchase"))?;
    let answer = connected(database)?
        .buy_premium_item_with_code(
            player(&user)?,
            &PremiumPurchaseInput {
                command_id: input.command_id,
                item_code: input.item,
                price: input.price,
                planet_id: input.planet_id,
                gift_to: input.gift_to,
            },
            input.promo_code.as_deref(),
        )
        .await
        .map_err(failed)?;
    Ok(success(answer))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CustomRequest {
    item: String,
    days: Option<i32>,
    planet_id: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CustomPurchase {
    item: String,
    days: Option<i32>,
    planet_id: Option<i32>,
    command_id: String,
    quote_id: String,
    price: i32,
}

async fn custom_quote(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<CustomRequest>, JsonRejection>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid purchase"))?;
    let order = platform_db::CustomOrder {
        item: &input.item,
        days: input.days,
        planet_id: input.planet_id,
    };
    Ok(success(
        connected(database)?
            .custom_premium_order(player(&user)?, &order, None)
            .await
            .map_err(failed)?,
    ))
}

async fn custom_purchase(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<CustomPurchase>, JsonRejection>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid purchase"))?;
    let order = platform_db::CustomOrder {
        item: &input.item,
        days: input.days,
        planet_id: input.planet_id,
    };
    let confirmation = platform_db::CustomConfirmation {
        command_id: &input.command_id,
        quote_id: &input.quote_id,
        price: input.price,
    };
    Ok(success(
        connected(database)?
            .custom_premium_order(player(&user)?, &order, Some(&confirmation))
            .await
            .map_err(failed)?,
    ))
}

async fn gifts_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let gifts = connected(database)?
        .premium_gifts(player(&user)?)
        .await
        .map_err(failed)?;
    let gifts: Vec<Value> = gifts
        .iter()
        .map(|gift| {
            json!({
                "id": gift.id,
                "from": gift.sender,
                "to": gift.recipient,
                "isOwn": gift.is_own,
                "item": gift.item,
                "state": gift.state,
                "createdAt": gift.created_at_unix,
                "expiresAt": gift.expires_at_unix,
            })
        })
        .collect();
    Ok(success(gifts))
}

#[derive(Deserialize)]
struct GiftAnswer {
    accept: bool,
}

async fn answer_gift_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(gift): Path<i64>,
    body: Result<Json<GiftAnswer>, JsonRejection>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid answer"))?;
    let answer = connected(database)?
        .answer_premium_gift(player(&user)?, gift, input.accept)
        .await
        .map_err(failed)?;
    Ok(success(answer))
}
