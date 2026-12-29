//! Buying Dark Matter with money. The buyer's return from the gateway's page
//! proves nothing: only a verified webhook or an answer of the gateway does.

use std::sync::{Arc, OnceLock};

use adapter_provider_payments::{
    environment_setting, Gateways, Locale, Mode, Money, Provider, WebhookRequest,
};
use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_db::{
    decimal_amount, receive_payment_webhook, Database, PaymentCheckout, PaymentDelivery,
    PaymentOrderDiscount, PaymentOrderInput, PaymentOrderRow, PurchaseError,
};
use platform_observability::metrics::Counter;
use serde::Deserialize;
use serde_json::{json, Value};

use super::shop::{code_message, email_unverified, player, Page, OWN_PRICE};
use crate::accounts::AccountRepository;
use crate::auth_guard::{refusal, AuthUser};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, service_unavailable, success, Rejection};

const UNAVAILABLE: &str = "Purchases are unavailable";
const MAX_WEBHOOK_BYTES: usize = 1024 * 1024;
const PAGE: i64 = 50;

static WEBHOOKS: Counter = Counter::new(
    "universus_payment_webhooks_total",
    "Notices of payment gateways, by result: accepted, refused, failed or off",
    &["provider", "result"],
);

pub(crate) mod funding;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!(
        "POST",
        "/api/payments/orders/:id/gift-code",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/payments/gifts/redeem", ActorPolicy::Player),
    rule!("GET", "/api/payments/offer", ActorPolicy::Player),
    rule!("GET", "/api/payments/orders", ActorPolicy::Player),
    rule!("POST", "/api/payments/orders", ActorPolicy::Player),
    rule!("GET", "/api/payments/orders/:id", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/payments/orders/:id/checkout",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/payments/orders/:id/check",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/payments/orders/:id/cancel",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/funding", ActorPolicy::Player),
    rule!("PUT", "/api/funding/currency", ActorPolicy::Player),
    rule!("POST", "/api/funding/checkout", ActorPolicy::Player),
    rule!("POST", "/api/funding/portal", ActorPolicy::Player),
    // The gateways sign these.
    rule!(
        "POST",
        "/api/webhooks/payments/:provider",
        ActorPolicy::Public
    ),
];

pub fn router() -> Router {
    // From the start, so that the first refused notice is seen as a change.
    for provider in Provider::ALL {
        for result in ["accepted", "refused", "failed"] {
            WEBHOOKS.add(&[provider.as_str(), result], 0);
        }
    }
    Router::new()
        .route("/api/funding", get(funding::offer))
        .route(
            "/api/funding/currency",
            axum::routing::put(funding::currency),
        )
        .route("/api/funding/checkout", post(funding::checkout))
        .route("/api/funding/portal", post(funding::portal))
        .route("/api/payments/offer", get(offer_handler))
        .route("/api/payments/orders", get(orders_handler))
        .route("/api/payments/orders", post(create_order_handler))
        .route("/api/payments/orders/:id", get(order_handler))
        .route("/api/payments/orders/:id/checkout", post(checkout_handler))
        .route("/api/payments/orders/:id/check", post(check_handler))
        .route("/api/payments/orders/:id/cancel", post(cancel_handler))
        .route(
            "/api/payments/orders/:id/gift-code",
            post(issue_code_handler),
        )
        .route("/api/payments/gifts/redeem", post(redeem_handler))
        .route_layer(axum::middleware::from_fn(super::shop::purchase_session))
        .merge(
            Router::new()
                .route("/api/webhooks/payments/:provider", post(webhook_handler))
                .layer(DefaultBodyLimit::max(MAX_WEBHOOK_BYTES)),
        )
}

type Handled = Result<Response, Rejection>;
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

fn site_url() -> Result<String, Rejection> {
    platform_auth::public_site_url().map_err(|error| {
        tracing::error!(%error, "purchases need the address of the site");
        service_unavailable(UNAVAILABLE).into()
    })
}

fn connected(database: Option<Database>) -> Result<Database, Rejection> {
    database.ok_or_else(|| service_unavailable(UNAVAILABLE).into())
}

fn failed(error: PurchaseError) -> Rejection {
    match error {
        PurchaseError::Invalid(what) => bad_request(&format!("Invalid {what}")),
        PurchaseError::NotFound => not_found("Not found"),
        PurchaseError::Refused(platform_db::PURCHASE_2FA_REQUIRED) => {
            return super::shop::purchase_factor_required()
        }
        PurchaseError::EmailUnverified => return email_unverified(),
        PurchaseError::Refused("shop_codes_locked") => refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "shop_codes_locked",
            "Shop codes temporarily locked after repeated attempts",
        ),
        PurchaseError::Refused("too_many_attempts") => refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_attempts",
            "Too many codes were tried; wait an hour",
        ),
        PurchaseError::Refused(code) => refusal(
            StatusCode::CONFLICT,
            code,
            match code {
                "provider_unavailable" | "live_payments_incomplete" => {
                    "This way to pay is not available"
                }
                "gift_recipient_invalid" => "That player cannot receive a gift",
                "gift_code_invalid" => "This gift code cannot be redeemed",
                "gift_code_unavailable" => "This order cannot issue a gift code",
                "terms_not_accepted" => "The terms must be accepted",
                "terms_changed" => "The terms have changed. Review them before ordering.",
                "delivery_not_accepted" => "The immediate delivery must be accepted",
                "too_young" => "You must have the minimum age",
                "country_not_served" => "Purchases are not possible in this country",
                "currency_not_supported" => "This way to pay does not take this currency",
                "daily_limit" => "The limit for one day is reached",
                "monthly_limit" => "The limit for one month is reached",
                "price_changed" => "The price has changed",
                "own_price" => OWN_PRICE,
                other if other.starts_with("code_") => code_message(other),
                "checkout_expired" => "The time to pay is over; place a new order",
                _ => "This is not possible for this order",
            },
        ),
        PurchaseError::Gateway(error) => {
            tracing::warn!(%error, "a payment gateway did not do what was asked");
            refusal(
                StatusCode::SERVICE_UNAVAILABLE,
                "provider_error",
                "The payment provider does not answer; try again",
            )
        }
        PurchaseError::Database(error) => {
            tracing::error!(%error, "a purchase failed");
            service_unavailable(UNAVAILABLE)
        }
    }
    .into()
}

fn price_json(minor: i64, currency: &str) -> Value {
    let text = currency
        .parse()
        .ok()
        .and_then(|currency| Money::new(minor, currency).ok())
        .map(decimal_amount);
    json!({ "currency": currency, "amountMinor": minor, "amount": text })
}

fn order_json(order: &PaymentOrderRow) -> Value {
    json!({
        "id": order.id,
        "reference": order.reference,
        "pack": order.pack,
        "darkMatter": order.dark_matter,
        "price": price_json(order.amount_minor, &order.currency),
        "provider": order.provider,
        "isTest": !order.is_live,
        "status": order.status,
        "review": order.review,
        "credited": order.credited,
        "giftTo": order.gift_to,
        "giftCode": order.gift_code,
        "giftExpiresAt": order.gift_expires_at,
        "giftDirect": order.gift_direct,
        "giftRedeemed": order.gift_redeemed,
        "createdAt": order.created_at_unix,
        "paidAt": order.paid_at_unix,
        "acceptedTerms": order.acceptance.accepted_terms,
        "termsVersion": order.acceptance.terms_version,
        "immediateDelivery": order.acceptance.immediate_delivery,
        "acceptedAt": order.acceptance.accepted_at,
    })
}

fn checkout_json(checkout: &PaymentCheckout) -> Value {
    json!({ "order": order_json(&checkout.order), "redirectUrl": checkout.redirect_url })
}

async fn offer_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    configured: Configured,
) -> Handled {
    let id = player(&user)?;
    let database = connected(database)?;
    let gift_days = database.payment_gift_days(id).await.map_err(failed)?;
    let offer = database
        .payment_offer(&gateways(configured))
        .await
        .map_err(failed)?;
    let (currency, inherited) = funding::suggestion(&database, id).await?;
    Ok(success(json!({
        "preferredCurrency": currency, "currencyInherited":inherited,
        "codePolicy":database.shop_code_policy(id).await.map_err(super::shop::failed)?,
        "supportsGifts": true,
        "giftCodeDays": gift_days,
        "packs": offer.packs.iter().map(|pack| json!({
            "code": pack.code,
            "darkMatter": pack.dark_matter,
            "prices": pack.prices.iter()
                .map(|(currency, minor)| {
                    let mut shown = price_json(*minor, currency);
                    let sale = offer.sales.iter().find(|sale| {
                        sale.code == pack.code && sale.currency.as_ref() == Some(currency)
                    });
                    if let Some(sale) = sale {
                        shown["regular"] = price_json(sale.regular_price, currency);
                        shown["saleEndsAt"] = sale.ends_at_unix.into();
                        shown["stockLeft"] = json!(sale.stock_left);
                    }
                    shown
                })
                .collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "providers": offer.providers.iter().map(|(provider, mode)| json!({
            "provider": provider.as_str(),
            "isTest": *mode == Mode::Test,
        })).collect::<Vec<_>>(),
        "limits": offer.limits.iter().map(|limit| json!({
            "currency": limit.currency,
            "dailyMinor": limit.daily_minor,
            "monthlyMinor": limit.monthly_minor,
        })).collect::<Vec<_>>(),
        "seller": offer.settings.seller(),
        "allowedCountries": offer.settings.allowed_countries,
        "minimumAge": offer.settings.minimum_age,
        "termsVersion": offer.settings.terms_version,
    })))
}

async fn orders_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Query(page): Query<Page>,
) -> Handled {
    let orders = connected(database)?
        .payment_orders_of(player(&user)?, page.before, PAGE)
        .await
        .map_err(failed)?;
    Ok(success(orders.iter().map(order_json).collect::<Vec<_>>()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrderRequest {
    command_id: String,
    pack: String,
    currency: String,
    provider: String,
    country: String,
    accept_terms: bool,
    terms_version: Option<String>,
    accept_immediate_delivery: bool,
    confirm_age: bool,
    locale: Locale,
    promo_code: Option<String>,
    gift_to: Option<String>,
    gift_code: Option<bool>,
    /// The price that the page showed. It is only compared.
    shown_amount_minor: Option<i64>,
}

/// The price is the server's, whatever the body says.
async fn create_order_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Extension(accounts): Extension<AccountRepository>,
    configured: Configured,
    body: Result<Json<OrderRequest>, JsonRejection>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid order"))?;
    let provider = input
        .provider
        .parse::<Provider>()
        .map_err(|_| bad_request("Invalid provider"))?;
    let shard = accounts.shard().cloned();
    let delivery = match (input.gift_to, input.gift_code.unwrap_or(false)) {
        (None, false) => PaymentDelivery::Personal,
        (Some(name), false) => PaymentDelivery::Player(name),
        (None, true) => PaymentDelivery::Code,
        (Some(_), true) => return Err(failed(PurchaseError::Refused("gift_recipient_invalid"))),
    };
    let checkout = connected(database)?
        .create_payment_order_for(
            &gateways(configured),
            &site_url()?,
            shard.as_ref().map_or("primary", |shard| shard.shard_id()),
            player(&user)?,
            &PaymentOrderInput {
                command_id: input.command_id,
                pack: input.pack,
                currency: input.currency,
                provider,
                country: input.country,
                accepts_terms: input.accept_terms,
                accepts_immediate_delivery: input.accept_immediate_delivery,
                is_old_enough: input.confirm_age,
                locale: input.locale,
            },
            &PaymentOrderDiscount {
                promo_code: input.promo_code,
                shown_minor: input.shown_amount_minor,
                shown_terms_version: input.terms_version,
            },
            &delivery,
        )
        .await
        .map_err(failed)?;
    Ok(success(checkout_json(&checkout)))
}

async fn issue_code_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(order): Path<i64>,
) -> Handled {
    let (code, expires_at) = connected(database)?
        .issue_payment_gift_with_deadline(player(&user)?, order)
        .await
        .map_err(failed)?;
    let mut response = success(json!({"code":code,"expiresAt":expires_at}));
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    Ok(response)
}

#[derive(Deserialize)]
struct GiftClaim {
    code: String,
}

async fn redeem_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    body: Result<Json<GiftClaim>, JsonRejection>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid gift"))?;
    let credit = connected(database)?
        .redeem_payment_gift(player(&user)?, &input.code)
        .await
        .map_err(failed)?;
    Ok(success(json!({"darkMatter":credit})))
}

async fn order_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(order): Path<i64>,
) -> Handled {
    let order = connected(database)?
        .payment_order(player(&user)?, order)
        .await
        .map_err(failed)?;
    Ok(success(order_json(&order)))
}

#[derive(Deserialize)]
struct CheckoutRequest {
    locale: Locale,
}

/// Goes to the gateway's page again, or for the first time after a review.
async fn checkout_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(order): Path<i64>,
    configured: Configured,
    body: Result<Json<CheckoutRequest>, JsonRejection>,
) -> Handled {
    let Json(input) = body.map_err(|_| bad_request("Invalid checkout"))?;
    let checkout = connected(database)?
        .open_payment_checkout(
            &gateways(configured),
            &site_url()?,
            player(&user)?,
            order,
            input.locale,
        )
        .await
        .map_err(failed)?;
    Ok(success(checkout_json(&checkout)))
}

/// For the page that the buyer returns to: asks the gateway.
async fn check_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(order): Path<i64>,
    configured: Configured,
) -> Handled {
    let order = connected(database)?
        .check_own_payment_order(&gateways(configured), player(&user)?, order)
        .await
        .map_err(failed)?;
    Ok(success(order_json(&order)))
}

async fn cancel_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(order): Path<i64>,
    configured: Configured,
) -> Handled {
    let order = connected(database)?
        .cancel_payment_order(&gateways(configured), player(&user)?, order)
        .await
        .map_err(failed)?;
    Ok(success(order_json(&order)))
}

async fn webhook_handler(
    Path(provider): Path<String>,
    Extension(database): Extension<Option<Database>>,
    Extension(accounts): Extension<AccountRepository>,
    configured: Configured,
    headers: HeaderMap,
    body: Bytes,
) -> Handled {
    if provider != "stripe-funding" && provider.parse::<Provider>().is_err() {
        return Err(not_found("Not found").into());
    }
    let databases: Vec<Database> = match accounts.several_shards() {
        Some(router) => router
            .shards()
            .iter()
            .map(|shard| shard.database().clone())
            .collect(),
        None => vec![connected(database)?],
    };
    let headers: Vec<(String, String)> = headers
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
        .collect();
    if provider == "stripe-funding" {
        return funding::webhook(&databases, configured, &headers, &body).await;
    }
    let provider = provider
        .parse::<Provider>()
        .map_err(|_| not_found("Not found"))?;
    let received = receive_payment_webhook(
        &databases,
        &gateways(configured),
        provider,
        WebhookRequest {
            headers: &headers,
            body: &body,
        },
    )
    .await;
    let result = match received {
        Ok(()) => "accepted",
        // This gateway is off here, so nobody has to do anything.
        Err(refused) if refused.status == 404 => "off",
        // Somebody else wrote it, or the keys of the gateway are wrong.
        Err(refused) if refused.status < 500 => "refused",
        // It is sent again.
        Err(_) => "failed",
    };
    WEBHOOKS.add(&[provider.as_str(), result], 1);
    received.map_err(|refused| {
        let status =
            StatusCode::from_u16(refused.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
        refusal(status, "webhook_refused", "The webhook was refused")
    })?;
    // Adyen may insist on this text; the others only read the status.
    Ok("[accepted]".into_response())
}
