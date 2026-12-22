-- Migration 144: the marketplace (MKT-001 to MKT-013)
--
-- A row is a listing, and once a buyer accepts it, also the trade. While it is
-- open it holds what was taken from the planet of the seller: the goods, the
-- fee, the fuel for the longest possible flight, and the ships. After that the
-- goods are in the two fleets. Rows stay, as history and for anti-cheat.
--
-- The tables trade_offers, trade_transactions and shard_market_listings of the
-- old schema were never filled by any service and are not used.

CREATE TABLE IF NOT EXISTS market_listings (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    seller_id INTEGER NOT NULL,
    planet_id INTEGER REFERENCES planets(id) ON DELETE SET NULL,
    command_id VARCHAR(64) NOT NULL,
    offered_resource TEXT NOT NULL,
    offered_amount BIGINT NOT NULL,
    wanted_resource TEXT NOT NULL,
    wanted_amount BIGINT NOT NULL,
    -- In the offered resource, on top of the goods.
    fee_amount BIGINT NOT NULL,
    -- Reserved deuterium. What the flight does not need goes back.
    fuel_reserved BIGINT NOT NULL,
    small_cargo BIGINT NOT NULL,
    large_cargo BIGINT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open',
    end_reason TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    expires_at TIMESTAMPTZ NOT NULL,
    ended_at TIMESTAMPTZ,
    -- The trade.
    buyer_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    buyer_planet_id INTEGER REFERENCES planets(id) ON DELETE SET NULL,
    buyer_command_id VARCHAR(64),
    accepted_at TIMESTAMPTZ,
    goods_fleet_id INTEGER REFERENCES fleets(id) ON DELETE SET NULL,
    payment_fleet_id INTEGER REFERENCES fleets(id) ON DELETE SET NULL,
    -- NULL while under way; FALSE if the receiver had no planet left and the
    -- cargo went back to its owner.
    goods_delivered BOOLEAN,
    payment_delivered BOOLEAN,
    -- Facts for anti-cheat, as they were at the acceptance.
    seller_score BIGINT,
    buyer_score BIGINT,
    -- Value paid per 1000 of value received by the buyer, at 3 : 2 : 1.
    price_milli BIGINT NOT NULL,
    CONSTRAINT market_listings_seller_fkey FOREIGN KEY (universe_id, seller_id)
        REFERENCES users (universe_id, id) ON DELETE CASCADE,
    CONSTRAINT market_listings_seller_command UNIQUE (seller_id, command_id),
    CONSTRAINT market_listings_terms_valid CHECK (
        offered_resource IN ('metal', 'crystal', 'deuterium')
        AND wanted_resource IN ('metal', 'crystal', 'deuterium')
        AND offered_resource <> wanted_resource
        AND offered_amount > 0 AND wanted_amount > 0
        AND fee_amount >= 0 AND fuel_reserved > 0
        AND small_cargo >= 0 AND large_cargo >= 0 AND small_cargo + large_cargo > 0
        AND expires_at > created_at
    ),
    CONSTRAINT market_listings_status_valid CHECK (
        status IN ('open', 'under_way', 'completed', 'returned', 'cancelled', 'expired')
        AND (status IN ('open', 'under_way')) = (ended_at IS NULL)
        AND (status IN ('under_way', 'completed', 'returned')) = (accepted_at IS NOT NULL)
    ),
    CONSTRAINT market_listings_not_with_oneself CHECK (buyer_id IS DISTINCT FROM seller_id)
);

CREATE INDEX IF NOT EXISTS idx_market_listings_open
    ON market_listings (universe_id, id DESC) WHERE status = 'open';
CREATE INDEX IF NOT EXISTS idx_market_listings_expiry
    ON market_listings (expires_at) WHERE status = 'open';
CREATE INDEX IF NOT EXISTS idx_market_listings_seller
    ON market_listings (seller_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_market_listings_buyer
    ON market_listings (buyer_id, id DESC) WHERE buyer_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_market_listings_planet
    ON market_listings (planet_id) WHERE status IN ('open', 'under_way');
CREATE INDEX IF NOT EXISTS idx_market_listings_buyer_planet
    ON market_listings (buyer_planet_id) WHERE status IN ('open', 'under_way');
CREATE UNIQUE INDEX IF NOT EXISTS idx_market_listings_goods_fleet
    ON market_listings (goods_fleet_id) WHERE goods_fleet_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_market_listings_payment_fleet
    ON market_listings (payment_fleet_id) WHERE payment_fleet_id IS NOT NULL;

-- Whether a player cannot trade again, or not until a ban is lifted. Their open
-- listings end.
CREATE OR REPLACE FUNCTION market_trader_is_gone(p_user_id INTEGER)
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM users AS account
        WHERE account.id = p_user_id AND (
            account.is_banned OR account.privacy_erasure_pending
            OR account.privacy_erased_at IS NOT NULL
            OR COALESCE(account.account_status, 'active') <> 'active'
            OR EXISTS (
                SELECT 1 FROM account_suspensions AS suspension
                WHERE suspension.user_id = account.id AND suspension.is_active
                  AND suspension.lifted_at IS NULL
                  AND (suspension.expires_at IS NULL OR suspension.expires_at > now())))
    )
$$;

-- The listings a player can see on the market of their universe. NULL is no
-- filter.
CREATE OR REPLACE FUNCTION market_open_listings(
    p_viewer_id INTEGER, p_offered TEXT, p_wanted TEXT, p_min BIGINT, p_max BIGINT
)
RETURNS SETOF BIGINT LANGUAGE SQL STABLE AS $$
    SELECT listing.id
    FROM market_listings AS listing
    JOIN users AS seller ON seller.id = listing.seller_id
    WHERE listing.universe_id = (SELECT universe_id FROM users WHERE id = p_viewer_id)
      AND listing.status = 'open' AND listing.expires_at > clock_timestamp()
      AND NOT seller.vacation_mode AND NOT seller.privacy_restriction_active
      AND NOT COALESCE(seller.is_locked, FALSE)
      AND NOT market_trader_is_gone(seller.id)
      AND (p_offered IS NULL OR listing.offered_resource = p_offered)
      AND (p_wanted IS NULL OR listing.wanted_resource = p_wanted)
      AND (p_min IS NULL OR listing.offered_amount >= p_min)
      AND (p_max IS NULL OR listing.offered_amount <= p_max)
$$;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, 'number',
       setting.value, setting.value, setting.min_value, setting.max_value,
       CASE WHEN setting.whole THEN '{"integer": true}'::jsonb END, TRUE
FROM (VALUES
    ('marketplace.fee_percent', 'Marketplace Fee',
     'Percent of the goods sold that the seller pays on top; it leaves the game',
     '10', 0::NUMERIC, 100::NUMERIC, FALSE),
    ('marketplace.listing_duration_hours', 'Listing Duration',
     'Hours until an open listing ends and everything reserved goes back',
     '48', 1, 720, TRUE),
    ('marketplace.max_ratio_factor', 'Largest Price Deviation',
     'How many times dearer or cheaper than metal : crystal : deuterium = 3 : 2 : 1 a listing may be',
     '2', 1, 100, FALSE),
    ('marketplace.max_open_listings', 'Open Listings',
     'Listings one player can have open at a time',
     '10', 1, 1000, TRUE),
    ('marketplace.listings_per_hour', 'Listings per Hour',
     'Listings one player can create in 60 minutes',
     '20', 1, 10000, TRUE)
) AS setting (key, name, description, value, min_value, max_value, whole)
JOIN config_categories AS category ON category.category_name = 'economy'
ON CONFLICT (parameter_key) DO NOTHING;
DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters
        WHERE parameter_key LIKE 'marketplace.%'
          AND split_part(parameter_key, '.', 2) IN (
              'fee_percent', 'listing_duration_hours', 'max_ratio_factor',
              'max_open_listings', 'listings_per_hour')) <> 5 THEN
        RAISE EXCEPTION 'the setting category economy is missing';
    END IF;
END $$;
