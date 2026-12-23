//! What staff can do to advertising (ADS-001, ADS-004, ADS-012).

use platform_auth::Permission;
use serde_json::{json, Value};
use tokio_postgres::types::Json;
use tokio_postgres::GenericClient;

use super::{Done, Work};
use crate::{
    https_host, is_ad_host, Database, StaffError, StaffTarget, AD_LANGUAGES, AD_PAGES,
    AD_PLACEMENTS,
};

const MOST_LINK_HOSTS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdChange {
    /// Replaces them all.
    Settings {
        enabled: bool,
        third_party_enabled: bool,
        adult_age: i32,
        purchase_removes_ads: bool,
        link_hosts: Vec<String>,
    },
    Placement {
        code: String,
        enabled: bool,
    },
    /// Creates a network (`id` of `None`) or replaces it.
    Network {
        id: Option<i32>,
        name: String,
        privacy_url: String,
        hosts: Vec<String>,
        enabled: bool,
    },
    /// An image that the caller has decoded and written anew.
    AddImage {
        content_type: &'static str,
        width: i32,
        height: i32,
        content: Vec<u8>,
    },
    DeleteImage {
        id: i32,
    },
    /// Creates a campaign (`id` of `None`) or replaces it.
    Campaign {
        id: Option<i32>,
        campaign: Box<AdCampaign>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdCampaign {
    pub name: String,
    pub enabled: bool,
    pub starts_at_unix: i64,
    pub ends_at_unix: Option<i64>,
    pub placements: Vec<String>,
    /// Empty: all pages that may show ads.
    pub pages: Vec<String>,
    /// Empty: all languages.
    pub languages: Vec<String>,
    pub daily_cap: Option<i32>,
    pub weight: i32,
    pub content: AdCampaignContent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdCampaignContent {
    House {
        language: String,
        title: String,
        body: Option<String>,
        action: String,
        link_url: String,
        image_id: Option<i32>,
        /// What the image shows, for people who do not see it.
        image_text: Option<String>,
    },
    Network {
        network_id: i32,
        frame_url: String,
    },
}

impl AdChange {
    pub(super) const fn name(&self) -> &'static str {
        match self {
            Self::Settings { .. } => "ads.settings",
            Self::Placement { .. } => "ads.placement",
            Self::Network { .. } => "ads.network",
            Self::AddImage { .. } => "ads.image_add",
            Self::DeleteImage { .. } => "ads.image_delete",
            Self::Campaign { .. } => "ads.campaign",
        }
    }

    pub(super) const fn permission(&self) -> Permission {
        Permission::AdsManage
    }

    /// Those that decide whether browsers of players talk to somebody else.
    pub(super) const fn is_destructive(&self) -> bool {
        matches!(self, Self::Settings { .. } | Self::Network { .. })
    }

    pub(super) fn target(&self) -> StaffTarget {
        let id = |id: &Option<i32>| id.map(|id| id.to_string()).unwrap_or_default();
        match self {
            Self::Settings { .. } => StaffTarget::platform("ad_settings", ""),
            Self::Placement { code, .. } => StaffTarget::platform("ad_placement", code),
            Self::Network { id: network, .. } => StaffTarget::platform("ad_network", id(network)),
            Self::AddImage { .. } => StaffTarget::platform("ad_image", ""),
            Self::DeleteImage { id } => StaffTarget::platform("ad_image", id),
            Self::Campaign { id: campaign, .. } => {
                StaffTarget::platform("ad_campaign", id(campaign))
            }
        }
    }

    pub(super) async fn apply(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        match self {
            Self::Settings {
                enabled,
                third_party_enabled,
                adult_age,
                purchase_removes_ads,
                link_hosts,
            } => {
                if !(18..=21).contains(adult_age) {
                    return Err(StaffError::Invalid("adultAge"));
                }
                if link_hosts.len() > MOST_LINK_HOSTS
                    || !link_hosts.iter().all(|host| is_ad_host(host))
                {
                    return Err(StaffError::Invalid("linkHosts"));
                }
                let before = lock_settings(work).await?;
                work.transaction
                    .execute(
                        "UPDATE ad_settings
                         SET enabled = $1, third_party_enabled = $2, adult_age = $3,
                             purchase_removes_ads = $4, link_hosts = $5, updated_by = $6,
                             updated_at = now()",
                        &[
                            enabled,
                            third_party_enabled,
                            adult_age,
                            purchase_removes_ads,
                            link_hosts,
                            &work.staff_id,
                        ],
                    )
                    .await?;
                renew_question(work).await?;
                Ok(Done::new(before, settings(&**work.transaction).await?))
            }
            Self::Placement { code, enabled } => {
                let changed = work
                    .transaction
                    .query_opt(
                        "UPDATE ad_placements AS placement
                         SET enabled = $2, updated_at = now()
                         FROM (SELECT code, enabled FROM ad_placements
                               WHERE code = $1 FOR UPDATE) AS old
                         WHERE placement.code = old.code RETURNING old.enabled",
                        &[code, enabled],
                    )
                    .await?
                    .ok_or(StaffError::NotFound)?;
                Ok(Done::new(
                    json!({ "enabled": changed.get::<_, bool>("enabled") }),
                    json!({ "code": code, "enabled": enabled }),
                ))
            }
            Self::Network {
                id,
                name,
                privacy_url,
                hosts,
                enabled,
            } => save_network(work, *id, name, privacy_url, hosts, *enabled).await,
            Self::AddImage {
                content_type,
                width,
                height,
                content,
            } => {
                let id: i32 = work
                    .transaction
                    .query_one(
                        "INSERT INTO ad_images (content_type, width, height, content, created_by)
                         VALUES ($1, $2, $3, $4, $5) RETURNING id",
                        &[content_type, width, height, content, &work.staff_id],
                    )
                    .await?
                    .get("id");
                Ok(Done::new(
                    Value::Null,
                    json!({ "adImageId": id, "width": width, "height": height,
                            "bytes": content.len() }),
                ))
            }
            Self::DeleteImage { id } => {
                let used = work
                    .transaction
                    .query_opt(
                        "SELECT EXISTS (SELECT 1 FROM ad_campaigns
                                        WHERE image_id = image.id) AS used
                         FROM ad_images AS image WHERE image.id = $1 FOR UPDATE",
                        &[id],
                    )
                    .await?
                    .ok_or(StaffError::NotFound)?;
                if used.get("used") {
                    return Err(StaffError::Conflict("image_in_use"));
                }
                work.transaction
                    .execute("DELETE FROM ad_images WHERE id = $1", &[id])
                    .await?;
                Ok(Done::new(json!({ "imageId": id }), Value::Null))
            }
            Self::Campaign { id, campaign } => save_campaign(work, *id, campaign).await,
        }
    }
}

/// Changes of settings and networks follow one another, because together they
/// make the question that players are asked.
async fn lock_settings(work: &Work<'_>) -> Result<Value, StaffError> {
    work.transaction
        .query_one("SELECT id FROM ad_settings FOR UPDATE", &[])
        .await?;
    settings(&**work.transaction).await
}

async fn settings(client: &(impl GenericClient + Sync)) -> Result<Value, StaffError> {
    Ok(client
        .query_one(
            "SELECT jsonb_build_object(
                        'enabled', enabled, 'thirdPartyEnabled', third_party_enabled,
                        'adultAge', adult_age, 'purchaseRemovesAds', purchase_removes_ads,
                        'linkHosts', link_hosts,
                        'consentVersion', (SELECT MAX(version) FROM ad_consent_texts)) AS found
             FROM ad_settings",
            &[],
        )
        .await?
        .get("found"))
}

/// A consent covers the networks and the age that were on the screen. If a
/// network is new or different now, or the age, everybody is asked again. A
/// network that is only switched off changes nothing.
async fn renew_question(work: &Work<'_>) -> Result<(), StaffError> {
    work.transaction
        .execute(
            "INSERT INTO ad_consent_texts (adult_age, networks)
             SELECT settings.adult_age, wanted.networks
             FROM ad_settings AS settings
             CROSS JOIN (
                 SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'id', id, 'name', name, 'privacyUrl', privacy_url,
                            'hosts', hosts) ORDER BY id), '[]') AS networks
                 FROM ad_networks WHERE enabled
             ) AS wanted
             CROSS JOIN (SELECT adult_age, networks FROM ad_consent_texts
                         ORDER BY version DESC LIMIT 1) AS last
             WHERE settings.adult_age <> last.adult_age
                OR NOT last.networks @> wanted.networks",
            &[],
        )
        .await?;
    Ok(())
}

fn check_text(text: &str, longest: usize, name: &'static str) -> Result<(), StaffError> {
    let valid = text.trim() == text
        && (1..=longest).contains(&text.chars().count())
        && !text.chars().any(char::is_control);
    valid.then_some(()).ok_or(StaffError::Invalid(name))
}

fn check_optional(
    text: &Option<String>,
    longest: usize,
    name: &'static str,
) -> Result<(), StaffError> {
    text.as_deref()
        .map_or(Ok(()), |text| check_text(text, longest, name))
}

fn check_address<'a>(
    address: &'a str,
    longest: usize,
    name: &'static str,
) -> Result<&'a str, StaffError> {
    https_host(address)
        .filter(|_| address.len() <= longest)
        .ok_or(StaffError::Invalid(name))
}

fn check_list(values: &[String], known: &[&str], name: &'static str) -> Result<(), StaffError> {
    let valid = values
        .iter()
        .enumerate()
        .all(|(index, value)| known.contains(&value.as_str()) && !values[..index].contains(value));
    valid.then_some(()).ok_or(StaffError::Invalid(name))
}

async fn save_network(
    work: &Work<'_>,
    id: Option<i32>,
    name: &str,
    privacy_url: &str,
    hosts: &Vec<String>,
    enabled: bool,
) -> Result<Done, StaffError> {
    check_text(name, 80, "name")?;
    check_address(privacy_url, 500, "privacyUrl")?;
    if !(1..=5).contains(&hosts.len()) || !hosts.iter().all(|host| is_ad_host(host)) {
        return Err(StaffError::Invalid("hosts"));
    }
    lock_settings(work).await?;
    let taken = work
        .transaction
        .query_opt(
            "SELECT 1 FROM ad_networks WHERE name = $1 AND id IS DISTINCT FROM $2",
            &[&name, &id],
        )
        .await?;
    if taken.is_some() {
        return Err(StaffError::Conflict("name_taken"));
    }
    let before = match id {
        Some(id) => network(work, id).await?.ok_or(StaffError::NotFound)?,
        None => Value::Null,
    };
    let id: i32 = match id {
        Some(id) => {
            work.transaction
                .execute(
                    "UPDATE ad_networks SET name = $2, privacy_url = $3, hosts = $4, enabled = $5,
                            updated_at = now()
                     WHERE id = $1",
                    &[&id, &name, &privacy_url, hosts, &enabled],
                )
                .await?;
            id
        }
        None => work
            .transaction
            .query_one(
                "INSERT INTO ad_networks (name, privacy_url, hosts, enabled)
                 VALUES ($1, $2, $3, $4) RETURNING id",
                &[&name, &privacy_url, hosts, &enabled],
            )
            .await?
            .get("id"),
    };
    renew_question(work).await?;
    let mut after = network(work, id).await?.ok_or(StaffError::NotFound)?;
    after["adNetworkId"] = id.into();
    Ok(Done::new(before, after))
}

async fn network(work: &Work<'_>, id: i32) -> Result<Option<Value>, StaffError> {
    Ok(work
        .transaction
        .query_opt(
            "SELECT jsonb_build_object('name', name, 'privacyUrl', privacy_url, 'hosts', hosts,
                                       'enabled', enabled) AS found
             FROM ad_networks WHERE id = $1",
            &[&id],
        )
        .await?
        .map(|row| row.get("found")))
}

async fn save_campaign(
    work: &Work<'_>,
    id: Option<i32>,
    campaign: &AdCampaign,
) -> Result<Done, StaffError> {
    check_text(&campaign.name, 120, "name")?;
    if campaign.placements.is_empty() {
        return Err(StaffError::Invalid("placements"));
    }
    check_list(&campaign.placements, &AD_PLACEMENTS, "placements")?;
    check_list(&campaign.pages, &AD_PAGES, "pages")?;
    check_list(&campaign.languages, &AD_LANGUAGES, "languages")?;
    if campaign
        .daily_cap
        .is_some_and(|cap| !(1..=1_000).contains(&cap))
    {
        return Err(StaffError::Invalid("dailyCap"));
    }
    if !(1..=100).contains(&campaign.weight) {
        return Err(StaffError::Invalid("weight"));
    }
    // From 2000 to 2100.
    let times = 946_684_800..=4_102_444_800;
    if !times.contains(&campaign.starts_at_unix) {
        return Err(StaffError::Invalid("startsAtUnix"));
    }
    if campaign
        .ends_at_unix
        .is_some_and(|end| !times.contains(&end) || end <= campaign.starts_at_unix)
    {
        return Err(StaffError::Invalid("endsAtUnix"));
    }

    let mut fields = json!({});
    match &campaign.content {
        AdCampaignContent::House {
            language,
            title,
            body,
            action,
            link_url,
            image_id,
            image_text,
        } => {
            if !AD_LANGUAGES.contains(&language.as_str()) {
                return Err(StaffError::Invalid("language"));
            }
            check_text(title, 40, "title")?;
            check_optional(body, 120, "body")?;
            check_text(action, 24, "action")?;
            check_optional(image_text, 120, "imageText")?;
            let link_host = check_address(link_url, 1_000, "linkUrl")?;
            let allowed: bool = work
                .transaction
                .query_one(
                    "SELECT $1::TEXT = ANY (link_hosts) AS allowed FROM ad_settings FOR SHARE",
                    &[&link_host],
                )
                .await?
                .get("allowed");
            if !allowed {
                return Err(StaffError::Conflict("link_host_not_allowed"));
            }
            match image_id {
                Some(image) => {
                    let found = work
                        .transaction
                        .query_opt(
                            "SELECT 1 FROM ad_images WHERE id = $1 FOR KEY SHARE",
                            &[image],
                        )
                        .await?;
                    if found.is_none() {
                        return Err(StaffError::Invalid("imageId"));
                    }
                }
                None if image_text.is_some() => return Err(StaffError::Invalid("imageText")),
                None => {}
            }
            fields = json!({
                "text_language": language, "title": title, "body": body, "action": action,
                "link_url": link_url, "link_host": link_host, "image_id": image_id,
                "image_text": image_text,
            });
        }
        AdCampaignContent::Network {
            network_id,
            frame_url,
        } => {
            let frame_host = check_address(frame_url, 1_000, "frameUrl")?;
            let allowed = work
                .transaction
                .query_opt(
                    "SELECT $2::TEXT = ANY (hosts) AS allowed FROM ad_networks
                     WHERE id = $1 FOR SHARE",
                    &[network_id, &frame_host],
                )
                .await?
                .ok_or(StaffError::Invalid("networkId"))?;
            if !allowed.get::<_, bool>("allowed") {
                return Err(StaffError::Conflict("frame_host_not_allowed"));
            }
            fields["network_id"] = (*network_id).into();
            fields["frame_url"] = frame_url.as_str().into();
            fields["frame_host"] = frame_host.into();
        }
    }

    let before = match id {
        Some(id) => stored_campaign(work, id)
            .await?
            .ok_or(StaffError::NotFound)?,
        None => Value::Null,
    };
    let id: i32 = work
        .transaction
        .query_one(
            // The old id again, or a new one.
            "WITH target AS (
                 SELECT COALESCE($1::INTEGER,
                        nextval(pg_get_serial_sequence('ad_campaigns', 'id'))::INTEGER) AS id
             ), content AS (
                 SELECT * FROM jsonb_to_record($11::JSONB) AS content (
                     text_language TEXT, title TEXT, body TEXT, action TEXT, link_url TEXT,
                     link_host TEXT, image_id INTEGER, image_text TEXT, network_id INTEGER,
                     frame_url TEXT, frame_host TEXT)
             )
             INSERT INTO ad_campaigns (
                 id, name, enabled, starts_at, ends_at, placements, pages, languages, daily_cap,
                 weight, text_language, title, body, action, link_url, link_host, image_id,
                 image_text, network_id, frame_url, frame_host)
             OVERRIDING SYSTEM VALUE
             SELECT target.id, $2, $3,
                    TIMESTAMPTZ 'epoch' + $4::BIGINT * INTERVAL '1 second',
                    TIMESTAMPTZ 'epoch' + $5::BIGINT * INTERVAL '1 second',
                    $6::TEXT[], $7::TEXT[], $8::TEXT[], $9::INTEGER, $10::INTEGER,
                    text_language, title, body, action, link_url, link_host, image_id,
                    image_text, network_id, frame_url, frame_host
             FROM target CROSS JOIN content
             ON CONFLICT (id) DO UPDATE SET
                 name = EXCLUDED.name, enabled = EXCLUDED.enabled,
                 starts_at = EXCLUDED.starts_at, ends_at = EXCLUDED.ends_at,
                 placements = EXCLUDED.placements, pages = EXCLUDED.pages,
                 languages = EXCLUDED.languages, daily_cap = EXCLUDED.daily_cap,
                 weight = EXCLUDED.weight, text_language = EXCLUDED.text_language,
                 title = EXCLUDED.title, body = EXCLUDED.body, action = EXCLUDED.action,
                 link_url = EXCLUDED.link_url, link_host = EXCLUDED.link_host,
                 image_id = EXCLUDED.image_id, image_text = EXCLUDED.image_text,
                 network_id = EXCLUDED.network_id, frame_url = EXCLUDED.frame_url,
                 frame_host = EXCLUDED.frame_host, updated_at = now()
             RETURNING id",
            &[
                &id,
                &campaign.name,
                &campaign.enabled,
                &campaign.starts_at_unix,
                &campaign.ends_at_unix,
                &campaign.placements,
                &campaign.pages,
                &campaign.languages,
                &campaign.daily_cap,
                &campaign.weight,
                &Json(&fields),
            ],
        )
        .await?
        .get("id");
    let mut after = stored_campaign(work, id)
        .await?
        .ok_or(StaffError::NotFound)?;
    after["adCampaignId"] = id.into();
    Ok(Done::new(before, after))
}

async fn stored_campaign(work: &Work<'_>, id: i32) -> Result<Option<Value>, StaffError> {
    Ok(work
        .transaction
        .query_opt(
            "SELECT to_jsonb(campaign) - ARRAY['created_at', 'updated_at'] AS found
             FROM ad_campaigns AS campaign WHERE id = $1 FOR UPDATE",
            &[&id],
        )
        .await?
        .map(|row| row.get("found")))
}

impl Database {
    /// Everything that staff can change, with the totals of each campaign.
    pub async fn ads_for_staff(&self) -> Result<Value, StaffError> {
        let client = self.pool.get().await?;
        let mut found: Value = client
            .query_one(
                "SELECT jsonb_build_object(
                    'placements', (SELECT jsonb_agg(jsonb_build_object(
                            'code', code, 'enabled', enabled) ORDER BY position)
                        FROM ad_placements),
                    'networks', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'id', id, 'name', name, 'privacyUrl', privacy_url, 'hosts', hosts,
                            'enabled', enabled) ORDER BY id), '[]') FROM ad_networks),
                    'images', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'id', image.id, 'width', image.width, 'height', image.height,
                            'inUse', EXISTS (SELECT 1 FROM ad_campaigns
                                             WHERE image_id = image.id)) ORDER BY image.id), '[]')
                        FROM ad_images AS image),
                    'campaigns', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'id', campaign.id, 'name', campaign.name,
                            'enabled', campaign.enabled,
                            'startsAtUnix', EXTRACT(EPOCH FROM campaign.starts_at)::BIGINT,
                            'endsAtUnix', EXTRACT(EPOCH FROM campaign.ends_at)::BIGINT,
                            'placements', campaign.placements, 'pages', campaign.pages,
                            'languages', campaign.languages, 'dailyCap', campaign.daily_cap,
                            'weight', campaign.weight,
                            'house', CASE WHEN campaign.network_id IS NULL
                                THEN jsonb_build_object(
                                    'language', campaign.text_language, 'title', campaign.title,
                                    'body', campaign.body, 'action', campaign.action,
                                    'linkUrl', campaign.link_url, 'imageId', campaign.image_id,
                                    'imageText', campaign.image_text) END,
                            'network', CASE WHEN campaign.network_id IS NOT NULL
                                THEN jsonb_build_object('networkId', campaign.network_id,
                                                        'frameUrl', campaign.frame_url) END,
                            'shown', totals.shown, 'clicked', totals.clicked,
                            'clicksRefused', totals.refused)
                            ORDER BY campaign.id DESC), '[]')
                        FROM ad_campaigns AS campaign
                        CROSS JOIN LATERAL (
                            SELECT COALESCE(SUM(shown), 0) AS shown,
                                   COALESCE(SUM(clicked), 0) AS clicked,
                                   COALESCE(SUM(clicks_refused), 0) AS refused
                            FROM ad_counts WHERE campaign_id = campaign.id) AS totals)) AS found",
                &[],
            )
            .await?
            .get("found");
        found["settings"] = settings(&**client).await?;
        found["pages"] = json!(AD_PAGES);
        found["languages"] = json!(AD_LANGUAGES);
        Ok(found)
    }

    /// Totals per campaign, day and placement of the last days, newest first.
    pub async fn ad_counts_for_staff(&self, days: i32) -> Result<Value, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT COALESCE(jsonb_agg(jsonb_build_object(
                            'campaignId', campaign_id, 'day', day, 'placement', placement,
                            'shown', shown, 'clicked', clicked,
                            'clicksRefused', clicks_refused)
                            ORDER BY day DESC, campaign_id, placement), '[]') AS found
                 FROM ad_counts WHERE day > (now() AT TIME ZONE 'UTC')::DATE - $1::INTEGER",
                &[&days.clamp(1, 366)],
            )
            .await?
            .get("found"))
    }

    /// How many players gave which answer, without saying who. An answer to an
    /// earlier question allows nothing.
    pub async fn ad_consent_totals(&self) -> Result<Value, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT jsonb_build_object(
                    'version', question.version, 'adultAge', question.adult_age,
                    'networks', question.networks,
                    'askedSinceUnix', EXTRACT(EPOCH FROM question.created_at)::BIGINT,
                    'granted', COUNT(*) FILTER (WHERE status = 'granted' AND is_current),
                    'outdated', COUNT(*) FILTER (WHERE status = 'granted' AND NOT is_current),
                    'denied', COUNT(*) FILTER (WHERE status = 'denied'),
                    'withdrawn', COUNT(*) FILTER (WHERE status = 'withdrawn')) AS found
                 FROM (SELECT version, adult_age, networks, created_at FROM ad_consent_texts
                       ORDER BY version DESC LIMIT 1) AS question
                 LEFT JOIN LATERAL (
                     SELECT status, policy_version = 'ads-' || question.version
                                    AND expires_at > now() AS is_current
                     FROM privacy_consents WHERE purpose = 'advertising'
                 ) AS answers ON TRUE
                 GROUP BY question.version, question.adult_age, question.networks,
                          question.created_at",
                &[],
            )
            .await?
            .get("found"))
    }
}
