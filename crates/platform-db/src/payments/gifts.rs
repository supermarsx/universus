//! Bind the destination to the original order. Provider events, issue, rotation
//! and redemption all serialize on the same payment_orders row.
use adapter_provider_payments::{PaymentRecord, PaymentStatus};
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio_postgres::{Row, Transaction};

use super::{
    flow::{lock_order, refund_room, settle_order},
    read_order_record, PurchaseError,
};
use crate::{
    premium::{find_recipient, require_purchase_factor, PremiumShopError},
    promotions::lock_buyer,
    Database,
};

pub enum PaymentDelivery {
    Personal,
    Player(String),
    Code,
}

const INVALID: PurchaseError = PurchaseError::Refused("gift_code_invalid");
const UNAVAILABLE: PurchaseError = PurchaseError::Refused("gift_code_unavailable");
const NO_PLAYER: PurchaseError = PurchaseError::Refused("gift_recipient_invalid");

impl PaymentDelivery {
    pub(super) async fn resolve(
        &self,
        transaction: &Transaction<'_>,
        buyer: i32,
        universe: i64,
    ) -> Result<(Option<&'static str>, Option<i32>), PurchaseError> {
        match self {
            Self::Personal => Ok((None, None)),
            Self::Code => Ok((Some("code"), None)),
            Self::Player(name) => {
                if !(1..=50).contains(&name.trim().chars().count()) {
                    return Err(NO_PLAYER);
                }
                let recipient =
                    find_recipient(transaction, buyer, name)
                        .await
                        .map_err(|e| match e {
                            PremiumShopError::Invalid(_) | PremiumShopError::NotFound(_) => {
                                NO_PLAYER
                            }
                            _ => e.into(),
                        })?;
                transaction
                    .query_opt(
                        "SELECT id FROM users WHERE id=$1 AND universe_id=$2 AND NOT is_bot
                         AND NOT privacy_erasure_pending AND privacy_erased_at IS NULL",
                        &[&recipient, &universe],
                    )
                    .await?
                    .ok_or(NO_PLAYER)?;
                Ok((Some("direct"), Some(recipient)))
            }
        }
    }
}

fn fully_paid(record: &PaymentRecord) -> bool {
    matches!(
        record.status(),
        PaymentStatus::Paid | PaymentStatus::ChargebackWon
    ) && record.retained() == record.expected()
}

// Include requests still awaiting provider confirmation in the decision.
async fn available(tx: &Transaction<'_>, order: i64) -> Result<bool, PurchaseError> {
    Ok(refund_room(tx, order, None).await?.is_some_and(|room| {
        fully_paid(&room.record) && room.left >= room.record.expected().minor()
    }))
}

pub(super) async fn recipient(
    transaction: &Transaction<'_>,
    row: &Row,
    record: &PaymentRecord,
) -> Result<Option<i32>, PurchaseError> {
    let Some(mode) = row.get::<_, Option<String>>("gift_mode") else {
        return Ok(Some(row.get("user_id")));
    };
    let order: i64 = row.get("id");
    let universe: i64 = row.get("universe_id");
    let recipient: Option<i32> = transaction
        .query_opt(
            "SELECT recipient_id FROM payment_gifts
             WHERE order_id=$1 AND universe_id=$2 AND mode=$3 FOR UPDATE",
            &[&order, &universe, &mode],
        )
        .await?
        .ok_or_else(|| PurchaseError::Database("missing payment gift".into()))?
        .get(0);
    if recipient.is_none() && !fully_paid(record) {
        transaction
            .execute(
                "UPDATE payment_gifts SET code_hash=NULL
             WHERE order_id=$1 AND code_hash IS NOT NULL",
                &[&order],
            )
            .await?;
    }
    Ok(recipient)
}

async fn validity_days(
    db: &impl tokio_postgres::GenericClient,
    user_id: i32,
) -> Result<i32, PurchaseError> {
    let days: String = db
        .query_one(
            "SELECT COALESCE(u.game_settings->>c.parameter_key, c.current_value)
         FROM users p JOIN universes u ON u.id=p.universe_id CROSS JOIN config_parameters c
         WHERE p.id=$1 AND c.parameter_key='gameplay.gift_code_days' AND c.retired_at IS NULL",
            &[&user_id],
        )
        .await?
        .get(0);
    days.parse::<i32>()
        .ok()
        .filter(|n| (1..=3650).contains(n))
        .ok_or(UNAVAILABLE)
}

impl Database {
    pub async fn payment_gift_days(&self, user_id: i32) -> Result<i32, PurchaseError> {
        let client = self.payment_client().await?;
        validity_days(&**client, user_id).await
    }

    /// The only disclosure of a bearer code. Repeating this replaces the old code.
    pub async fn issue_payment_gift_code(
        &self,
        user_id: i32,
        order_id: i64,
    ) -> Result<String, PurchaseError> {
        Ok(self
            .issue_payment_gift_with_deadline(user_id, order_id)
            .await?
            .0)
    }

    pub async fn issue_payment_gift_with_deadline(
        &self,
        user_id: i32,
        order_id: i64,
    ) -> Result<(String, i64), PurchaseError> {
        let mut client = self.payment_client().await?;
        let tx = client.transaction().await?;
        require_purchase_factor(&tx, user_id).await?;
        tx.query_opt(
            "SELECT o.id FROM payment_orders o JOIN users u ON u.id=o.user_id
             WHERE o.id=$1 AND o.user_id=$2 AND u.universe_id=o.universe_id
               AND o.terms->>'giftMode'='code'",
            &[&order_id, &user_id],
        )
        .await?
        .ok_or(UNAVAILABLE)?;
        let row = lock_order(&tx, order_id).await?;
        lock_buyer(&tx, user_id).await?;
        if !available(&tx, order_id).await? || row.get::<_, i32>("credited") != 0 {
            return Err(UNAVAILABLE);
        }
        let mut bytes = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let code: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let hash = Sha256::digest(code.as_bytes()).to_vec();
        let universe: i64 = row.get("universe_id");
        let days = validity_days(&*tx, user_id).await?;
        let deadline = tx
            .query_opt(
                "UPDATE payment_gifts SET code_hash=$2,
                    code_expires_at=date_trunc('second',clock_timestamp()) + $4::INTEGER * INTERVAL '24 hours'
             WHERE order_id=$1 AND mode='code' AND recipient_id IS NULL AND universe_id=$3
             RETURNING EXTRACT(EPOCH FROM code_expires_at)::BIGINT",
                &[&order_id, &hash, &universe, &days],
            )
            .await?.ok_or(UNAVAILABLE)?.get(0);
        tx.execute(
            "UPDATE payment_orders SET updated_at=clock_timestamp() WHERE id=$1",
            &[&order_id],
        )
        .await?;
        tx.commit().await?;
        Ok((code, deadline))
    }

    pub async fn redeem_payment_gift(
        &self,
        user_id: i32,
        code: &str,
    ) -> Result<i32, PurchaseError> {
        let work = async {
            let mut client = self.payment_client().await?;
            let tx = client.transaction().await?;
            require_purchase_factor(&tx, user_id).await?;
            let code = code.trim();
            if code.len() != 48 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(INVALID);
            }
            let hash = Sha256::digest(code.to_ascii_lowercase().as_bytes()).to_vec();
            let order: i64 = tx
                .query_opt(
                    "SELECT order_id FROM payment_gifts WHERE code_hash=$1",
                    &[&hash],
                )
                .await?
                .ok_or(INVALID)?
                .get(0);
            let row = lock_order(&tx, order).await?;
            let record = read_order_record(&row)?;
            if row.get::<_, i32>("user_id") == user_id
                || row.get::<_, Option<String>>("gift_mode").as_deref() != Some("code")
                || row.get::<_, i32>("credited") != 0
                || !available(&tx, order).await?
            {
                return Err(INVALID);
            }
            lock_buyer(&tx, user_id).await?;
            // The token may have rotated or been redeemed while we waited for the order lock.
            let claimed = tx
                .execute(
                    "UPDATE payment_gifts g
                 SET recipient_id=$3, redeemed_at=clock_timestamp(), code_hash=NULL
                 FROM users u
                 WHERE g.order_id=$1 AND g.mode='code' AND g.code_hash=$2
                   AND (g.code_expires_at IS NULL OR g.code_expires_at > clock_timestamp())
                   AND g.recipient_id IS NULL AND u.id=$3 AND u.universe_id=g.universe_id
                   AND NOT u.is_bot AND NOT u.is_banned
                   AND NOT u.privacy_erasure_pending AND u.privacy_erased_at IS NULL",
                    &[&order, &hash, &user_id],
                )
                .await?;
            if claimed != 1 {
                return Err(INVALID);
            }
            let credit = settle_order(&tx, &row, &record).await?;
            if credit <= 0 {
                return Err(INVALID);
            }
            tx.commit().await?;
            Ok(credit)
        };
        self.with_code_attempt(user_id, work, |e| {
            matches!(e, PurchaseError::Refused("gift_code_invalid"))
        })
        .await
    }
}
