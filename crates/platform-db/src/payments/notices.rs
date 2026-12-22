//! The inbox of notices from gateways.

use std::time::{Duration, SystemTime};

use adapter_provider_payments::{
    Gateways, Lookup, Notice, PaymentError, PaymentGateway, Provider, WebhookRequest,
};
use tokio_postgres::types::Json;

use super::{parse_provider, PurchaseError};
use crate::Database;

/// Gateways give up on an answer after 10 to 15 seconds.
const PROCESSING_TIME: Duration = Duration::from_secs(5);

/// Why a webhook is not accepted, as an HTTP status. With 503 the gateway
/// sends it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebhookRefusal {
    pub status: u16,
}

/// Takes a webhook in: checks that it is authentic, finds the shard of its
/// order among `databases`, stores it there and processes it at once. What
/// fails after it was stored is left to the scheduler.
pub async fn receive_payment_webhook(
    databases: &[Database],
    gateways: &Gateways,
    provider: Provider,
    request: WebhookRequest<'_>,
) -> Result<(), WebhookRefusal> {
    let refuse = |status: u16, reason: &dyn std::fmt::Display| {
        // The reason never contains a secret or the text of the notice.
        tracing::warn!(provider = provider.as_str(), status, %reason, "a payment webhook was refused");
        WebhookRefusal { status }
    };
    let gateway = gateways
        .get(provider)
        .map_err(|_| refuse(404, &"the gateway is off"))?;
    let notices = gateway
        .verify_webhook(request, SystemTime::now())
        .await
        .map_err(|error| refuse(error.http_status(), &error))?;
    let mut stored = Vec::new();
    for notice in notices {
        let places = place(databases, &**gateway, &notice)
            .await
            .map_err(|error| refuse(503, &error))?;
        for (database, order_id) in places {
            let event = database
                .store_payment_notice(&notice, order_id)
                .await
                .map_err(|error| refuse(503, &error))?;
            match event {
                // Reports are long; the scheduler reads them.
                Some(event) if notice.report().is_none() => stored.push((database, event)),
                Some(_) => {}
                None => tracing::info!(
                    provider = provider.as_str(),
                    "a payment notice arrived again"
                ),
            }
        }
    }
    let processing = async {
        for (database, event) in stored {
            if let Err(error) = database.process_payment_notice(gateways, event).await {
                tracing::warn!(event, %error, "a payment notice is tried again later");
            }
        }
    };
    if tokio::time::timeout(PROCESSING_TIME, processing)
        .await
        .is_err()
    {
        tracing::warn!("processing a payment notice took too long; the scheduler goes on");
    }
    Ok(())
}

/// Where a notice belongs: the shard of its order; every shard for a report;
/// nowhere if it has nothing to do with us.
async fn place<'a>(
    databases: &'a [Database],
    gateway: &dyn PaymentGateway,
    notice: &Notice,
) -> Result<Vec<(&'a Database, Option<i64>)>, PurchaseError> {
    if notice.report().is_some() {
        return Ok(databases.iter().map(|database| (database, None)).collect());
    }
    let provider = gateway.provider();
    if let Some(place) = find_shard(databases, provider, notice.lookup()).await? {
        return Ok(vec![place]);
    }
    if provider == Provider::Mollie {
        // Anybody can send an id here, so nobody asks Mollie about a strange
        // one. It may belong to a checkout whose id is not stored yet.
        for database in databases {
            if database.awaits_payment_checkout(provider).await? {
                return Err(PurchaseError::Refused("a checkout is being made"));
            }
        }
        return Ok(Vec::new());
    }
    let Some(update) = gateway.resolve(notice).await? else {
        return Ok(Vec::new());
    };
    if let Some(place) = find_shard(databases, provider, update.lookup()).await? {
        return Ok(vec![place]);
    }
    let is_own = update
        .lookup()
        .order
        .as_ref()
        .is_some_and(|order| is_own_reference(order.as_str()));
    // One of ours that is nowhere: staff should know.
    Ok(databases
        .first()
        .filter(|_| is_own)
        .map(|database| (database, None))
        .into_iter()
        .collect())
}

async fn find_shard<'a>(
    databases: &'a [Database],
    provider: Provider,
    lookup: &Lookup,
) -> Result<Option<(&'a Database, Option<i64>)>, PurchaseError> {
    let mut failure = None;
    for database in databases {
        match database.find_payment_order(provider, lookup).await {
            Ok(Some(order)) => return Ok(Some((database, Some(order)))),
            Ok(None) => {}
            Err(error) => failure = Some(error),
        }
    }
    // The order may be on the shard that did not answer.
    failure.map_or(Ok(None), Err)
}

/// `u<universe>-<24 hexadecimal digits>`, as `create_payment_order` makes it.
fn is_own_reference(reference: &str) -> bool {
    reference
        .strip_prefix('u')
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(universe, random)| {
            universe.parse::<i64>().is_ok()
                && random.len() == 24
                && random.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

/// Two notices with this key are the same notice. Mollie sends only the id of
/// a payment, so every arrival there means that something changed.
fn event_key(notice: &Notice) -> String {
    match notice.event_key() {
        Some(key) => key.to_owned(),
        None => {
            let lookup = notice.lookup();
            let id = lookup.payment_id.as_ref().or(lookup.checkout_id.as_ref());
            format!("payment:{}", id.map_or("", String::as_str))
        }
    }
}

impl Database {
    /// The order that a notice is about, if it is on this shard.
    pub async fn find_payment_order(
        &self,
        provider: Provider,
        lookup: &Lookup,
    ) -> Result<Option<i64>, PurchaseError> {
        let row = self
            .payment_client()
            .await?
            .query_opt(
                "SELECT id FROM payment_orders
                 WHERE provider = $1
                   AND (reference = $2
                        OR ($2::TEXT IS NULL AND (checkout_id = $3 OR payment_id = $4)))
                 ORDER BY id LIMIT 1",
                &[
                    &provider.as_str(),
                    &lookup.order.as_ref().map(|order| order.as_str()),
                    &lookup.checkout_id,
                    &lookup.payment_id,
                ],
            )
            .await?;
        Ok(row.map(|row| row.get("id")))
    }

    /// Whether a checkout at this gateway is being made right now. Its first
    /// notice can be faster than the answer that names it.
    pub async fn awaits_payment_checkout(&self, provider: Provider) -> Result<bool, PurchaseError> {
        Ok(self
            .payment_client()
            .await?
            .query_one(
                "SELECT EXISTS (
                     SELECT 1 FROM payment_orders
                     WHERE provider = $1 AND checkout_id IS NULL AND status = 'created'
                       AND checkout_started_at > now() - INTERVAL '15 minutes'
                 ) AS waits",
                &[&provider.as_str()],
            )
            .await?
            .get("waits"))
    }

    /// Stores a verified notice before the gateway gets its answer. Returns
    /// its id, or `None` if it was processed before.
    pub async fn store_payment_notice(
        &self,
        notice: &Notice,
        order_id: Option<i64>,
    ) -> Result<Option<i64>, PurchaseError> {
        let row = self
            .payment_client()
            .await?
            .query_one(
                "INSERT INTO payment_events AS known (provider, event_key, notice, order_id)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (provider, event_key) DO UPDATE
                 SET arrivals = known.arrivals + 1,
                     processed_at = CASE WHEN $5 THEN NULL ELSE known.processed_at END,
                     next_attempt_at = CASE WHEN $5 THEN now() ELSE known.next_attempt_at END
                 RETURNING id, processed_at IS NOT NULL AS done",
                &[
                    &notice.provider().as_str(),
                    &event_key(notice),
                    &Json(notice),
                    &order_id,
                    &notice.event_key().is_none(),
                ],
            )
            .await?;
        Ok((!row.get::<_, bool>("done")).then(|| row.get("id")))
    }

    /// Processes a stored notice. If that fails, the scheduler tries again.
    pub async fn process_payment_notice(
        &self,
        gateways: &Gateways,
        event_id: i64,
    ) -> Result<(), PurchaseError> {
        let result = self.try_payment_notice(gateways, event_id).await;
        if let Err(error) = &result {
            self.payment_client()
                .await?
                .execute(
                    "UPDATE payment_events
                     SET attempts = attempts + 1, last_error = LEFT($2, 500),
                         next_attempt_at = now()
                             + LEAST(3600, 15 * POWER(2, LEAST(attempts, 10)))
                               * INTERVAL '1 second'
                     WHERE id = $1 AND processed_at IS NULL",
                    &[&event_id, &error.to_string()],
                )
                .await?;
        }
        result
    }

    async fn try_payment_notice(
        &self,
        gateways: &Gateways,
        event_id: i64,
    ) -> Result<(), PurchaseError> {
        let (notice, arrivals, provider) = {
            let row = self
                .payment_client()
                .await?
                .query_opt(
                    "SELECT provider, notice, arrivals FROM payment_events
                     WHERE id = $1 AND processed_at IS NULL",
                    &[&event_id],
                )
                .await?;
            let Some(row) = row else {
                return Ok(());
            };
            (
                row.try_get::<_, Json<Notice>>("notice")?.0,
                row.get::<_, i32>("arrivals"),
                parse_provider(&row.get::<_, String>("provider"))?,
            )
        };
        let gateway = gateways
            .get(provider)
            .map_err(|_| PurchaseError::Refused("provider_unavailable"))?;
        if let Some(report) = notice.report() {
            self.import_payment_report(gateway.report(report).await?, provider, report, None)
                .await?;
            return self
                .close_payment_notice(event_id, arrivals, "report")
                .await;
        }
        let Some(update) = gateway.resolve(&notice).await? else {
            return self
                .close_payment_notice(event_id, arrivals, "not_ours")
                .await;
        };
        let Some(order_id) = self.find_payment_order(provider, update.lookup()).await? else {
            self.note_payment_difference(
                provider,
                None,
                update
                    .lookup()
                    .payment_id
                    .as_deref()
                    .or(update.lookup().checkout_id.as_deref())
                    .unwrap_or("unknown"),
                "unknown_order",
                &serde_json::json!({ "event": event_key(&notice) }),
            )
            .await?;
            return self
                .close_payment_notice(event_id, arrivals, "unknown_order")
                .await;
        };
        let applied = match self
            .apply_payment_update(order_id, &update, Some((event_id, arrivals)))
            .await
        {
            Err(PurchaseError::Refused("another_payment")) => {
                self.note_payment_difference(
                    provider,
                    Some(order_id),
                    &format!("order {order_id}"),
                    "another_payment",
                    &serde_json::json!({ "event": event_key(&notice) }),
                )
                .await?;
                return self
                    .close_payment_notice(event_id, arrivals, "another_payment")
                    .await;
            }
            applied => applied?,
        };
        // The notice is done. The order remembers that a capture is due, so an
        // error here loses nothing.
        match self
            .capture_if_approved(gateways, provider, order_id, applied)
            .await
        {
            Err(PurchaseError::Gateway(PaymentError::Unavailable { .. })) => Ok(()),
            result => result.map(|_| ()),
        }
    }

    async fn close_payment_notice(
        &self,
        event_id: i64,
        arrivals: i32,
        outcome: &str,
    ) -> Result<(), PurchaseError> {
        self.payment_client()
            .await?
            .execute(
                "UPDATE payment_events
                 SET processed_at = now(), outcome = $3, last_error = NULL
                 WHERE id = $1 AND arrivals = $2",
                &[&event_id, &arrivals, &outcome],
            )
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::is_own_reference;

    #[test]
    fn only_our_references_are_missed() {
        assert!(is_own_reference("u12-0f8fad5bd9cb469fa1657086"));
        for other in ["", "order-7", "u12-0f8f", "ux-0f8fad5bd9cb469fa1657086"] {
            assert!(!is_own_reference(other), "{other}");
        }
    }
}
