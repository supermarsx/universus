//! No live Stripe connections. Persist only the outcome of a verified renewal.
use adapter_provider_payments::Gateways;
use platform_db::{PrivacyRequestCreateInput, PrivacyRequestType, PurchaseError};
use platform_testkit::TestDatabase;

#[tokio::test]
async fn recurring_access_is_scoped_expires_and_must_stop_renewing_before_erasure() {
    let site = TestDatabase::create().await;
    let client = site.client().await;
    let db = site.database();
    let user: i32 = client
        .query_one(
            "INSERT INTO users (username,email,password_hash,universe_id)
 VALUES ('Supporter','funding@example.test','hashed-test-password',1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let gateways = Gateways::from_settings(
        |name| {
            Ok(match name {
                "STRIPE_SECRET_KEY" => Some("sk_test_funding".into()),
                "STRIPE_FUNDING_WEBHOOK_SECRET" => Some("whsec_funding".into()),
                _ => None,
            })
        },
        "test",
    );
    let off = Gateways::from_settings(|_| Ok(None), "test");
    assert!(!platform_db::funding_available(&off));
    assert!(matches!(
        db.funding_checkout(
            &gateways,
            user,
            "membership",
            500,
            "EUR",
            "test-command",
            "https://example.test/funding"
        )
        .await,
        Err(PurchaseError::EmailUnverified)
    ));
    platform_testkit::verify_address(&client, user).await;
    assert!(matches!(
        db.funding_checkout(
            &gateways,
            user,
            "membership",
            500,
            "EUR",
            "test-command",
            "https://example.test/funding"
        )
        .await,
        Err(PurchaseError::Invalid(_))
    ));
    let insert="INSERT INTO funding_payments(reference,universe_id,user_id,command_id,mode,kind,cents,currency)
 VALUES ($1,1,$2,$1,'test','membership',500,'EUR')";
    client.execute(insert, &[&"ref1", &user]).await.unwrap();
    assert!(client.execute(insert, &[&"ref2", &user]).await.is_err());
    assert_eq!(
        db.funding_status(&gateways, user).await.unwrap()["memberActive"],
        false
    );
    client
        .execute(
            "UPDATE funding_payments SET paid=true,paid_until=now()+interval '1 day',
 customer_id='cus_1',subscription_id='sub_1',checked_at=now() WHERE user_id=$1",
            &[&user],
        )
        .await
        .unwrap();
    let status = db.funding_status(&gateways, user).await.unwrap();
    assert_eq!(status["memberActive"], true);
    assert_eq!(status["membershipPortal"], true);
    assert_eq!(status["donationActive"], false);
    assert_eq!(
        db.funding_status(&off, user).await.unwrap()["memberActive"],
        false
    );
    assert_eq!(
        db.funding_status(&gateways, user + 1).await.unwrap()["memberActive"],
        false
    );
    assert!(matches!(
        db.funding_portal(
            &gateways,
            user + 1,
            "membership",
            "https://example.test/funding"
        )
        .await,
        Err(PurchaseError::NotFound)
    ));
    let erase = || PrivacyRequestCreateInput {
        universe_id: 1,
        user_id: user,
        request_type: PrivacyRequestType::Erasure,
        idempotency_key: "funding-erasure".into(),
        request_source: "integration_test".into(),
        requester_ip_digest: None,
        encrypted_payload: None,
        erasure_cooling_off_seconds: Some(0),
    };
    let error = db.create_privacy_request(erase()).await.unwrap_err();
    assert!(
        error.to_string().contains("cancel recurring funding"),
        "{error}"
    );
    client
        .execute(
            "UPDATE funding_payments SET cancelling=true WHERE user_id=$1",
            &[&user],
        )
        .await
        .unwrap();
    assert_eq!(
        db.funding_status(&gateways, user).await.unwrap()["memberActive"],
        true
    );
    db.create_privacy_request(erase()).await.unwrap();
    client
        .execute(
            "UPDATE funding_payments SET paid_until=now()-interval '1 second' WHERE user_id=$1",
            &[&user],
        )
        .await
        .unwrap();
    assert_eq!(
        db.funding_status(&gateways, user).await.unwrap()["memberActive"],
        false
    );
}

/// A deliberately silent payment provider. No browser return or webhook
/// updates the row. The next status check must verify every payment object.
#[tokio::test]
async fn missed_webhook_recovers_once_from_stripe_and_a_refund_removes_access() {
    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let site = TestDatabase::create().await;
    let client = site.client().await;
    let db = site.database();
    let user: i32 = client
        .query_one(
            "INSERT INTO users (username,email,password_hash,universe_id)
 VALUES ('Astronomer','member@example.test','hashed-test-password',1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    platform_testkit::verify_address(&client, user).await;
    client.execute("UPDATE config_parameters SET current_value='optional' WHERE parameter_key='funding.membership_mode'",&[]).await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let gateways = Gateways::from_settings(
        |name| {
            Ok(match name {
                "STRIPE_SECRET_KEY" => Some("sk_test_funding".into()),
                "STRIPE_FUNDING_WEBHOOK_SECRET" => Some("whsec_funding".into()),
                "STRIPE_TEST_BASE_URL" => Some(endpoint.clone()),
                _ => None,
            })
        },
        "test",
    );
    let server = tokio::spawn(async move {
        let mut reference = String::new();
        let mut previous_key = String::new();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let start = now - 300;
        let end = start + 30 * 86400;
        for call in 0..12 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut data = Vec::new();
            let request = loop {
                let mut chunk = [0; 4096];
                let n = stream.read(&mut chunk).await.unwrap();
                assert!(n > 0);
                data.extend_from_slice(&chunk[..n]);
                let text = std::str::from_utf8(&data).unwrap();
                if let Some((headers, body)) = text.split_once("\r\n\r\n") {
                    let len = headers
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length: "))
                        .map(|n| n.parse::<usize>().unwrap())
                        .unwrap_or_default();
                    if body.len() >= len {
                        break text.to_owned();
                    }
                }
            };
            let path = request.split_whitespace().nth(1).unwrap();
            let answer=match path {
 "/v1/checkout/sessions" | "/v1/checkout/sessions/cs_1"=>{
 if path=="/v1/checkout/sessions"{
 let key=request.lines().find_map(|s|s.strip_prefix("idempotency-key: ")).unwrap();
 if previous_key.is_empty(){previous_key=key.to_owned()}else{assert_eq!(previous_key,key)}
 reference=request.split("client_reference_id=").nth(1).unwrap().split('&').next().unwrap().to_owned();
 }
 json!({"livemode":false,"id":"cs_1","status":if call<2{"open"}else{"complete"},"mode":"subscription",
 "client_reference_id":reference,"metadata":{"funding_reference":reference},"amount_total":500,"currency":"eur",
 "customer":"cus_1","subscription":"sub_1","url":"https://checkout.stripe.com/test"})
 },
 "/v1/subscriptions/sub_1"=>json!({"livemode":false,"id":"sub_1","customer":"cus_1","status":"active",
 "metadata":{"funding_reference":reference},"latest_invoice":"in_1",
 "items":{"data":[{"price":{"id":"price_a","currency":"eur","unit_amount":500,"recurring":{"interval":"month","interval_count":1}},"quantity":1,"current_period_start":start,"current_period_end":end}]}}),
 "/v1/invoices/in_1"=>json!({"livemode":false,"id":"in_1","customer":"cus_1","parent":{"subscription_details":{"subscription":"sub_1"}},
 "status":"paid","currency":"eur","amount_paid":500,"amount_remaining":0,
 "lines":{"data":[{"amount":500,"currency":"eur","pricing":{"price_details":{"price":"price_a"}},"period":{"start":start,"end":end}}]}}),
 p if p.starts_with("/v1/invoice_payments?")=>json!({"data":[{"invoice":"in_1","amount_paid":500,"currency":"eur","status":"paid","payment":{"type":"payment_intent","payment_intent":"pi_1"}}]}),
 p if p.starts_with("/v1/payment_intents/pi_1?")=>json!({"id":"pi_1","livemode":false,"customer":"cus_1","status":"succeeded","amount_received":500,"currency":"eur",
 "latest_charge":{"livemode":false,"payment_intent":"pi_1","amount_captured":500,"currency":"eur","paid":true,"amount_refunded":if call>6 {500}else{0},"disputed":false}}),
 _=>panic!("unexpected call {path}")
 }.to_string();
            let response=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{answer}",answer.len());
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    for cmd in ["first-command", "other-command"] {
        let url = db
            .funding_checkout(
                &gateways,
                user,
                "membership",
                500,
                "EUR",
                cmd,
                "https://example.test/funding",
            )
            .await
            .unwrap();
        assert_eq!(url, "https://checkout.stripe.com/test");
    }
    let one = client
        .query_one(
            "SELECT count(*),bool_or(paid) FROM funding_payments WHERE user_id=$1",
            &[&user],
        )
        .await
        .unwrap();
    assert_eq!(one.get::<_, i64>(0), 1);
    assert!(!one.get::<_, bool>(1));
    assert_eq!(
        db.funding_status(&gateways, user).await.unwrap()["memberActive"],
        true
    );
    client
        .execute(
            "UPDATE funding_payments SET checked_at=now()-interval '2 hours' WHERE user_id=$1",
            &[&user],
        )
        .await
        .unwrap();
    assert_eq!(
        db.funding_status(&gateways, user).await.unwrap()["memberActive"],
        false
    );
    tokio::time::timeout(std::time::Duration::from_secs(3), server)
        .await
        .unwrap()
        .unwrap();
}
