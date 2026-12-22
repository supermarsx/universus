-- Buying Dark Matter with money: what is sold, under which conditions, and
-- every order. Amounts are whole minor units of their currency.

CREATE TABLE IF NOT EXISTS payment_packs (
    code VARCHAR(40) PRIMARY KEY CHECK (code ~ '^[a-z][a-z0-9_-]*$'),
    dark_matter INTEGER NOT NULL CHECK (dark_matter BETWEEN 1 AND 1000000),
    position INTEGER NOT NULL DEFAULT 0,
    active BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- With all taxes. A pack is offered in the currencies that it has a price in.
CREATE TABLE IF NOT EXISTS payment_pack_prices (
    pack_code VARCHAR(40) NOT NULL REFERENCES payment_packs (code) ON DELETE CASCADE,
    currency CHAR(3) NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    amount_minor BIGINT NOT NULL CHECK (amount_minor BETWEEN 1 AND 99999999),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (pack_code, currency)
);

INSERT INTO payment_packs (code, dark_matter, position) VALUES
    ('dm-500', 500, 1), ('dm-2500', 2500, 2), ('dm-6500', 6500, 3), ('dm-15000', 15000, 4)
ON CONFLICT DO NOTHING;
INSERT INTO payment_pack_prices (pack_code, currency, amount_minor) VALUES
    ('dm-500', 'USD', 299), ('dm-2500', 'USD', 999), ('dm-6500', 'USD', 1999),
    ('dm-15000', 'USD', 3999)
ON CONFLICT DO NOTHING;

-- Most that one player may order in 24 hours and in 30 days, and the price
-- above which an order waits for staff. A currency without a row is not sold.
CREATE TABLE IF NOT EXISTS payment_limits (
    currency CHAR(3) PRIMARY KEY CHECK (currency ~ '^[A-Z]{3}$'),
    daily_minor BIGINT NOT NULL CHECK (daily_minor > 0),
    monthly_minor BIGINT NOT NULL CHECK (monthly_minor >= daily_minor),
    review_above_minor BIGINT NOT NULL CHECK (review_above_minor > 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO payment_limits (currency, daily_minor, monthly_minor, review_above_minor)
VALUES ('USD', 10000, 50000, 10000)
ON CONFLICT DO NOTHING;

-- One row. While a value that live payments need is NULL, live checkout is
-- refused (PAY-003).
CREATE TABLE IF NOT EXISTS payment_settings (
    id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    -- How long orders are kept. No default on purpose (RET-004).
    financial_retention_months INTEGER CHECK (financial_retention_months BETWEEN 1 AND 240),
    seller_name VARCHAR(200),
    seller_address VARCHAR(500),
    seller_contact VARCHAR(200),
    seller_tax_id VARCHAR(60),
    -- ISO 3166 codes.
    allowed_countries TEXT[],
    minimum_age INTEGER CHECK (minimum_age BETWEEN 13 AND 21),
    terms_version VARCHAR(40),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_by INTEGER REFERENCES users (id) ON DELETE SET NULL
);
INSERT INTO payment_settings DEFAULT VALUES ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS payment_orders (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    -- Goes to the gateway and comes back. It starts with the universe at the
    -- time of the order, by which a notice finds this shard.
    reference VARCHAR(40) NOT NULL UNIQUE,
    universe_id BIGINT NOT NULL REFERENCES universes (id) ON DELETE RESTRICT,
    shard_id VARCHAR(64) NOT NULL,
    -- A financial record outlives an account; erasure empties the account.
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    command_id VARCHAR(64) NOT NULL CHECK (char_length(command_id) BETWEEN 8 AND 64),
    pack_code VARCHAR(40) NOT NULL,
    dark_matter INTEGER NOT NULL CHECK (dark_matter > 0),
    amount_minor BIGINT NOT NULL CHECK (amount_minor > 0),
    currency CHAR(3) NOT NULL,
    provider TEXT NOT NULL CHECK (provider IN ('stripe', 'paypal', 'adyen', 'mollie')),
    mode TEXT NOT NULL CHECK (mode IN ('test', 'live')),
    status TEXT NOT NULL DEFAULT 'created',
    -- An expensive order waits for staff before it can be paid (PAY-016).
    review TEXT NOT NULL DEFAULT 'none'
        CHECK (review IN ('none', 'waiting', 'approved', 'refused')),
    reviewed_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    -- What the gateway confirmed, in the form of adapter-provider-payments.
    -- Ids, amounts and states only.
    record JSONB NOT NULL,
    -- Exactly what the gateway was asked, for repeating it.
    checkout_request JSONB,
    checkout_started_at TIMESTAMPTZ,
    checkout_id VARCHAR(255),
    payment_id VARCHAR(255),
    -- Dark Matter that this order has given and not taken back.
    credited INTEGER NOT NULL DEFAULT 0 CHECK (credited BETWEEN 0 AND dark_matter),
    -- Counts the corrections, for their entries in the ledger.
    credit_changes INTEGER NOT NULL DEFAULT 0,
    -- What a person should look at.
    attention JSONB NOT NULL DEFAULT '[]',
    -- What the buyer was shown and confirmed (PAY-020).
    country CHAR(2),
    terms JSONB NOT NULL DEFAULT '{}',
    receipt_sent_at TIMESTAMPTZ,
    paid_at TIMESTAMPTZ,
    -- When the scheduler asks the gateway next. NULL: only the daily comparison.
    next_check_at TIMESTAMPTZ,
    checked_at TIMESTAMPTZ,
    checks INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_payment_orders_user ON payment_orders (user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_payment_orders_checkout
    ON payment_orders (provider, checkout_id) WHERE checkout_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_payment_orders_payment
    ON payment_orders (provider, payment_id) WHERE payment_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_payment_orders_due
    ON payment_orders (next_check_at) WHERE next_check_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_payment_orders_time ON payment_orders (created_at);
CREATE INDEX IF NOT EXISTS idx_payment_orders_review
    ON payment_orders (id) WHERE review = 'waiting';
