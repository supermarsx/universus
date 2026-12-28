-- Hosted Stripe donations and membership are independent of pack purchases.
-- No redirect URLs, customer email addresses, card details, or raw events.
CREATE TABLE funding_payments (
    reference TEXT PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id),
    user_id INTEGER NOT NULL REFERENCES users(id),
    command_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('test','live')),
    kind TEXT NOT NULL CHECK(kind IN ('donation','monthly','membership')),
    currency TEXT NOT NULL CHECK(currency IN ('EUR','USD','GBP','CAD','AUD','NZD','CHF','BRL','SEK','NOK','DKK','PLN')),
    cents BIGINT NOT NULL CHECK (cents BETWEEN 100 AND 100000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT date_trunc('second',now()) + interval '1 hour',
    checkout_id TEXT,
    customer_id TEXT,
    subscription_id TEXT,
    invoice_id TEXT,
    payment_id TEXT,
    last_event TEXT,
    checked_at TIMESTAMPTZ,
    revision BIGINT NOT NULL DEFAULT 0,
    paid BOOLEAN NOT NULL DEFAULT FALSE,
    paid_until TIMESTAMPTZ,
    cancelling BOOLEAN NOT NULL DEFAULT FALSE,
    closed BOOLEAN NOT NULL DEFAULT FALSE,
    UNIQUE(user_id,command_id),
    UNIQUE(mode,checkout_id),
    UNIQUE(mode,subscription_id),
    UNIQUE(mode,payment_id),
    CHECK (paid_until IS NULL OR (paid AND kind <> 'donation' AND subscription_id IS NOT NULL)),
    CHECK (subscription_id IS NULL OR (customer_id IS NOT NULL AND kind <> 'donation'))
);
CREATE UNIQUE INDEX funding_one_recurring ON funding_payments(user_id,mode,kind)
    WHERE kind <> 'donation' AND NOT closed;
CREATE INDEX funding_history ON funding_payments(user_id,created_at DESC);
CREATE INDEX funding_retention ON funding_payments(created_at);
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='universus_app') THEN
        REVOKE UPDATE ON funding_payments FROM universus_app;
        GRANT SELECT, INSERT, DELETE ON funding_payments TO universus_app;
        GRANT UPDATE(checkout_id,customer_id,subscription_id,invoice_id,payment_id,last_event,
            checked_at,revision,paid,paid_until,cancelling,closed) ON funding_payments TO universus_app;
    END IF;
END $$;
