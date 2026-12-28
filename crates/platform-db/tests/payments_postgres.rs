//! Money becomes Dark Matter, once, at each of the four local gateways
//! (PAY-005 to PAY-018). No real gateway is contacted.

mod payment_support;

use adapter_provider_payments::fake::Fault;
use adapter_provider_payments::Provider;
use payment_support::{at_every_gateway, futures_join, order_input, Bank, Dispute, Shop, SITE};
use platform_db::{PremiumPurchaseInput, PremiumShopError, PurchaseError, WebhookRefusal};

/// What a new player has.
const START: i64 = 1_500;

fn shop_item(command: &str, code: &str, price: i32) -> PremiumPurchaseInput {
    PremiumPurchaseInput {
        command_id: command.to_string(),
        item_code: code.to_string(),
        price,
        planet_id: None,
        gift_to: None,
    }
}

/// PAY-006, PAY-008, PAY-020.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_notice_delivered_ten_times_credits_once() {
    at_every_gateway(|shop| async move {
        let order = shop.order("command-1").await;
        assert_eq!(shop.balance().await, START, "coming back is not paying");
        let notice = shop.bank.pay(&order, order.amount);
        let together = (0..5).map(|_| shop.deliver(&notice));
        for result in futures_join(together).await {
            result.unwrap();
        }
        for _ in 0..5 {
            shop.deliver(&notice).await.unwrap();
        }
        shop.make_due().await;
        shop.work().await;
        assert_eq!(shop.balance().await, START + 500);
        assert_eq!(shop.status(&order).await, "paid");
        assert_eq!(
            shop.number("SELECT COUNT(*) FROM dark_matter_ledger WHERE kind = 'purchase'")
                .await,
            1
        );
        // Exactly one receipt, by email, without a preference of the player.
        assert_eq!(
            shop.number(
                "SELECT COUNT(*) FROM notifications AS notice
                 JOIN notification_types AS kind ON kind.id = notice.notification_type_id
                 WHERE kind.type_name = 'purchase_receipt'"
            )
            .await,
            1
        );
        assert_eq!(
            shop.number(
                "SELECT COUNT(*) FROM communication_outbox
                 WHERE channel = 'email' AND category = 'transactional'"
            )
            .await,
            1
        );
    })
    .await;
}

/// The answer to the order never arrives (or the process dies before it is
/// stored), but the buyer has paid: the notice, or without it the scheduler,
/// finds the order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_payment_before_the_answer_to_the_order_is_credited() {
    at_every_gateway(|shop| async move {
        // PayPal signs in first.
        if let Bank::PayPal(_) = &shop.bank {
            shop.order("command-0").await;
        }
        shop.bank.fail_next(Fault::WorkThenFail, 3);
        let error = shop.try_order("command-1", "dm-500").await.unwrap_err();
        assert!(matches!(error, PurchaseError::Gateway(_)), "{error}");
        let id = shop.number("SELECT MAX(id) FROM payment_orders").await;
        let mut order = shop.stored(id).await;
        assert_eq!(order.checkout, "", "nobody knows the page yet");

        // The gateway knows it by the first number it gave out.
        order.checkout = match &shop.bank {
            Bank::Stripe(fake) => last_id(fake.received(), "cs_test_1"),
            Bank::PayPal(_) => paypal_order(&shop, 2),
            Bank::Adyen(_) => "PL1".to_string(),
            Bank::Mollie(_) => "tr_1".to_string(),
        };
        let notice = shop.bank.pay(&order, order.amount);
        let answer = shop.deliver(&notice).await;
        if shop.bank.provider() == Provider::Mollie {
            // Its notice names only an id that is not known yet.
            assert_eq!(answer, Err(WebhookRefusal { status: 503 }));
        } else {
            answer.unwrap();
            assert_eq!(shop.balance().await, START + 500);
        }
        shop.make_due().await;
        shop.work().await;
        shop.make_due().await;
        shop.work().await;
        shop.deliver(&notice).await.unwrap();
        assert_eq!(shop.balance().await, START + 500);
        assert_eq!(shop.status(&order).await, "paid");
    })
    .await;
}

fn last_id(_received: Vec<adapter_provider_payments::fake::Received>, id: &str) -> String {
    id.to_string()
}

fn paypal_order(_shop: &Shop, number: u32) -> String {
    format!("ORDER{number}")
}

/// PAY-013: the notice never comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_scheduler_credits_a_payment_whose_notice_was_lost() {
    at_every_gateway(|shop| async move {
        let order = shop.order("command-1").await;
        shop.bank.pay(&order, order.amount);
        shop.make_due().await;
        let work = shop.work().await;
        assert_eq!(work.completed, 1, "{work:?}");
        assert_eq!(shop.balance().await, START + 500);
        assert_eq!(shop.status(&order).await, "paid");
        // Compared once a day.
        assert_eq!(
            shop.number(
                "SELECT COUNT(*) FROM payment_reconciliations WHERE finished_at IS NOT NULL"
            )
            .await,
            1
        );
        assert_eq!(shop.work().await.compared, 0);
    })
    .await;
}

/// PAY-013: the daily comparison finds what everything else overlooked, and
/// says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_daily_comparison_reports_differences() {
    at_every_gateway(|shop| async move {
        let order = shop.order("command-1").await;
        shop.bank.pay(&order, order.amount);
        shop.client
            .batch_execute("UPDATE payment_orders SET next_check_at = NULL")
            .await
            .unwrap();
        let work = shop.work().await;
        assert_eq!((work.orders, work.compared, work.completed), (0, 1, 1));
        assert_eq!(shop.balance().await, START + 500);
        assert_eq!(
            shop.number("SELECT COUNT(*) FROM payment_differences WHERE kind = 'notice_lost'")
                .await,
            1
        );
    })
    .await;
}

/// The process dies after the notice was stored and answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stored_notice_is_processed_after_a_crash() {
    at_every_gateway(|shop| async move {
        let order = shop.order("command-1").await;
        let notice = shop.bank.pay(&order, order.amount);
        let gateway = shop.gateways.get(shop.bank.provider()).unwrap();
        for notice in gateway
            .verify_webhook(notice.request(), std::time::SystemTime::now())
            .await
            .unwrap()
        {
            shop.database
                .store_payment_notice(&notice, Some(order.id))
                .await
                .unwrap()
                .expect("a new notice");
        }
        assert_eq!(shop.balance().await, START);
        let work = shop.work().await;
        assert_eq!(work.notices, 1, "{work:?}");
        assert_eq!(shop.balance().await, START + 500);
        assert_eq!(shop.status(&order).await, "paid");
    })
    .await;
}

/// Dies between the two halves of crediting: either both or none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killed_connections_neither_lose_nor_double_a_credit() {
    let shop = Shop::open(Provider::Stripe).await;
    for round in 0..8_u64 {
        let order = shop.order(&format!("command-{round}")).await;
        let notice = shop.bank.pay(&order, order.amount);
        let kill = async {
            tokio::time::sleep(std::time::Duration::from_millis(round * 4)).await;
            shop.client
                .execute(
                    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                     WHERE datname = current_database() AND pid <> pg_backend_pid()
                       AND backend_type = 'client backend'",
                    &[],
                )
                .await
                .unwrap();
        };
        let (answer, ()) = tokio::join!(shop.deliver(&notice), kill);
        if answer.is_err() {
            // Stripe sends it again after a 503.
            assert_eq!(answer, Err(WebhookRefusal { status: 503 }));
            let mut answer = shop.deliver(&notice).await;
            while answer.is_err() {
                answer = shop.deliver(&notice).await;
            }
        }
        shop.make_due().await;
        shop.work().await;
        assert_eq!(shop.balance().await, START + 500 * (round as i64 + 1));
        shop.client
            .batch_execute("UPDATE payment_orders SET created_at = now() - INTERVAL '40 days'")
            .await
            .unwrap();
    }
}

/// PAY-011: the refund takes away what was spent. That blocks spending, not
/// play.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refund_after_spending_leaves_a_debt() {
    at_every_gateway(|shop| async move {
        let (order, payment) = shop.buy("command-1").await;
        for (command, code, price) in [
            ("spending-1", "booster-production-silver", 1_200),
            ("spending-2", "booster-production-bronze", 500),
        ] {
            let result = shop
                .database
                .buy_premium_item(shop.user_id, &shop_item(command, code, price))
                .await;
            if code.ends_with("bronze") {
                assert_eq!(result, Err(PremiumShopError::Conflict("no_effect")));
            } else {
                result.unwrap();
            }
        }
        shop.database
            .buy_premium_item(
                shop.user_id,
                &PremiumPurchaseInput {
                    planet_id: None,
                    ..shop_item("spending-3", "booster-production-silver", 1_200)
                },
            )
            .await
            .expect_err("800 is not 1,200");
        shop.client
            .execute(
                "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
                 VALUES ($1, $2, -700, 0, 'spent_elsewhere')",
                &[&shop.universe_id, &shop.user_id],
            )
            .await
            .unwrap();
        assert_eq!(shop.balance().await, 100);

        shop.refund(&order, order.amount).await;
        shop.deliver(&shop.bank.refunded(&order, &payment, 1, order.amount))
            .await
            .unwrap();
        assert_eq!(shop.status(&order).await, "refunded");
        assert_eq!(shop.balance().await, -400);
        assert_eq!(
            shop.database
                .buy_premium_item(
                    shop.user_id,
                    &shop_item("spending-4", "booster-building", 1_000)
                )
                .await,
            Err(PremiumShopError::InsufficientFunds {
                balance: -400,
                price: 1_000
            })
        );
        // Play goes on.
        let planet = shop
            .number(&format!(
                "SELECT id::BIGINT FROM planets WHERE user_id = {}",
                shop.user_id
            ))
            .await;
        shop.database
            .gameplay_rename_planet(&shop.user_id.to_string(), &planet.to_string(), "Debtor")
            .await
            .unwrap();
        // A new purchase pays the debt first.
        shop.buy("command-2").await;
        assert_eq!(shop.balance().await, 100);
    })
    .await;
}

/// PAY-011, PAY-012: parts, and disputes that are won and lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn partial_refunds_and_disputes() {
    at_every_gateway(|shop| async move {
        shop.client
            .batch_execute("UPDATE payment_settings SET terms_version='Sale-A'")
            .await
            .unwrap();
        let (order, payment) = shop.buy("command-1").await;
        shop.client
            .batch_execute("UPDATE payment_settings SET terms_version='Sale-B'")
            .await
            .unwrap();
        shop.refund(&order, 100).await;
        let notice = shop.bank.refunded(&order, &payment, 1, 100);
        for _ in 0..3 {
            shop.deliver(&notice).await.unwrap();
        }
        // 199 of 299 cents are still ours: 332 of 500, rounded down.
        assert_eq!(shop.status(&order).await, "partly_refunded");
        assert_eq!(shop.balance().await, START + 332);
        assert_eq!(
            shop.number(
                "SELECT COUNT(*) FROM notifications AS n
                 JOIN payment_orders AS o ON o.reference = n.metadata->>'order'
                 WHERE n.metadata->>'event'='purchase_receipt'
                   AND n.metadata @> '{\"acceptedTerms\":true,\"immediateDelivery\":true,\"termsVersion\":\"Sale-A\"}'
                   AND (n.metadata->>'acceptedAt')::BIGINT=unix_seconds(o.created_at)"
            )
            .await,
            1
        );

        for (command, end, status, kept) in [
            ("command-2", Dispute::Won, "chargeback_won", 500),
            ("command-3", Dispute::Lost, "chargeback_lost", 0),
        ] {
            let before = shop.balance().await;
            let (order, payment) = shop.buy(command).await;
            assert_eq!(shop.balance().await, before + 500);
            shop.deliver(&shop.bank.dispute(&order, &payment, Dispute::Open))
                .await
                .unwrap();
            assert_eq!(
                shop.balance().await,
                before,
                "a disputed amount is not ours"
            );
            if shop.bank.provider() != Provider::Mollie {
                assert_eq!(shop.status(&order).await, "disputed");
            }
            let notice = shop.bank.dispute(&order, &payment, end);
            for _ in 0..3 {
                shop.deliver(&notice).await.unwrap();
            }
            assert_eq!(shop.status(&order).await, status);
            assert_eq!(shop.balance().await, before + kept);
        }
    })
    .await;
}

/// The refund's notice comes first, then the payment's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn notices_in_the_wrong_order_end_the_same() {
    at_every_gateway(|shop| async move {
        let order = shop.order("command-1").await;
        let paid = shop.bank.pay(&order, order.amount);
        if let Bank::Adyen(_) = &shop.bank {
            // The only gateway whose notices carry the facts themselves.
            let payment = format!("PSP{:013}", order.id);
            let dispute = shop.bank.dispute(&order, &payment, Dispute::Lost);
            shop.deliver(&dispute).await.unwrap();
            shop.deliver(&shop.bank.dispute(&order, &payment, Dispute::Open))
                .await
                .unwrap();
            shop.deliver(&paid).await.unwrap();
        } else {
            shop.make_due().await;
            shop.work().await;
            let payment = shop
                .client
                .query_one("SELECT payment_id FROM payment_orders", &[])
                .await
                .unwrap()
                .get::<_, String>(0);
            let dispute = shop.bank.dispute(&order, &payment, Dispute::Lost);
            shop.deliver(&dispute).await.unwrap();
            shop.deliver(&paid).await.unwrap();
        }
        assert_eq!(shop.status(&order).await, "chargeback_lost");
        assert_eq!(shop.balance().await, START);
    })
    .await;
}

/// Whatever else arrives, only the price of the order is credited.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_amount_or_currency_is_never_credited() {
    at_every_gateway(|shop| async move {
        for (number, (minor, currency)) in [(1, "USD"), (298, "USD"), (299, "EUR"), (99_900, "USD")]
            .into_iter()
            .enumerate()
        {
            let order = shop.order(&format!("command-{number}")).await;
            // PayPal's is refused before the money is taken.
            let _ = shop
                .deliver(&shop.bank.pay_in(&order, minor, currency))
                .await;
            shop.make_due().await;
            shop.work().await;
            assert_eq!(shop.balance().await, START, "{minor} {currency}");
            assert_ne!(shop.status(&order).await, "paid");
        }
        if shop.bank.provider() != Provider::PayPal {
            assert_eq!(
                shop.number(
                    "SELECT COUNT(*) FROM payment_differences WHERE kind = 'amount_mismatch'"
                )
                .await,
                4
            );
        }
    })
    .await;
}

/// PAY-009.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forged_notices_are_refused() {
    at_every_gateway(|shop| async move {
        let order = shop.order("command-1").await;
        let genuine = shop.bank.pay(&order, order.amount);
        let mut changed = genuine.clone();
        changed.body = String::from_utf8(changed.body)
            .unwrap()
            .replace(&order.reference, "u1-000000000000000000000000")
            .replace("id=tr_1", "id=tr_strange")
            .replace("CHECKOUT.ORDER.APPROVED", "CHECKOUT.ORDER.COMPLETED")
            .into_bytes();
        assert_ne!(changed.body, genuine.body);
        match shop.bank.provider() {
            // Not signed: an unknown id is nobody's.
            Provider::Mollie => shop.deliver(&changed).await.unwrap(),
            _ => assert_eq!(
                shop.deliver(&changed).await,
                Err(WebhookRefusal { status: 401 })
            ),
        }
        assert_eq!(shop.balance().await, START);
        assert_eq!(shop.number("SELECT COUNT(*) FROM payment_events").await, 0);
    })
    .await;
}

/// The money leaves once, although the answer to the refund was lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_uncertain_refund_is_made_once() {
    at_every_gateway(|shop| async move {
        let (order, payment) = shop.buy("command-1").await;
        let refund = shop
            .number(&format!(
                "INSERT INTO payment_refunds (order_id, amount_minor, reason)
                 VALUES ({}, 100, 'test') RETURNING id",
                order.id
            ))
            .await;
        shop.bank.fail_next(Fault::WorkThenFail, 3);
        shop.database
            .send_payment_refund(&shop.gateways, refund)
            .await
            .expect_err("no answer");
        shop.make_due().await;
        assert_eq!(shop.work().await.refunds, 1);
        assert_eq!(
            shop.number("SELECT COUNT(*) FROM payment_refunds WHERE state = 'sent'")
                .await,
            1
        );
        shop.deliver(&shop.bank.refunded(&order, &payment, 1, 100))
            .await
            .unwrap();
        assert_eq!(shop.balance().await, START + 332);
        let made = shop
            .client
            .query_one("SELECT record FROM payment_orders", &[])
            .await
            .unwrap()
            .get::<_, serde_json::Value>(0);
        assert_eq!(made["facts"]["refunds"].as_object().unwrap().len(), 1);
    })
    .await;
}

/// PAY-012: failed, cancelled and expired orders.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn orders_can_be_given_up() {
    at_every_gateway(|shop| async move {
        let order = shop.order("command-1").await;
        let cancelled = shop
            .database
            .cancel_payment_order(&shop.gateways, shop.user_id, order.id)
            .await
            .unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert!(matches!(
            shop.database
                .open_payment_checkout(
                    &shop.gateways,
                    SITE,
                    shop.user_id,
                    order.id,
                    adapter_provider_payments::Locale::PtPt
                )
                .await,
            Err(PurchaseError::Refused("not_payable"))
        ));
        assert_eq!(shop.balance().await, START);
        // Another player sees nothing of it.
        assert!(matches!(
            shop.database
                .payment_order(shop.user_id + 1, order.id)
                .await,
            Err(PurchaseError::NotFound)
        ));
    })
    .await;
}

/// The same request again leads to the same page.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_order_sent_twice_is_one_order() {
    at_every_gateway(|shop| async move {
        let first = shop.try_order("command-1", "dm-500").await.unwrap();
        let again = shop.try_order("command-1", "dm-500").await.unwrap();
        assert_eq!(first.order.id, again.order.id);
        assert_eq!(first.redirect_url, again.redirect_url);
        assert!(matches!(
            shop.try_order("command-1", "dm-2500").await,
            Err(PurchaseError::Refused("command_id_reused"))
        ));
        assert_eq!(shop.number("SELECT COUNT(*) FROM payment_orders").await, 1);
        let row = shop
            .client
            .query_one(
                "SELECT reference LIKE 'u' || universe_id || '-%', shard_id FROM payment_orders",
                &[],
            )
            .await
            .unwrap();
        assert!(row.get::<_, bool>(0));
        assert_eq!(row.get::<_, String>(1), "shard-test");
    })
    .await;
}

/// PAY-003, PAY-016, PAY-020 and IDN-005.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conditions_of_a_purchase() {
    let shop = Shop::open(Provider::Stripe).await;
    let provider = Provider::Stripe;
    let order = |change: fn(&mut platform_db::PaymentOrderInput)| {
        let mut input = order_input(provider, "command-1", "dm-500");
        change(&mut input);
        let shop = &shop;
        async move {
            shop.database
                .create_payment_order(&shop.gateways, SITE, "s", shop.user_id, &input)
                .await
                .unwrap_err()
                .to_string()
        }
    };
    assert_eq!(
        order(|input| input.accepts_terms = false).await,
        "terms_not_accepted"
    );
    assert_eq!(
        order(|input| input.accepts_immediate_delivery = false).await,
        "delivery_not_accepted"
    );
    assert_eq!(
        order(|input| input.currency = "EUR".into()).await,
        "not found"
    );
    assert_eq!(
        order(|input| input.provider = Provider::Mollie).await,
        "provider_unavailable"
    );
    shop.client
        .batch_execute(
            "UPDATE payment_settings SET allowed_countries = '{ES}', minimum_age = 18;
             UPDATE users SET email_verified = FALSE",
        )
        .await
        .unwrap();
    assert_eq!(
        order(|_| ()).await,
        PurchaseError::EmailUnverified.to_string()
    );
    shop.client
        .batch_execute("UPDATE users SET email_verified = TRUE")
        .await
        .unwrap();
    assert_eq!(order(|_| ()).await, "country_not_served");
    assert_eq!(
        order(|input| {
            input.country = "ES".into();
            input.is_old_enough = false;
        })
        .await,
        "too_young"
    );
    shop.client
        .batch_execute(
            "UPDATE payment_settings SET allowed_countries = NULL, minimum_age = NULL;
             UPDATE payment_limits SET daily_minor = 5000, monthly_minor = 5500,
                                       review_above_minor = 3000",
        )
        .await
        .unwrap();

    // Above the limit an order waits for staff, and no page exists.
    let waiting = shop.try_order("command-2", "dm-15000").await.unwrap();
    assert_eq!(waiting.order.review, "waiting");
    assert_eq!(waiting.redirect_url, None);
    assert_eq!(
        shop.try_order("command-3", "dm-6500")
            .await
            .unwrap_err()
            .to_string(),
        "daily_limit"
    );
    shop.client
        .batch_execute("UPDATE payment_orders SET created_at = now() - INTERVAL '2 days'")
        .await
        .unwrap();
    assert_eq!(
        shop.try_order("command-3", "dm-6500")
            .await
            .map(|_| ())
            .unwrap_err()
            .to_string(),
        "monthly_limit"
    );
    shop.client
        .batch_execute("UPDATE payment_orders SET review = 'approved'")
        .await
        .unwrap();
    let approved = shop
        .database
        .open_payment_checkout(
            &shop.gateways,
            SITE,
            shop.user_id,
            waiting.order.id,
            adapter_provider_payments::Locale::EnUs,
        )
        .await
        .unwrap();
    assert!(approved.redirect_url.is_some());
}

/// PAY-003: with live credentials and the switch, but not all conditions,
/// nothing is offered and nothing is asked of the gateway.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_payments_wait_for_every_condition() {
    let shop = Shop::open(Provider::Stripe).await;
    let live = adapter_provider_payments::Gateways::from_settings(
        |name| {
            Ok(match name {
                "STRIPE_SECRET_KEY" => Some("sk_live_not_a_real_key".to_string()),
                "STRIPE_WEBHOOK_SECRETS" => Some("whsec_x".to_string()),
                "PAYMENTS_LIVE_ENABLED" => Some("true".to_string()),
                _ => None,
            })
        },
        "production",
    );
    shop.client
        .batch_execute(
            "UPDATE payment_settings SET seller_name = 'S', seller_address = 'A',
                 seller_contact = 'C', allowed_countries = '{PT}', minimum_age = 18,
                 terms_version = '1'",
        )
        .await
        .unwrap();
    let offer = shop.database.payment_offer(&live).await.unwrap();
    assert!(offer.providers.is_empty());
    assert_eq!(
        offer.settings.missing_for_live(),
        ["financialRetentionMonths"]
    );
    let refused = shop
        .database
        .create_payment_order(
            &live,
            "https://game.example",
            "s",
            shop.user_id,
            &order_input(Provider::Stripe, "command-1", "dm-500"),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), "live_payments_incomplete");
    assert_eq!(shop.number("SELECT COUNT(*) FROM payment_orders").await, 0);
    shop.client
        .batch_execute("UPDATE payment_settings SET financial_retention_months = 120")
        .await
        .unwrap();
    assert_eq!(
        shop.database
            .payment_offer(&live)
            .await
            .unwrap()
            .providers
            .len(),
        1
    );
}

/// Adyen tells about refunds and disputes only by notice. Its daily report
/// finds a lost one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_finds_a_lost_refund_and_dispute() {
    let shop = Shop::open(Provider::Adyen).await;
    let (first, first_payment) = shop.buy("command-1").await;
    let (second, second_payment) = shop.buy("command-2").await;
    let Bank::Adyen(fake) = &shop.bank else {
        unreachable!()
    };
    let name = "payments_accounting_report_2026_12_21.csv";
    fake.publish_report(
        name,
        &[
            (
                "Authorised",
                &first_payment,
                "",
                &first.reference,
                "",
                "2.99 USD",
            ),
            (
                "Refunded",
                &first_payment,
                "REFUND0000000077",
                &first.reference,
                "",
                "2.99 USD",
            ),
            (
                "Chargeback",
                &second_payment,
                "DISPUTE000000077",
                &second.reference,
                "",
                "2.99 USD",
            ),
            (
                "Refunded",
                "OTHERSHOP0000001",
                "REFUND0000000078",
                "order-9",
                "",
                "5.00 USD",
            ),
        ],
    );
    let ready = adapter_provider_payments::fake::FakeAdyen::item(
        "REPORT_AVAILABLE",
        true,
        name,
        "",
        "",
        (0, "EUR"),
        payment_support::now(),
    );
    let notice = adapter_provider_payments::fake::FakeAdyen::webhook(
        vec![ready],
        adapter_provider_payments::fake::FakeAdyen::CURRENT_KEY,
    );
    shop.deliver(&notice).await.unwrap();
    assert_eq!(shop.balance().await, START + 1_000);
    shop.work().await;
    assert_eq!(shop.balance().await, START);
    assert_eq!(shop.status(&first).await, "refunded");
    assert_eq!(shop.status(&second).await, "disputed");
    let report = shop
        .client
        .query_one("SELECT lines, changed, unknown FROM payment_reports", &[])
        .await
        .unwrap();
    assert_eq!(
        (
            report.get::<_, i32>(0),
            report.get::<_, i32>(1),
            report.get::<_, i32>(2)
        ),
        (4, 2, 1)
    );
}
