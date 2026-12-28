//! Voluntary support and monthly membership. Only a verified provider
//! update can change access. The return page has no authority over it.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn unavailable() -> Rejection {
    service_unavailable("Funding unavailable").into()
}

fn country_currency(country: &str) -> Option<&'static str> {
    Some(match country {
        "US" => "USD",
        "GB" => "GBP",
        "CA" => "CAD",
        "AU" => "AUD",
        "NZ" => "NZD",
        "CH" | "LI" => "CHF",
        "BR" => "BRL",
        "SE" => "SEK",
        "NO" => "NOK",
        "DK" => "DKK",
        "PL" => "PLN",
        "PT" | "ES" | "DE" | "FR" | "FI" | "IT" | "GR" | "IE" | "AT" | "BE" | "NL" | "LU"
        | "EE" | "LV" | "LT" | "HR" | "SK" | "SI" | "MT" | "CY" | "BG" => "EUR",
        "JP" => "JPY",
        "MX" => "MXN",
        "IN" => "INR",
        "ZA" => "ZAR",
        "CZ" => "CZK",
        "SG" => "SGD",
        _ => return None,
    })
}

pub(super) async fn suggestion(
    db: &Database,
    user: i32,
) -> Result<(Option<String>, bool), Rejection> {
    let (currency, country) = db.payment_currency(user).await.map_err(|_| unavailable())?;
    let auto = currency.is_none();
    Ok((
        currency.or_else(|| {
            country
                .as_deref()
                .and_then(country_currency)
                .map(str::to_owned)
        }),
        auto,
    ))
}

pub(super) async fn offer(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    configured: Configured,
) -> Handled {
    let db = connected(db)?;
    let id = player(&user)?;
    let owner = db.membership_owner(id).await.map_err(|_| unavailable())?;
    let settings = db.funding_settings().await.map_err(|_| unavailable())?;
    let gateway = gateways(configured);
    let status = db.funding_status(&gateway, owner).await.map_err(failed)?;
    let (currency, inherited) = suggestion(&db, id).await?;
    let prices: Vec<_> = settings
        .currencies
        .iter()
        .filter_map(|code| {
            let (suggestions, price) = settings.prices(code)?;
            Some(json!({"currency":code,"suggestedCents":suggestions,"membershipCents":price}))
        })
        .collect();
    let required = user.role == "player"
        && settings.membership_mode == "required"
        && status["memberActive"] != true;
    let primary = owner == id;
    Ok(success(json!({
        "accessRequired":required,"memberUntil":status["memberUntil"],"memberActive":status["memberActive"],
        "membershipPortal":primary && status["membershipPortal"]==true,
        "donationPortal":primary && status["donationPortal"]==true,"donationActive":status["donationActive"],
        "stripeAvailable":primary && platform_db::funding_available(&gateway),
        "testMode":platform_db::funding_mode(&gateway)==Some("test"), "primaryAccount":primary,
        "settings":settings,"prices":prices,"currency":currency,"currencyInherited":inherited,
        "now":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preference {
    currency: Value,
}

pub(super) async fn currency(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    configured: Configured,
    Json(input): Json<Preference>,
) -> Handled {
    let db = connected(db)?;
    let choice = match &input.currency {
        Value::Null => None,
        Value::String(code) if code.len() == 3 && code.bytes().all(|c| c.is_ascii_uppercase()) => {
            if !db
                .funding_settings()
                .await
                .map_err(|_| unavailable())?
                .currencies
                .contains(code)
                && !db
                    .payment_offer(&gateways(configured))
                    .await
                    .map_err(failed)?
                    .packs
                    .iter()
                    .any(|pack| pack.prices.iter().any(|(c, _)| c == code))
            {
                return Err(bad_request("Unsupported currency").into());
            }
            Some(code.as_str())
        }
        _ => return Err(bad_request("Unsupported currency").into()),
    };
    if !db
        .save_payment_currency(player(&user)?, choice)
        .await
        .map_err(|_| unavailable())?
    {
        return Err(unavailable());
    }
    Ok(success(json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Start {
    kind: String,
    amount_cents: i64,
    currency: String,
    request_id: String,
    consent: bool,
}

pub(super) async fn checkout(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    configured: Configured,
    Json(input): Json<Start>,
) -> Handled {
    if !input.consent
        || !(16..=64).contains(&input.request_id.len())
        || !input
            .request_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(bad_request("Confirm the amount and payment conditions").into());
    }
    let db = connected(db)?;
    let settings = db.funding_settings().await.map_err(|_| unavailable())?;
    let Some((suggestions, price)) = settings.prices(&input.currency) else {
        return Err(bad_request("Unsupported currency").into());
    };
    let allowed = match input.kind.as_str() {
        "membership" => settings.membership_mode != "off" && price == input.amount_cents,
        "donation" | "monthly" => {
            settings.donation_enabled
                && (input.kind == "donation" || settings.monthly_enabled)
                && (settings.allow_custom || suggestions.contains(&input.amount_cents))
        }
        _ => false,
    };
    if !allowed || !(100..=100_000).contains(&input.amount_cents) {
        return Err(bad_request("This amount or payment option is unavailable").into());
    }
    let gateway = gateways(configured);
    if !platform_db::funding_available(&gateway) {
        return Err(unavailable());
    }
    let url = db
        .funding_checkout(
            &gateway,
            player(&user)?,
            &input.kind,
            input.amount_cents,
            &input.currency,
            &input.request_id,
            &format!("{}/funding", site_url()?),
        )
        .await
        .map_err(failed)?;
    Ok(success(json!({"url":url})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Portal {
    kind: String,
}

pub(super) async fn portal(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    configured: Configured,
    Json(input): Json<Portal>,
) -> Handled {
    if !matches!(input.kind.as_str(), "monthly" | "membership") {
        return Err(bad_request("Unknown subscription").into());
    }
    let url = connected(db)?
        .funding_portal(
            &gateways(configured),
            player(&user)?,
            &input.kind,
            &format!("{}/funding", site_url()?),
        )
        .await
        .map_err(failed)?;
    Ok(success(json!({"url":url})))
}

pub(super) async fn webhook(
    databases: &[Database],
    configured: Configured,
    headers: &[(String, String)],
    body: &[u8],
) -> Handled {
    platform_db::receive_funding_webhook(
        databases,
        &gateways(configured),
        WebhookRequest { headers, body },
    )
    .await
    .map_err(|status| {
        refusal(
            StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
            "webhook_refused",
            "The webhook was refused",
        )
    })?;
    Ok("accepted".into_response())
}

pub(crate) async fn check_access(
    extensions: &axum::http::Extensions,
    db: &Database,
    claims: &platform_auth::Claims,
    path: &str,
    read: bool,
) -> Result<(), Rejection> {
    if claims.role != "player"
        || !claims.is_access_token()
        || super::super::staff_view::is_view(claims)
        || matches!(
            path,
            "/api/funding" | "/api/users/me" | "/api/users/me/interaction" | "/api/season-pass"
        )
        || [
            "/api/funding/",
            "/api/auth/",
            "/api/account/",
            "/api/privacy/",
            "/api/support/",
            "/api/themes/",
            "/api/notifications",
            "/api/mcp/tokens",
            "/api/analytics/",
            "/api/universe-feed",
        ]
        .iter()
        .any(|prefix| path.starts_with(prefix))
        || path.starts_with("/api/payments/orders") && read
    {
        return Ok(());
    }
    let Ok(id) = claims.sub.parse::<i32>() else {
        return Err(bad_request("Invalid account").into());
    };
    let gateways = gateways(extensions.get::<Arc<Gateways>>().cloned().map(Extension));
    if db
        .membership_required(id, platform_db::funding_mode(&gateways))
        .await
        .map_err(|_| unavailable())?
    {
        return Err(refusal(
            StatusCode::PAYMENT_REQUIRED,
            "subscription_required",
            "A membership is required to play.",
        )
        .into());
    }
    Ok(())
}
