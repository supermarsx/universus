//! What the scheduler does for payments: everything that did not happen while
//! somebody was waiting, and the daily comparison with each gateway (PAY-013).

use std::time::{Duration, Instant};

use adapter_provider_payments::{
    Gateways, Outcome, PaymentError, Provider, RefundReference, RefundRequest, Update,
};
use serde_json::{json, Value};

use super::flow::{lock_order, refund_room};
use super::{parse_provider, PurchaseError};
use crate::Database;

const BATCH: i64 = 20;
/// Disputes can come up to half a year after a payment.
const COMPARED_DAYS: i32 = 180;

/// What one pass did, for the scheduler's log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaymentWork {
    pub notices: usize,
    pub refunds: usize,
    pub orders: usize,
    pub compared: usize,
    /// Payments that were credited although their notice was lost.
    pub completed: usize,
    pub gifts_returned: usize,
    pub failures: usize,
}

impl Database {
    /// One pass. Stops taking up new work when `time` is over; the next pass
    /// goes on. Failures of single items are counted, logged and tried again
    /// later. An error of the database ends the pass.
    pub async fn run_payment_work(
        &self,
        gateways: &Gateways,
        time: Duration,
    ) -> Result<PaymentWork, PurchaseError> {
        let end = Instant::now() + time;
        let mut done = PaymentWork::default();

        for event in self
            .due_payment_ids(
                "UPDATE payment_events SET next_attempt_at = now() + INTERVAL '1 minute'
                 WHERE id IN (
                     SELECT id FROM payment_events
                     WHERE processed_at IS NULL AND next_attempt_at <= now()
                     ORDER BY next_attempt_at, id LIMIT $1 FOR UPDATE SKIP LOCKED)
                 RETURNING id",
            )
            .await?
        {
            if Instant::now() >= end {
                return Ok(done);
            }
            done.notices += 1;
            count(
                &mut done,
                "notice",
                event,
                self.process_payment_notice(gateways, event).await,
            )?;
        }

        for refund in self
            .due_payment_ids(
                "UPDATE payment_refunds SET next_attempt_at = now() + INTERVAL '1 minute'
                 WHERE id IN (
                     SELECT id FROM payment_refunds
                     WHERE state = 'requested' AND next_attempt_at <= now()
                     ORDER BY next_attempt_at, id LIMIT $1 FOR UPDATE SKIP LOCKED)
                 RETURNING id",
            )
            .await?
        {
            if Instant::now() >= end {
                return Ok(done);
            }
            done.refunds += 1;
            count(
                &mut done,
                "refund",
                refund,
                self.send_payment_refund(gateways, refund).await,
            )?;
        }

        for order in self
            .due_payment_ids(
                // Less and less often: after 10, 20, 40 minutes, up to 12 hours.
                "UPDATE payment_orders
                 SET checks = checks + 1,
                     next_check_at = now()
                         + LEAST(720, 10 * POWER(2, LEAST(checks, 10))) * INTERVAL '1 minute'
                 WHERE id IN (
                     SELECT id FROM payment_orders WHERE next_check_at <= now()
                     ORDER BY next_check_at, id LIMIT $1 FOR UPDATE SKIP LOCKED)
                 RETURNING id",
            )
            .await?
        {
            if Instant::now() >= end {
                return Ok(done);
            }
            done.orders += 1;
            let result = self.check_payment_order(gateways, order).await;
            if matches!(&result, Ok(applied) if applied.credit > 0) {
                done.completed += 1;
            }
            count(&mut done, "order", order, result.map(|_| ()))?;
        }

        loop {
            let returned = self.return_expired_gifts(BATCH).await?;
            done.gifts_returned += returned;
            if returned < BATCH as usize || Instant::now() >= end {
                break;
            }
        }

        for gateway in gateways.available() {
            self.compare_payments(gateways, gateway.provider(), end, &mut done)
                .await?;
        }
        Ok(done)
    }

    /// Claims due rows, so that a second scheduler takes others.
    async fn due_payment_ids(&self, claim: &str) -> Result<Vec<i64>, PurchaseError> {
        Ok(self
            .payment_client()
            .await?
            .query(claim, &[&BATCH])
            .await?
            .iter()
            .map(|row| row.get("id"))
            .collect())
    }

    /// Goes on with today's comparison of all orders of the last months.
    async fn compare_payments(
        &self,
        gateways: &Gateways,
        provider: Provider,
        end: Instant,
        done: &mut PaymentWork,
    ) -> Result<(), PurchaseError> {
        let key = provider.as_str();
        while Instant::now() < end {
            // Midnight may pass during the comparison; it counts for its day.
            let (day, through, orders) = {
                let mut client = self.payment_client().await?;
                let transaction = client.transaction().await?;
                transaction
                    .execute(
                        "INSERT INTO payment_reconciliations (provider, day)
                         VALUES ($1, (now() AT TIME ZONE 'UTC')::DATE) ON CONFLICT DO NOTHING",
                        &[&key],
                    )
                    .await?;
                let Some(run) = transaction
                    .query_opt(
                        "SELECT done_through, day::TEXT AS day FROM payment_reconciliations
                         WHERE provider = $1 AND day = (now() AT TIME ZONE 'UTC')::DATE
                           AND finished_at IS NULL FOR UPDATE",
                        &[&key],
                    )
                    .await?
                else {
                    return Ok(());
                };
                let orders: Vec<i64> = transaction
                    .query(
                        "SELECT id FROM payment_orders
                         WHERE provider = $1 AND id > $2 AND checkout_id IS NOT NULL
                           AND created_at > now() - $3 * INTERVAL '1 day'
                           AND (status NOT IN ('expired', 'cancelled')
                                OR created_at > now() - INTERVAL '7 days')
                         ORDER BY id LIMIT $4",
                        &[
                            &key,
                            &run.get::<_, i64>("done_through"),
                            &f64::from(COMPARED_DAYS),
                            &BATCH,
                        ],
                    )
                    .await?
                    .iter()
                    .map(|row| row.get("id"))
                    .collect();
                let through = orders.last().copied();
                // Taken before the work: a crash skips some orders for a day,
                // and an order that always fails stops nobody else.
                transaction
                    .execute(
                        "UPDATE payment_reconciliations
                         SET done_through = COALESCE($2, done_through),
                             finished_at = CASE WHEN $2 IS NULL THEN now() END
                         WHERE provider = $1 AND day = (now() AT TIME ZONE 'UTC')::DATE",
                        &[&key, &through],
                    )
                    .await?;
                transaction.commit().await?;
                (run.get::<_, String>("day"), through, orders)
            };
            if through.is_none() {
                return Ok(());
            }
            let (mut completed, mut failed) = (0, 0);
            for order in &orders {
                done.compared += 1;
                match self.compare_payment(gateways, provider, *order).await {
                    Ok(true) => completed += 1,
                    Ok(false) => {}
                    Err(error @ PurchaseError::Database(_)) => return Err(error),
                    Err(error) => {
                        tracing::warn!(order, %error, "a payment could not be compared");
                        failed += 1;
                    }
                }
            }
            done.completed += completed as usize;
            done.failures += failed as usize;
            self.payment_client()
                .await?
                .execute(
                    "UPDATE payment_reconciliations
                     SET checked = checked + $2, completed = completed + $3, failed = failed + $4
                     WHERE provider = $1 AND day = $5::TEXT::DATE",
                    &[&key, &(orders.len() as i32), &completed, &failed, &day],
                )
                .await?;
        }
        Ok(())
    }

    /// Compares one order. Returns whether a lost payment was credited.
    async fn compare_payment(
        &self,
        gateways: &Gateways,
        provider: Provider,
        order_id: i64,
    ) -> Result<bool, PurchaseError> {
        let subject = format!("order {order_id}");
        let applied = match self.check_payment_order(gateways, order_id).await {
            Err(PurchaseError::Gateway(PaymentError::NotFound(_))) => {
                self.note_payment_difference(
                    provider,
                    Some(order_id),
                    &subject,
                    "missing_at_gateway",
                    &json!({}),
                )
                .await?;
                return Ok(false);
            }
            applied => applied?,
        };
        let is_changed = matches!(
            applied.outcome,
            Outcome::Changed { before, after } if before != after
        );
        if is_changed {
            if let Outcome::Changed { before, after } = applied.outcome {
                self.note_payment_difference(
                    provider,
                    Some(order_id),
                    &subject,
                    "notice_lost",
                    &json!({
                        "before": before.as_str(),
                        "after": after.as_str(),
                        "darkMatter": applied.credit,
                    }),
                )
                .await?;
            }
        }
        Ok(applied.credit > 0)
    }

    /// Records a difference that staff should look at, once while it is open.
    pub(super) async fn note_payment_difference(
        &self,
        provider: Provider,
        order_id: Option<i64>,
        subject: &str,
        kind: &str,
        detail: &Value,
    ) -> Result<(), PurchaseError> {
        tracing::warn!(
            provider = provider.as_str(),
            order_id,
            kind,
            "a payment differs"
        );
        self.payment_client()
            .await?
            .execute(
                "INSERT INTO payment_differences (provider, order_id, subject, kind, detail)
                 VALUES ($1, $2, LEFT($3, 255), $4, $5)
                 ON CONFLICT (provider, subject, kind) WHERE resolved_at IS NULL
                 DO UPDATE SET last_seen_at = now(), detail = EXCLUDED.detail",
                &[&provider.as_str(), &order_id, &subject, &kind, &detail],
            )
            .await?;
        Ok(())
    }

    /// Compares the lines of a gateway's report with our orders (Adyen).
    /// Importing a report again changes nothing.
    pub async fn import_payment_report(
        &self,
        lines: Vec<Update>,
        provider: Provider,
        name: &str,
        staff_id: Option<i32>,
    ) -> Result<PaymentReport, PurchaseError> {
        let mut report = PaymentReport {
            lines: lines.len() as i32,
            changed: 0,
            unknown: 0,
        };
        for line in &lines {
            let Some(order_id) = self.find_payment_order(provider, line.lookup()).await? else {
                report.unknown += 1;
                continue;
            };
            let applied = match self.apply_payment_update(order_id, line, None).await {
                Err(PurchaseError::Refused(_)) => {
                    report.unknown += 1;
                    continue;
                }
                applied => applied?,
            };
            if let Outcome::Changed { before, after } = applied.outcome {
                if before != after || applied.credit != 0 {
                    report.changed += 1;
                    self.note_payment_difference(
                        provider,
                        Some(order_id),
                        &format!("order {order_id}"),
                        "notice_lost",
                        &json!({
                            "report": name,
                            "before": before.as_str(),
                            "after": after.as_str(),
                            "darkMatter": applied.credit,
                        }),
                    )
                    .await?;
                }
            }
        }
        self.payment_client()
            .await?
            .execute(
                "INSERT INTO payment_reports (provider, name, staff_id, lines, changed, unknown)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (provider, name) DO UPDATE
                 SET lines = EXCLUDED.lines, unknown = EXCLUDED.unknown,
                     changed = payment_reports.changed + EXCLUDED.changed,
                     staff_id = EXCLUDED.staff_id, imported_at = now()",
                &[
                    &provider.as_str(),
                    &name,
                    &staff_id,
                    &report.lines,
                    &report.changed,
                    &report.unknown,
                ],
            )
            .await?;
        Ok(report)
    }

    /// Carries out a refund that staff requested. Repeating it is safe: the
    /// gateway knows the reference, and after its memory ends the payment is
    /// read first.
    pub async fn send_payment_refund(
        &self,
        gateways: &Gateways,
        refund_id: i64,
    ) -> Result<(), PurchaseError> {
        let result = self.try_payment_refund(gateways, refund_id).await;
        let Err(error) = &result else {
            return Ok(());
        };
        // After an unreadable answer the refund may have been made. It stays
        // open, and keeps its share of the payment, until that is known.
        let is_passing = matches!(
            error,
            PurchaseError::Database(_)
                | PurchaseError::Refused(_)
                | PurchaseError::Gateway(
                    PaymentError::Unavailable { .. }
                        | PaymentError::PaymentReferenceUnknown
                        | PaymentError::UnexpectedResponse { .. }
                )
        );
        self.payment_client()
            .await?
            .execute(
                "UPDATE payment_refunds
                 SET last_error = LEFT($2, 500), updated_at = now(),
                     state = CASE WHEN $3 THEN state ELSE 'failed' END,
                     next_attempt_at = now()
                         + LEAST(3600, 60 * POWER(2, LEAST(attempts, 10))) * INTERVAL '1 second'
                 WHERE id = $1 AND state = 'requested'",
                &[&refund_id, &error.to_string(), &is_passing],
            )
            .await?;
        result
    }

    /// Staff have to look at Adyen. Until they have resolved this, the refund
    /// counts as made.
    async fn note_unclear_refund(
        &self,
        provider: Provider,
        order_id: i64,
        refund_id: i64,
    ) -> Result<(), PurchaseError> {
        self.note_payment_difference(
            provider,
            Some(order_id),
            &format!("refund {refund_id}"),
            "refund_unclear",
            &json!({}),
        )
        .await
    }

    async fn try_payment_refund(
        &self,
        gateways: &Gateways,
        refund_id: i64,
    ) -> Result<(), PurchaseError> {
        let row = {
            let client = self.payment_client().await?;
            client
                .query_opt(
                    // Counted before the attempt, so that a crash is seen.
                    "UPDATE payment_refunds AS refund SET attempts = refund.attempts + 1
                     FROM payment_orders AS ordered
                     WHERE refund.id = $1 AND refund.state = 'requested'
                       AND ordered.id = refund.order_id
                     RETURNING refund.order_id, refund.amount_minor,
                               refund.attempts - 1 AS attempts,
                               EXTRACT(EPOCH FROM now() - refund.created_at)::BIGINT AS age,
                               ordered.provider",
                    &[&refund_id],
                )
                .await?
        };
        let Some(row) = row else {
            return Ok(());
        };
        let order_id: i64 = row.get("order_id");
        let provider = parse_provider(&row.get::<_, String>("provider"))?;
        let gateway = gateways
            .get(provider)
            .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
        let reference: RefundReference = format!("r{refund_id}").parse()?;
        let is_late =
            row.get::<_, i64>("age") >= provider.idempotency_window().as_secs() as i64 - 300;
        let is_repeated = row.get::<_, i32>("attempts") > 0;
        if is_repeated {
            // An earlier attempt may have reached the gateway. A gateway that
            // cannot answer now decides nothing about the refund.
            let record = self.payment_record(order_id).await?;
            let update = gateway.refresh(&record).await.map_err(|error| {
                tracing::warn!(refund_id, %error, "a refund cannot be looked up");
                PurchaseError::Refused("payment_not_readable")
            })?;
            self.apply_payment_update(order_id, &update, None).await?;
        }
        // Counted again under the lock: a dispute may have come since the
        // refund was requested.
        let room = {
            let mut client = self.payment_client().await?;
            let transaction = client.transaction().await?;
            lock_order(&transaction, order_id).await?;
            let room = refund_room(&*transaction, order_id, Some(refund_id)).await?;
            transaction.commit().await?;
            room.ok_or(PurchaseError::NotFound)?
        };
        let record = room.record;
        let is_known = record
            .refunds()
            .values()
            .any(|refund| refund.reference.as_ref() == Some(&reference));
        if !is_known {
            let has_room = row.get::<_, i64>("amount_minor") <= room.left;
            // Adyen cannot be asked about refunds. A second one must not be
            // risked, nor an earlier attempt forgotten.
            let is_unclear = is_repeated && provider == Provider::Adyen;
            if is_unclear && (is_late || !has_room) {
                self.note_unclear_refund(provider, order_id, refund_id)
                    .await?;
                return Err(PurchaseError::Gateway(PaymentError::NotAllowedNow(
                    "it is not known whether this refund was made; look at Adyen",
                )));
            }
            if !has_room {
                return Err(PurchaseError::Gateway(PaymentError::RefundExceedsPayment));
            }
            let amount =
                adapter_provider_payments::Money::new(row.get("amount_minor"), record.currency())?;
            let update = match gateway
                .refund(&record, &RefundRequest { reference, amount })
                .await
            {
                Err(
                    error @ (PaymentError::Rejected { .. }
                    | PaymentError::CredentialsRejected(_)
                    | PaymentError::NotFound(_)),
                ) if is_unclear => {
                    // Refused now, but the first attempt may have worked.
                    self.note_unclear_refund(provider, order_id, refund_id)
                        .await?;
                    return Err(error.into());
                }
                update => update?,
            };
            self.apply_payment_update(order_id, &update, None).await?;
        }
        self.payment_client()
            .await?
            .execute(
                "UPDATE payment_refunds SET state = 'sent', last_error = NULL, updated_at = now()
                 WHERE id = $1",
                &[&refund_id],
            )
            .await?;
        Ok(())
    }
}

/// What a report changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentReport {
    pub lines: i32,
    /// Orders that a lost notice had left behind.
    pub changed: i32,
    /// Lines about no order of this shard.
    pub unknown: i32,
}

fn count(
    done: &mut PaymentWork,
    what: &str,
    id: i64,
    result: Result<(), PurchaseError>,
) -> Result<(), PurchaseError> {
    match result {
        Err(error @ PurchaseError::Database(_)) => {
            tracing::error!(what, id, %error, "payment work failed");
            Err(error)
        }
        Err(error) => {
            tracing::warn!(what, id, %error, "payment work is tried again later");
            done.failures += 1;
            Ok(())
        }
        Ok(()) => Ok(()),
    }
}
