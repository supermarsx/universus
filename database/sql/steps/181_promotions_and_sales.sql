-- Promotion codes and timed sales (COS-004 to COS-008).

CREATE TABLE IF NOT EXISTS promotion_codes (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    code VARCHAR(40) NOT NULL UNIQUE CHECK (code ~ '^[A-Z0-9][A-Z0-9-]{3,39}$'),
    -- percent and fixed lower one price. The others give something at once.
    kind TEXT NOT NULL CHECK (kind IN ('percent', 'fixed', 'cosmetic', 'booster', 'dark_matter')),
    -- For discounts: things for Dark Matter, or Dark Matter for money.
    area TEXT CHECK (area IN ('shop', 'payment')),
    percent INTEGER CHECK (percent BETWEEN 1 AND 100),
    -- What a fixed discount takes off, or how much Dark Matter a code gives.
    amount INTEGER CHECK (amount BETWEEN 1 AND 99999999),
    -- Of a fixed discount on money.
    currency CHAR(3) CHECK (currency ~ '^[A-Z]{3}$'),
    -- What a discount is for. NULL: everything in its area.
    items TEXT[] CHECK (cardinality(items) > 0),
    -- The cosmetic or booster that a code gives.
    reward_code VARCHAR(60),
    -- Without this a discount never makes anything free. A payment never is.
    allow_free BOOLEAN NOT NULL DEFAULT FALSE,
    description VARCHAR(200) NOT NULL DEFAULT '',
    -- Shown to everybody in the shop. Others have to be known.
    is_public BOOLEAN NOT NULL DEFAULT FALSE,
    starts_at TIMESTAMPTZ NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL CHECK (ends_at > starts_at),
    -- NULL: no limit.
    max_uses INTEGER CHECK (max_uses > 0),
    max_uses_per_player INTEGER NOT NULL DEFAULT 1 CHECK (max_uses_per_player > 0),
    active BOOLEAN NOT NULL DEFAULT TRUE,
    created_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((kind IN ('percent', 'fixed')) = (area IS NOT NULL)),
    CHECK ((kind = 'percent') = (percent IS NOT NULL)),
    CHECK ((kind IN ('fixed', 'dark_matter')) = (amount IS NOT NULL)),
    CHECK ((kind IN ('cosmetic', 'booster')) = (reward_code IS NOT NULL)),
    CHECK ((kind = 'fixed' AND COALESCE(area, '') = 'payment') = (currency IS NOT NULL)),
    CHECK (items IS NULL OR area IS NOT NULL),
    CHECK (NOT allow_free OR COALESCE(area, '') = 'shop'),
    CHECK (COALESCE(percent, 0) < 100 OR allow_free)
);

-- Entered codes, right or wrong, of the last hour (COS-006).
CREATE TABLE IF NOT EXISTS promotion_attempts (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    attempted_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS idx_promotion_attempts_user
    ON promotion_attempts (user_id, attempted_at);

CREATE TABLE IF NOT EXISTS promotion_settings (
    id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    attempts_per_hour INTEGER NOT NULL DEFAULT 10 CHECK (attempts_per_hour BETWEEN 1 AND 100),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO promotion_settings DEFAULT VALUES ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS shop_sales (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    -- item: premium_items. cosmetic: cosmetics. pack: payment_packs, for money.
    target_kind TEXT NOT NULL CHECK (target_kind IN ('item', 'cosmetic', 'pack')),
    target_code VARCHAR(60) NOT NULL,
    currency CHAR(3) CHECK (currency ~ '^[A-Z]{3}$'),
    -- Dark Matter, or minor units of the currency.
    price BIGINT NOT NULL CHECK (price BETWEEN 1 AND 99999999),
    starts_at TIMESTAMPTZ NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL CHECK (ends_at > starts_at),
    -- How many can be bought at this price. NULL: any number.
    stock INTEGER CHECK (stock > 0),
    active BOOLEAN NOT NULL DEFAULT TRUE,
    created_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((target_kind = 'pack') = (currency IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_shop_sales_target
    ON shop_sales (target_kind, target_code, ends_at) WHERE active;
