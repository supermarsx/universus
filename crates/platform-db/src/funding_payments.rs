//! Hosted funding is separate from the Dark Matter ledger. Only fresh
//! provider snapshots can set paid time, never a browser redirect.
use crate::{Database, PurchaseError};
use adapter_provider_payments::{Gateways, Mode, PaymentGateway, StripeGateway, WebhookRequest};
use serde_json::{json, Value};
use std::time::SystemTime;

pub fn funding_available(gateways: &Gateways) -> bool {
    gateways.funding().is_some()
}
pub fn funding_mode(gateways: &Gateways) -> Option<&'static str> {
    Some(match gateways.funding()?.mode() {
        Mode::Test => "test",
        Mode::Live => "live",
    })
}

impl Database {
    async fn funding_client(&self) -> Result<deadpool_postgres::Client, PurchaseError> {
        self.pool
            .get()
            .await
            .map_err(|e| PurchaseError::Database(e.to_string()))
    }

    pub async fn funding_status(
        &self,
        gateways: &Gateways,
        user: i32,
    ) -> Result<Value, PurchaseError> {
        // A provider outage cannot grant time or hide a portal that already
        // belongs to the player. A later visit can repair a missed webhook.
        if let Some(stripe) = gateways.funding() {
            let stale=self.funding_client().await?.query(
                "SELECT reference,checkout_id,kind<>'donation',cents,currency,revision
                 FROM funding_payments WHERE user_id=$1 AND mode=$2 AND NOT closed
                   AND checkout_id IS NOT NULL AND (checked_at IS NULL OR checked_at < now() -
                     CASE WHEN subscription_id IS NULL OR paid_until<=now() THEN interval '15 seconds'
                          ELSE interval '1 hour' END)
                 ORDER BY (kind='membership') DESC,(kind='monthly') DESC,created_at DESC LIMIT 3",
                &[&user,&funding_mode(gateways)]
            ).await?;
            for row in stale {
                let _ = self.reconcile_funding(stripe, &row, row.get(1), None).await;
            }
        }
        let row=self.funding_client().await?.query_one(
            "SELECT extract(epoch from max(paid_until) FILTER (WHERE kind='membership'))::bigint,
                    COALESCE(bool_or(kind='membership' AND paid AND paid_until>now()),false),
                    COALESCE(bool_or(kind='monthly' AND paid AND paid_until>now()),false),
                    COALESCE(bool_or(kind='membership' AND customer_id IS NOT NULL),false),
                    COALESCE(bool_or(kind='monthly' AND customer_id IS NOT NULL),false)
             FROM funding_payments WHERE user_id=$1 AND mode=$2 AND NOT closed",
            &[&user,&funding_mode(gateways)]).await?;
        Ok(json!({
            "memberUntil":row.get::<_,Option<i64>>(0),
            "memberActive":row.get::<_,bool>(1),
            "donationActive":row.get::<_,bool>(2),
            "membershipPortal":row.get::<_,bool>(3),
            "donationPortal":row.get::<_,bool>(4)
        }))
    }

    pub async fn funding_portal(
        &self,
        gateways: &Gateways,
        user: i32,
        kind: &str,
        return_url: &str,
    ) -> Result<String, PurchaseError> {
        let stripe = gateways
            .funding()
            .ok_or(PurchaseError::Refused("funding_unavailable"))?;
        let customer: String = self
            .funding_client()
            .await?
            .query_opt(
                "SELECT f.customer_id FROM funding_payments f JOIN users u ON u.id=f.user_id
 WHERE f.user_id=$1 AND f.kind=$2 AND f.mode=$3 AND f.kind<>'donation' AND NOT f.closed
 AND f.customer_id IS NOT NULL AND u.privacy_erased_at IS NULL AND u.season_owner_id IS NULL",
                &[&user, &kind, &funding_mode(gateways)],
            )
            .await?
            .ok_or(PurchaseError::NotFound)?
            .get(0);
        Ok(stripe.funding_portal(&customer, return_url).await?)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn funding_checkout(
        &self,
        gateways: &Gateways,
        user: i32,
        kind: &str,
        cents: i64,
        currency: &str,
        command_id: &str,
        return_url: &str,
    ) -> Result<String, PurchaseError> {
        let mode = funding_mode(gateways).ok_or(PurchaseError::Refused("funding_unavailable"))?;
        let stripe = gateways
            .funding()
            .ok_or(PurchaseError::Refused("funding_unavailable"))?;
        if !(8..=64).contains(&command_id.len()) || !command_id.is_ascii() {
            return Err(PurchaseError::Invalid("command_id"));
        }
        // Re-check the account and current settings after any Stripe call;
        // never hold the account lock or a connection over network I/O.
        let mut reconciled = false;
        let (reference, expires) = loop {
            let mut client = self.funding_client().await?;
            let tx = client.transaction().await?;
            let owner=tx.query_opt("SELECT universe_id,email_verified FROM users
 WHERE id=$1 AND season_owner_id IS NULL AND NOT is_bot AND NOT is_banned AND account_status='active'
 AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending AND NOT privacy_restriction_active
 FOR NO KEY UPDATE",&[&user]).await?.ok_or(PurchaseError::NotFound)?;
            if !owner.get::<_, bool>(1) {
                return Err(PurchaseError::EmailUnverified);
            }
            crate::premium::require_purchase_factor(&tx, user).await?;

            let settings = crate::config::load_funding_settings(&*tx)
                .await
                .map_err(|_| PurchaseError::Refused("funding_unavailable"))?;
            let (suggestions, price) = settings
                .prices(currency)
                .ok_or(PurchaseError::Invalid("currency"))?;
            let valid = match kind {
                "membership" => settings.membership_mode != "off" && price == cents,
                "monthly" | "donation" => {
                    settings.donation_enabled
                        && (kind == "donation" || settings.monthly_enabled)
                        && (settings.allow_custom || suggestions.contains(&cents))
                }
                _ => false,
            };
            if !valid || !(100..=100_000).contains(&cents) {
                return Err(PurchaseError::Invalid("funding"));
            }
            let erasure:bool=tx.query_one(
                "SELECT EXISTS(SELECT FROM gdpr_requests WHERE user_id=$1 AND request_type='erasure'
                 AND status NOT IN ('completed','cancelled','rejected'))",
                &[&user]
            ).await?.get(0);
            if erasure {
                return Err(PurchaseError::Refused("funding_unavailable"));
            }

            if let Some(row)=tx.query_opt(
                "SELECT reference,unix_seconds(expires_at),mode=$3 AND kind=$4 AND cents=$5 AND currency=$6,
                        NOT closed AND subscription_id IS NULL AND expires_at>now()
                 FROM funding_payments WHERE user_id=$1 AND command_id=$2",
                &[&user,&command_id,&mode,&kind,&cents,&currency]
            ).await?{
                if !row.get::<_,bool>(2){return Err(PurchaseError::Refused("command_id_reused"))}
                if !row.get::<_,bool>(3){return Err(PurchaseError::Refused("checkout_expired"))}
                break (row.get::<_,String>(0),row.get::<_,i64>(1));
            }
            tx.execute(
                "UPDATE funding_payments SET closed=true WHERE user_id=$1 AND NOT closed
                   AND checkout_id IS NULL AND expires_at<=now()",
                &[&user],
            )
            .await?;
            if kind != "donation" {
                let previous=tx.query_opt(
                    "SELECT reference,checkout_id,true,cents,currency,revision,subscription_id IS NULL,
                            unix_seconds(expires_at),expires_at>now()
                     FROM funding_payments WHERE user_id=$1 AND mode=$2 AND kind=$3 AND NOT closed",
                    &[&user,&mode,&kind]
                ).await?;
                if let Some(old) = previous {
                    let pending: bool = old.get(6);
                    let same = old.get::<_, i64>(3) == cents && old.get::<_, &str>(4) == currency;
                    if pending && same && old.get::<_, bool>(8) {
                        // Stripe replays the original URL under this same idempotency key.
                        break (old.get::<_, String>(0), old.get::<_, i64>(7));
                    }
                    if reconciled {
                        return Err(PurchaseError::Refused("funding_active"));
                    }
                    let checkout = old
                        .get::<_, Option<String>>(1)
                        .ok_or(PurchaseError::Refused("funding_active"))?;
                    tx.rollback().await?;
                    drop(client);
                    if pending && !same && old.get::<_, bool>(8) {
                        stripe
                            .expire_funding_checkout(&checkout, old.get(0), old.get(3), old.get(4))
                            .await?;
                    }
                    self.reconcile_funding(stripe, &old, &checkout, None)
                        .await?;
                    reconciled = true;
                    continue;
                }
            }
            let limited:bool=tx.query_one(
                "SELECT count(*)>=10 FROM funding_payments WHERE user_id=$1 AND created_at>now()-interval '1 hour'",
                &[&user]
            ).await?.get(0);
            if limited {
                return Err(PurchaseError::Refused("too_many_attempts"));
            }
            let row=tx.query_one(
                "INSERT INTO funding_payments(reference,universe_id,user_id,command_id,mode,kind,cents,currency)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING reference,unix_seconds(expires_at)",
                &[&platform_auth::generate_secure_id(),&owner.get::<_,i64>(0),&user,&command_id,&mode,&kind,&cents,&currency]
            ).await?;
            tx.commit().await?;
            break (row.get::<_, String>(0), row.get::<_, i64>(1));
        };
        let session = stripe
            .funding_checkout(&reference, kind, cents, currency, return_url, expires)
            .await?;
        let bound=self.funding_client().await?.execute(
            "UPDATE funding_payments SET checkout_id=$2 WHERE reference=$1 AND (checkout_id IS NULL OR checkout_id=$2)
               AND NOT closed AND subscription_id IS NULL AND expires_at>now()",
            &[&reference,&session.checkout_id]
        ).await?;
        if bound != 1 {
            return Err(PurchaseError::Refused("checkout_expired"));
        }
        Ok(session.redirect_url.to_string())
    }

    async fn reconcile_funding(
        &self,
        stripe: &StripeGateway,
        row: &tokio_postgres::Row,
        checkout: &str,
        event: Option<&str>,
    ) -> Result<bool, PurchaseError> {
        let reference: &str = row.get(0);
        let state = stripe
            .funding_state(checkout, reference, row.get(3), row.get(4), row.get(2))
            .await?;
        let updated=self.funding_client().await?.execute(
            "UPDATE funding_payments SET checkout_id=$2,customer_id=$3,subscription_id=$4,payment_id=$5,
                invoice_id=$6,paid=$7,paid_until=TIMESTAMPTZ 'epoch'+$8::bigint*interval '1 second',
                closed=$9,cancelling=$10,checked_at=now(),last_event=COALESCE($11,last_event),revision=revision+1
             WHERE reference=$1 AND revision=$12 AND (checkout_id IS NULL OR checkout_id=$2)
                AND (customer_id IS NULL OR customer_id=$3) AND (subscription_id IS NULL OR subscription_id=$4)",
            &[&reference,&checkout,&state.customer,&state.subscription,&state.payment,&state.invoice,&state.paid,
                &state.paid_until,&state.closed,&state.cancelling,&event,&row.get::<_,i64>(5)]
        ).await?;
        Ok(updated == 1)
    }
}

/// A signed event only selects the row. Pull current state independently and
/// reject a racing snapshot so Stripe retries after the other writer commits.
pub async fn receive_funding_webhook(
    databases: &[Database],
    gateways: &Gateways,
    request: WebhookRequest<'_>,
) -> Result<(), u16> {
    let stripe = gateways.funding().ok_or(503u16)?;
    let Some(hint) = stripe
        .funding_hint(request, SystemTime::now())
        .map_err(|e| e.http_status())?
    else {
        return Ok(());
    };
    for db in databases {
        let client = db.funding_client().await.map_err(|_| 503u16)?;
        let Some(row)=client.query_opt(
            "SELECT reference,checkout_id,kind<>'donation',cents,currency,revision,last_event FROM funding_payments
             WHERE mode=$1 AND (reference=$2 OR checkout_id=$3 OR subscription_id=$4 OR payment_id=$5)",
            &[&funding_mode(gateways),&hint.reference,&hint.checkout,&hint.subscription,&hint.payment]
        ).await.map_err(|_|503u16)? else {continue};
        drop(client);
        if row.get::<_, Option<String>>(6).as_ref() == Some(&hint.event) {
            return Ok(());
        }
        let checkout = row
            .get::<_, Option<String>>(1)
            .or(hint.checkout)
            .ok_or(503u16)?;
        let updated = db
            .reconcile_funding(stripe, &row, &checkout, Some(&hint.event))
            .await
            .map_err(|_| 503u16)?;
        return if updated { Ok(()) } else { Err(503) };
    }
    Ok(())
}
