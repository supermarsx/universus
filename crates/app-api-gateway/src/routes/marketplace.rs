//! The marketplace. Rules and rows are in `platform_db`; both sides of a trade
//! are fleets, and `/api/fleet` shows them too.
//!
//! `quote` answers what a listing or an acceptance would cost and when the
//! fleets would arrive, and changes nothing (MKT-009).

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use platform_db::{
    CargoShips, Database, MarketAcceptInput, MarketDeliveryRow, MarketDirection, MarketError,
    MarketFilter, MarketListingInput, MarketListingRow, MarketMatchReview, MarketSort,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth_guard::AuthUser;
use crate::authorization::{numeric_subject, rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success, Rejection};

const UNAVAILABLE: &str = "The marketplace is unavailable";
const DEFAULT_PAGE_SIZE: i64 = 20;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/marketplace/classes", ActorPolicy::Player),
    rule!("POST", "/api/marketplace/classes", ActorPolicy::Player),
    rule!("GET", "/api/marketplace/auction", ActorPolicy::Player),
    rule!("POST", "/api/marketplace/auction", ActorPolicy::Player),
    rule!("GET", "/api/marketplace/listings", ActorPolicy::Player),
    rule!("POST", "/api/marketplace/listings", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/marketplace/listings/auto-match",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/marketplace/listings/auto-match/quote",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/marketplace/listings/quote",
        ActorPolicy::Player
    ),
    rule!(
        "DELETE",
        "/api/marketplace/listings/:id",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/marketplace/listings/:id", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/marketplace/listings/:id/accept",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/marketplace/listings/:id/quote",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/marketplace/my-history", ActorPolicy::Player),
    rule!("GET", "/api/marketplace/my-listings", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/marketplace/classes", get(classes).post(choose_class))
        .route("/api/marketplace/auction", get(auction).post(bid))
        .route("/api/marketplace/listings", get(listings_handler))
        .route("/api/marketplace/listings", post(create_handler))
        .route(
            "/api/marketplace/listings/auto-match",
            post(auto_match_handler),
        )
        .route(
            "/api/marketplace/listings/auto-match/quote",
            post(auto_quote_handler),
        )
        .route(
            "/api/marketplace/listings/quote",
            post(quote_listing_handler),
        )
        .route("/api/marketplace/listings/:id", get(listing_handler))
        .route("/api/marketplace/listings/:id", delete(cancel_handler))
        .route("/api/marketplace/listings/:id/accept", post(accept_handler))
        .route(
            "/api/marketplace/listings/:id/quote",
            post(quote_acceptance_handler),
        )
        .route("/api/marketplace/my-listings", get(my_listings_handler))
        .route("/api/marketplace/my-history", get(my_history_handler))
}

type Handled = Result<Response, Rejection>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClassChoice {
    choice: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Offer {
    planet_id: i32,
    close: i64,
    bid: i64,
}

async fn classes(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (id, db) = caller(&user, db)?;
    Ok(success(db.specializations(id).await.map_err(refuse)?))
}

async fn choose_class(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<ClassChoice>,
) -> Handled {
    let (id, db) = caller(&user, db)?;
    db.specialize(id, &body(payload)?.choice)
        .await
        .map_err(refuse)?;
    Ok(success(json!({"ok":true})))
}

async fn auction(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (id, db) = caller(&user, db)?;
    Ok(success(db.auction(id).await.map_err(refuse)?))
}

async fn bid(AuthUser(user): AuthUser, Extension(db): Db, payload: Body<Offer>) -> Handled {
    let (id, db) = caller(&user, db)?;
    let offer = body(payload)?;
    db.auction_bid(id, offer.planet_id, offer.close, offer.bid)
        .await
        .map_err(refuse)?;
    Ok(success(json!({"ok":true})))
}

type Db = Extension<Option<Database>>;
type Body<T> = Result<Json<T>, JsonRejection>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListingsQuery {
    offered: Option<String>,
    wanted: Option<String>,
    min: Option<i64>,
    max: Option<i64>,
    min_wanted: Option<i64>,
    max_wanted: Option<i64>,
    min_price: Option<i64>,
    max_price: Option<i64>,
    galaxy: Option<i32>,
    system: Option<i32>,
    seller: Option<String>,
    #[serde(default)]
    hide_own: bool,
    expires_within: Option<i32>,
    #[serde(default)]
    sort: MarketSort,
    #[serde(default)]
    direction: MarketDirection,
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Deserialize)]
struct HistoryQuery {
    before: Option<i64>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
struct Amount {
    resource: String,
    amount: i64,
}

/// Ships of any other type are refused, not ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ships {
    #[serde(default)]
    small_cargo: i64,
    #[serde(default)]
    large_cargo: i64,
}

impl From<Ships> for CargoShips {
    fn from(ships: Ships) -> Self {
        Self {
            small_cargo: ships.small_cargo,
            large_cargo: ships.large_cargo,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListingRequest {
    /// Not needed for a quote.
    #[serde(default)]
    command_id: String,
    planet_id: i32,
    offered: Amount,
    wanted: Amount,
    ships: Ships,
}

impl From<ListingRequest> for MarketListingInput {
    fn from(request: ListingRequest) -> Self {
        Self {
            command_id: request.command_id,
            planet_id: request.planet_id,
            offered_resource: request.offered.resource,
            offered_amount: request.offered.amount,
            wanted_resource: request.wanted.resource,
            wanted_amount: request.wanted.amount,
            ships: request.ships.into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcceptRequest {
    /// Not needed for a quote.
    #[serde(default)]
    command_id: String,
    planet_id: i32,
    ships: Ships,
}

impl AcceptRequest {
    fn for_listing(self, listing_id: i64) -> MarketAcceptInput {
        MarketAcceptInput {
            command_id: self.command_id,
            listing_id,
            planet_id: self.planet_id,
            ships: self.ships.into(),
        }
    }
}

fn caller(
    user: &platform_auth::AuthUser,
    database: Option<Database>,
) -> Result<(i32, Database), Rejection> {
    let database = database.ok_or_else(|| Rejection::from(service_unavailable(UNAVAILABLE)))?;
    let user_id = i32::try_from(numeric_subject(&user.user_id))
        .map_err(|_| Rejection::from(bad_request("Invalid user id")))?;
    Ok((user_id, database))
}

fn body<T>(payload: Body<T>) -> Result<T, Rejection> {
    payload
        .map(|Json(value)| value)
        .map_err(|_| bad_request("Invalid request body").into())
}

fn listing_id(value: &str) -> Result<i64, Rejection> {
    value
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| bad_request("Invalid listing id").into())
}

fn refuse(error: MarketError) -> Rejection {
    let message = error.to_string();
    let refusal = |status: StatusCode| (status, Json(crate::refusals::body(&message)));
    match error {
        MarketError::NotFound(_) => not_found(&message),
        MarketError::AccountTooNew(_) => crate::response::refused(StatusCode::FORBIDDEN, &message),
        MarketError::EmailUnverified => {
            crate::auth_guard::refusal(StatusCode::FORBIDDEN, "email_unverified", &message)
        }
        MarketError::UniverseMerging(merge) => super::universe::merging_refusal(&merge, &message),
        MarketError::UniverseNotOnline(access) => super::universe::not_playable(*access),
        MarketError::Forbidden(_) => refusal(StatusCode::FORBIDDEN).into_response(),
        MarketError::Invalid(_) => bad_request(&message),
        MarketError::Conflict(_)
        | MarketError::Gone
        | MarketError::InsufficientShips
        | MarketError::InsufficientResources
        | MarketError::FleetSlotsExhausted => conflict(&message),
        MarketError::RateLimited {
            retry_after_seconds,
        } => (
            [(header::RETRY_AFTER, retry_after_seconds.to_string())],
            refusal(StatusCode::TOO_MANY_REQUESTS),
        )
            .into_response(),
        MarketError::Retryable(_) => {
            tracing::warn!(%message, "marketplace action rolled back");
            service_unavailable("Someone else changed this at the same moment. Try again")
        }
        MarketError::Database(_) => {
            tracing::error!(%message, "marketplace database error");
            service_unavailable(UNAVAILABLE)
        }
    }
    .into()
}

/// A listing as `viewer` may see it. Who bought, and the fleets, are for both
/// sides; fee, fuel and ships for the seller, whose they are.
fn listing_json(row: &MarketListingRow, viewer: i32) -> Value {
    let is_seller = row.seller_id == viewer;
    let is_buyer = row.buyer_id == Some(viewer);
    let mut listing = json!({
        "id": row.id,
        "status": row.status,
        "seller": { "userId": row.seller_id, "username": row.seller_name },
        "place": row.planet_place.map(|(galaxy, system, position)| json!({
            "galaxy": galaxy, "system": system, "position": position
        })),
        "offered": { "resource": row.offered_resource, "amount": row.offered_amount },
        "wanted": { "resource": row.wanted_resource, "amount": row.wanted_amount },
        // 1000 is the reference ratio.
        "priceMilli": row.price_milli,
        "createdAt": row.created_at_unix,
        "expiresAt": row.expires_at_unix
    });
    if is_seller {
        listing["planetId"] = json!(row.planet_id);
        listing["fee"] = json!(row.fee_amount);
        listing["fuelReserved"] = json!(row.fuel_reserved);
        listing["ships"] = json!({
            "small_cargo": row.ships.small_cargo,
            "large_cargo": row.ships.large_cargo
        });
    }
    if is_seller || is_buyer {
        listing["endReason"] = json!(row.end_reason);
        listing["endedAt"] = json!(row.ended_at_unix);
        listing["acceptedAt"] = json!(row.accepted_at_unix);
        listing["buyer"] = json!(row
            .buyer_id
            .map(|id| json!({ "userId": id, "username": row.buyer_name })));
        listing["goodsDelivery"] = json!(row
            .goods
            .as_ref()
            .map(|delivery| delivery_json(delivery, is_seller)));
        listing["paymentDelivery"] = json!(row
            .payment
            .as_ref()
            .map(|delivery| delivery_json(delivery, is_buyer)));
    }
    listing
}

fn delivery_json(delivery: &MarketDeliveryRow, is_own: bool) -> Value {
    let mut fleet = json!({
        "arrivesAt": delivery.arrives_at_unix,
        // null on the way, false if the goods went back to their owner.
        "delivered": delivery.delivered
    });
    if is_own {
        fleet["fleetId"] = json!(delivery.fleet_id);
        fleet["returnsAt"] = json!(delivery.returns_at_unix);
        fleet["fuel"] = json!(delivery.fuel_consumed);
    }
    fleet
}

/// Nothing of a quote exists, so it has no ids.
fn quote_json(row: &MarketListingRow, viewer: i32) -> Value {
    let mut quote = listing_json(row, viewer);
    let drop_key = |value: &mut Value, key: &str| {
        if let Some(fields) = value.as_object_mut() {
            fields.remove(key);
        }
    };
    if row.accepted_at_unix.is_none() {
        drop_key(&mut quote, "id");
    }
    for delivery in ["goodsDelivery", "paymentDelivery"] {
        if let Some(delivery) = quote.get_mut(delivery) {
            drop_key(delivery, "fleetId");
        }
    }
    quote
}

fn listings_json(rows: &[MarketListingRow], viewer: i32) -> Vec<Value> {
    rows.iter().map(|row| listing_json(row, viewer)).collect()
}

async fn listings_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    query: Result<Query<ListingsQuery>, QueryRejection>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let Query(query) = query.map_err(|_| Rejection::from(bad_request("Invalid market query")))?;
    if [query.galaxy, query.system, query.expires_within]
        .into_iter()
        .flatten()
        .any(|value| value <= 0)
        || query.seller.as_deref().is_some_and(|s| s.contains('\0'))
    {
        return Err(bad_request("Invalid market filter").into());
    }
    for (min, max) in [
        (query.min, query.max),
        (query.min_wanted, query.max_wanted),
        (query.min_price, query.max_price),
    ] {
        if min.is_some_and(|v| v < 0)
            || max.is_some_and(|v| v < 0)
            || matches!((min,max), (Some(low),Some(high)) if low > high)
        {
            return Err(bad_request("Invalid market range").into());
        }
    }
    let filter = MarketFilter {
        offered_resource: query.offered,
        wanted_resource: query.wanted,
        min_amount: query.min,
        max_amount: query.max,
        min_wanted: query.min_wanted,
        max_wanted: query.max_wanted,
        min_price: query.min_price,
        max_price: query.max_price,
        galaxy: query.galaxy,
        system: query.system,
        seller: query.seller,
        hide_own: query.hide_own,
        expires_within: query.expires_within,
        sort: query.sort,
        direction: query.direction,
        page: query.page.unwrap_or(1),
        page_size: query.page_size.unwrap_or(DEFAULT_PAGE_SIZE),
    };
    let (rows, total) = database
        .market_listings(user_id, &filter)
        .await
        .map_err(refuse)?;
    Ok(success(json!({
        "listings": listings_json(&rows, user_id),
        "total": total
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewedMatch {
    #[serde(flatten)]
    listing: ListingRequest,
    expected_listing_id: i64,
    max_fee: i64,
    max_fuel: i64,
}

async fn auto_match_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<ReviewedMatch>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let review = MarketMatchReview {
        expected_listing_id: input.expected_listing_id,
        max_fee: input.max_fee,
        max_fuel: input.max_fuel,
    };
    auto_match_response(user_id, database, input.listing, Some(review)).await
}

async fn auto_quote_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<ListingRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    auto_match_response(user_id, database, body(payload)?, None).await
}

async fn auto_match_response(
    user_id: i32,
    database: Database,
    request: ListingRequest,
    review: Option<MarketMatchReview>,
) -> Handled {
    let row = database
        .auto_match_market(user_id, &request.into(), review)
        .await
        .map_err(refuse)?;
    let (fee, fuel) = row.match_costs(user_id);
    let matched = row.buyer_id == Some(user_id);
    let listing = if review.is_some() {
        listing_json(&row, user_id)
    } else {
        quote_json(&row, user_id)
    };
    Ok(success(
        json!({"matched":matched,"listing":listing,"expectedListingId":if matched{row.id}else{0},"maxFee":fee,"maxFuel":fuel}),
    ))
}

async fn create_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<ListingRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let listing = database
        .create_market_listing(user_id, &body(payload)?.into())
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({ "listing": listing_json(&listing, user_id) }),
    ))
}

async fn quote_listing_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<ListingRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let quote = database
        .quote_market_listing(user_id, &body(payload)?.into())
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "quote": quote_json(&quote, user_id) })))
}

async fn listing_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let listing = database
        .market_listing(user_id, listing_id(&id)?)
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({ "listing": listing_json(&listing, user_id) }),
    ))
}

async fn accept_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(id): Path<String>,
    payload: Body<AcceptRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?.for_listing(listing_id(&id)?);
    let trade = database
        .accept_market_listing(user_id, &input)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "listing": listing_json(&trade, user_id) })))
}

async fn quote_acceptance_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(id): Path<String>,
    payload: Body<AcceptRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?.for_listing(listing_id(&id)?);
    let quote = database
        .quote_market_acceptance(user_id, &input)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "quote": quote_json(&quote, user_id) })))
}

async fn cancel_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let listing = database
        .cancel_market_listing(user_id, listing_id(&id)?)
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({ "listing": listing_json(&listing, user_id) }),
    ))
}

async fn my_listings_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let rows = database
        .own_market_listings(user_id)
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({ "listings": listings_json(&rows, user_id) }),
    ))
}

async fn my_history_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Query(query): Query<HistoryQuery>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let limit = query.limit.unwrap_or(DEFAULT_PAGE_SIZE);
    let rows = database
        .market_history(user_id, query.before, limit)
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({ "transactions": listings_json(&rows, user_id) }),
    ))
}
