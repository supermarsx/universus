-- Every order marked terms.giftMode requires a row here. The order is locked
-- before every change of delivery, including a refund or provider dispute.
CREATE TABLE IF NOT EXISTS payment_gifts (
    order_id BIGINT PRIMARY KEY REFERENCES payment_orders(id) ON DELETE CASCADE,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    mode TEXT NOT NULL CHECK (mode IN ('direct', 'code')),
    recipient_id INTEGER REFERENCES users(id) ON DELETE RESTRICT,
    code_hash BYTEA UNIQUE CHECK (octet_length(code_hash) = 32),
    redeemed_at TIMESTAMPTZ,
    CHECK (
        (mode = 'direct' AND recipient_id IS NOT NULL AND code_hash IS NULL AND redeemed_at IS NULL)
        OR (mode = 'code' AND (
            (recipient_id IS NULL AND redeemed_at IS NULL)
            OR (recipient_id IS NOT NULL AND redeemed_at IS NOT NULL AND code_hash IS NULL)
        ))
    )
);
CREATE INDEX IF NOT EXISTS payment_gifts_recipient ON payment_gifts (recipient_id);
CREATE INDEX IF NOT EXISTS payment_gifts_universe ON payment_gifts (universe_id);

-- Even before a code is claimed, its paid order consumes the discount.
CREATE OR REPLACE FUNCTION payment_order_settles_discount()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.credited > 0 OR (NEW.terms->>'giftMode' = 'code' AND NEW.paid_at IS NOT NULL) THEN
        UPDATE shop_discount_uses SET state = 'used', updated_at = now()
        WHERE order_id = NEW.id AND state = 'reserved';
    ELSIF NEW.status IN ('cancelled', 'expired') THEN
        UPDATE shop_discount_uses SET state = 'released', updated_at = now()
        WHERE order_id = NEW.id AND state = 'reserved';
    END IF;
    RETURN NULL;
END $$;
