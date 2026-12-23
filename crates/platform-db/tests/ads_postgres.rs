//! Which ads a player gets, how often, and with which consent.

mod payment_support;

use std::collections::BTreeSet;

use adapter_provider_payments::Provider;
use payment_support::{now, sign_up, Shop};
use platform_db::{
    AdAnswer, AdCampaign, AdCampaignContent, AdChange, AdContent, AdError, AuthSessionCreateInput,
    Database, PremiumPurchaseInput, StaffActor, StaffChange, StaffError, StaffRequest,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;

const HOST: &str = "ads.example.test";

struct Site {
    client: Client,
    database: Database,
    staff: StaffActor,
    player: i32,
    db: Option<TestDatabase>,
}

/// An open admin session of this account.
async fn open_office(db: &TestDatabase, database: &Database, user_id: i32) -> StaffActor {
    let session = platform_auth::generate_secure_id();
    database
        .create_auth_session(AuthSessionCreateInput {
            account_id: user_id.to_string(),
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
    db.open_staff_session(&session).await;
    StaffActor::session(user_id, &session, None)
}

impl Site {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = db.database();
        let (player, _) = sign_up(&database, &client, "Viewer").await;
        let mut site = Self::on(&db, player).await;
        site.db = Some(db);
        site
    }

    /// Ads are on, with one placement after the other, and house links may
    /// lead to shop.example.com.
    async fn on(db: &TestDatabase, player: i32) -> Self {
        let client = db.client().await;
        let database = db.database();
        let (staff, _) = sign_up(&database, &client, "Manager").await;
        db.grant_staff_role(staff, "ads_manager").await;
        let staff = open_office(db, &database, staff).await;
        let site = Self {
            client,
            database,
            staff,
            player,
            db: None,
        };
        site.settings(true, false, 18, true).await;
        for code in ["sidebar", "footer", "overview", "rankings"] {
            site.change(AdChange::Placement {
                code: code.to_string(),
                enabled: true,
            })
            .await
            .unwrap();
        }
        site
    }

    async fn change(&self, change: AdChange) -> Result<Value, StaffError> {
        self.database
            .staff_change(
                &self.staff,
                &StaffRequest {
                    command_id: platform_auth::generate_secure_id()[..20].to_string(),
                    reason: Some("test".to_string()),
                    change: StaffChange::Ads(change),
                },
            )
            .await
    }

    async fn settings(&self, enabled: bool, third_party: bool, age: i32, purchase: bool) {
        self.change(AdChange::Settings {
            enabled,
            third_party_enabled: third_party,
            adult_age: age,
            purchase_removes_ads: purchase,
            link_hosts: vec!["shop.example.com".to_string()],
        })
        .await
        .unwrap();
    }

    async fn network(&self, name: &str, host: &str, enabled: bool) -> i32 {
        self.save_network(None, name, host, enabled).await
    }

    async fn save_network(&self, id: Option<i32>, name: &str, host: &str, enabled: bool) -> i32 {
        let saved = self
            .change(AdChange::Network {
                id,
                name: name.to_string(),
                privacy_url: "https://network.example.com/privacy".to_string(),
                hosts: vec![host.to_string()],
                enabled,
            })
            .await
            .unwrap();
        saved["adNetworkId"].as_i64().unwrap() as i32
    }

    async fn campaign(&self, campaign: AdCampaign) -> i32 {
        self.save(None, campaign).await.unwrap()
    }

    async fn save(&self, id: Option<i32>, campaign: AdCampaign) -> Result<i32, StaffError> {
        let saved = self
            .change(AdChange::Campaign {
                id,
                campaign: Box::new(campaign),
            })
            .await?;
        Ok(saved["adCampaignId"].as_i64().unwrap() as i32)
    }

    async fn placements(&self, page: &str) -> Vec<String> {
        self.database
            .ads_on_page(self.player, page, "en-US")
            .await
            .unwrap()
            .placements
    }

    async fn shown(&self) -> Option<i32> {
        self.database
            .show_ad(self.player, "overview", "footer", "en-US")
            .await
            .unwrap()
            .map(|ad| ad.campaign_id)
    }

    async fn allow(&self) {
        let question = self
            .database
            .ad_consent(self.player)
            .await
            .unwrap()
            .question;
        let after = self
            .database
            .answer_ad_consent(self.player, Some((question.version, question.adult_age)))
            .await
            .unwrap();
        assert_eq!(after.answer, AdAnswer::Granted);
    }

    async fn answer(&self) -> AdAnswer {
        self.database.ad_consent(self.player).await.unwrap().answer
    }

    async fn number(&self, sql: &str) -> i64 {
        self.client.query_one(sql, &[]).await.unwrap().get(0)
    }
}

fn house() -> AdCampaign {
    AdCampaign {
        name: "Autumn".to_string(),
        enabled: true,
        starts_at_unix: now() - 60,
        ends_at_unix: None,
        placements: vec!["footer".to_string()],
        pages: Vec::new(),
        languages: Vec::new(),
        daily_cap: None,
        weight: 10,
        content: AdCampaignContent::House {
            language: "en-US".to_string(),
            title: "New shirts".to_string(),
            body: None,
            action: "Look".to_string(),
            link_url: "https://shop.example.com/shirts".to_string(),
            image_id: None,
            image_text: None,
        },
    }
}

fn framed(network_id: i32, host: &str) -> AdCampaign {
    AdCampaign {
        content: AdCampaignContent::Network {
            network_id,
            frame_url: format!("https://{host}/frame.html"),
        },
        ..house()
    }
}

#[tokio::test]
async fn everything_is_off_until_staff_turn_it_on() {
    let site = Site::open().await;
    site.campaign(house()).await;
    assert_eq!(site.placements("overview").await, ["footer"]);

    site.settings(false, false, 18, true).await;
    assert!(site.placements("overview").await.is_empty());
    assert_eq!(site.shown().await, None);
    site.settings(true, false, 18, true).await;
    assert!(site.shown().await.is_some());
    site.change(AdChange::Placement {
        code: "footer".to_string(),
        enabled: false,
    })
    .await
    .unwrap();
    assert_eq!(site.shown().await, None);

    // As migrated, before anybody touched it.
    let fresh = TestDatabase::create().await;
    let off: bool = fresh
        .client()
        .await
        .query_one(
            "SELECT NOT enabled AND NOT third_party_enabled AND adult_age = 18
                    AND NOT EXISTS (SELECT 1 FROM ad_placements WHERE enabled)
             FROM ad_settings",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(off);
}

#[tokio::test]
async fn a_campaign_follows_its_schedule_page_and_language() {
    let site = Site::open().await;
    let id = site
        .campaign(AdCampaign {
            starts_at_unix: now() + 3_600,
            ..house()
        })
        .await;
    assert_eq!(site.shown().await, None, "not yet");
    site.save(Some(id), house()).await.unwrap();
    assert_eq!(site.shown().await, Some(id));
    site.save(
        Some(id),
        AdCampaign {
            starts_at_unix: now() - 60,
            ends_at_unix: Some(now() - 1),
            ..house()
        },
    )
    .await
    .unwrap();
    assert_eq!(site.shown().await, None, "over");

    site.save(
        Some(id),
        AdCampaign {
            pages: vec!["research".to_string()],
            languages: vec!["pt-PT".to_string()],
            ..house()
        },
    )
    .await
    .unwrap();
    for (page, language, expected) in [
        ("research", "pt-PT", true),
        ("research", "en-US", false),
        ("overview", "pt-PT", false),
    ] {
        let ad = site
            .database
            .show_ad(site.player, page, "footer", language)
            .await
            .unwrap();
        assert_eq!(ad.is_some(), expected, "{page} {language}");
    }
    // A page without ads has none, whatever a campaign says.
    for page in ["fleet", "account", "login", "galaxy"] {
        assert_eq!(
            site.database
                .show_ad(site.player, page, "footer", "pt-PT")
                .await,
            Err(AdError::Invalid("placement"))
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_daily_limit_holds_for_pages_opened_at_once() {
    let site = Site::open().await;
    let id = site
        .campaign(AdCampaign {
            daily_cap: Some(3),
            ..house()
        })
        .await;
    let views: Vec<_> = (0..24)
        .map(|_| {
            let database = site.database.clone();
            let player = site.player;
            tokio::spawn(async move {
                database
                    .show_ad(player, "overview", "footer", "en-US")
                    .await
                    .unwrap()
                    .is_some()
            })
        })
        .collect();
    let mut shown = 0;
    for view in views {
        shown += i32::from(view.await.unwrap());
    }
    assert_eq!(shown, 3);
    assert_eq!(site.number("SELECT shown FROM ad_counts").await, 3);
    assert!(site.placements("overview").await.is_empty());

    // Another player has a limit of their own, and another campaign fills in.
    let (other, _) = sign_up(&site.database, &site.client, "Other").await;
    assert!(site
        .database
        .show_ad(other, "overview", "footer", "en-US")
        .await
        .unwrap()
        .is_some());
    let second = site.campaign(house()).await;
    assert_eq!(site.shown().await, Some(second));

    // A new day.
    site.client
        .execute("UPDATE ad_views_today SET day = day - 1", &[])
        .await
        .unwrap();
    let mut seen = BTreeSet::new();
    for _ in 0..60 {
        seen.extend(site.shown().await);
    }
    assert_eq!(seen, BTreeSet::from([id, second]));
    assert_eq!(site.database.delete_old_ad_views().await.unwrap(), 2);
    assert_eq!(
        site.number("SELECT COUNT(*) FROM ad_views_today").await,
        1,
        "today's views stay"
    );
}

#[tokio::test]
async fn counts_name_no_player() {
    let site = Site::open().await;
    let id = site.campaign(house()).await;
    site.shown().await;
    let seen = site
        .database
        .show_ad(site.player, "overview", "footer", "en-US")
        .await
        .unwrap()
        .unwrap();
    let click = |placement: &'static str| {
        site.database
            .count_ad_click(site.player, id, placement, seen.view)
    };
    // Not where the ad was seen, and once where it was.
    assert_eq!(click("sidebar").await, Ok(false));
    assert_eq!(click("footer").await, Ok(true));
    assert_eq!(click("footer").await, Ok(false));
    let counts = site.database.ad_counts_for_staff(7).await.unwrap();
    assert_eq!(counts.as_array().unwrap().len(), 1);
    assert_eq!(counts[0]["campaignId"], id);
    assert_eq!(
        (&counts[0]["shown"], &counts[0]["clicked"]),
        (&json!(2), &json!(1))
    );
    assert_eq!(counts[0]["clicksRefused"], 1);
    // Without a limit no views are counted for the player. Which ads were seen is
    // known for a day, for the clicks, and then forgotten.
    assert_eq!(site.number("SELECT COUNT(*) FROM ad_views_today").await, 0);
    let views = "SELECT COUNT(*) FROM ad_views";
    assert_eq!(site.number(views).await, 2);
    site.client
        .execute(
            "UPDATE ad_views SET shown_at = shown_at - INTERVAL '27 hours' WHERE clicked_at IS NOT NULL",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(site.database.delete_old_ad_views().await.unwrap(), 1);
    assert_eq!(site.number(views).await, 1);
    assert_eq!(
        site.number(
            "SELECT COUNT(*) FROM information_schema.columns
             WHERE table_name = 'ad_counts' AND column_name LIKE '%user%'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn third_party_ads_need_a_current_consent() {
    let site = Site::open().await;
    let network = site.network("Example Ads", HOST, true).await;
    site.campaign(framed(network, HOST)).await;
    let page = || site.database.ads_on_page(site.player, "overview", "en-US");
    assert_eq!(page().await.unwrap(), Default::default(), "switched off");

    site.settings(true, true, 18, true).await;
    let asked = page().await.unwrap();
    assert!(asked.placements.is_empty() && asked.frame_hosts.is_empty());
    let question = asked.question.expect("a question");
    assert_eq!(question.networks[0]["name"], "Example Ads");
    assert_eq!(question.networks[0]["hosts"], json!([HOST]));
    assert_eq!(site.shown().await, None);

    // Only to the question on the screen and only as an adult.
    for seen in [
        (question.version - 1, 18),
        (question.version, 17),
        (question.version, 16),
    ] {
        assert_eq!(
            site.database
                .answer_ad_consent(site.player, Some(seen))
                .await,
            Err(AdError::ConsentChanged)
        );
    }
    assert_eq!(site.answer().await, AdAnswer::None);

    site.allow().await;
    let allowed = page().await.unwrap();
    assert_eq!(allowed.placements, ["footer"]);
    assert_eq!(allowed.frame_hosts, [HOST]);
    assert_eq!(allowed.question, None);
    let ad = site
        .database
        .show_ad(site.player, "overview", "footer", "en-US")
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ad.content, AdContent::Network(_)));

    // Withdrawn: nothing more, and nobody asks again.
    let after = site
        .database
        .answer_ad_consent(site.player, None)
        .await
        .unwrap();
    assert_eq!(after.answer, AdAnswer::Refused);
    assert_eq!(page().await.unwrap(), Default::default());
    assert_eq!(site.shown().await, None);
    site.database
        .answer_ad_consent(site.player, None)
        .await
        .unwrap();

    let history: Vec<String> = site
        .client
        .query(
            "SELECT policy_version || ' ' || status || ' ' || (proof_digest IS NOT NULL)
             FROM privacy_consent_events
             WHERE user_id = $1 AND purpose = 'advertising' ORDER BY id",
            &[&site.player],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let version = question.version;
    assert_eq!(
        history,
        [
            format!("ads-{version} granted true"),
            format!("ads-{version} withdrawn false")
        ]
    );
}

#[tokio::test]
async fn a_consent_covers_only_what_was_asked() {
    let site = Site::open().await;
    let first = site.network("Example Ads", HOST, true).await;
    site.network("Sleeping", "sleeping.example.test", false)
        .await;
    site.settings(true, true, 18, true).await;
    site.campaign(framed(first, HOST)).await;
    site.allow().await;

    // One network fewer is still covered.
    site.save_network(Some(first), "Example Ads", HOST, false)
        .await;
    assert_eq!(site.answer().await, AdAnswer::Granted);
    assert_eq!(site.shown().await, None);
    site.save_network(Some(first), "Example Ads", HOST, true)
        .await;
    assert_eq!(site.answer().await, AdAnswer::Granted);
    assert!(site.shown().await.is_some());

    // One more, another host or another age is not.
    let second = site.network("Second", "second.example.test", true).await;
    assert_eq!(site.answer().await, AdAnswer::None);
    assert_eq!(site.shown().await, None);
    site.allow().await;
    site.save_network(Some(second), "Second", "moved.example.test", true)
        .await;
    assert_eq!(site.answer().await, AdAnswer::None);
    site.allow().await;
    site.settings(true, true, 21, true).await;
    assert_eq!(site.answer().await, AdAnswer::None);
    site.allow().await;

    // After its time the question is open again.
    site.client
        .execute(
            "UPDATE privacy_consents SET collected_at = now() - INTERVAL '2 years',
                    expires_at = now() - INTERVAL '1 second'
             WHERE purpose = 'advertising'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(site.answer().await, AdAnswer::None);

    // Who refused is not asked again, whatever changes.
    site.database
        .answer_ad_consent(site.player, None)
        .await
        .unwrap();
    site.network("Third", "third.example.test", true).await;
    assert_eq!(site.answer().await, AdAnswer::Refused);
    let page = site
        .database
        .ads_on_page(site.player, "overview", "en-US")
        .await
        .unwrap();
    assert_eq!(page.question, None);

    let totals = site.database.ad_consent_totals().await.unwrap();
    assert_eq!(
        (&totals["granted"], &totals["denied"]),
        (&json!(0), &json!(1))
    );
}

#[tokio::test]
async fn staff_cannot_save_an_unsafe_ad() {
    let site = Site::open().await;
    let network = site.network("Example Ads", HOST, true).await;
    let with_link = |link: &str| {
        let mut campaign = house();
        if let AdCampaignContent::House { link_url, .. } = &mut campaign.content {
            *link_url = link.to_string();
        }
        campaign
    };
    for (campaign, refusal) in [
        (
            with_link("javascript:alert(1)"),
            StaffError::Invalid("linkUrl"),
        ),
        (
            with_link("http://shop.example.com/"),
            StaffError::Invalid("linkUrl"),
        ),
        (
            with_link("https://elsewhere.example.com/"),
            StaffError::Conflict("link_host_not_allowed"),
        ),
        (
            framed(network, "elsewhere.example.test"),
            StaffError::Conflict("frame_host_not_allowed"),
        ),
        (framed(network + 1, HOST), StaffError::Invalid("networkId")),
        (
            AdCampaign {
                pages: vec!["account".to_string()],
                ..house()
            },
            StaffError::Invalid("pages"),
        ),
        (
            AdCampaign {
                placements: vec!["login".to_string()],
                ..house()
            },
            StaffError::Invalid("placements"),
        ),
        (
            AdCampaign {
                daily_cap: Some(0),
                ..house()
            },
            StaffError::Invalid("dailyCap"),
        ),
        (
            AdCampaign {
                ends_at_unix: Some(now() - 120),
                ..house()
            },
            StaffError::Invalid("endsAtUnix"),
        ),
    ] {
        assert_eq!(site.save(None, campaign).await, Err(refusal));
    }
    for age in [17, 22] {
        let refused = site
            .change(AdChange::Settings {
                enabled: true,
                third_party_enabled: true,
                adult_age: age,
                purchase_removes_ads: true,
                link_hosts: Vec::new(),
            })
            .await;
        assert_eq!(refused, Err(StaffError::Invalid("adultAge")));
    }
    for host in [
        "*.example.test",
        "localhost",
        "a.test; script-src *",
        "10.0.0.1",
    ] {
        let refused = site
            .change(AdChange::Network {
                id: None,
                name: "Bad".to_string(),
                privacy_url: "https://network.example.com/".to_string(),
                hosts: vec![host.to_string()],
                enabled: true,
            })
            .await;
        assert_eq!(refused, Err(StaffError::Invalid("hosts")), "{host}");
    }

    // A host that is taken off the list stops the ads that lead there.
    site.campaign(house()).await;
    assert!(site.shown().await.is_some());
    site.change(AdChange::Settings {
        enabled: true,
        third_party_enabled: false,
        adult_age: 18,
        purchase_removes_ads: true,
        link_hosts: Vec::new(),
    })
    .await
    .unwrap();
    assert_eq!(site.shown().await, None);
}

#[tokio::test]
async fn an_image_is_kept_while_a_campaign_uses_it() {
    let site = Site::open().await;
    let saved = site
        .change(AdChange::AddImage {
            content_type: "image/png",
            width: 1,
            height: 1,
            content: vec![1, 2, 3],
        })
        .await
        .unwrap();
    let image = saved["adImageId"].as_i64().unwrap() as i32;
    let visible = || site.database.ad_image_for_players(image);
    assert_eq!(visible().await.unwrap(), None, "not shown anywhere");
    let mut campaign = house();
    if let AdCampaignContent::House { image_id, .. } = &mut campaign.content {
        *image_id = Some(image);
    }
    let id = site.campaign(campaign).await;
    assert!(visible().await.unwrap().is_some());
    assert_eq!(
        site.change(AdChange::DeleteImage { id: image }).await,
        Err(StaffError::Conflict("image_in_use"))
    );
    site.save(Some(id), house()).await.unwrap();
    site.change(AdChange::DeleteImage { id: image })
        .await
        .unwrap();
    let everything = site.database.ads_for_staff().await.unwrap();
    assert_eq!(everything["images"], json!([]));
    assert_eq!(everything["campaigns"][0]["house"]["title"], "New shirts");
}

#[tokio::test]
async fn paying_players_see_no_ads_until_everything_is_refunded() {
    let shop = Shop::open(Provider::Stripe).await;
    let site = Site::on(&shop.db, shop.user_id).await;
    site.campaign(house()).await;
    let is_free = || async {
        site.database
            .ad_consent(site.player)
            .await
            .unwrap()
            .is_ad_free
    };
    assert!(site.shown().await.is_some());

    let (order, payment) = shop.buy("purchase-1").await;
    assert!(site.placements("overview").await.is_empty());
    assert_eq!(site.shown().await, None);
    assert!(is_free().await);

    // Only if the setting says so.
    site.settings(true, false, 18, false).await;
    assert!(site.shown().await.is_some());
    site.settings(true, false, 18, true).await;

    // Part of the Dark Matter is still there.
    shop.refund(&order, 100).await;
    shop.deliver(&shop.bank.refunded(&order, &payment, 1, 100))
        .await
        .unwrap();
    assert_eq!(site.shown().await, None);
    let rest = order.amount - 100;
    shop.refund(&order, rest).await;
    shop.deliver(&shop.bank.refunded(&order, &payment, 2, rest))
        .await
        .unwrap();
    assert_eq!(
        shop.number("SELECT credited::BIGINT FROM payment_orders")
            .await,
        0
    );
    assert!(site.shown().await.is_some());
    assert!(!is_free().await);
}

#[tokio::test]
async fn play_without_ads_is_sold_for_dark_matter() {
    let site = Site::open().await;
    site.campaign(house()).await;
    site.settings(true, false, 18, false).await;
    site.client
        .execute(
            "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
             SELECT universe_id, id, 2000, 0, 'test' FROM users WHERE id = $1",
            &[&site.player],
        )
        .await
        .unwrap();
    site.database
        .buy_premium_item(
            site.player,
            &PremiumPurchaseInput {
                command_id: "ad-free-1".to_string(),
                item_code: "ad-free".to_string(),
                price: 2_000,
                planet_id: None,
                gift_to: None,
            },
        )
        .await
        .unwrap();
    assert!(site.placements("overview").await.is_empty());
    assert_eq!(site.shown().await, None);
    site.client
        .execute(
            "UPDATE premium_effects SET starts_at = now() - INTERVAL '40 days',
                    ends_at = now() - INTERVAL '1 second'
             WHERE effect_group = 'ad_free'",
            &[],
        )
        .await
        .unwrap();
    assert!(site.shown().await.is_some());
}

#[tokio::test]
async fn a_database_in_use_gets_the_tables_and_keeps_its_settings() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(183).await;
    db.migrate().await;
    let client = db.client().await;
    client
        .batch_execute(
            "UPDATE ad_settings SET adult_age = 20;
             UPDATE ad_placements SET enabled = TRUE WHERE code = 'footer';
             UPDATE premium_items SET price = 1500 WHERE code = 'ad-free';",
        )
        .await
        .unwrap();
    for step in [
        include_str!("../../../database/sql/steps/184_advertising.sql"),
        include_str!("../../../database/sql/steps/185_advertising_counts.sql"),
        include_str!("../../../database/sql/steps/242_ad_free_play.sql"),
    ] {
        client.batch_execute(step).await.unwrap();
    }
    let row = client
        .query_one(
            "SELECT (SELECT COUNT(*) FROM ad_settings), (SELECT adult_age FROM ad_settings),
                    (SELECT COUNT(*) FROM ad_consent_texts),
                    (SELECT COUNT(*) FROM ad_placements WHERE enabled),
                    (SELECT price FROM premium_items WHERE code = 'ad-free')",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        (
            row.get::<_, i64>(0),
            row.get::<_, i32>(1),
            row.get::<_, i64>(2),
            row.get::<_, i64>(3),
            row.get::<_, i32>(4)
        ),
        (1, 20, 1, 1, 1500)
    );
}
