-- Play without ads for Dark Matter (ADS-011, PRM-001). It is sold like a
-- booster: for a time, extendable, and also as a gift. ads.rs reads the effect.
INSERT INTO premium_items
    (code, category, effect_group, price, duration_hours, effects, position, active)
VALUES
    ('ad-free', 'booster', 'ad_free', 2000, 720, '{"ad_free": 1}', 90, TRUE)
ON CONFLICT DO NOTHING;
