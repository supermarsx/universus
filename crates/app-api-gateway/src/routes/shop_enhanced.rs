//! Cosmetics, promotion codes, sales and the Matrix (COS-001 to COS-012).

use axum::extract::rejection::JsonRejection;
use axum::extract::Query;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_db::{
    CosmeticPurchaseInput, Database, MatrixProgress, RunningSale, MOST_WORN_AT_ONCE,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::shop::{failed, player};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, service_unavailable, success, Rejection};

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/shop-enhanced/cosmetics", ActorPolicy::Player),
    rule!("POST", "/api/shop-enhanced/purchases", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/shop-enhanced/my-cosmetics",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/shop-enhanced/my-cosmetics/wear",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/shop-enhanced/my-cosmetics/take-off",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/shop-enhanced/worn", ActorPolicy::Player),
    rule!("GET", "/api/shop-enhanced/flash-sales", ActorPolicy::Player),
    rule!("GET", "/api/shop-enhanced/promotions", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/shop-enhanced/promotions/validate",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/shop-enhanced/promotions/redeem",
        ActorPolicy::Player
    ),
    rule!(
        "GET",
        "/api/shop-enhanced/matrix/progress",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/shop-enhanced/matrix/visit",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/shop-enhanced/matrix/claim",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/shop-enhanced/cosmetics", get(cosmetics_handler))
        .route("/api/shop-enhanced/purchases", post(purchase_handler))
        .route("/api/shop-enhanced/my-cosmetics", get(my_cosmetics_handler))
        .route("/api/shop-enhanced/my-cosmetics/wear", post(wear_handler))
        .route(
            "/api/shop-enhanced/my-cosmetics/take-off",
            post(take_off_handler),
        )
        .route("/api/shop-enhanced/worn", get(worn_handler))
        .route("/api/shop-enhanced/flash-sales", get(sales_handler))
        .route("/api/shop-enhanced/promotions", get(promotions_handler))
        .route(
            "/api/shop-enhanced/promotions/validate",
            post(validate_handler),
        )
        .route("/api/shop-enhanced/promotions/redeem", post(redeem_handler))
        .route("/api/shop-enhanced/matrix/progress", get(progress_handler))
        .route("/api/shop-enhanced/matrix/visit", post(visit_handler))
        .route("/api/shop-enhanced/matrix/claim", post(claim_handler))
        .route_layer(axum::middleware::from_fn(super::shop::purchase_session))
}

type Handled = Result<Response, Rejection>;
type Body<T> = Result<Json<T>, JsonRejection>;

fn connected(database: Option<Database>) -> Result<Database, Rejection> {
    database.ok_or_else(|| service_unavailable("The shop is unavailable").into())
}

fn sale_json(sale: &RunningSale) -> Value {
    json!({
        "saleId": sale.id,
        "type": sale.target.key(),
        "code": sale.code,
        "currency": sale.currency,
        "price": sale.price,
        "regularPrice": sale.regular_price,
        "endsAt": sale.ends_at_unix,
        "stockLeft": sale.stock_left,
    })
}

async fn cosmetics_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let offers = connected(database)?
        .cosmetic_shop(player(&user)?)
        .await
        .map_err(failed)?;
    let offers: Vec<Value> = offers
        .iter()
        .map(|offer| {
            let mut shown = offer.cosmetic.as_json();
            shown["sale"] = offer.sale.as_ref().map_or(Value::Null, sale_json);
            shown["owned"] = offer.owned.into();
            shown["unlocked"] = offer.unlocked.into();
            shown
        })
        .collect();
    Ok(success(offers))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PurchaseRequest {
    command_id: String,
    cosmetic: String,
    price: i32,
    promo_code: Option<String>,
}

async fn purchase_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Body<PurchaseRequest>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid purchase"))?;
    let answer = connected(database)?
        .buy_cosmetic(
            player(&user)?,
            &CosmeticPurchaseInput {
                command_id: input.command_id,
                code: input.cosmetic,
                price: input.price,
                promo_code: input.promo_code,
            },
        )
        .await
        .map_err(failed)?;
    Ok(success(answer))
}

async fn my_cosmetics_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let owned = connected(database)?
        .owned_cosmetics(player(&user)?)
        .await
        .map_err(failed)?;
    let owned: Vec<Value> = owned
        .iter()
        .map(|owned| {
            let mut shown = owned.cosmetic.as_json();
            shown["source"] = owned.source.as_str().into();
            shown["worn"] = owned.worn.into();
            shown["obtainedAt"] = owned.obtained_at_unix.into();
            shown
        })
        .collect();
    Ok(success(owned))
}

#[derive(Deserialize)]
struct WearRequest {
    cosmetic: String,
}

async fn wear_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Body<WearRequest>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid cosmetic"))?;
    connected(database)?
        .wear_cosmetic(player(&user)?, &input.cosmetic)
        .await
        .map_err(failed)?;
    Ok(success(json!({ "cosmetic": input.cosmetic, "worn": true })))
}

#[derive(Deserialize)]
struct TakeOffRequest {
    kind: String,
}

async fn take_off_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Body<TakeOffRequest>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid kind"))?;
    connected(database)?
        .take_off_cosmetic(player(&user)?, &input.kind)
        .await
        .map_err(failed)?;
    Ok(success(json!({ "kind": input.kind, "worn": false })))
}

#[derive(Deserialize)]
struct WornQuery {
    /// Account numbers with commas between them.
    players: String,
}

/// What other players wear, for profiles, rankings, the map and chat.
async fn worn_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Query(query): Query<WornQuery>,
) -> Handled {
    let players: Vec<i32> = query
        .players
        .split(',')
        .take(MOST_WORN_AT_ONCE + 1)
        .map(|id| id.trim().parse())
        .collect::<Result<_, _>>()
        .map_err(|_| bad_request("Invalid players"))?;
    let worn = connected(database)?
        .worn_cosmetics(player(&user)?, &players)
        .await
        .map_err(failed)?;
    let worn: Vec<Value> = worn
        .iter()
        .map(|worn| {
            json!({
                "playerId": worn.user_id,
                "code": worn.code,
                "kind": worn.kind,
                "rarity": worn.rarity,
                "name": worn.name,
                "style": worn.style,
                "target": worn.target,
            })
        })
        .collect();
    Ok(success(worn))
}

async fn sales_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let database = connected(database)?;
    let sales = database
        .player_sales(player(&user)?)
        .await
        .map_err(failed)?;
    Ok(success(sales.iter().map(sale_json).collect::<Vec<_>>()))
}

async fn promotions_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let database = connected(database)?;
    player(&user)?;
    let promotions = database.public_promotions().await.map_err(failed)?;
    let promotions: Vec<Value> = promotions
        .iter()
        .map(|promotion| {
            json!({
                "promoCode": promotion.code,
                "kind": promotion.kind,
                "area": promotion.area,
                "percent": promotion.percent,
                "amount": promotion.amount,
                "currency": promotion.currency,
                "items": promotion.items,
                "reward": promotion.reward,
                "description": promotion.description,
                "endsAt": promotion.ends_at_unix,
            })
        })
        .collect();
    Ok(success(promotions))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValidateRequest {
    promo_code: String,
}

/// What a code would do. Nothing is used.
async fn validate_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Body<ValidateRequest>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid promotion payload"))?;
    let answer = connected(database)?
        .check_promotion_code(player(&user)?, &input.promo_code)
        .await
        .map_err(failed)?;
    Ok(success(answer))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RedeemRequest {
    command_id: String,
    promo_code: String,
}

async fn redeem_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Body<RedeemRequest>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid promotion payload"))?;
    let answer = connected(database)?
        .redeem_promotion_code(player(&user)?, &input.command_id, &input.promo_code)
        .await
        .map_err(failed)?;
    Ok(success(answer))
}

fn progress_json(progress: &MatrixProgress) -> Value {
    json!({
        "points": progress.points,
        "level": progress.level,
        "nextLevelAt": progress.next_level_at,
        "visitedToday": progress.visited_today,
        "levels": progress.levels.iter().map(|level| json!({
            "level": level.level,
            "points": level.points,
            "reward": match (&level.cosmetic, &level.booster) {
                (Some(code), _) => json!({ "type": "cosmetic", "code": code }),
                (None, Some(code)) => json!({ "type": "booster", "code": code }),
                (None, None) => Value::Null,
            },
            "reached": level.points <= progress.points,
            "claimed": progress.claimed.contains(&level.level),
        })).collect::<Vec<_>>(),
        "sources": progress.sources.iter().map(|source| json!({
            "source": source.source,
            "points": source.points,
            "per": source.per,
            "earned": progress.earned.iter()
                .find(|(name, _)| *name == source.source)
                .map_or(0, |(_, points)| *points),
        })).collect::<Vec<_>>(),
    })
}

async fn progress_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let progress = connected(database)?
        .matrix_progress(player(&user)?)
        .await
        .map_err(failed)?;
    Ok(success(progress_json(&progress)))
}

/// Counts today's visit. The page calls it when the player opens the Matrix.
async fn visit_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Handled {
    let progress = connected(database)?
        .visit_matrix(player(&user)?)
        .await
        .map_err(failed)?;
    Ok(success(progress_json(&progress)))
}

#[derive(Deserialize)]
struct ClaimRequest {
    level: i32,
}

async fn claim_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Body<ClaimRequest>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid level"))?;
    let answer = connected(database)?
        .claim_matrix_level(player(&user)?, input.level)
        .await
        .map_err(failed)?;
    Ok(success(answer))
}
