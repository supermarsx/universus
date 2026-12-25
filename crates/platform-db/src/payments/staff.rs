//! What staff see of payments. Changes are in `admin/payments.rs`.

use adapter_provider_payments::{Gateways, Provider};
use serde_json::{json, Value};

use super::checkout::{read_limits, read_packs};
use super::flow::refund_room;
use super::{
    gateway_problem, mode_key, PaymentLimit, PaymentOrderRow, PaymentPack, PaymentSettings,
    PurchaseError, ORDER_COLUMNS,
};
use crate::premium::{PremiumItem, ITEM_COLUMNS};
use crate::{older_than, Database};

/// Which orders to list. `None` does not restrict.
#[derive(Debug, Clone, Default)]
pub struct PaymentOrderFilter {
    pub universes: Option<Vec<i64>>,
    pub user_id: Option<i32>,
    pub status: Option<String>,
    pub review: Option<String>,
    pub provider: Option<String>,
    /// Our reference, or an id of the gateway.
    pub reference: Option<String>,
    /// Only orders with something to look at.
    pub attention: bool,
    pub before: Option<i64>,
    pub limit: i64,
}

#[derive(Debug, Clone)]
pub struct PaymentConfiguration {
    pub settings: PaymentSettings,
    pub packs: Vec<PaymentPack>,
    pub limits: Vec<PaymentLimit>,
    pub items: Vec<PremiumItem>,
}

/// Each gateway with its mode, or why it is off (PAY-002).
pub fn payment_gateway_states(gateways: &Gateways) -> Value {
    Provider::ALL
        .into_iter()
        .map(|provider| {
            json!({
                "provider": provider.as_str(),
                "mode": gateways.get(provider).ok().map(|gateway| mode_key(gateway.mode())),
                "problem": gateway_problem(gateways, provider),
            })
        })
        .collect()
}

impl Database {
    pub async fn payment_configuration(&self) -> Result<PaymentConfiguration, PurchaseError> {
        let settings = self.payment_settings().await?;
        let client = self.payment_client().await?;
        let items = client
            .query(
                &format!("SELECT {ITEM_COLUMNS} FROM premium_items ORDER BY position, code"),
                &[],
            )
            .await?;
        Ok(PaymentConfiguration {
            settings,
            packs: read_packs(&**client, false).await?,
            limits: read_limits(&**client).await?,
            items: items
                .iter()
                .map(PremiumItem::read)
                .collect::<Result<_, _>>()?,
        })
    }

    /// Newest first.
    pub async fn payment_orders(
        &self,
        filter: &PaymentOrderFilter,
    ) -> Result<Vec<PaymentOrderRow>, PurchaseError> {
        Ok(self
            .payment_client()
            .await?
            .query(
                &format!(
                    "SELECT {ORDER_COLUMNS} FROM payment_orders
                     WHERE ($1::INTEGER IS NULL OR user_id = $1)
                       AND ($2::TEXT IS NULL OR status = $2)
                       AND ($3::TEXT IS NULL OR review = $3)
                       AND ($4::TEXT IS NULL OR provider = $4)
                       AND ($5::TEXT IS NULL OR $5 IN (reference, checkout_id, payment_id))
                       AND (NOT $6 OR attention <> '[]')
                       AND {}
                       AND ($9::BIGINT[] IS NULL OR universe_id = ANY($9))
                     ORDER BY payment_orders.created_at DESC, id DESC LIMIT $8",
                    older_than("payment_orders", "", "created_at", "$7::BIGINT")
                ),
                &[
                    &filter.user_id,
                    &filter.status,
                    &filter.review,
                    &filter.provider,
                    &filter.reference,
                    &filter.attention,
                    &filter.before,
                    &filter.limit.clamp(1, 100),
                    &filter.universes,
                ],
            )
            .await?
            .iter()
            .map(PaymentOrderRow::read)
            .collect())
    }

    /// One order with its history.
    pub async fn payment_order_detail(
        &self,
        order_id: i64,
    ) -> Result<(PaymentOrderRow, Value), PurchaseError> {
        let client = self.payment_client().await?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT {ORDER_COLUMNS}, checkout_id, payment_id, country::TEXT AS country,
                            terms, shard_id
                     FROM payment_orders WHERE id = $1"
                ),
                &[&order_id],
            )
            .await?
            .ok_or(PurchaseError::NotFound)?;
        let room = refund_room(&**client, order_id, None)
            .await?
            .ok_or(PurchaseError::NotFound)?;
        let history: Value = client
            .query_one(
                "SELECT jsonb_build_object(
                    'gift', (SELECT jsonb_build_object(
                            'mode', gift.mode, 'userId', gift.recipient_id,
                            'username', recipient.username,
                            'redeemedAt', EXTRACT(EPOCH FROM gift.redeemed_at)::BIGINT)
                        FROM payment_gifts gift
                        LEFT JOIN users recipient ON recipient.id = gift.recipient_id
                            AND recipient.universe_id = gift.universe_id
                            AND recipient.privacy_erased_at IS NULL
                        WHERE gift.order_id = $1 AND gift.universe_id = $2),
                    'notices', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'key', event_key, 'arrivals', arrivals, 'outcome', outcome,
                            'receivedAt', EXTRACT(EPOCH FROM received_at)::BIGINT,
                            'error', last_error) ORDER BY received_at, id), '[]')
                        FROM payment_events WHERE order_id = $1),
                    'refunds', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'id', id, 'amount', amount_minor, 'reason', reason, 'state', state,
                            'staffId', staff_id, 'error', last_error,
                            'createdAt', EXTRACT(EPOCH FROM created_at)::BIGINT)
                            ORDER BY created_at, id), '[]')
                        FROM payment_refunds WHERE order_id = $1),
                    'ledger', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'id', entry.id, 'amount', entry.amount, 'kind', entry.kind,
                            'balanceAfter', entry.balance_after,
                            'createdAt', EXTRACT(EPOCH FROM entry.created_at)::BIGINT)
                            ORDER BY entry.created_at, entry.id), '[]')
                        FROM dark_matter_ledger AS entry
                        JOIN payment_orders AS ordered ON ordered.id = $1
                        WHERE entry.user_id = COALESCE(
                            (SELECT recipient_id FROM payment_gifts WHERE order_id = ordered.id), ordered.user_id)
                          AND entry.reference LIKE ordered.reference || ':%'),
                    'differences', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'id', id, 'kind', kind, 'detail', detail,
                            'open', resolved_at IS NULL) ORDER BY found_at, id), '[]')
                        FROM payment_differences WHERE order_id = $1)
                 ) AS history",
                &[&order_id, &row.get::<_, i64>("universe_id")],
            )
            .await?
            .get("history");
        let mut detail = history;
        detail["checkoutId"] = json!(row.get::<_, Option<String>>("checkout_id"));
        detail["paymentId"] = json!(row.get::<_, Option<String>>("payment_id"));
        detail["country"] = json!(row.get::<_, Option<String>>("country"));
        detail["terms"] = row.get("terms");
        detail["shardId"] = json!(row.get::<_, String>("shard_id"));
        detail["refundable"] = json!(room.left.max(0));
        Ok((PaymentOrderRow::read(&row), detail))
    }

    /// The daily comparisons, open or recent differences, and imported reports.
    pub async fn payment_reconciliation(&self) -> Result<Value, PurchaseError> {
        Ok(self
            .payment_client()
            .await?
            .query_one(
                "SELECT jsonb_build_object(
                    'runs', (SELECT COALESCE(jsonb_agg(run ORDER BY day DESC, provider), '[]') FROM (
                        SELECT day, provider, jsonb_build_object(
                            'provider', provider, 'day', day, 'checked', checked,
                            'completed', completed, 'failed', failed,
                            'finished', finished_at IS NOT NULL) AS run
                        FROM payment_reconciliations
                        WHERE day > (now() AT TIME ZONE 'UTC')::DATE - 31) AS runs),
                    'differences', (SELECT COALESCE(
                            jsonb_agg(item ORDER BY found_at DESC, id DESC), '[]') FROM (
                        SELECT id, found_at, jsonb_build_object(
                            'id', id, 'provider', provider, 'orderId', order_id,
                            'subject', subject, 'kind', kind, 'detail', detail,
                            'foundAt', EXTRACT(EPOCH FROM found_at)::BIGINT,
                            'lastSeenAt', EXTRACT(EPOCH FROM last_seen_at)::BIGINT,
                            'resolvedAt', EXTRACT(EPOCH FROM resolved_at)::BIGINT,
                            'resolution', resolution) AS item
                        FROM payment_differences
                        WHERE resolved_at IS NULL OR resolved_at > now() - INTERVAL '31 days'
                        ORDER BY resolved_at IS NOT NULL, found_at DESC, id DESC LIMIT 200) AS items),
                    'reports', (SELECT COALESCE(jsonb_agg(item ORDER BY imported DESC), '[]') FROM (
                        SELECT imported_at AS imported, jsonb_build_object(
                            'provider', provider, 'name', name, 'lines', lines,
                            'changed', changed, 'unknown', unknown, 'staffId', staff_id,
                            'importedAt', EXTRACT(EPOCH FROM imported_at)::BIGINT) AS item
                        FROM payment_reports ORDER BY imported_at DESC LIMIT 50) AS items),
                    'waitingNotices', (SELECT COUNT(*) FROM payment_events
                                       WHERE processed_at IS NULL)
                 ) AS state",
                &[],
            )
            .await?
            .get("state"))
    }
}
