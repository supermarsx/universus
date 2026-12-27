mod payment_support;
use adapter_provider_payments::Provider;
use payment_support::{balance, order_input, sign_up, Dispute, Shop, SITE};
use platform_db::{PaymentCheckout, PaymentDelivery, PaymentOrderDiscount, PurchaseError};

async fn place(
    shop: &Shop,
    key: &str,
    delivery: PaymentDelivery,
) -> Result<PaymentCheckout, PurchaseError> {
    shop.database
        .create_payment_order_for(
            &shop.gateways,
            SITE,
            "primary",
            shop.user_id,
            &order_input(Provider::Stripe, key, "dm-500"),
            &PaymentOrderDiscount::default(),
            &delivery,
        )
        .await
}

#[tokio::test]
async fn direct_delivery_is_immutable_and_follows_disputes() {
    let shop = Shop::open(Provider::Stripe).await;
    let start = shop.balance().await;
    let (receiver, _) = sign_up(&shop.database, &shop.client, "Receiver").await;
    let delivery = || PaymentDelivery::Player(" rECEIVER ".into());
    assert!(matches!(
        place(&shop, "gift-self", PaymentDelivery::Player("Buyer".into())).await,
        Err(PurchaseError::Refused("gift_recipient_invalid"))
    ));
    let checkout = place(&shop, "gift-key1", delivery()).await.unwrap();
    let id = checkout.order.id;
    assert_eq!(checkout.order.gift_to.as_deref(), Some("Receiver"));
    assert_eq!(
        place(&shop, "gift-key1", delivery())
            .await
            .unwrap()
            .order
            .id,
        id
    );
    for other in [PaymentDelivery::Personal, PaymentDelivery::Code] {
        assert!(matches!(
            place(&shop, "gift-key1", other).await,
            Err(PurchaseError::Refused("command_id_reused"))
        ));
    }
    let order = shop.stored(id).await;
    assert_eq!(balance(&shop.client, receiver).await, start);
    let payment = shop.bank.pay(&order, order.amount);
    shop.deliver(&payment).await.unwrap();
    shop.deliver(&payment).await.unwrap();
    assert_eq!(balance(&shop.client, receiver).await, start + 500);
    assert_eq!(shop.balance().await, start);
    let payment: String = shop
        .client
        .query_one("SELECT payment_id FROM payment_orders WHERE id=$1", &[&id])
        .await
        .unwrap()
        .get(0);
    for (state, total) in [(Dispute::Open, 0), (Dispute::Won, 500)] {
        shop.deliver(&shop.bank.dispute(&order, &payment, state))
            .await
            .unwrap();
        assert_eq!(balance(&shop.client, receiver).await, start + total);
        assert_eq!(shop.balance().await, start);
    }
}

#[tokio::test]
async fn paid_code_rotates_once_and_refunds_the_actual_recipient() {
    let shop = Shop::open(Provider::Stripe).await;
    let start = shop.balance().await;
    let db = &shop.database;
    let (a, _) = sign_up(db, &shop.client, "Receiver").await;
    let (b, _) = sign_up(db, &shop.client, "ReceiverTwo").await;
    let id = place(&shop, "code-key1", PaymentDelivery::Code)
        .await
        .unwrap()
        .order
        .id;
    let issue = || db.issue_payment_gift_code(shop.user_id, id);
    assert!(issue().await.is_err());
    let order = shop.stored(id).await;
    shop.deliver(&shop.bank.pay(&order, order.amount))
        .await
        .unwrap();
    let paid = db.payment_order(shop.user_id, id).await.unwrap();
    assert!(paid.gift_code && !paid.gift_redeemed && paid.paid_at_unix.is_some());
    assert_eq!(paid.credited, 0);
    assert!(db.issue_payment_gift_code(a, id).await.is_err());
    let expiring = issue().await.unwrap();
    let deadline = db
        .payment_order(shop.user_id, id)
        .await
        .unwrap()
        .gift_expires_at
        .unwrap();
    shop.client.execute("UPDATE universes SET game_settings=game_settings || '{\"gameplay.gift_code_days\":\"2\"}'::jsonb WHERE id=(SELECT universe_id FROM payment_gifts WHERE order_id=$1)", &[&id]).await.unwrap();
    assert_eq!(db.payment_gift_days(shop.user_id).await.unwrap(), 2);
    assert_eq!(
        db.payment_order(shop.user_id, id)
            .await
            .unwrap()
            .gift_expires_at,
        Some(deadline)
    );
    shop.client
        .execute(
            "UPDATE payment_gifts SET code_expires_at=now() WHERE order_id=$1",
            &[&id],
        )
        .await
        .unwrap();
    assert!(matches!(
        db.redeem_payment_gift(a, &expiring).await,
        Err(PurchaseError::Refused("gift_code_invalid"))
    ));
    assert_eq!(balance(&shop.client, a).await, start);
    let old = issue().await.unwrap();
    let left: i64 = shop
        .client
        .query_one(
            "SELECT EXTRACT(EPOCH FROM code_expires_at-now())::bigint
             FROM payment_gifts WHERE order_id=$1",
            &[&id],
        )
        .await
        .unwrap()
        .get(0);
    assert!((172740..=172800).contains(&left));
    let code = issue().await.unwrap();
    assert_eq!(code.len(), 48);
    assert!(db.redeem_payment_gift(a, &old).await.is_err());
    assert!(db.redeem_payment_gift(shop.user_id, &code).await.is_err());
    // A code issued before migration 378 has no deadline. It remains single-use.
    shop.client
        .execute(
            "UPDATE payment_gifts SET code_expires_at=NULL WHERE order_id=$1",
            &[&id],
        )
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        db.redeem_payment_gift(a, &code),
        db.redeem_payment_gift(b, &code)
    );
    assert_ne!(first.is_ok(), second.is_ok());
    assert_eq!(first.or(second).unwrap(), 500);
    assert!(issue().await.is_err());
    assert!(
        db.payment_order(shop.user_id, id)
            .await
            .unwrap()
            .gift_redeemed
    );
    assert_eq!(
        balance(&shop.client, a).await + balance(&shop.client, b).await,
        2 * start + 500
    );
    assert_eq!(shop.balance().await, start);
    let payment: String = shop
        .client
        .query_one("SELECT payment_id FROM payment_orders WHERE id=$1", &[&id])
        .await
        .unwrap()
        .get(0);
    shop.refund(&order, order.amount).await;
    shop.deliver(&shop.bank.refunded(&order, &payment, 1, order.amount))
        .await
        .unwrap();
    assert_eq!(
        balance(&shop.client, a).await + balance(&shop.client, b).await,
        2 * start
    );
    assert_eq!(shop.balance().await, start);
}

#[tokio::test]
async fn neither_delivery_route_crosses_universes_and_refunds_void_unused_codes() {
    let shop = Shop::open(Provider::Stripe).await;
    let db = &shop.database;
    let (a, _) = sign_up(db, &shop.client, "Receiver").await;
    shop.client
        .batch_execute(
            "INSERT INTO universes (id,name,speed,registration_open) VALUES (2,'Sibling',1,TRUE)",
        )
        .await
        .unwrap();
    let sibling = db
        .register_account_in_universe(
            platform_db::AccountCreateInput {
                username: "Sibling".into(),
                email: "sibling@example.test".into(),
                password_hash: "!test!".into(),
            },
            Some(2),
        )
        .await
        .unwrap();
    let sibling: i32 = sibling.id.parse().unwrap();
    platform_testkit::verify_address(&shop.client, sibling).await;
    assert!(matches!(
        place(
            &shop,
            "gift-cross",
            PaymentDelivery::Player("Sibling".into())
        )
        .await,
        Err(PurchaseError::Refused("gift_recipient_invalid"))
    ));
    let id = place(&shop, "code-cross", PaymentDelivery::Code)
        .await
        .unwrap()
        .order
        .id;
    let order = shop.stored(id).await;
    shop.deliver(&shop.bank.pay(&order, order.amount))
        .await
        .unwrap();
    let code = db.issue_payment_gift_code(shop.user_id, id).await.unwrap();
    assert!(matches!(
        db.redeem_payment_gift(sibling, &code).await,
        Err(PurchaseError::Refused("gift_code_invalid"))
    ));
    let payment: String = shop
        .client
        .query_one("SELECT payment_id FROM payment_orders WHERE id=$1", &[&id])
        .await
        .unwrap()
        .get(0);
    shop.refund(&order, order.amount).await;
    // A refund sent to the provider is already enough to block both operations.
    assert!(db.issue_payment_gift_code(shop.user_id, id).await.is_err());
    assert!(db.redeem_payment_gift(a, &code).await.is_err());
    shop.deliver(&shop.bank.refunded(&order, &payment, 1, order.amount))
        .await
        .unwrap();
    assert!(db.issue_payment_gift_code(shop.user_id, id).await.is_err());
    assert!(db.redeem_payment_gift(a, &code).await.is_err());
    assert_eq!(
        shop.number("SELECT count(*) FROM payment_gifts WHERE code_hash IS NOT NULL")
            .await,
        0
    );
}

#[tokio::test]
async fn legacy_workers_cannot_post_gifts_to_buyers_but_personal_orders_still_settle() {
    let shop = Shop::open(Provider::Stripe).await;
    let start = shop.balance().await;
    sign_up(&shop.database, &shop.client, "Receiver").await;
    for (key, delivery) in [
        ("legacy-direct", PaymentDelivery::Player("Receiver".into())),
        ("legacy-code", PaymentDelivery::Code),
    ] {
        let order = place(&shop, key, delivery).await.unwrap().order;
        for kind in ["purchase", "purchase_refund", "purchase_dispute"] {
            let error = shop
                .client
                .execute(
                    "INSERT INTO dark_matter_ledger(user_id,amount,kind,reference)
             VALUES ($1,500,$2,$3)",
                    &[&shop.user_id, &kind, &format!("{}:1", order.reference)],
                )
                .await
                .unwrap_err();
            assert_eq!(
                error.code(),
                Some(&tokio_postgres::error::SqlState::CHECK_VIOLATION)
            );
            assert_eq!(
                error.as_db_error().unwrap().message(),
                "wrong recipient for a payment gift"
            );
        }
    }
    assert_eq!(shop.balance().await, start);
    let (personal, payment) = shop.buy("legacy-self").await;
    assert_eq!(shop.balance().await, start + 500);
    shop.refund(&personal, personal.amount).await;
    shop.deliver(&shop.bank.refunded(&personal, &payment, 1, personal.amount))
        .await
        .unwrap();
    assert_eq!(shop.balance().await, start);
}
