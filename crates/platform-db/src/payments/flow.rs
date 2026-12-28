//! What a gateway says becomes the state of an order and its credit.

use adapter_provider_payments::{
    Gateways, Outcome, PaymentError, PaymentRecord, PaymentStatus, Provider, Update,
};
use game_premium::share_of_pack;
use serde_json::json;
use tokio_postgres::types::Json;
use tokio_postgres::{GenericClient, Row, Transaction};

use super::checkout::{repeat_request, REPEAT_SECONDS};
use super::{decimal_amount, parse_provider, read_order_record, PaymentOrderRow, PurchaseError};
use crate::premium::{post_entry, tell, NewEntry};
use crate::{notify, Database, NotificationInput};

/// What an update did to its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedPayment {
    pub outcome: Outcome,
    /// Dark Matter given, or taken if negative.
    pub credit: i32,
}

impl AppliedPayment {
    pub(super) fn key(&self) -> &'static str {
        match self.outcome {
            Outcome::Changed { .. } => "changed",
            Outcome::Unchanged => "unchanged",
            Outcome::Replayed => "replayed",
            Outcome::Stale => "stale",
        }
    }
}

impl Database {
    /// Applies a verified update to an order, corrects the credit, and marks
    /// the notice (its id and arrival) as processed, all in one transaction.
    pub(super) async fn apply_payment_update(
        &self,
        order_id: i64,
        update: &Update,
        event: Option<(i64, i32)>,
    ) -> Result<AppliedPayment, PurchaseError> {
        let mut client = self.payment_client().await?;
        let transaction = client.transaction().await?;
        let row = lock_order(&transaction, order_id).await?;
        let mut record = read_order_record(&row)?;
        let outcome = record.apply(update).map_err(|error| {
            tracing::warn!(order_id, %error, "a payment update does not fit its order");
            PurchaseError::Refused("another_payment")
        })?;
        let credit = settle_order(&transaction, &row, &record).await?;
        let applied = AppliedPayment { outcome, credit };
        if let Some((event_id, arrivals)) = event {
            // A further arrival of the same notice is processed once more.
            transaction
                .execute(
                    "UPDATE payment_events
                     SET processed_at = now(), outcome = $3, order_id = $4, last_error = NULL
                     WHERE id = $1 AND arrivals = $2",
                    &[&event_id, &arrivals, &applied.key(), &order_id],
                )
                .await?;
        }
        transaction.commit().await?;
        if let Outcome::Changed { before, after } = outcome {
            tracing::info!(
                order_id,
                credit,
                before = before.as_str(),
                after = after.as_str(),
                "a payment changed"
            );
        }
        Ok(applied)
    }

    /// Makes the credit agree with the stored record, for an order that a restore
    /// brought back. Returns the Dark Matter given or taken.
    pub(crate) async fn settle_order_again(&self, order_id: i64) -> Result<i32, PurchaseError> {
        let mut client = self.payment_client().await?;
        let transaction = client.transaction().await?;
        let row = lock_order(&transaction, order_id).await?;
        let record = read_order_record(&row)?;
        let credit = settle_order(&transaction, &row, &record).await?;
        transaction.commit().await?;
        Ok(credit)
    }

    /// Asks the gateway about an order and brings it up to date. This is how
    /// an order recovers from a lost notice or a crash.
    pub async fn check_payment_order(
        &self,
        gateways: &Gateways,
        order_id: i64,
    ) -> Result<AppliedPayment, PurchaseError> {
        let (provider, stored, may_repeat) = {
            let client = self.payment_client().await?;
            let row = client
                .query_opt(
                    "SELECT provider, checkout_request,
                            COALESCE(checkout_started_at > now() - $2 * INTERVAL '1 second', FALSE)
                                AS repeatable
                     FROM payment_orders WHERE id = $1",
                    &[&order_id, &(REPEAT_SECONDS as f64)],
                )
                .await?
                .ok_or(PurchaseError::NotFound)?;
            client
                .execute(
                    "UPDATE payment_orders SET checked_at = now() WHERE id = $1",
                    &[&order_id],
                )
                .await?;
            (
                parse_provider(&row.get::<_, String>("provider"))?,
                row.get::<_, Option<serde_json::Value>>("checkout_request"),
                row.get::<_, bool>("repeatable"),
            )
        };
        let mut record = self.payment_record(order_id).await?;
        let gateway = gateways
            .get(provider)
            .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
        if record.checkout_id().is_none() {
            // The process may have ended between the gateway's answer and
            // storing its id. Asking again gives the same checkout.
            let Some(stored) = stored.filter(|_| may_repeat) else {
                return self.expire_payment_order(order_id, None).await;
            };
            let checkout = match gateway
                .create_checkout(&repeat_request(&record, &stored)?)
                .await
            {
                // There is no page, so none has to be closed.
                Err(PaymentError::Rejected { .. }) if record.has_ended() => {
                    return self.expire_payment_order(order_id, None).await;
                }
                checkout => checkout?,
            };
            self.attach_payment_checkout(order_id, &checkout.checkout_id)
                .await?;
            record = self.payment_record(order_id).await?;
        }
        if record.has_ended() && record.can_still_be_paid() {
            return self.close_payment_page(gateways, order_id).await;
        }
        let update = match gateway.refresh(&record).await {
            Err(PaymentError::NotFound(_)) if record.payment_id().is_none() => {
                return self
                    .expire_payment_order(order_id, record.checkout_id())
                    .await;
            }
            update => update?,
        };
        let applied = self.apply_payment_update(order_id, &update, None).await?;
        self.capture_if_approved(gateways, provider, order_id, applied)
            .await
    }

    /// The buyer is back and wants to know. Asks the gateway if the order is
    /// open and nobody asked in the last seconds.
    pub async fn check_own_payment_order(
        &self,
        gateways: &Gateways,
        user_id: i32,
        order_id: i64,
    ) -> Result<PaymentOrderRow, PurchaseError> {
        let is_due = self
            .payment_client()
            .await?
            .query_opt(
                "UPDATE payment_orders SET checked_at = now()
                 WHERE id = $1 AND user_id = $2 AND status IN ('created', 'pending', 'failed')
                   AND checkout_id IS NOT NULL
                   AND (checked_at IS NULL OR checked_at < now() - INTERVAL '5 seconds')
                 RETURNING id",
                &[&order_id, &user_id],
            )
            .await?
            .is_some();
        if is_due {
            self.check_payment_order(gateways, order_id).await?;
        }
        self.payment_order(user_id, order_id).await
    }

    /// Collects the money of an order that the buyer has approved (PayPal).
    pub(super) async fn capture_if_approved(
        &self,
        gateways: &Gateways,
        provider: Provider,
        order_id: i64,
        applied: AppliedPayment,
    ) -> Result<AppliedPayment, PurchaseError> {
        let record = self.payment_record(order_id).await?;
        if !record.needs_capture() {
            return Ok(applied);
        }
        let gateway = gateways
            .get(provider)
            .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
        let update = gateway.capture(&record).await?;
        self.apply_payment_update(order_id, &update, None).await
    }

    /// Closes the page of an order that ended while the gateway made it. Until
    /// that has worked, the scheduler tries again.
    pub(super) async fn close_payment_page(
        &self,
        gateways: &Gateways,
        order_id: i64,
    ) -> Result<AppliedPayment, PurchaseError> {
        let record = self.payment_record(order_id).await?;
        let gateway = gateways
            .get(record.provider())
            .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
        let update = match gateway.cancel_checkout(&record).await {
            Err(PaymentError::NotFound(_)) => {
                return self
                    .expire_payment_order(order_id, record.checkout_id())
                    .await;
            }
            // The buyer was faster.
            Err(PaymentError::NotAllowedNow(_)) => gateway.refresh(&record).await?,
            update => update?,
        };
        self.apply_payment_update(order_id, &update, None).await
    }

    /// Gives up an order that has no page yet. `false` if it has one by now.
    pub(super) async fn cancel_unopened_order(&self, order_id: i64) -> Result<bool, PurchaseError> {
        let mut client = self.payment_client().await?;
        let transaction = client.transaction().await?;
        let row = lock_order(&transaction, order_id).await?;
        let mut record = read_order_record(&row)?;
        if record.checkout_id().is_some() {
            return Ok(false);
        }
        // It may have ended already, or be paid: Adyen's notice does not name
        // the page.
        if !matches!(
            record.status(),
            PaymentStatus::Created | PaymentStatus::Pending | PaymentStatus::Failed
        ) {
            return Ok(true);
        }
        // The gateway may be making the page right now. Whoever gets its
        // answer closes it; if nobody does, the scheduler.
        record.mark_cancelled(row.get("has_started"));
        settle_order(&transaction, &row, &record).await?;
        transaction
            .execute(
                "UPDATE payment_orders
                 SET checks = 0, next_check_at = now() + INTERVAL '1 minute'
                 WHERE id = $1 AND can_be_paid",
                &[&order_id],
            )
            .await?;
        transaction.commit().await?;
        Ok(true)
    }

    /// For a checkout that never came about or that the gateway forgot. `seen`
    /// is the checkout that was asked for: if the order has another one by
    /// now, nothing is known about that.
    async fn expire_payment_order(
        &self,
        order_id: i64,
        seen: Option<&str>,
    ) -> Result<AppliedPayment, PurchaseError> {
        let mut client = self.payment_client().await?;
        let transaction = client.transaction().await?;
        let row = lock_order(&transaction, order_id).await?;
        let mut record = read_order_record(&row)?;
        if record.checkout_id() != seen {
            return Ok(AppliedPayment {
                outcome: Outcome::Stale,
                credit: 0,
            });
        }
        let before = record.status();
        record.mark_expired();
        let credit = settle_order(&transaction, &row, &record).await?;
        transaction.commit().await?;
        Ok(AppliedPayment {
            outcome: Outcome::Changed {
                before,
                after: record.status(),
            },
            credit,
        })
    }
}

/// What can still be given back of an order.
pub(crate) struct RefundRoom {
    pub record: PaymentRecord,
    pub status: String,
    pub left: i64,
}

/// Counts what was paid, less disputes and all refunds, those too that wait or
/// of which nobody knows whether they were made. `except` leaves one out.
///
/// To decide with it, lock the order in a statement before this one. A lock in
/// the same statement does not help: what others did while it waited for the
/// lock would be missing from the sum.
pub(crate) async fn refund_room(
    client: &(impl GenericClient + Sync),
    order_id: i64,
    except: Option<i64>,
) -> Result<Option<RefundRoom>, PurchaseError> {
    let Some(order) = client
        .query_opt(
            "SELECT record, status, can_be_paid FROM payment_orders WHERE id = $1",
            &[&order_id],
        )
        .await?
    else {
        return Ok(None);
    };
    let record = read_order_record(&order)?;
    let mut left = record.refundable().minor();
    for refund in client
        .query(
            "SELECT refund.id, refund.amount_minor FROM payment_refunds AS refund
             WHERE refund.order_id = $1 AND refund.id IS DISTINCT FROM $2
               AND (refund.state <> 'failed' OR EXISTS (
                   SELECT 1 FROM payment_differences AS unclear
                   WHERE unclear.order_id = refund.order_id AND unclear.kind = 'refund_unclear'
                     AND unclear.subject = 'refund ' || refund.id
                     AND unclear.resolved_at IS NULL))",
            &[&order_id, &except],
        )
        .await?
    {
        // What the gateway has told us is in the record already.
        let reference = format!("r{}", refund.get::<_, i64>("id"));
        let is_known = record
            .refunds()
            .values()
            .filter_map(|known| known.reference.as_ref())
            .any(|known| known.as_str() == reference);
        if !is_known {
            left -= refund.get::<_, i64>("amount_minor");
        }
    }
    Ok(Some(RefundRoom {
        record,
        status: order.get("status"),
        left,
    }))
}

pub(super) async fn lock_order(
    transaction: &Transaction<'_>,
    order_id: i64,
) -> Result<Row, PurchaseError> {
    transaction
        .query_opt(
            "SELECT id, reference, user_id, universe_id, terms->>'giftMode' AS gift_mode,
                    dark_matter, amount_minor, status, credited, attention,
                    credit_changes, receipt_sent_at IS NOT NULL AS has_receipt, record,
                    can_be_paid, checkout_started_at IS NOT NULL AS has_started,
                    unix_seconds(now()) AS now,
                    terms AS checkout_terms, unix_seconds(created_at) AS placed_at,
                    created_at < now() - INTERVAL '35 days' AS is_old
             FROM payment_orders WHERE id = $1 FOR UPDATE",
            &[&order_id],
        )
        .await?
        .ok_or(PurchaseError::NotFound)
}

/// Makes the stored order and the balance agree with the record. The caller
/// holds the lock on the order's row, `row`.
pub(super) async fn settle_order(
    transaction: &Transaction<'_>,
    row: &Row,
    record: &PaymentRecord,
) -> Result<i32, PurchaseError> {
    let order_id: i64 = row.get("id");
    let user_id: i32 = row.get("user_id");
    let status = record.status();
    let credited: i32 = row.get("credited");
    let lost_price = lost_discount(transaction, order_id).await?;
    let price = lost_price.unwrap_or(row.get("amount_minor"));
    let purchased = share_of_pack(row.get("dark_matter"), record.retained().minor(), price);
    let recipient = super::gifts::recipient(transaction, row, record).await?;
    let due = if recipient.is_some() { purchased } else { 0 };
    let difference = due - credited;
    let mut changes: i32 = row.get("credit_changes");
    if difference != 0 {
        changes += 1;
        let kind = match status {
            _ if changes == 1 => "purchase",
            PaymentStatus::Disputed
            | PaymentStatus::ChargebackLost
            | PaymentStatus::ChargebackWon => "purchase_dispute",
            _ => "purchase_refund",
        };
        let reference = format!("{}:{changes}", record.order().as_str());
        let entry = NewEntry {
            user_id: recipient
                .ok_or_else(|| PurchaseError::Database("missing gift recipient".into()))?,
            amount: difference,
            kind,
            reference: Some(&reference),
            note: None,
            staff_id: None,
        };
        if post_entry(transaction, &entry).await?.is_none() {
            return Err(PurchaseError::Database(format!(
                "the ledger has {reference} already"
            )));
        }
    }

    let is_receipt_due = purchased > 0 && !row.get::<_, bool>("has_receipt");
    if is_receipt_due {
        let bought = share_of_pack(row.get("dark_matter"), record.expected().minor(), price);
        send_receipt(transaction, row, record, bought).await?;
    } else if (recipient == Some(user_id) && difference != 0)
        || status.as_str() != row.get::<_, String>("status")
    {
        tell_buyer(transaction, order_id, user_id, status, difference).await?;
    }

    let mut attention = serde_json::to_value(record.attention())
        .map_err(|error| PurchaseError::Database(error.to_string()))?;
    if let (Some(_), true, Some(problems)) = (lost_price, changes > 0, attention.as_array_mut()) {
        problems.push("discount_lost".into());
    }
    note_problems(transaction, row, record, &attention).await?;

    // While something can still happen the scheduler asks again; a paid order
    // is left to the daily comparison.
    let is_old: bool = row.get("is_old");
    let can_be_paid = record.can_still_be_paid() && !is_old;
    let is_open = can_be_paid
        || !is_old
            && matches!(
                status,
                PaymentStatus::Created | PaymentStatus::Pending | PaymentStatus::Failed
            );
    transaction
        .execute(
            "UPDATE payment_orders
             SET record = $2, status = $3, checkout_id = $4, payment_id = COALESCE($5, payment_id),
                 credited = $6, credit_changes = $7, attention = $8,
                 receipt_sent_at = CASE WHEN $9 THEN now() ELSE receipt_sent_at END,
                 paid_at = CASE WHEN $9 THEN COALESCE(paid_at, now()) ELSE paid_at END,
                 next_check_at = CASE WHEN $10 THEN now()
                                      WHEN $11 THEN COALESCE(next_check_at, now() + INTERVAL '10 minutes')
                                 END,
                 can_be_paid = $12, updated_at = now()
             WHERE id = $1",
            &[
                &order_id,
                &Json(record),
                &status.as_str(),
                &record.checkout_id(),
                &record.payment_id(),
                &due,
                &changes,
                &attention,
                &is_receipt_due,
                &(record.needs_capture() && !read_order_record(row)?.needs_capture()),
                &is_open,
                &can_be_paid,
            ],
        )
        .await?;
    Ok(difference)
}

/// The regular price of an order whose code or piece of a sale was given back
/// before the money came. Somebody else may have it by now, so the money buys
/// what it is worth without the discount.
async fn lost_discount(
    transaction: &Transaction<'_>,
    order_id: i64,
) -> Result<Option<i64>, PurchaseError> {
    Ok(transaction
        .query_opt(
            "SELECT state, regular_price FROM shop_discount_uses WHERE order_id = $1 FOR UPDATE",
            &[&order_id],
        )
        .await?
        .filter(|taken| taken.get::<_, String>("state") == "released")
        .and_then(|taken| taken.get("regular_price")))
}

/// Puts what is new to look at on the list of staff.
async fn note_problems(
    transaction: &Transaction<'_>,
    row: &Row,
    record: &PaymentRecord,
    attention: &serde_json::Value,
) -> Result<(), PurchaseError> {
    let known: serde_json::Value = row.get("attention");
    let is_known = |problem| {
        known
            .as_array()
            .is_some_and(|known| known.contains(problem))
    };
    for problem in attention
        .as_array()
        .into_iter()
        .flatten()
        .filter(|problem| !is_known(problem))
    {
        let kind = problem.as_str().unwrap_or("unknown_provider_state");
        let order_id: i64 = row.get("id");
        tracing::warn!(order_id, kind, "a payment needs attention");
        transaction
            .execute(
                "INSERT INTO payment_differences (provider, order_id, subject, kind, detail)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (provider, subject, kind) WHERE resolved_at IS NULL
                 DO UPDATE SET last_seen_at = now(), detail = EXCLUDED.detail",
                &[
                    &record.provider().as_str(),
                    &order_id,
                    &format!("order {order_id}"),
                    &kind,
                    &json!({ "problem": problem }),
                ],
            )
            .await?;
    }
    Ok(())
}

/// The receipt for an own purchase always goes out by email (PAY-020).
async fn send_receipt(
    transaction: &Transaction<'_>,
    row: &Row,
    record: &PaymentRecord,
    dark_matter: i32,
) -> Result<(), PurchaseError> {
    let item = format!("{dark_matter} Dark Matter");
    let amount = decimal_amount(record.expected());
    let currency = record.currency();
    let acceptance = super::PaymentAcceptance::read(row);
    let input = NotificationInput {
        metadata: Some(json!({
            "event": "purchase_receipt",
            "order": record.order().as_str(),
            "item": item,
            "darkMatter": dark_matter,
            "amount": amount,
            "currency": currency.code(),
            "paidAt": row.get::<_, i64>("now"),
            "acceptedTerms": acceptance.accepted_terms,
            "termsVersion": acceptance.terms_version,
            "immediateDelivery": acceptance.immediate_delivery,
            "acceptedAt": acceptance.accepted_at,
        })),
        ..NotificationInput::of(row.get("user_id"), "purchase_receipt")
    };
    notify(transaction, &input).await?;
    Ok(())
}

async fn tell_buyer(
    transaction: &Transaction<'_>,
    order_id: i64,
    user_id: i32,
    status: PaymentStatus,
    credit: i32,
) -> Result<(), PurchaseError> {
    let is_news = match status {
        PaymentStatus::Failed
        | PaymentStatus::PartlyRefunded
        | PaymentStatus::Refunded
        | PaymentStatus::Disputed
        | PaymentStatus::ChargebackWon
        | PaymentStatus::ChargebackLost => true,
        PaymentStatus::Paid => credit != 0,
        _ => false,
    };
    if !is_news {
        return Ok(());
    }
    let metadata = json!({
        "event": "order_changed",
        "orderId": order_id,
        "status": status.as_str(),
        "darkMatter": credit,
    });
    Ok(tell(transaction, user_id, metadata).await?)
}
