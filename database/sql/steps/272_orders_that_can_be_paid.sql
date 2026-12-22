-- Which orders can still be paid at the gateway, and what a given up order may
-- keep of its discount.

-- TRUE while the buyer may have a page where the order can be paid, or money is
-- on its way. These orders count for the limits (PAY-016), a failed one too.
-- For a cancelled order it means that its page still has to be closed.
ALTER TABLE payment_orders
    ADD COLUMN IF NOT EXISTS can_be_paid BOOLEAN NOT NULL DEFAULT TRUE;

-- Orders from before. One that was given up while its page was made may have a
-- page that nobody closed. The gateway repeats its answer for an hour.
UPDATE payment_orders
SET can_be_paid = FALSE
WHERE NOT (
    status IN ('created', 'pending', 'failed') AND created_at > now() - INTERVAL '35 days'
    OR status = 'cancelled' AND checkout_id IS NULL
        AND checkout_started_at > now() - INTERVAL '1 hour'
);
UPDATE payment_orders
SET next_check_at = now()
WHERE can_be_paid AND next_check_at IS NULL AND status IN ('failed', 'cancelled');

CREATE INDEX IF NOT EXISTS idx_payment_orders_payable
    ON payment_orders (user_id, currency) WHERE can_be_paid;

-- An order that is paid has used what it holds. A code or a piece of a sale
-- that was given back stays given back: it may belong to somebody else by now.
CREATE OR REPLACE FUNCTION payment_order_settles_discount()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.credited > 0 THEN
        UPDATE shop_discount_uses SET state = 'used', updated_at = now()
        WHERE order_id = NEW.id AND state = 'reserved';
    ELSIF NEW.status IN ('cancelled', 'expired') THEN
        UPDATE shop_discount_uses SET state = 'released', updated_at = now()
        WHERE order_id = NEW.id AND state = 'reserved';
    END IF;
    RETURN NULL;
END $$;
