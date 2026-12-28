//! Offers, orders and the way to the gateway's page.

use adapter_provider_payments::{
    CheckoutRequest, Gateways, Locale, Mode, Money, OrderReference, PaymentError, PaymentGateway,
    PaymentRecord, PaymentStatus, Provider,
};
use rand::RngCore;
use serde_json::{json, Value};
use tokio_postgres::types::Json;
use tokio_postgres::{GenericClient, Transaction};

use super::flow::lock_order;
use super::PaymentDelivery;
use super::{
    mode_key, parse_provider, read_order_record, read_record, PaymentOrderRow, PaymentSettings,
    PurchaseError, ORDER_COLUMNS, SETTINGS,
};
use crate::promotions::{quote, record_use, running_sales, Priced, SaleTarget, UsedFor};
use crate::{email_is_verified, older_than, Database, RunningSale};

/// How long an unpaid page at the gateway is valid, where it can be set.
const CHECKOUT_SECONDS: i64 = 2 * 3600;
/// How long the same checkout can be asked for again. Shorter than what every
/// gateway promises to recognise, and than Stripe's shortest validity allows.
pub(super) const REPEAT_SECONDS: i64 = 55 * 60;

/// Where the gateways' notices arrive, below the public address of the site.
pub const PAYMENT_WEBHOOK_PATH: &str = "/game-api/api/webhooks/payments";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentPack {
    pub code: String,
    pub dark_matter: i32,
    pub active: bool,
    /// Currency and price with tax, in minor units.
    pub prices: Vec<(String, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentLimit {
    pub currency: String,
    pub daily_minor: i64,
    pub monthly_minor: i64,
    pub review_above_minor: i64,
}

#[derive(Debug, Clone)]
pub struct PaymentOffer {
    /// With the prices of now.
    pub packs: Vec<PaymentPack>,
    /// The sales behind those prices.
    pub sales: Vec<RunningSale>,
    pub limits: Vec<PaymentLimit>,
    /// Gateways that can be used now. Empty: nothing can be bought.
    pub providers: Vec<(Provider, Mode)>,
    pub settings: PaymentSettings,
}

#[derive(Debug, Clone)]
pub struct PaymentOrderInput {
    /// The same id again leads to the same order.
    pub command_id: String,
    pub pack: String,
    pub currency: String,
    pub provider: Provider,
    /// ISO 3166 code that the buyer gave.
    pub country: String,
    pub accepts_terms: bool,
    /// Consent to delivery at once, which ends the right to withdraw.
    pub accepts_immediate_delivery: bool,
    pub is_old_enough: bool,
    pub locale: Locale,
}

/// What a buyer adds to an order to pay less.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaymentOrderDiscount {
    pub promo_code: Option<String>,
    /// The price that the buyer saw. It decides nothing; if the real one is
    /// another, the order is refused with `price_changed`.
    pub shown_minor: Option<i64>,
    /// Optional for older clients. A retry of an existing order keeps its original terms.
    pub shown_terms_version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PaymentCheckout {
    pub order: PaymentOrderRow,
    /// The gateway's page. `None` while the order waits for staff.
    pub redirect_url: Option<String>,
}

pub(super) async fn read_packs(
    client: &(impl GenericClient + Sync),
    only_active: bool,
) -> Result<Vec<PaymentPack>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT pack.code, pack.dark_matter, pack.active,
                    ARRAY(SELECT price.currency::TEXT FROM payment_pack_prices AS price
                          WHERE price.pack_code = pack.code ORDER BY price.currency) AS currencies,
                    ARRAY(SELECT price.amount_minor FROM payment_pack_prices AS price
                          WHERE price.pack_code = pack.code ORDER BY price.currency) AS amounts
             FROM payment_packs AS pack WHERE pack.active OR NOT $1
             ORDER BY pack.position, pack.code",
            &[&only_active],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| PaymentPack {
            code: row.get("code"),
            dark_matter: row.get("dark_matter"),
            active: row.get("active"),
            prices: row
                .get::<_, Vec<String>>("currencies")
                .into_iter()
                .zip(row.get::<_, Vec<i64>>("amounts"))
                .collect(),
        })
        .collect())
}

pub(super) async fn read_limits(
    client: &(impl GenericClient + Sync),
) -> Result<Vec<PaymentLimit>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT currency::TEXT AS currency, daily_minor, monthly_minor, review_above_minor
             FROM payment_limits ORDER BY currency",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| PaymentLimit {
            currency: row.get("currency"),
            daily_minor: row.get("daily_minor"),
            monthly_minor: row.get("monthly_minor"),
            review_above_minor: row.get("review_above_minor"),
        })
        .collect())
}

/// The gateway, if a new checkout may start there.
fn usable<'a>(
    gateways: &'a Gateways,
    provider: Provider,
    settings: &PaymentSettings,
) -> Result<&'a dyn PaymentGateway, PurchaseError> {
    let gateway = gateways
        .get(provider)
        .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
    if gateway.mode() == Mode::Live && !settings.missing_for_live().is_empty() {
        return Err(PurchaseError::Refused("live_payments_incomplete"));
    }
    Ok(&**gateway)
}

/// The values of a checkout, as they are stored for repeating it.
fn checkout_request(
    order: &OrderReference,
    amount: Money,
    stored: &Value,
) -> Result<CheckoutRequest, PurchaseError> {
    let broken = || PurchaseError::Database("a stored checkout is unreadable".to_string());
    let url = |name: &str| {
        stored[name]
            .as_str()
            .and_then(|url| url.parse().ok())
            .ok_or_else(broken)
    };
    Ok(CheckoutRequest {
        order: order.clone(),
        amount,
        description: stored["description"]
            .as_str()
            .ok_or_else(broken)?
            .to_owned(),
        return_url: url("returnUrl")?,
        cancel_url: url("cancelUrl")?,
        webhook_url: url("webhookUrl")?,
        locale: serde_json::from_value(stored["locale"].clone()).map_err(|_| broken())?,
        expires_at: stored["expiresAt"].as_i64(),
    })
}

impl Database {
    /// What can be bought with money, and what the buyer has to know before
    /// (PAY-020).
    pub async fn payment_offer(&self, gateways: &Gateways) -> Result<PaymentOffer, PurchaseError> {
        let client = self.payment_client().await?;
        let settings = client
            .query_opt(SETTINGS, &[])
            .await?
            .as_ref()
            .map(PaymentSettings::read)
            .unwrap_or_default();
        let limits = read_limits(&**client).await?;
        let mut packs = read_packs(&**client, true).await?;
        for pack in &mut packs {
            // Without limits a currency is not sold.
            pack.prices
                .retain(|(currency, _)| limits.iter().any(|limit| limit.currency == *currency));
        }
        packs.retain(|pack| !pack.prices.is_empty());
        let sales = running_sales(&**client, &[SaleTarget::Pack]).await?;
        for sale in &sales {
            for pack in packs.iter_mut().filter(|pack| pack.code == sale.code) {
                for (currency, price) in &mut pack.prices {
                    if sale.currency.as_deref() == Some(currency.as_str()) {
                        *price = sale.price;
                    }
                }
            }
        }
        Ok(PaymentOffer {
            sales,
            providers: gateways
                .available()
                .filter(|gateway| usable(gateways, gateway.provider(), &settings).is_ok())
                .map(|gateway| (gateway.provider(), gateway.mode()))
                .collect(),
            packs,
            limits,
            settings,
        })
    }

    /// Stores an order and opens a page at the gateway for it. The price comes
    /// from the catalogue (PAY-005).
    pub async fn create_payment_order(
        &self,
        gateways: &Gateways,
        site_url: &str,
        shard_id: &str,
        user_id: i32,
        input: &PaymentOrderInput,
    ) -> Result<PaymentCheckout, PurchaseError> {
        let discount = PaymentOrderDiscount::default();
        self.create_discounted_payment_order(
            gateways, site_url, shard_id, user_id, input, &discount,
        )
        .await
    }

    /// [`Self::create_payment_order`] with a promotion code. The code, or a
    /// piece of a sale, is held until the order is paid or given up.
    pub async fn create_discounted_payment_order(
        &self,
        gateways: &Gateways,
        site_url: &str,
        shard_id: &str,
        user_id: i32,
        input: &PaymentOrderInput,
        discount: &PaymentOrderDiscount,
    ) -> Result<PaymentCheckout, PurchaseError> {
        self.create_payment_order_for(
            gateways,
            site_url,
            shard_id,
            user_id,
            input,
            discount,
            &PaymentDelivery::Personal,
        )
        .await
    }

    /// The delivery destination is bound before the provider receives a checkout.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_payment_order_for(
        &self,
        gateways: &Gateways,
        site_url: &str,
        shard_id: &str,
        user_id: i32,
        input: &PaymentOrderInput,
        discount: &PaymentOrderDiscount,
        delivery: &PaymentDelivery,
    ) -> Result<PaymentCheckout, PurchaseError> {
        let work = self.place_payment_order(gateways, shard_id, user_id, input, discount, delivery);
        let order_id =
            if discount.promo_code.is_some() {
                self.with_code_attempt(user_id, work, |error| {
                matches!(error, PurchaseError::Refused(code) if code.starts_with("code_"))
            })
            .await?
            } else {
                work.await?
            };
        self.open_payment_checkout(gateways, site_url, user_id, order_id, input.locale)
            .await
    }

    async fn place_payment_order(
        &self,
        gateways: &Gateways,
        shard_id: &str,
        user_id: i32,
        input: &PaymentOrderInput,
        discount: &PaymentOrderDiscount,
        delivery: &PaymentDelivery,
    ) -> Result<i64, PurchaseError> {
        if !(8..=64).contains(&input.command_id.len()) || !input.command_id.is_ascii() {
            return Err(PurchaseError::Invalid("command_id"));
        }
        let mut client = self.payment_client().await?;
        let transaction = client.transaction().await?;
        // Orders of one player follow one another, or two could pass a limit
        // that only one fits in.
        let universe_id: i64 = transaction
            .query_opt(
                "SELECT universe_id FROM users WHERE id = $1 FOR NO KEY UPDATE",
                &[&user_id],
            )
            .await?
            .ok_or(PurchaseError::NotFound)?
            .get("universe_id");
        crate::premium::require_purchase_factor(&transaction, user_id).await?;
        let (mode, recipient) = delivery.resolve(&transaction, user_id, universe_id).await?;
        let known = transaction
            .query_opt(
                "SELECT id, pack_code, currency::TEXT AS currency, provider,
                    terms->>'giftMode' AS gift_mode,
                    (SELECT recipient_id FROM payment_gifts WHERE order_id=payment_orders.id AND mode='direct') AS direct_id
                 FROM payment_orders
                 WHERE user_id = $1 AND command_id = $2",
                &[&user_id, &input.command_id],
            )
            .await?;
        let order_id = match known {
            Some(order) => {
                if order.get::<_, String>("pack_code") != input.pack
                    || order.get::<_, String>("currency") != input.currency
                    || order.get::<_, Option<String>>("gift_mode").as_deref() != mode
                    || order.get::<_, Option<i32>>("direct_id") != recipient
                    || order.get::<_, String>("provider") != input.provider.as_str()
                {
                    return Err(PurchaseError::Refused("command_id_reused"));
                }
                order.get("id")
            }
            None => {
                let id = insert_order(
                    &transaction,
                    gateways,
                    universe_id,
                    shard_id,
                    user_id,
                    input,
                    discount,
                )
                .await?;
                if let Some(mode) = mode {
                    transaction
                        .execute(
                            "INSERT INTO payment_gifts (order_id,universe_id,mode,recipient_id)
                             VALUES ($1,$2,$3,$4)",
                            &[&id, &universe_id, &mode, &recipient],
                        )
                        .await?;
                    transaction.execute(
                        "UPDATE payment_orders SET terms=terms || jsonb_build_object('giftMode',$2::TEXT)
                         WHERE id=$1",
                        &[&id,&mode],
                    ).await?;
                }
                id
            }
        };
        transaction.commit().await?;
        Ok(order_id)
    }

    /// Leads the buyer to the gateway's page, for a new order or again for one
    /// that is not paid.
    pub async fn open_payment_checkout(
        &self,
        gateways: &Gateways,
        site_url: &str,
        user_id: i32,
        order_id: i64,
        locale: Locale,
    ) -> Result<PaymentCheckout, PurchaseError> {
        let started = {
            let mut client = self.payment_client().await?;
            let transaction = client.transaction().await?;
            let started =
                start_checkout(&transaction, gateways, site_url, user_id, order_id, locale).await?;
            transaction.commit().await?;
            started
        };
        let Some((provider, request)) = started else {
            return Ok(PaymentCheckout {
                order: self.payment_order(user_id, order_id).await?,
                redirect_url: None,
            });
        };
        let gateway = gateways
            .get(provider)
            .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
        let checkout = match gateway.create_checkout(&request).await {
            Ok(checkout) => checkout,
            Err(error) => {
                if !matches!(error, PaymentError::Unavailable { .. }) {
                    // No page will ever exist for this order.
                    self.fail_payment_order(order_id).await?;
                }
                return Err(error.into());
            }
        };
        if !self
            .attach_payment_checkout(order_id, &checkout.checkout_id)
            .await?
        {
            // The order ended while the gateway made the page. Nobody gets to
            // see it, and what the order held may belong to somebody else.
            if let Err(error) = self.close_payment_page(gateways, order_id).await {
                tracing::warn!(order_id, %error, "the page of a given up order is closed later");
            }
            return Err(PurchaseError::Refused("not_payable"));
        }
        Ok(PaymentCheckout {
            order: self.payment_order(user_id, order_id).await?,
            redirect_url: Some(checkout.redirect_url.into()),
        })
    }

    /// Stores the page that the gateway made. `false` if the order ended
    /// meanwhile: the page is stored only to be closed.
    pub(super) async fn attach_payment_checkout(
        &self,
        order_id: i64,
        checkout_id: &str,
    ) -> Result<bool, PurchaseError> {
        let mut client = self.payment_client().await?;
        let transaction = client.transaction().await?;
        let row = lock_order(&transaction, order_id).await?;
        let mut record = read_order_record(&row)?;
        // A notice may have been faster and named it already.
        if record.checkout_id().is_none() {
            record.attach_checkout(checkout_id);
            transaction
                .execute(
                    "UPDATE payment_orders
                     SET record = $2, checkout_id = $3, status = $4, can_be_paid = $5,
                         next_check_at = CASE WHEN $6 THEN now() ELSE next_check_at END,
                         updated_at = now()
                     WHERE id = $1",
                    &[
                        &order_id,
                        &Json(&record),
                        &checkout_id,
                        &record.status().as_str(),
                        &record.can_still_be_paid(),
                        &record.has_ended(),
                    ],
                )
                .await?;
        }
        transaction.commit().await?;
        Ok(!record.has_ended())
    }

    /// For an order whose checkout the gateway refused to make. It can be opened
    /// again for a while, and counts for the limits until it cannot: then the
    /// scheduler lets it expire.
    async fn fail_payment_order(&self, order_id: i64) -> Result<(), PurchaseError> {
        self.payment_client()
            .await?
            .execute(
                "UPDATE payment_orders
                 SET status = 'failed', updated_at = now(),
                     next_check_at = checkout_started_at + $2 * INTERVAL '1 second'
                 WHERE id = $1 AND checkout_id IS NULL AND status = 'created'",
                &[&order_id, &(REPEAT_SECONDS as f64)],
            )
            .await?;
        Ok(())
    }

    /// An order of this player.
    pub async fn payment_order(
        &self,
        user_id: i32,
        order_id: i64,
    ) -> Result<PaymentOrderRow, PurchaseError> {
        self.payment_client()
            .await?
            .query_opt(
                &format!(
                    "SELECT {ORDER_COLUMNS} FROM payment_orders WHERE id = $1 AND user_id = $2"
                ),
                &[&order_id, &user_id],
            )
            .await?
            .as_ref()
            .map(PaymentOrderRow::read)
            .ok_or(PurchaseError::NotFound)
    }

    /// The player's orders, newest first (PAY-012).
    pub async fn payment_orders_of(
        &self,
        user_id: i32,
        before: Option<i64>,
        limit: i64,
    ) -> Result<Vec<PaymentOrderRow>, PurchaseError> {
        Ok(self
            .payment_client()
            .await?
            .query(
                &format!(
                    "SELECT {ORDER_COLUMNS} FROM payment_orders
                     WHERE user_id = $1 AND {}
                     ORDER BY payment_orders.created_at DESC, id DESC LIMIT $3",
                    older_than("payment_orders", "", "created_at", "$2::BIGINT")
                ),
                &[&user_id, &before, &limit.clamp(1, 100)],
            )
            .await?
            .iter()
            .map(PaymentOrderRow::read)
            .collect())
    }

    /// Gives up an order that is not paid.
    pub async fn cancel_payment_order(
        &self,
        gateways: &Gateways,
        user_id: i32,
        order_id: i64,
    ) -> Result<PaymentOrderRow, PurchaseError> {
        let order = self.payment_order(user_id, order_id).await?;
        if !matches!(order.status.as_str(), "created" | "pending" | "failed") {
            return Err(PurchaseError::Refused("not_payable"));
        }
        let provider = parse_provider(&order.provider)?;
        if self.cancel_unopened_order(order_id).await? {
            return self.payment_order(user_id, order_id).await;
        }
        let record = self.payment_record(order_id).await?;
        let gateway = gateways
            .get(provider)
            .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
        match gateway.cancel_checkout(&record).await {
            Ok(update) => {
                self.apply_payment_update(order_id, &update, None).await?;
            }
            Err(PaymentError::NotAllowedNow(_)) => {
                // Paid meanwhile, most likely. Ask, and show what is true.
                self.check_payment_order(gateways, order_id).await?;
            }
            Err(error) => return Err(error.into()),
        }
        self.payment_order(user_id, order_id).await
    }

    pub(super) async fn payment_record(
        &self,
        order_id: i64,
    ) -> Result<PaymentRecord, PurchaseError> {
        let row = self
            .payment_client()
            .await?
            .query_opt(
                "SELECT record, status, can_be_paid FROM payment_orders WHERE id = $1",
                &[&order_id],
            )
            .await?
            .ok_or(PurchaseError::NotFound)?;
        read_order_record(&row)
    }
}

async fn insert_order(
    transaction: &Transaction<'_>,
    gateways: &Gateways,
    universe_id: i64,
    shard_id: &str,
    user_id: i32,
    input: &PaymentOrderInput,
    discount: &PaymentOrderDiscount,
) -> Result<i64, PurchaseError> {
    if !email_is_verified(transaction, user_id).await? {
        return Err(PurchaseError::EmailUnverified);
    }
    let settings = transaction
        .query_opt(SETTINGS, &[])
        .await?
        .as_ref()
        .map(PaymentSettings::read)
        .unwrap_or_default();
    let gateway = usable(gateways, input.provider, &settings)?;
    if !input.accepts_terms {
        return Err(PurchaseError::Refused("terms_not_accepted"));
    }
    if discount
        .shown_terms_version
        .as_ref()
        .is_some_and(|shown| settings.terms_version.as_ref() != Some(shown))
    {
        return Err(PurchaseError::Refused("terms_changed"));
    }
    if !input.accepts_immediate_delivery {
        return Err(PurchaseError::Refused("delivery_not_accepted"));
    }
    if settings.minimum_age.is_some() && !input.is_old_enough {
        return Err(PurchaseError::Refused("too_young"));
    }
    let country = input.country.trim();
    if country.len() != 2 || !country.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(PurchaseError::Invalid("country"));
    }
    if let Some(allowed) = &settings.allowed_countries {
        if !allowed.iter().any(|code| code == country) {
            return Err(PurchaseError::Refused("country_not_served"));
        }
    }

    let pack = transaction
        .query_opt(
            "SELECT pack.dark_matter, price.amount_minor
             FROM payment_packs AS pack
             JOIN payment_pack_prices AS price ON price.pack_code = pack.code
             WHERE pack.code = $1 AND price.currency = $2::TEXT AND pack.active",
            &[&input.pack, &input.currency],
        )
        .await?
        .ok_or(PurchaseError::NotFound)?;
    let dark_matter: i32 = pack.get("dark_matter");
    let priced = Priced {
        target: SaleTarget::Pack,
        code: &input.pack,
        currency: Some(&input.currency),
        regular: pack.get("amount_minor"),
    };
    let quote = quote(transaction, user_id, priced, discount.promo_code.as_deref()).await?;
    let amount_minor = quote.price;
    if discount
        .shown_minor
        .is_some_and(|shown| shown != amount_minor)
    {
        return Err(PurchaseError::Refused("price_changed"));
    }
    let amount = input
        .currency
        .parse()
        .and_then(|currency| Money::new(amount_minor, currency))
        .map_err(|_| PurchaseError::Invalid("currency"))?;
    if !gateway.supports(amount) {
        return Err(PurchaseError::Refused("currency_not_supported"));
    }

    let limits = transaction
        .query_opt(
            "SELECT daily_minor, monthly_minor, review_above_minor
             FROM payment_limits WHERE currency = $1::TEXT",
            &[&input.currency],
        )
        .await?
        .ok_or(PurchaseError::Refused("currency_not_supported"))?;
    // An order that can still be paid counts whatever its status is, and as one
    // of today, because it can be paid today. A paid one counts from the day of
    // its payment.
    let spent = transaction
        .query_one(
            "SELECT COALESCE(SUM(amount_minor)
                        FILTER (WHERE since > now() - INTERVAL '24 hours'), 0)::BIGINT AS day,
                    COALESCE(SUM(amount_minor)
                        FILTER (WHERE since > now() - INTERVAL '30 days'), 0)::BIGINT AS month
             FROM (SELECT amount_minor,
                          CASE WHEN can_be_paid AND review <> 'waiting' THEN now()
                               ELSE GREATEST(created_at, paid_at) END AS since
                   FROM payment_orders
                   WHERE user_id = $1 AND currency = $2::TEXT
                     AND (can_be_paid OR status NOT IN ('failed', 'cancelled', 'expired'))
                  ) AS counted",
            &[&user_id, &input.currency],
        )
        .await?;
    if spent.get::<_, i64>("day") + amount_minor > limits.get::<_, i64>("daily_minor") {
        return Err(PurchaseError::Refused("daily_limit"));
    }
    if spent.get::<_, i64>("month") + amount_minor > limits.get::<_, i64>("monthly_minor") {
        return Err(PurchaseError::Refused("monthly_limit"));
    }
    let review = if amount_minor > limits.get::<_, i64>("review_above_minor") {
        "waiting"
    } else {
        "none"
    };

    let mut random = [0; 12];
    rand::rngs::OsRng.fill_bytes(&mut random);
    let random: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let reference: OrderReference = format!("u{universe_id}-{random}")
        .parse()
        .map_err(PurchaseError::Gateway)?;
    let record = PaymentRecord::new(input.provider, gateway.mode(), reference.clone(), amount);
    let terms = json!({
        "version": settings.terms_version,
        "accepted": true,
        "immediateDelivery": true,
        "minimumAge": settings.minimum_age,
        "seller": settings.seller(),
        "priceIncludesTax": true,
    });
    let id = transaction
        .query_one(
            "INSERT INTO payment_orders
                (reference, universe_id, shard_id, user_id, command_id, pack_code, dark_matter,
                 amount_minor, currency, provider, mode, status, review, record, country, terms,
                 next_check_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::TEXT, $10, $11, $12, $13, $14,
                     $15::TEXT, $16,
                     CASE WHEN $12 = 'none' THEN now() + INTERVAL '1 day' END)
             RETURNING id",
            &[
                &reference.as_str(),
                &universe_id,
                &shard_id,
                &user_id,
                &input.command_id,
                &input.pack,
                &dark_matter,
                &amount_minor,
                &input.currency,
                &input.provider.as_str(),
                &mode_key(gateway.mode()),
                &PaymentStatus::Created.as_str(),
                &review,
                &Json(&record),
                &country,
                &terms,
            ],
        )
        .await?
        .get("id");
    record_use(transaction, user_id, &quote, UsedFor::Order(id)).await?;
    Ok(id)
}

/// Records that a checkout is being made, before the gateway is asked. So a
/// crash after that is noticed. `None` if the order waits for staff.
async fn start_checkout(
    transaction: &Transaction<'_>,
    gateways: &Gateways,
    site_url: &str,
    user_id: i32,
    order_id: i64,
    locale: Locale,
) -> Result<Option<(Provider, CheckoutRequest)>, PurchaseError> {
    let order = transaction
        .query_opt(
            "SELECT record, provider, status, review, dark_matter, checkout_request,
                    unix_seconds(now()) AS now,
                    COALESCE(checkout_started_at > now() - $3 * INTERVAL '1 second', TRUE)
                        AS repeatable
             FROM payment_orders WHERE id = $1 AND user_id = $2 FOR UPDATE",
            &[&order_id, &user_id, &(REPEAT_SECONDS as f64)],
        )
        .await?
        .ok_or(PurchaseError::NotFound)?;
    if !matches!(
        order.get::<_, String>("status").as_str(),
        "created" | "pending" | "failed"
    ) {
        return Err(PurchaseError::Refused("not_payable"));
    }
    crate::premium::require_purchase_factor(transaction, user_id).await?;
    match order.get::<_, String>("review").as_str() {
        "waiting" => return Ok(None),
        "refused" => return Err(PurchaseError::Refused("not_payable")),
        _ => {}
    }
    if !order.get::<_, bool>("repeatable") {
        return Err(PurchaseError::Refused("checkout_expired"));
    }
    let record = read_record(&order)?;
    let settings = transaction
        .query_opt(SETTINGS, &[])
        .await?
        .as_ref()
        .map(PaymentSettings::read)
        .unwrap_or_default();
    let provider = parse_provider(&order.get::<_, String>("provider"))?;
    if usable(gateways, provider, &settings)?.mode() != record.mode() {
        return Err(PurchaseError::Refused("provider_unavailable"));
    }
    let stored = match order.get::<_, Option<Value>>("checkout_request") {
        Some(stored) => stored,
        None => {
            let reference = record.order().as_str();
            let stored = json!({
                "description": format!("{} Dark Matter", order.get::<_, i32>("dark_matter")),
                "returnUrl": format!("{site_url}/shop?order={order_id}"),
                "cancelUrl": format!("{site_url}/shop?order={order_id}&cancelled=1"),
                "webhookUrl": format!("{site_url}{PAYMENT_WEBHOOK_PATH}/{provider}",
                                      provider = provider.as_str()),
                "locale": locale,
                "expiresAt": order.get::<_, i64>("now") + CHECKOUT_SECONDS,
            });
            tracing::info!(reference, "a checkout starts");
            transaction
                .execute(
                    "UPDATE payment_orders
                     SET checkout_request = $2, checkout_started_at = now(), checks = 0,
                         next_check_at = now() + INTERVAL '5 minutes', updated_at = now()
                     WHERE id = $1",
                    &[&order_id, &stored],
                )
                .await?;
            stored
        }
    };
    checkout_request(record.order(), record.expected(), &stored)
        .map(|request| Some((provider, request)))
}

/// The stored request of an order whose checkout never got its id.
pub(super) fn repeat_request(
    record: &PaymentRecord,
    stored: &Value,
) -> Result<CheckoutRequest, PurchaseError> {
    checkout_request(record.order(), record.expected(), stored)
}
