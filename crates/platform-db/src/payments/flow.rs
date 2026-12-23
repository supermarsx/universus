//! What a gateway says becomes the state of an order and its credit.

use adapter_provider_payments::{
    Gateways, Outcome, PaymentError, PaymentRecord, PaymentStatus, Provider, Update,
};
use game_premium::share_of_pack;
use serde_json::json;
use tokio_postgres::types::Json;
use tokio_postgres::{Row, Transaction};

use super::checkout::{repeat_request, REPEAT_SECONDS};
use super::{decimal_amount, parse_provider, read_record, PaymentOrderRow, PurchaseError};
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
        let mut record = read_record(&row)?;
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
        let record = read_record(&row)?;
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
                return self.expire_payment_order(order_id).await;
            };
            let checkout = gateway
                .create_checkout(&repeat_request(&record, &stored)?)
                .await?;
            self.attach_payment_checkout(order_id, &checkout.checkout_id)
                .await?;
            record = self.payment_record(order_id).await?;
        }
        let update = match gateway.refresh(&record).await {
            Err(PaymentError::NotFound(_)) if record.payment_id().is_none() => {
                return self.expire_payment_order(order_id).await;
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

    /// For a checkout that never came about or that the gateway forgot.
    async fn expire_payment_order(&self, order_id: i64) -> Result<AppliedPayment, PurchaseError> {
        let mut client = self.payment_client().await?;
        let transaction = client.transaction().await?;
        let row = lock_order(&transaction, order_id).await?;
        let mut record = read_record(&row)?;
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

async fn lock_order(transaction: &Transaction<'_>, order_id: i64) -> Result<Row, PurchaseError> {
    transaction
        .query_opt(
            "SELECT id, reference, user_id, dark_matter, amount_minor, status, credited, attention,
                    credit_changes, receipt_sent_at IS NOT NULL AS has_receipt, record,
                    EXTRACT(EPOCH FROM now())::BIGINT AS now,
                    created_at < now() - INTERVAL '35 days' AS is_old
             FROM payment_orders WHERE id = $1 FOR UPDATE",
            &[&order_id],
        )
        .await?
        .ok_or(PurchaseError::NotFound)
}

/// Makes the stored order and the balance agree with the record. The caller
/// holds the lock on the order's row, `row`.
async fn settle_order(
    transaction: &Transaction<'_>,
    row: &Row,
    record: &PaymentRecord,
) -> Result<i32, PurchaseError> {
    let order_id: i64 = row.get("id");
    let user_id: i32 = row.get("user_id");
    let status = record.status();
    let credited: i32 = row.get("credited");
    let due = share_of_pack(
        row.get("dark_matter"),
        record.retained().minor(),
        row.get("amount_minor"),
    );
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
            user_id,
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

    let is_receipt_due = due > 0 && !row.get::<_, bool>("has_receipt");
    if is_receipt_due {
        send_receipt(transaction, row, record).await?;
    } else if difference != 0 || status.as_str() != row.get::<_, String>("status") {
        tell_buyer(transaction, order_id, user_id, status, difference).await?;
    }

    let attention = serde_json::to_value(record.attention())
        .map_err(|error| PurchaseError::Database(error.to_string()))?;
    note_problems(transaction, row, record, &attention).await?;

    // While something can still happen the scheduler asks again; a paid order
    // is left to the daily comparison.
    let is_open = matches!(
        status,
        PaymentStatus::Created | PaymentStatus::Pending | PaymentStatus::Failed
    ) && !row.get::<_, bool>("is_old");
    transaction
        .execute(
            "UPDATE payment_orders
             SET record = $2, status = $3, checkout_id = $4, payment_id = COALESCE($5, payment_id),
                 credited = $6, credit_changes = $7, attention = $8,
                 receipt_sent_at = CASE WHEN $9 THEN now() ELSE receipt_sent_at END,
                 paid_at = CASE WHEN $6 > 0 THEN COALESCE(paid_at, now()) ELSE paid_at END,
                 next_check_at = CASE WHEN $10 THEN now()
                                      WHEN $11 THEN COALESCE(next_check_at, now() + INTERVAL '10 minutes')
                                 END,
                 updated_at = now()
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
                &(record.needs_capture() && !read_record(row)?.needs_capture()),
                &is_open,
            ],
        )
        .await?;
    Ok(difference)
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
) -> Result<(), PurchaseError> {
    let item = format!("{} Dark Matter", row.get::<_, i32>("dark_matter"));
    let amount = decimal_amount(record.expected());
    let currency = record.currency();
    let message = format!("{item} for {amount} {}", currency.code());
    let input = NotificationInput {
        metadata: Some(json!({
            "order": record.order().as_str(),
            "item": item,
            "amount": amount,
            "currency": currency.code(),
            "paidAt": row.get::<_, i64>("now"),
        })),
        ..NotificationInput::new(row.get("user_id"), "purchase_receipt", "Receipt", &message)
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
    let title = match status {
        PaymentStatus::Failed => "A payment failed",
        PaymentStatus::PartlyRefunded => "Part of a purchase was refunded",
        PaymentStatus::Refunded => "A purchase was refunded",
        PaymentStatus::Disputed => "A payment is disputed",
        PaymentStatus::ChargebackWon => "A disputed payment was confirmed",
        PaymentStatus::ChargebackLost => "A disputed payment was taken back",
        PaymentStatus::Paid if credit != 0 => "A purchase was corrected",
        _ => return Ok(()),
    };
    let metadata = json!({
        "event": "order_changed",
        "orderId": order_id,
        "status": status.as_str(),
        "darkMatter": credit,
    });
    Ok(tell(transaction, user_id, title, metadata).await?)
}
