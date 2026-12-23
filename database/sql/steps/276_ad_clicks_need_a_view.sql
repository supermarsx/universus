-- A click on an ad counts for one view that this player had (ADS-012). Until now
-- anybody could add clicks for an ad without having seen it.

-- The totals still name nobody. Refused: without a view, for one that was
-- clicked before, too late, or above the limit of the day.
ALTER TABLE ad_counts ADD COLUMN IF NOT EXISTS clicks_refused BIGINT NOT NULL DEFAULT 0
    CHECK (clicks_refused >= 0);

-- The views of house ads whose clicks can still matter. The scheduler deletes
-- them after a day; nothing else reads them.
CREATE TABLE IF NOT EXISTS ad_views (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    campaign_id INTEGER NOT NULL REFERENCES ad_campaigns (id) ON DELETE CASCADE,
    placement VARCHAR(20) NOT NULL,
    shown_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    clicked_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_ad_views_user ON ad_views (user_id, campaign_id);
CREATE INDEX IF NOT EXISTS idx_ad_views_campaign ON ad_views (campaign_id);
CREATE INDEX IF NOT EXISTS idx_ad_views_shown ON ad_views (shown_at);

-- They go with the account, like the views of step 254, whose trigger this is.
CREATE OR REPLACE FUNCTION users_forget_ad_views()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM ad_views_today WHERE user_id = NEW.id;
    DELETE FROM ad_views WHERE user_id = NEW.id;
    RETURN NULL;
END $$;
