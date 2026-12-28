//! Requests that overlap a slow gateway or each other: refunds, orders given up
//! while their page is made, and the limits on orders that can still be paid
//! (PAY-012, PAY-015, PAY-016, COS-005, COS-007). No real gateway is contacted.

mod payment_support;

use std::time::Duration;

use adapter_provider_payments::fake::{FakeAdyen, Fault, SignedWebhook};
use adapter_provider_payments::{Locale, Provider};
use payment_support::{
    at_every_gateway, balance, futures_join, order_input, sign_up, Bank, Dispute, Order, Shop, SITE,
};
use platform_db::{
    AuthSessionCreateInput, PaymentChange, PaymentCheckout, PaymentOrderDiscount, PurchaseError,
    StaffActor, StaffChange, StaffError, StaffRequest,
};
use serde_json::Value;

/// What a new player has.
const START: i64 = 1_500;
const SLOW: Duration = Duration::from_millis(900);

// ---------------------------------------------------------------------------
// What the gateways saw
// ---------------------------------------------------------------------------

fn requests(bank: &Bank) -> Vec<adapter_provider_payments::fake::Received> {
    match bank {
        Bank::Stripe(fake) => fake.received(),
        Bank::PayPal(fake) => fake.received(),
        Bank::Adyen(fake) => fake.received(),
        Bank::Mollie(fake) => fake.received(),
    }
}

/// Every different refund that was asked of the gateway: key and amount.
fn refunds_asked(bank: &Bank) -> Vec<(String, i64)> {
    let mut asked: Vec<(String, i64)> = requests(bank)
        .into_iter()
        .filter(|request| {
            request.method == "POST"
                && (request.path.ends_with("/refunds") || request.path.ends_with("/refund"))
        })
        .map(|request| {
            let key = ["idempotency-key", "paypal-request-id"]
                .iter()
                .find_map(|name| request.headers.get(*name))
                .expect("a refund carries a key")
                .clone();
            let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let minor = match bank {
                Bank::Stripe(_) => String::from_utf8(request.body.clone())
                    .unwrap()
                    .split('&')
                    .find_map(|field| field.strip_prefix("amount=").map(str::to_string))
                    .unwrap(),
                Bank::Adyen(_) => body["amount"]["value"].to_string(),
                _ => body["amount"]["value"].as_str().unwrap().replace('.', ""),
            };
            (key, minor.parse().unwrap())
        })
        .collect();
    asked.sort();
    asked.dedup();
    asked
}

/// How often a page was closed. PayPal cannot close one; there nothing is
/// collected after the order was given up.
fn pages_closed(bank: &Bank) -> usize {
    requests(bank)
        .iter()
        .filter(|request| match bank {
            Bank::Stripe(_) => request.path.ends_with("/expire"),
            Bank::Adyen(_) => request.method == "PATCH",
            Bank::Mollie(_) => request.method == "DELETE",
            Bank::PayPal(_) => false,
        })
        .count()
}

/// Every balance is the sum of its ledger, each order gave what its money is
/// worth, and the orders hold what the buyers paid less what went back.
async fn books_agree(shop: &Shop, taken: i64) {
    for user in shop
        .client
        .query("SELECT id FROM users ORDER BY id", &[])
        .await
        .unwrap()
    {
        balance(&shop.client, user.get(0)).await;
    }
    let mut held = 0;
    for row in shop
        .client
        .query(
            "SELECT ordered.record, ordered.credited, ordered.dark_matter, ordered.amount_minor,
                    CASE WHEN taken.state = 'released' THEN taken.regular_price
                         ELSE ordered.amount_minor END AS basis,
                    (SELECT COALESCE(SUM(amount), 0)::BIGINT FROM dark_matter_ledger
                     WHERE reference LIKE ordered.reference || ':%') AS entries
             FROM payment_orders AS ordered
             LEFT JOIN shop_discount_uses AS taken ON taken.order_id = ordered.id",
            &[],
        )
        .await
        .unwrap()
    {
        let record: adapter_provider_payments::PaymentRecord =
            serde_json::from_value(row.get("record")).unwrap();
        let retained = record.retained().minor();
        let credited: i32 = row.get("credited");
        assert_eq!(i64::from(credited), row.get::<_, i64>("entries"));
        assert_eq!(
            i64::from(credited),
            i64::from(row.get::<_, i32>("dark_matter")) * retained / row.get::<_, i64>("basis")
        );
        held += retained;
    }
    let returned: i64 = refunds_asked(&shop.bank)
        .iter()
        .map(|(_, minor)| minor)
        .sum();
    assert_eq!(held, taken - returned, "money taken less money returned");
}

// ---------------------------------------------------------------------------
// Refunds
// ---------------------------------------------------------------------------

async fn office(shop: &Shop) -> StaffActor {
    let (boss, _) = sign_up(&shop.database, &shop.client, "Boss").await;
    shop.db.grant_staff_role(boss, "superadmin").await;
    let session = platform_auth::generate_secure_id();
    shop.database
        .create_auth_session(AuthSessionCreateInput {
            account_id: boss.to_string(),
            session_id: session.clone(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![1; 32],
        })
        .await
        .unwrap();
    shop.db.open_staff_session(&session).await;
    StaffActor::session(boss, &session, None)
}

/// Stores a refund as the admin interface does.
async fn request_refund(
    shop: &Shop,
    staff: &StaffActor,
    order: i64,
    amount_minor: i64,
) -> Result<i64, StaffError> {
    let change = PaymentChange::Refund {
        order_id: order,
        amount_minor,
    };
    let request = StaffRequest {
        command_id: platform_auth::generate_secure_id()[..20].to_string(),
        reason: Some("test".to_string()),
        change: StaffChange::Payment(change),
    };
    let answer = shop.database.staff_change(staff, &request).await?;
    Ok(answer["refundId"].as_i64().unwrap())
}

async fn five_refunds(shop: &Shop, staff: &StaffActor, order: i64, minor: i64) -> usize {
    shop.bank.fail_next(Fault::WorkThenWait(SLOW), 2);
    futures_join((0..5).map(|_| async move {
        let refund = request_refund(shop, staff, order, minor).await?;
        shop.database
            .send_payment_refund(&shop.gateways, refund)
            .await
            .expect("the gateway takes it");
        Ok::<_, StaffError>(())
    }))
    .await
    .into_iter()
    .filter(|result| match result {
        Ok(()) => true,
        Err(StaffError::Conflict("more_than_paid")) => false,
        Err(other) => panic!("{other:?}"),
    })
    .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refunds_at_once_never_exceed_the_payment() {
    at_every_gateway(|shop| async move {
        let staff = office(&shop).await;
        let (whole, whole_payment) = shop.buy("command-1").await;
        assert_eq!(five_refunds(&shop, &staff, whole.id, 299).await, 1);
        shop.deliver(&shop.bank.refunded(&whole, &whole_payment, 1, 299))
            .await
            .unwrap();

        let (parts, parts_payment) = shop.buy("command-2").await;
        assert_eq!(five_refunds(&shop, &staff, parts.id, 100).await, 2);
        let asked = refunds_asked(&shop.bank);
        assert_eq!(asked.len(), 3, "{asked:?}");
        // Repeating what was sent asks for nothing new.
        shop.make_due().await;
        shop.work().await;
        assert_eq!(refunds_asked(&shop.bank), asked);
        let first = if matches!(shop.bank, Bank::Mollie(_)) {
            1
        } else {
            2
        };
        for number in [first, first + 1] {
            let notice = match &shop.bank {
                Bank::Adyen(_) => adyen_refunded(&shop.bank, &parts_payment, number, 100),
                bank => bank.refunded(&parts, &parts_payment, number, 100),
            };
            shop.deliver(&notice).await.unwrap();
        }
        assert_eq!(shop.status_of(parts.id).await, "partly_refunded");
        books_agree(&shop, 598).await;
    })
    .await;
}

/// Adyen confirms the `number`th refund, whichever was asked for last.
fn adyen_refunded(bank: &Bank, payment: &str, number: u32, minor: i64) -> SignedWebhook {
    let mut references: Vec<String> = Vec::new();
    for request in requests(bank) {
        if request.path.ends_with("/refunds") {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let reference = body["reference"].as_str().unwrap().to_string();
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
    }
    let item = FakeAdyen::item(
        "REFUND",
        true,
        &format!("REFUND{number:010}"),
        payment,
        &references[number as usize - 1],
        (minor, "USD"),
        payment_support::now(),
    );
    FakeAdyen::webhook(vec![item], FakeAdyen::CURRENT_KEY)
}

/// Four buyers order, pay and give up at the same moment, for two pieces of a
/// sale, with slow answers and lost ones. Then everything is counted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_everything_at_once_the_books_agree() {
    at_every_gateway(|shop| async move {
        let shop = &shop;
        shop.client
            .batch_execute(
                "INSERT INTO shop_sales
                     (target_kind, target_code, currency, price, starts_at, ends_at, stock)
                 VALUES ('pack', 'dm-500', 'USD', 150, now(), now() + INTERVAL '1 day', 2)",
            )
            .await
            .unwrap();
        let mut buyers = vec![shop.user_id];
        for name in ["Second", "Third", "Fourth"] {
            buyers.push(sign_up(&shop.database, &shop.client, name).await.0);
        }
        shop.bank
            .fail_next(Fault::WorkThenWait(Duration::from_millis(80)), 30);
        let paid = futures_join(buyers.iter().zip(0_u64..).map(|(buyer, place)| async move {
            let mut paid = Vec::new();
            for round in 0..5_u64 {
                let command = format!("command-{round}");
                let pause = Duration::from_millis((place * 37 + round * 53) % 160);
                let (opened, ()) =
                    tokio::join!(lowered_order(shop, *buyer, &command, None, None), async {
                        if (place + round).is_multiple_of(3) {
                            let id = started(shop, *buyer, &command).await;
                            tokio::time::sleep(pause).await;
                            // Whether it is still possible is not the point.
                            let _ = shop
                                .database
                                .cancel_payment_order(&shop.gateways, *buyer, id)
                                .await;
                        }
                    });
                let Ok(opened) = opened else { continue };
                let order = shop.stored(opened.order.id).await;
                if order.checkout.is_empty() {
                    continue;
                }
                let notice = shop.bank.pay(&order, order.amount);
                let _ = tokio::join!(
                    shop.deliver(&notice),
                    shop.deliver(&notice),
                    shop.database
                        .cancel_payment_order(&shop.gateways, *buyer, order.id),
                );
                paid.push(order);
            }
            paid
        }))
        .await
        .concat();
        assert!(paid.len() > 10, "{}", paid.len());
        for _ in 0..3 {
            look_again(shop).await;
        }
        // PayPal has the money once it was collected, the others at once.
        let collected: Vec<String> = requests(&shop.bank)
            .into_iter()
            .filter(|request| request.path.ends_with("/capture"))
            .map(|request| request.path)
            .collect();
        let taken: i64 = paid
            .iter()
            .filter(|order| {
                !matches!(shop.bank, Bank::PayPal(_))
                    || collected
                        .iter()
                        .any(|path| path.contains(&format!("/{}/", order.checkout)))
            })
            .map(|order| order.amount)
            .sum();
        books_agree(shop, taken).await;
        assert!(shop.number(HELD).await <= 2, "never more than the stock");
        assert_eq!(
            shop.number(
                "SELECT COUNT(*) FROM shop_discount_uses AS taken
                 JOIN payment_orders AS ordered ON ordered.id = taken.order_id
                 WHERE taken.state = 'released' AND ordered.credited = 500"
            )
            .await,
            0,
            "no whole pack at a price that was given back"
        );
    })
    .await;
}

/// A refund waits, and the buyer's bank takes the same money back meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dispute_counts_before_a_waiting_refund_is_sent() {
    at_every_gateway(|shop| async move {
        let staff = office(&shop).await;
        let (order, payment) = shop.buy("command-1").await;
        let waiting = request_refund(&shop, &staff, order.id, 200).await.unwrap();
        shop.deliver(&shop.bank.dispute(&order, &payment, Dispute::Open))
            .await
            .unwrap();
        shop.database
            .send_payment_refund(&shop.gateways, waiting)
            .await
            .expect_err("the money is not ours any more");
        assert!(refunds_asked(&shop.bank).is_empty());
        assert!(matches!(
            request_refund(&shop, &staff, order.id, 1).await,
            Err(StaffError::Conflict("more_than_paid"))
        ));
        assert_eq!(shop.balance().await, START);
    })
    .await;
}

/// Adyen cannot be asked whether a refund was made. While that is not known,
/// its money cannot be given back a second time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unclear_refund_still_counts() {
    let shop = Shop::open(Provider::Adyen).await;
    let staff = office(&shop).await;
    let (order, _) = shop.buy("command-1").await;
    let refund = request_refund(&shop, &staff, order.id, 299).await.unwrap();
    shop.bank.fail_next(Fault::WorkThenFail, 3);
    shop.database
        .send_payment_refund(&shop.gateways, refund)
        .await
        .expect_err("no answer");
    shop.client
        .batch_execute("UPDATE payment_refunds SET created_at = now() - INTERVAL '3 hours'")
        .await
        .unwrap();
    shop.make_due().await;
    shop.work().await;
    assert_eq!(
        shop.number("SELECT COUNT(*) FROM payment_refunds WHERE state = 'failed'")
            .await,
        1
    );
    assert!(matches!(
        request_refund(&shop, &staff, order.id, 299).await,
        Err(StaffError::Conflict("more_than_paid"))
    ));
    // Staff looked at Adyen: it was not made.
    shop.client
        .batch_execute("UPDATE payment_differences SET resolved_at = now()")
        .await
        .unwrap();
    request_refund(&shop, &staff, order.id, 299).await.unwrap();
}

// ---------------------------------------------------------------------------
// Orders given up while their page is made
// ---------------------------------------------------------------------------

async fn lowered_order(
    shop: &Shop,
    user_id: i32,
    command: &str,
    code: Option<&str>,
    shown_minor: Option<i64>,
) -> Result<PaymentCheckout, PurchaseError> {
    shop.database
        .create_discounted_payment_order(
            &shop.gateways,
            SITE,
            "shard-test",
            user_id,
            &order_input(shop.bank.provider(), command, "dm-500"),
            &PaymentOrderDiscount {
                promo_code: code.map(str::to_string),
                shown_minor,
                shown_terms_version: None,
            },
        )
        .await
}

/// The order of this command, as soon as the gateway is asked for its page.
async fn started(shop: &Shop, user_id: i32, command: &str) -> i64 {
    for _ in 0..500 {
        let row = shop
            .client
            .query_opt(
                "SELECT id FROM payment_orders
                 WHERE user_id = $1 AND command_id = $2 AND checkout_started_at IS NOT NULL",
                &[&user_id, &command],
            )
            .await
            .unwrap();
        if let Some(row) = row {
            return row.get(0);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the order never started");
}

async fn give_up(shop: &Shop, user_id: i32, order: i64) -> String {
    shop.database
        .cancel_payment_order(&shop.gateways, user_id, order)
        .await
        .unwrap()
        .status
}

const HELD: &str = "SELECT COUNT(*) FROM shop_discount_uses WHERE state <> 'released'";

/// Places an order, and gives it up while the gateway makes its page.
async fn given_up_too_early(
    shop: &Shop,
    user_id: i32,
    command: &str,
    code: Option<&str>,
    price: i64,
) -> Order {
    // PayPal is asked for a login first.
    shop.bank.fail_next(Fault::WorkThenWait(SLOW), 2);
    let (opened, id) = tokio::join!(
        lowered_order(shop, user_id, command, code, Some(price)),
        async {
            let id = started(shop, user_id, command).await;
            assert_eq!(give_up(shop, user_id, id).await, "cancelled");
            id
        }
    );
    assert!(
        matches!(opened, Err(PurchaseError::Refused("not_payable"))),
        "{opened:?}"
    );
    let order = shop.stored(id).await;
    assert_eq!(shop.status_of(id).await, "cancelled");
    assert_ne!(order.checkout, "", "the page that has to be closed");
    order
}

/// Leads the scheduler and the daily comparison over all orders.
async fn look_again(shop: &Shop) {
    shop.client
        .batch_execute("DELETE FROM payment_reconciliations")
        .await
        .unwrap();
    shop.make_due().await;
    shop.work().await;
}

/// COS-005.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_given_back_is_not_used_by_the_old_order() {
    at_every_gateway(|shop| async move {
        let (other, _) = sign_up(&shop.database, &shop.client, "Other").await;
        shop.client
            .batch_execute(
                "INSERT INTO promotion_codes
                     (code, starts_at, ends_at, kind, area, percent, max_uses)
                 VALUES ('ONE-ORDER', now(), now() + INTERVAL '1 day', 'percent', 'payment', 33, 1)",
            )
            .await
            .unwrap();
        let old = given_up_too_early(&shop, shop.user_id, "command-1", Some("ONE-ORDER"), 201).await;
        assert_eq!(shop.number(HELD).await, 0);
        let taken = lowered_order(&shop, other, "command-1", Some("ONE-ORDER"), Some(201))
            .await
            .unwrap()
            .order;
        look_again(&shop).await;
        assert_eq!(shop.status_of(old.id).await, "cancelled");
        assert!(matches!(
            shop.database
                .open_payment_checkout(&shop.gateways, SITE, shop.user_id, old.id, Locale::PtPt)
                .await,
            Err(PurchaseError::Refused("not_payable"))
        ));

        // The buyer was faster than the closing of the page.
        let late = shop.bank.pay(&old, old.amount);
        for _ in 0..3 {
            shop.deliver(&late).await.unwrap();
        }
        look_again(&shop).await;
        assert_eq!(shop.number(HELD).await, 1, "only the new order holds it");
        let mut taken_money = 0;
        if matches!(shop.bank, Bank::PayPal(_)) {
            // PayPal takes no money before we collect it.
            assert_eq!(shop.status_of(old.id).await, "cancelled");
            assert_eq!(shop.balance().await, START);
        } else {
            // The money is there, at the regular price: 500 * 2.01 / 2.99.
            assert_eq!(shop.status_of(old.id).await, "paid");
            assert_eq!(shop.balance().await, START + 336);
            assert_eq!(
                shop.number(
                    "SELECT COUNT(*) FROM payment_differences
                     WHERE kind IN ('paid_after_cancel', 'discount_lost') AND resolved_at IS NULL"
                )
                .await,
                2
            );
            taken_money += 201;
        }
        let new = shop.stored(taken.id).await;
        shop.deliver(&shop.bank.pay(&new, new.amount)).await.unwrap();
        assert_eq!(balance(&shop.client, other).await, START + 500);
        books_agree(&shop, taken_money + 201).await;
    })
    .await;
}

/// COS-007: one piece is sold once, however often orders are given up early.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stock_given_back_is_sold_once() {
    at_every_gateway(|shop| async move {
        shop.client
            .batch_execute(
                "INSERT INTO shop_sales
                     (target_kind, target_code, currency, price, starts_at, ends_at, stock)
                 VALUES ('pack', 'dm-500', 'USD', 150, now(), now() + INTERVAL '1 day', 1)",
            )
            .await
            .unwrap();
        for command in ["command-1", "command-2"] {
            given_up_too_early(&shop, shop.user_id, command, None, 150).await;
        }
        lowered_order(&shop, shop.user_id, "command-3", None, Some(150))
            .await
            .unwrap();
        assert!(matches!(
            lowered_order(&shop, shop.user_id, "command-4", None, Some(150)).await,
            Err(PurchaseError::Refused("price_changed"))
        ));
        assert_eq!(shop.number(HELD).await, 1);
        look_again(&shop).await;
        assert_eq!(
            shop.number("SELECT COUNT(*) FROM payment_orders WHERE status = 'pending'")
                .await,
            1
        );
    })
    .await;
}

/// The process ends at each step between giving an order up and closing its
/// page. The scheduler closes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_is_closed_after_a_crash() {
    at_every_gateway(|shop| async move {
        let has_pages = usize::from(!matches!(shop.bank, Bank::PayPal(_)));
        // The page is made, and nobody is there for the answer.
        shop.bank.fail_next(Fault::WorkThenHang, 1);
        let asked = requests(&shop.bank).len();
        let first = tokio::select! {
            answer = shop.try_order("command-1", "dm-500") => panic!("answered: {answer:?}"),
            // The process ends here, however long it took to come so far.
            id = async {
                let id = started(&shop, shop.user_id, "command-1").await;
                while requests(&shop.bank).len() == asked {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                assert_eq!(give_up(&shop, shop.user_id, id).await, "cancelled");
                id
            } => id,
        };
        look_again(&shop).await;
        assert_eq!(shop.status_of(first).await, "cancelled");
        assert_eq!(pages_closed(&shop.bank), has_pages);
        assert_eq!(shop.payable().await, 0);

        // It ends while the page is being closed: the gateway does not answer.
        shop.bank.fail_next(Fault::WorkThenWait(SLOW), 1);
        let closing = async {
            let id = started(&shop, shop.user_id, "command-2").await;
            assert_eq!(give_up(&shop, shop.user_id, id).await, "cancelled");
            shop.bank.fail_next(Fault::Refuse(503), 12);
            id
        };
        let (refused, second) = tokio::join!(shop.try_order("command-2", "dm-500"), closing);
        assert!(matches!(
            refused,
            Err(PurchaseError::Refused("not_payable"))
        ));
        assert_eq!(shop.status_of(second).await, "cancelled");
        for _ in 0..12 {
            look_again(&shop).await;
        }
        assert_eq!(shop.status_of(second).await, "cancelled");
        assert_eq!(shop.payable().await, 0);
        if has_pages == 1 {
            assert!(pages_closed(&shop.bank) >= 2);
        }
        assert_eq!(
            shop.number("SELECT COUNT(*) FROM payment_orders WHERE next_check_at IS NOT NULL")
                .await,
            0,
            "nothing is left to do"
        );
    })
    .await;
}

/// The page arrives between the look at an order and giving it up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn giving_up_and_opening_at_once_agree() {
    at_every_gateway(|shop| async move {
        for round in 0..6_u64 {
            let command = format!("command-{round}");
            let (opened, _) = tokio::join!(shop.try_order(&command, "dm-500"), async {
                let id = started(&shop, shop.user_id, &command).await;
                tokio::time::sleep(Duration::from_millis(round * 3)).await;
                assert_eq!(give_up(&shop, shop.user_id, id).await, "cancelled");
            });
            if let Err(error) = &opened {
                assert!(matches!(error, PurchaseError::Refused("not_payable")));
            }
            look_again(&shop).await;
            assert_eq!(shop.payable().await, 0);
            assert_eq!(
                shop.number("SELECT COUNT(*) FROM payment_orders WHERE status <> 'cancelled'")
                    .await,
                0
            );
        }
    })
    .await;
}

// ---------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------

/// An order whose page the gateway refused to make can be opened again, so it
/// counts, at every gateway.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_order_that_can_be_opened_again_counts() {
    at_every_gateway(|shop| async move {
        let first = shop.try_order("command-1", "dm-15000").await.unwrap();
        shop.bank.fail_next(Fault::Refuse(400), 1);
        shop.try_order("command-2", "dm-15000")
            .await
            .expect_err("the gateway refuses");
        assert_eq!(
            shop.number("SELECT COUNT(*) FROM payment_orders WHERE status = 'failed'")
                .await,
            1
        );
        // 39.99 three times is more than 100.00.
        assert!(matches!(
            shop.try_order("command-3", "dm-15000").await,
            Err(PurchaseError::Refused("daily_limit"))
        ));
        let again = shop.try_order("command-2", "dm-15000").await.unwrap();
        assert!(again.redirect_url.is_some());
        // Given up at the gateway, one makes room.
        assert_eq!(
            give_up(&shop, shop.user_id, first.order.id).await,
            "cancelled"
        );
        shop.try_order("command-3", "dm-15000").await.unwrap();
        assert!(matches!(
            shop.try_order("command-4", "dm-15000").await,
            Err(PurchaseError::Refused("daily_limit"))
        ));
    })
    .await;
}

/// The first attempt on each page fails, and the page stays open (Adyen).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_attempts_that_are_paid_later_stay_within_the_limits() {
    let shop = Shop::open(Provider::Adyen).await;
    let mut orders = Vec::new();
    let mut refused = 0;
    for number in 0..5 {
        match shop
            .try_order(&format!("command-{number}"), "dm-15000")
            .await
        {
            Ok(checkout) => {
                let order = shop.stored(checkout.order.id).await;
                let failed = FakeAdyen::item(
                    "AUTHORISATION",
                    false,
                    &format!("TRY{number:013}"),
                    "",
                    &order.reference,
                    (order.amount, "USD"),
                    payment_support::now(),
                );
                shop.deliver(&FakeAdyen::webhook(vec![failed], FakeAdyen::CURRENT_KEY))
                    .await
                    .unwrap();
                assert_eq!(shop.status_of(order.id).await, "failed");
                orders.push(order);
            }
            Err(PurchaseError::Refused("daily_limit")) => refused += 1,
            Err(other) => panic!("{other:?}"),
        }
    }
    assert_eq!((orders.len(), refused), (2, 3));
    let (paid, open) = (&orders[0], &orders[1]);
    shop.deliver(&shop.bank.pay(paid, paid.amount))
        .await
        .unwrap();
    // Closing the other page makes room for one more.
    assert_eq!(give_up(&shop, shop.user_id, open.id).await, "cancelled");
    shop.try_order("command-8", "dm-15000").await.unwrap();
    assert!(matches!(
        shop.try_order("command-9", "dm-15000").await,
        Err(PurchaseError::Refused("daily_limit"))
    ));
    books_agree(&shop, 3_999).await;
}

/// A payment that has failed for good takes no room.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_payment_that_cannot_be_repeated_does_not_count() {
    at_every_gateway(|shop| async move {
        for command in ["command-1", "command-2"] {
            let checkout = shop.try_order(command, "dm-15000").await.unwrap();
            let order = shop.stored(checkout.order.id).await;
            let notice = match &shop.bank {
                Bank::Stripe(fake) => {
                    fake.finish(&order.checkout, "unpaid", "requires_payment_method");
                    fake.session_event(
                        "checkout.session.async_payment_failed",
                        &order.checkout,
                        "whsec_current",
                        payment_support::now(),
                    )
                }
                Bank::PayPal(fake) => {
                    fake.set_capture_status("DECLINED");
                    shop.bank.pay(&order, order.amount)
                }
                Bank::Mollie(fake) => {
                    fake.set_payment(&order.checkout, "status", "failed".into());
                    fake.webhook(&order.checkout)
                }
                // Its link stays open: see the test before.
                Bank::Adyen(_) => return,
            };
            shop.deliver(&notice).await.unwrap();
            assert_eq!(shop.status_of(order.id).await, "failed");
        }
        shop.try_order("command-3", "dm-15000").await.unwrap();
    })
    .await;
}

// ---------------------------------------------------------------------------
// Older databases
// ---------------------------------------------------------------------------

/// Step 272 on a database with orders from before: one that was given up while
/// its page was made, one that failed, and one that is paid.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orders_from_before_are_taken_over() {
    let shop = Shop::open(Provider::Stripe).await;
    let given_up = shop.order("command-1").await;
    let failed = shop.order("command-2").await;
    let (paid, _) = shop.buy("command-3").await;
    let step = include_str!("../../../database/sql/steps/272_orders_that_can_be_paid.sql");
    shop.client
        .batch_execute(&format!(
            "ALTER TABLE payment_orders DROP COLUMN can_be_paid;
             UPDATE payment_orders
             SET status = 'cancelled', next_check_at = NULL, checkout_id = NULL,
                 record = jsonb_set(record, '{{checkout_id}}', 'null') #- '{{facts,checkout}}'
             WHERE id = {};
             UPDATE payment_orders SET status = 'failed', next_check_at = NULL WHERE id = {};
             UPDATE payment_orders
             SET record = record #- '{{facts,page_may_be_open}}';
             {step}",
            given_up.id, failed.id
        ))
        .await
        .unwrap();
    assert_eq!(shop.payable().await, 2);
    look_again(&shop).await;
    assert_eq!(shop.status_of(given_up.id).await, "cancelled");
    assert_eq!(pages_closed(&shop.bank), 1);
    assert_eq!(shop.status_of(failed.id).await, "pending");
    assert_eq!(shop.status_of(paid.id).await, "paid");
    assert_eq!(shop.payable().await, 1);
}

/// Adyen's notice comes before the answer that names the page, and does not
/// name it either. The order is paid and cannot be given up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_order_paid_before_its_page_is_stored_is_not_given_up() {
    let shop = Shop::open(Provider::Adyen).await;
    shop.bank.fail_next(Fault::WorkThenWait(SLOW), 1);
    let (opened, id) = tokio::join!(shop.try_order("command-1", "dm-500"), async {
        let id = started(&shop, shop.user_id, "command-1").await;
        let order = shop.stored(id).await;
        shop.deliver(&shop.bank.pay(&order, order.amount))
            .await
            .unwrap();
        assert!(matches!(
            shop.database
                .cancel_payment_order(&shop.gateways, shop.user_id, id)
                .await,
            Err(PurchaseError::Refused("not_payable"))
        ));
        id
    });
    assert_eq!(opened.unwrap().order.status, "paid");
    look_again(&shop).await;
    assert_eq!(shop.status_of(id).await, "paid");
    assert_eq!(
        shop.number("SELECT COUNT(*) FROM payment_orders WHERE attention <> '[]'")
            .await,
        0
    );
    books_agree(&shop, 299).await;
}
