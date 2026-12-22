-- What was shown, as totals. No player is in here (ADS-012).
CREATE TABLE IF NOT EXISTS ad_counts (
    campaign_id INTEGER NOT NULL REFERENCES ad_campaigns (id) ON DELETE CASCADE,
    day DATE NOT NULL,
    placement VARCHAR(20) NOT NULL,
    shown BIGINT NOT NULL DEFAULT 0 CHECK (shown >= 0),
    clicked BIGINT NOT NULL DEFAULT 0 CHECK (clicked >= 0),
    PRIMARY KEY (campaign_id, day, placement)
);

-- How often a player saw a campaign with a daily limit today (ADS-009). It is
-- used for nothing else, and the scheduler deletes the days before today.
CREATE TABLE IF NOT EXISTS ad_views_today (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    campaign_id INTEGER NOT NULL REFERENCES ad_campaigns (id) ON DELETE CASCADE,
    day DATE NOT NULL,
    shown INTEGER NOT NULL CHECK (shown > 0),
    PRIMARY KEY (user_id, campaign_id, day)
);
CREATE INDEX IF NOT EXISTS idx_ad_views_today_campaign ON ad_views_today (campaign_id);
CREATE INDEX IF NOT EXISTS idx_ad_views_today_day ON ad_views_today (day);
