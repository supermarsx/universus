//! Advertising: which ads a page shows, how often, and the consent for those
//! of third parties (ADS-001 to ADS-013). What staff change is in
//! `admin/ads.rs`.
//!
//! An ad is chosen by page and language and by nothing about the player, except
//! that players without ads get none and that a campaign can have a limit per
//! player and day. Ads of third parties also need a current consent, in which
//! the player says that they are an adult.
//!
//! The consent is a row of `privacy_consents`, so its history, the export and
//! erasure work as for every other consent.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_postgres::Row;

use crate::gameplay::describe_db_error;
use crate::{ConsentStatus, ConsentUpdate, Database, PrivacyError};

pub const ADS_CONSENT_PURPOSE: &str = "advertising";
/// After this time the question is asked again.
const CONSENT_DAYS: i64 = 365;
/// A page can stay open for a while before its ad is clicked.
const CLICK_WITHIN_MINUTES: i32 = 60;
/// Clicks of one player on one campaign that count in 24 hours.
const CLICKS_PER_DAY: i64 = 3;

/// Pages that may show ads. Everything else never does: signing in, account,
/// privacy, payment, messages (which hold battle reports), fleets, the galaxy
/// (fleets start there too), appeals and legal pages (ADS-002).
pub const AD_PAGES: [&str; 6] = [
    "overview",
    "buildings",
    "research",
    "shipyard",
    "rankings",
    "alliance",
];
pub const AD_PLACEMENTS: [&str; 4] = ["sidebar", "footer", "overview", "rankings"];
pub const AD_LANGUAGES: [&str; 6] = ["en-US", "pt-PT", "es-ES", "fr-FR", "de-DE", "it-IT"];

/// The placements of a page. Unknown pages have none.
pub fn ad_placements_on(page: &str) -> Vec<&'static str> {
    if !AD_PAGES.contains(&page) {
        return Vec::new();
    }
    AD_PLACEMENTS
        .into_iter()
        .filter(|placement| matches!(*placement, "sidebar" | "footer") || *placement == page)
        .collect()
}

/// The host of an https address, if it is one that a page can use as it is:
/// a lower-case name, no port, no user, nothing that needs escaping.
pub fn https_host(address: &str) -> Option<&str> {
    let rest = address.strip_prefix("https://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(end);
    let clean = tail
        .bytes()
        .all(|byte| byte.is_ascii_graphic() && !b"\"'<>\\^`{|}".contains(&byte));
    (clean && is_ad_host(host)).then_some(host)
}

/// An exact host name, never a pattern or an address in numbers.
pub fn is_ad_host(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
        && labels
            .last()
            .is_some_and(|label| label.bytes().any(|byte| byte.is_ascii_lowercase()))
}

/// Whether one host is the other or lies below it. An ad frame must not be on
/// the game's own site.
pub fn is_related_host(one: &str, other: &str) -> bool {
    one == other || one.ends_with(&format!(".{other}")) || other.ends_with(&format!(".{one}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdError {
    Invalid(&'static str),
    /// The player saw another question than the current one.
    ConsentChanged,
    Database(String),
}

impl std::fmt::Display for AdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(what) => write!(f, "invalid: {what}"),
            Self::ConsentChanged => f.write_str("the question has changed"),
            Self::Database(error) => write!(f, "database error: {error}"),
        }
    }
}

impl std::error::Error for AdError {}

impl From<tokio_postgres::Error> for AdError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Database(describe_db_error(&error))
    }
}

impl From<deadpool_postgres::PoolError> for AdError {
    fn from(error: deadpool_postgres::PoolError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<PrivacyError> for AdError {
    fn from(error: PrivacyError) -> Self {
        Self::Database(error.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HouseAd {
    pub language: String,
    pub title: String,
    pub body: Option<String>,
    pub action: String,
    pub link_url: String,
    pub image_id: Option<i32>,
    pub image_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAd {
    pub name: String,
    pub frame_url: String,
    host: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdContent {
    House(HouseAd),
    Network(NetworkAd),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownAd {
    /// What a click must name to count. Only for house ads.
    pub view: Option<i64>,
    pub campaign_id: i32,
    pub content: AdContent,
}

/// What a page needs to know before it is written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageAds {
    /// Placements that have an ad for this player now.
    pub placements: Vec<String>,
    /// Hosts from which frames on this page may come. Empty without consent.
    pub frame_hosts: Vec<String>,
    /// The question to ask, if third-party ads wait for an answer.
    pub question: Option<AdQuestion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdQuestion {
    pub version: i32,
    pub adult_age: i32,
    /// `[{name, privacyUrl, hosts}]`
    pub networks: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdAnswer {
    /// Never asked, or asked so long ago or about something else that a
    /// consent no longer holds.
    None,
    Granted,
    /// Refused or withdrawn. Nobody asks again.
    Refused,
}

impl AdAnswer {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Granted => "granted",
            Self::Refused => "refused",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdConsentState {
    pub answer: AdAnswer,
    pub answered_at_unix: Option<i64>,
    pub question: AdQuestion,
    /// Whether the game shows ads of third parties at all.
    pub third_party_enabled: bool,
    pub is_ad_free: bool,
}

struct Candidate {
    placement: String,
    daily_cap: Option<i32>,
    ad: ShownAd,
}

/// $1 player, $2 page, $3 language, $4 placements of the page. Heavier
/// campaigns tend to come first; each has its chance.
const CANDIDATES: &str = "SELECT placement.code AS placement, campaign.id, campaign.daily_cap,
        campaign.text_language, campaign.title, campaign.body, campaign.action,
        campaign.link_url, campaign.image_id, campaign.image_text,
        network.name AS network, campaign.frame_url, campaign.frame_host
 FROM ad_settings AS settings
 CROSS JOIN ad_placements AS placement
 JOIN ad_campaigns AS campaign ON placement.code = ANY (campaign.placements)
 LEFT JOIN ad_networks AS network ON network.id = campaign.network_id
 WHERE settings.enabled AND placement.enabled AND campaign.enabled
   AND placement.code = ANY ($4::TEXT[])
   AND campaign.starts_at <= now() AND (campaign.ends_at IS NULL OR campaign.ends_at > now())
   AND (campaign.pages = '{}' OR $2::TEXT = ANY (campaign.pages))
   AND (campaign.languages = '{}' OR $3::TEXT = ANY (campaign.languages))
   AND CASE WHEN campaign.network_id IS NULL
            THEN campaign.link_host = ANY (settings.link_hosts)
            ELSE settings.third_party_enabled AND network.enabled
                 AND campaign.frame_host = ANY (network.hosts) END
   AND (campaign.daily_cap IS NULL OR NOT EXISTS (
        SELECT 1 FROM ad_views_today AS seen
        WHERE seen.user_id = $1::INTEGER AND seen.campaign_id = campaign.id
          AND seen.day = (now() AT TIME ZONE 'UTC')::DATE AND seen.shown >= campaign.daily_cap))
   AND NOT EXISTS (
        SELECT 1 FROM premium_effects AS bought
        WHERE bought.user_id = $1 AND bought.effect_group = 'ad_free'
          AND bought.starts_at <= clock_timestamp() AND bought.ends_at > clock_timestamp())
   AND NOT (settings.purchase_removes_ads AND EXISTS (
        SELECT 1 FROM payment_orders AS paid WHERE paid.user_id = $1 AND paid.credited > 0))
 ORDER BY placement.position, -ln(1.0 - random()) / campaign.weight";

fn read_candidate(row: &Row) -> Candidate {
    let content = match row.get::<_, Option<String>>("network") {
        Some(name) => AdContent::Network(NetworkAd {
            name,
            frame_url: row.get("frame_url"),
            host: row.get("frame_host"),
        }),
        None => AdContent::House(HouseAd {
            language: row.get("text_language"),
            title: row.get("title"),
            body: row.get("body"),
            action: row.get("action"),
            link_url: row.get("link_url"),
            image_id: row.get("image_id"),
            image_text: row.get("image_text"),
        }),
    };
    Candidate {
        placement: row.get("placement"),
        daily_cap: row.get("daily_cap"),
        ad: ShownAd {
            view: None,
            campaign_id: row.get("id"),
            content,
        },
    }
}

impl Database {
    async fn ad_candidates(
        &self,
        user_id: i32,
        page: &str,
        language: &str,
        placements: &[&str],
    ) -> Result<Vec<Candidate>, AdError> {
        if placements.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self
            .pool
            .get()
            .await?
            .query(CANDIDATES, &[&user_id, &page, &language, &placements])
            .await?;
        Ok(rows.iter().map(read_candidate).collect())
    }

    /// What the page `page` shows to this player. Counts nothing.
    pub async fn ads_on_page(
        &self,
        user_id: i32,
        page: &str,
        language: &str,
    ) -> Result<PageAds, AdError> {
        let candidates = self
            .ad_candidates(user_id, page, language, &ad_placements_on(page))
            .await?;
        let mut found = PageAds::default();
        let mut waiting = false;
        let has_network = candidates
            .iter()
            .any(|candidate| matches!(candidate.ad.content, AdContent::Network(_)));
        let consent = match has_network {
            true => Some(self.ad_consent(user_id).await?),
            false => None,
        };
        for candidate in candidates {
            if let AdContent::Network(network) = &candidate.ad.content {
                match consent.as_ref().map(|consent| consent.answer) {
                    Some(AdAnswer::Granted) => {}
                    Some(AdAnswer::None) => {
                        waiting = true;
                        continue;
                    }
                    _ => continue,
                }
                if !found.frame_hosts.contains(&network.host) {
                    found.frame_hosts.push(network.host.clone());
                }
            }
            if !found.placements.contains(&candidate.placement) {
                found.placements.push(candidate.placement);
            }
        }
        if waiting {
            found.question = consent.map(|consent| consent.question);
        }
        Ok(found)
    }

    /// Chooses the ad for a place that the player is looking at, and counts it.
    /// `None` if there is none any more.
    pub async fn show_ad(
        &self,
        user_id: i32,
        page: &str,
        placement: &str,
        language: &str,
    ) -> Result<Option<ShownAd>, AdError> {
        if !ad_placements_on(page).contains(&placement) {
            return Err(AdError::Invalid("placement"));
        }
        let mut consent = None;
        for candidate in self
            .ad_candidates(user_id, page, language, &[placement])
            .await?
        {
            if matches!(candidate.ad.content, AdContent::Network(_)) {
                if consent.is_none() {
                    consent = Some(self.ad_consent(user_id).await?.answer);
                }
                if consent != Some(AdAnswer::Granted) {
                    continue;
                }
            }
            if let Some(view) = self.count_ad(user_id, &candidate).await? {
                return Ok(Some(ShownAd {
                    view,
                    ..candidate.ad
                }));
            }
        }
        Ok(None)
    }

    /// One statement, so that two pages opened at once cannot both take the
    /// last view that the limit allows. `false`: the limit is reached.
    /// Otherwise the view, whose id is what a click on a house ad must name.
    async fn count_ad(
        &self,
        user_id: i32,
        candidate: &Candidate,
    ) -> Result<Option<Option<i64>>, AdError> {
        let is_house = matches!(candidate.ad.content, AdContent::House(_));
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "WITH claimed AS (
                     INSERT INTO ad_views_today (user_id, campaign_id, day, shown)
                     SELECT $1::INTEGER, $2::INTEGER, (now() AT TIME ZONE 'UTC')::DATE, 1
                     WHERE $4::INTEGER IS NOT NULL
                     ON CONFLICT (user_id, campaign_id, day) DO UPDATE
                     SET shown = ad_views_today.shown + 1 WHERE ad_views_today.shown < $4
                     RETURNING 1
                 ), counted AS (
                     INSERT INTO ad_counts (campaign_id, day, placement, shown)
                     SELECT $2, (now() AT TIME ZONE 'UTC')::DATE, $3::TEXT, 1
                     WHERE $4 IS NULL OR EXISTS (SELECT 1 FROM claimed)
                     ON CONFLICT (campaign_id, day, placement) DO UPDATE
                     SET shown = ad_counts.shown + 1
                     RETURNING 1
                 ), seen AS (
                     INSERT INTO ad_views (user_id, campaign_id, placement)
                     SELECT $1, $2, $3 FROM counted WHERE $5::BOOLEAN
                     RETURNING id
                 )
                 SELECT EXISTS (SELECT 1 FROM counted) AS is_shown,
                        (SELECT id FROM seen) AS view",
                &[
                    &user_id,
                    &candidate.ad.campaign_id,
                    &candidate.placement,
                    &candidate.daily_cap,
                    &is_house,
                ],
            )
            .await?;
        Ok(row.get::<_, bool>("is_shown").then(|| row.get("view")))
    }

    /// Counts a click on a house ad, on the day when it was shown. It counts
    /// once for a view that this player had here in the last hour, and at most
    /// [`CLICKS_PER_DAY`] times in 24 hours for one campaign. Everything else is
    /// counted as refused, and `false`. Clicks in the frame of a network cannot
    /// be seen.
    pub async fn count_ad_click(
        &self,
        user_id: i32,
        campaign_id: i32,
        placement: &str,
        view: Option<i64>,
    ) -> Result<bool, AdError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // One click of a player at a time, so that the limit holds.
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtext('ad_clicks'), $1)",
                &[&user_id],
            )
            .await?;
        // All times are compared with the beginning of this transaction.
        let accepted = transaction
            .query_opt(
                "WITH taken AS (
                     UPDATE ad_views SET clicked_at = now()
                     WHERE id = $1 AND user_id = $2 AND campaign_id = $3 AND placement = $4::TEXT
                       AND clicked_at IS NULL
                       AND shown_at > now() - $5::INTEGER * INTERVAL '1 minute'
                       AND (SELECT COUNT(*) FROM ad_views AS earlier
                            WHERE earlier.user_id = $2 AND earlier.campaign_id = $3
                              AND earlier.clicked_at > now() - INTERVAL '24 hours') < $6::BIGINT
                     RETURNING (shown_at AT TIME ZONE 'UTC')::DATE AS day
                 )
                 INSERT INTO ad_counts (campaign_id, day, placement, clicked)
                 SELECT $3, day, $4, 1 FROM taken
                 ON CONFLICT (campaign_id, day, placement) DO UPDATE
                 SET clicked = ad_counts.clicked + 1
                 RETURNING 1",
                &[
                    &view,
                    &user_id,
                    &campaign_id,
                    &placement,
                    &CLICK_WITHIN_MINUTES,
                    &CLICKS_PER_DAY,
                ],
            )
            .await?
            .is_some();
        if !accepted {
            transaction
                .execute(
                    "INSERT INTO ad_counts (campaign_id, day, placement, clicks_refused)
                     SELECT id, (now() AT TIME ZONE 'UTC')::DATE, $2::TEXT, 1 FROM ad_campaigns
                     WHERE id = $1 AND network_id IS NULL AND $2 = ANY (placements)
                     ON CONFLICT (campaign_id, day, placement) DO UPDATE
                     SET clicks_refused = ad_counts.clicks_refused + 1",
                    &[&campaign_id, &placement],
                )
                .await?;
        }
        transaction.commit().await?;
        Ok(accepted)
    }

    /// The image of a house ad: its type and content.
    pub async fn ad_image(&self, image_id: i32) -> Result<Option<(String, Vec<u8>)>, AdError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT content_type, content FROM ad_images WHERE id = $1",
                &[&image_id],
            )
            .await?
            .map(|row| (row.get("content_type"), row.get("content"))))
    }

    /// The image, if a campaign shows it now. What is planned stays unseen.
    pub async fn ad_image_for_players(
        &self,
        image_id: i32,
    ) -> Result<Option<(String, Vec<u8>)>, AdError> {
        let is_shown = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT 1 FROM ad_campaigns
                 WHERE image_id = $1 AND enabled AND starts_at <= now()
                   AND (ends_at IS NULL OR ends_at > now()) LIMIT 1",
                &[&image_id],
            )
            .await?
            .is_some();
        match is_shown {
            true => self.ad_image(image_id).await,
            false => Ok(None),
        }
    }

    pub async fn ad_consent(&self, user_id: i32) -> Result<AdConsentState, AdError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT question.version, question.adult_age, question.networks,
                        settings.enabled AND settings.third_party_enabled AS third_party,
                        consent.status,
                        EXTRACT(EPOCH FROM consent.collected_at)::BIGINT AS answered_at,
                        consent.lawful_basis = 'consent'
                            AND consent.policy_version = 'ads-' || question.version
                            AND consent.expires_at > now() AS is_current,
                        EXISTS (SELECT 1 FROM premium_effects AS bought
                                WHERE bought.user_id = player.id
                                  AND bought.effect_group = 'ad_free'
                                  AND bought.starts_at <= clock_timestamp()
                                  AND bought.ends_at > clock_timestamp())
                        OR settings.purchase_removes_ads
                            AND EXISTS (SELECT 1 FROM payment_orders AS paid
                                        WHERE paid.user_id = player.id AND paid.credited > 0)
                            AS is_ad_free
                 FROM users AS player
                 CROSS JOIN ad_settings AS settings
                 CROSS JOIN (SELECT version, adult_age, networks FROM ad_consent_texts
                             ORDER BY version DESC LIMIT 1) AS question
                 LEFT JOIN privacy_consents AS consent
                   ON consent.universe_id = player.universe_id AND consent.user_id = player.id
                  AND consent.purpose = 'advertising' AND consent.channel = 'all'
                 WHERE player.id = $1",
                &[&user_id],
            )
            .await?
            .ok_or(AdError::Invalid("player"))?;
        let status: Option<String> = row.get("status");
        let is_current = row.get::<_, Option<bool>>("is_current") == Some(true);
        Ok(AdConsentState {
            answer: match status.as_deref() {
                Some("granted") if is_current => AdAnswer::Granted,
                None | Some("granted") => AdAnswer::None,
                Some(_) => AdAnswer::Refused,
            },
            answered_at_unix: row.get("answered_at"),
            question: AdQuestion {
                version: row.get("version"),
                adult_age: row.get("adult_age"),
                networks: row.get("networks"),
            },
            third_party_enabled: row.get("third_party"),
            is_ad_free: row.get("is_ad_free"),
        })
    }

    /// Records the player's answer. Allowing names the question that was on the
    /// screen, `(version, age)`, with which the player says to be that old;
    /// refusing and withdrawing need nothing.
    pub async fn answer_ad_consent(
        &self,
        user_id: i32,
        allowed: Option<(i32, i32)>,
    ) -> Result<AdConsentState, AdError> {
        let before = self.ad_consent(user_id).await?;
        let question = &before.question;
        if allowed.is_some_and(|seen| seen != (question.version, question.adult_age)) {
            return Err(AdError::ConsentChanged);
        }
        let universe_id: i64 = self
            .pool
            .get()
            .await?
            .query_opt("SELECT universe_id FROM users WHERE id = $1", &[&user_id])
            .await?
            .and_then(|row| row.get("universe_id"))
            .ok_or(AdError::Invalid("player"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let status = match (allowed, before.answer) {
            (Some(_), _) => ConsentStatus::Granted,
            (None, AdAnswer::Granted) => ConsentStatus::Withdrawn,
            // Saying no again changes nothing.
            (None, AdAnswer::Refused) => return Ok(before),
            (None, AdAnswer::None) => ConsentStatus::Denied,
        };
        // What was agreed to. If the question changes at this very moment, the
        // answer is for the old one and allows nothing.
        let proof = json!({
            "purpose": ADS_CONSENT_PURPOSE, "universe": universe_id, "player": user_id, "at": now,
            "version": question.version, "adultAge": question.adult_age,
            "networks": question.networks,
        });
        self.set_privacy_consent(ConsentUpdate {
            universe_id,
            user_id,
            purpose: ADS_CONSENT_PURPOSE.to_string(),
            channel: "all".to_string(),
            status,
            lawful_basis: "consent".to_string(),
            policy_version: format!("ads-{}", question.version),
            proof_digest: allowed.map(|_| Sha256::digest(proof.to_string()).into()),
            expires_at_unix: allowed.map(|_| now + CONSENT_DAYS * 86_400),
            changed_by_user_id: user_id,
            actor_type: "user".to_string(),
        })
        .await?;
        self.ad_consent(user_id).await
    }

    /// Forgets who saw what before today, and views whose clicks no longer
    /// matter: an hour in which to click and the 24 hours of the limit are over.
    /// For the scheduler.
    pub async fn delete_old_ad_views(&self) -> Result<u64, AdError> {
        let client = self.pool.get().await?;
        let counted = client
            .execute(
                "DELETE FROM ad_views_today WHERE day < (now() AT TIME ZONE 'UTC')::DATE",
                &[],
            )
            .await?;
        let seen = client
            .execute(
                "DELETE FROM ad_views WHERE shown_at < now() - INTERVAL '26 hours'",
                &[],
            )
            .await?;
        Ok(counted + seen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placements_belong_to_pages() {
        assert_eq!(
            ad_placements_on("overview"),
            ["sidebar", "footer", "overview"]
        );
        assert_eq!(
            ad_placements_on("rankings"),
            ["sidebar", "footer", "rankings"]
        );
        assert_eq!(ad_placements_on("research"), ["sidebar", "footer"]);
        for page in ["login", "fleet", "account", "galaxy", "messages", ""] {
            assert!(ad_placements_on(page).is_empty(), "{page}");
        }
    }

    #[test]
    fn only_plain_https_addresses_have_a_host() {
        for (address, host) in [
            ("https://shop.example.com/a?b=1#c", "shop.example.com"),
            ("https://example.com", "example.com"),
        ] {
            assert_eq!(https_host(address), Some(host));
        }
        for address in [
            "http://example.com/",
            "HTTPS://example.com/",
            "https://Example.com/",
            "https://example.com:8443/",
            "https://user@example.com/",
            "https://example.com\\@evil.test/",
            "https://*.example.com/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://example.com/a b",
            "https://example.com/\"onload=x",
            "https://example.com;script-src/",
            "https:///x",
            "https://a..b/",
            "javascript:alert(1)",
            "//example.com/",
        ] {
            assert_eq!(https_host(address), None, "{address}");
        }
    }

    #[test]
    fn frames_of_the_own_site_are_recognized() {
        assert!(is_related_host("play.example.com", "play.example.com"));
        assert!(is_related_host("ads.play.example.com", "play.example.com"));
        assert!(is_related_host("example.com", "play.example.com"));
        assert!(!is_related_host("ads.example.net", "example.com"));
        assert!(!is_related_host("badexample.com", "example.com"));
    }
}
