//! Money. What a gateway did after the chosen moment is not undone by a restore,
//! so orders and refunds of that time come back as they were, and the credit
//! follows from them. The credit itself is not copied: it belongs to the game
//! that is gone.

use std::time::Duration;

use adapter_provider_payments::Gateways;
use deadpool_postgres::{Client, Transaction};
use serde_json::{json, Value};

use super::{count, import as import_rows, text, Restore};
use crate::{Database, DbResult};

const COMPARISON: Duration = Duration::from_secs(20 * 60);

pub(super) async fn import(
    transaction: &Transaction<'_>,
    lost: &Client,
    restore: &Restore<'_>,
    todo: &mut Vec<Value>,
) -> DbResult<Value> {
    let since = restore.restored_to;
    for (table, condition) in [
        ("payment_orders", "updated_at >= $1"),
        ("payment_refunds", "updated_at >= $1"),
        (
            "payment_events",
            "GREATEST(received_at, processed_at) >= $1",
        ),
    ] {
        import_rows(transaction, lost, table, &["*"], condition, since).await?;
    }
    // An order of somebody who signed up since has nobody to belong to. Those of
    // somebody who was erased stay with the empty account, as money does.
    let homeless = transaction
        .query(
            "SELECT there.id, there.reference, there.provider, there.payment_id, there.status,
                    there.amount_minor, there.currency::TEXT AS currency
             FROM lost_payment_orders AS there
             WHERE there.user_id NOT IN (SELECT id FROM same_accounts)
               AND NOT EXISTS (SELECT 1 FROM payment_orders AS here WHERE here.id = there.id)
               AND there.status NOT IN ('cancelled', 'expired')
             ORDER BY there.id",
            &[],
        )
        .await
        .map_err(text)?;
    if !homeless.is_empty() {
        let orders: Vec<Value> = homeless
            .iter()
            .map(|row| {
                json!({
                    "reference": row.get::<_, String>("reference"),
                    "provider": row.get::<_, String>("provider"),
                    "paymentId": row.get::<_, Option<String>>("payment_id"),
                    "status": row.get::<_, String>("status"),
                    "amountMinor": row.get::<_, i64>("amount_minor"),
                    "currency": row.get::<_, String>("currency"),
                })
            })
            .collect();
        todo.push(json!({
            "what": "payments_without_account",
            "text": "The accounts of these buyers did not exist at the chosen moment. Refund what \
                     was paid on the pages of the gateway.",
            "count": orders.len(),
            "orders": orders,
        }));
    }

    // `credited` stays what this database really gave.
    let known = count(
        transaction,
        "orders",
        "UPDATE payment_orders AS here
         SET record = there.record, status = there.status, review = there.review,
             reviewed_by = there.reviewed_by, checkout_request = there.checkout_request,
             checkout_started_at = there.checkout_started_at, checkout_id = there.checkout_id,
             payment_id = there.payment_id, attention = there.attention,
             receipt_sent_at = there.receipt_sent_at, paid_at = there.paid_at,
             next_check_at = now(), updated_at = now()
         FROM lost_payment_orders AS there
         WHERE here.id = there.id AND here.reference = there.reference
           -- Repeated, it must not undo what was settled the first time.
           AND here.updated_at < there.updated_at",
    )
    .await?;
    let missing = count(
        transaction,
        "new orders",
        "INSERT INTO payment_orders OVERRIDING SYSTEM VALUE
         SELECT (jsonb_populate_record(NULL::payment_orders, to_jsonb(there)
                 || jsonb_build_object('credited', 0, 'credit_changes', 0, 'next_check_at', now(),
                        'reviewed_by', (SELECT id FROM same_people WHERE id = there.reviewed_by)))).*
         FROM lost_payment_orders AS there
         WHERE there.user_id IN (SELECT id FROM same_accounts)
         ON CONFLICT DO NOTHING",
    )
    .await?;
    let refunds_known = count(
        transaction,
        "refunds",
        "UPDATE payment_refunds AS here
         SET state = there.state, attempts = there.attempts, last_error = there.last_error,
             updated_at = now()
         FROM lost_payment_refunds AS there
         WHERE here.id = there.id AND here.order_id = there.order_id
           AND here.updated_at < there.updated_at",
    )
    .await?;
    let refunds_missing = count(
        transaction,
        "new refunds",
        "INSERT INTO payment_refunds OVERRIDING SYSTEM VALUE
         SELECT (jsonb_populate_record(NULL::payment_refunds, to_jsonb(there)
                 || jsonb_build_object('staff_id',
                        (SELECT id FROM same_people WHERE id = there.staff_id)))).*
         FROM lost_payment_refunds AS there
         WHERE EXISTS (SELECT 1 FROM payment_orders WHERE payment_orders.id = there.order_id)
         ON CONFLICT DO NOTHING",
    )
    .await?;
    let notices = count(
        transaction,
        "notices",
        "INSERT INTO payment_events OVERRIDING SYSTEM VALUE
         SELECT there.* FROM lost_payment_events AS there
         WHERE there.order_id IS NULL
            OR EXISTS (SELECT 1 FROM payment_orders WHERE payment_orders.id = there.order_id)
         ON CONFLICT (provider, event_key) DO UPDATE
         SET processed_at = EXCLUDED.processed_at, outcome = EXCLUDED.outcome,
             order_id = EXCLUDED.order_id, arrivals = EXCLUDED.arrivals",
    )
    .await?;
    let ids: Vec<i64> = transaction
        .query(
            "SELECT id FROM payment_orders WHERE id IN (SELECT id FROM lost_payment_orders)
             ORDER BY id",
            &[],
        )
        .await
        .map_err(text)?
        .iter()
        .map(|row| row.get(0))
        .collect();
    Ok(json!({
        "ordersBroughtUpToDate": known, "ordersAdded": missing,
        "refundsBroughtUpToDate": refunds_known, "refundsAdded": refunds_missing,
        "notices": notices, "orderIds": ids,
    }))
}

/// A refund without an attempt is sent to the gateway at once; with one, the
/// gateway is asked first whether it was made. And today's comparison of all
/// payments starts again.
pub(super) async fn ask_before_paying(transaction: &Transaction<'_>) -> DbResult<()> {
    count(
        transaction,
        "refunds under way",
        "UPDATE payment_refunds SET attempts = GREATEST(attempts, 1), next_attempt_at = now()
         WHERE state = 'requested'",
    )
    .await?;
    count(
        transaction,
        "comparison of payments",
        "DELETE FROM payment_reconciliations WHERE day >= (now() AT TIME ZONE 'UTC')::DATE",
    )
    .await?;
    Ok(())
}

impl Database {
    pub(super) async fn settle_imported_orders(
        &self,
        imported: &Value,
        todo: &mut Vec<Value>,
    ) -> DbResult<Value> {
        let (mut orders, mut dark_matter) = (0, 0);
        for order in imported["orderIds"].as_array().into_iter().flatten() {
            let id = order.as_i64().unwrap_or_default();
            match self.settle_order_again(id).await {
                Ok(0) => {}
                Ok(credit) => {
                    orders += 1;
                    dark_matter += i64::from(credit);
                }
                Err(error) => todo.push(json!({
                    "what": "order_not_settled", "blocks": true, "orderId": id,
                    "text": error.to_string(),
                })),
            }
        }
        Ok(json!({ "orders": orders, "darkMatter": dark_matter }))
    }

    /// The daily comparison with the gateways, whole and now.
    pub(super) async fn compare_all_payments(
        &self,
        gateways: &Gateways,
        todo: &mut Vec<Value>,
    ) -> DbResult<Value> {
        let providers: Vec<&str> = gateways
            .available()
            .map(|gateway| gateway.provider().as_str())
            .collect();
        if providers.is_empty() {
            return Ok(json!("no gateway is configured"));
        }
        let work = self
            .run_payment_work(gateways, COMPARISON)
            .await
            .map_err(|error| error.to_string())?;
        let open: Vec<String> = self
            .recovery_client()
            .await?
            .query(
                "SELECT provider FROM unnest($1::TEXT[]) AS provider
                 WHERE NOT EXISTS (SELECT 1 FROM payment_reconciliations AS run
                                   WHERE run.provider = provider.provider
                                     AND run.day = (now() AT TIME ZONE 'UTC')::DATE
                                     AND run.finished_at IS NOT NULL)",
                &[&providers],
            )
            .await
            .map_err(text)?
            .iter()
            .map(|row| row.get(0))
            .collect();
        if !open.is_empty() || work.failures > 0 {
            todo.push(json!({
                "what": "payments_not_compared",
                "text": "Not every payment could be compared with its gateway. The scheduler goes \
                         on with it. Make no refunds until the page Payments shows today's \
                         comparison as finished.",
                "providers": open,
                "failures": work.failures,
            }));
        }
        Ok(json!({
            "compared": work.compared, "completed": work.completed, "refunds": work.refunds,
            "notices": work.notices, "failures": work.failures,
        }))
    }
}
