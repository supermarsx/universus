-- A booster or officer paid by one player for another. The price is taken when
-- it is sent and returned if it is declined or not accepted in time. Dark
-- Matter itself never passes between players.
CREATE TABLE IF NOT EXISTS premium_gifts (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    purchase_id BIGINT NOT NULL UNIQUE REFERENCES premium_purchases (id) ON DELETE CASCADE,
    sender_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    recipient_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    state TEXT NOT NULL DEFAULT 'sent'
        CHECK (state IN ('sent', 'accepted', 'declined', 'expired')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    decided_at TIMESTAMPTZ,
    CHECK (sender_id <> recipient_id),
    CHECK ((state = 'sent') = (decided_at IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_premium_gifts_sender ON premium_gifts (sender_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_premium_gifts_recipient ON premium_gifts (recipient_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_premium_gifts_open
    ON premium_gifts (expires_at) WHERE state = 'sent';
