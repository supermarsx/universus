-- What codes and sales did to purchases and orders, and how they are undone.

ALTER TABLE premium_purchases DROP CONSTRAINT IF EXISTS premium_purchases_price_check;
ALTER TABLE premium_purchases
    -- `price` is what was really paid: what a refund or a returned gift gives
    -- back. It is 0 only with a code that staff allowed to make things free.
    ADD CONSTRAINT premium_purchases_price_check CHECK (price >= 0),
    ADD COLUMN IF NOT EXISTS regular_price INTEGER,
    -- Matrix points that the purchase gave.
    ADD COLUMN IF NOT EXISTS matrix_points INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS refunded_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS refunded_by INTEGER REFERENCES users (id) ON DELETE SET NULL;

-- One row for each use of a code or of a sale price. Rows outlive the account,
-- without its number: else erasing it would make a used code good again.
CREATE TABLE IF NOT EXISTS shop_discount_uses (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    code_id BIGINT REFERENCES promotion_codes (id),
    sale_id BIGINT REFERENCES shop_sales (id),
    -- Of a code that gives something at once, for repeating the request.
    command_id VARCHAR(64),
    answer JSONB NOT NULL DEFAULT '{}',
    purchase_id BIGINT REFERENCES premium_purchases (id) ON DELETE SET NULL,
    order_id BIGINT REFERENCES payment_orders (id) ON DELETE SET NULL,
    -- reserved: for an order that is not paid yet. released: given back.
    state TEXT NOT NULL CHECK (state IN ('reserved', 'used', 'released')),
    regular_price BIGINT,
    price BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (num_nonnulls(code_id, sale_id) = 1),
    UNIQUE (user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_shop_discount_uses_code
    ON shop_discount_uses (code_id, user_id) WHERE state <> 'released';
CREATE INDEX IF NOT EXISTS idx_shop_discount_uses_sale
    ON shop_discount_uses (sale_id) WHERE state <> 'released';
CREATE INDEX IF NOT EXISTS idx_shop_discount_uses_purchase
    ON shop_discount_uses (purchase_id) WHERE purchase_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_shop_discount_uses_order
    ON shop_discount_uses (order_id) WHERE order_id IS NOT NULL;

-- An order that is paid has used its discount, however late the payment came.
-- One that is given up returns it.
CREATE OR REPLACE FUNCTION payment_order_settles_discount()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.credited > 0 THEN
        UPDATE shop_discount_uses SET state = 'used', updated_at = now()
        WHERE order_id = NEW.id AND state <> 'used';
    ELSIF NEW.status IN ('cancelled', 'expired') THEN
        UPDATE shop_discount_uses SET state = 'released', updated_at = now()
        WHERE order_id = NEW.id AND state = 'reserved';
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS payment_order_settles_discount ON payment_orders;
CREATE TRIGGER payment_order_settles_discount AFTER UPDATE OF status, credited ON payment_orders
    FOR EACH ROW
    WHEN (OLD.status IS DISTINCT FROM NEW.status OR OLD.credited IS DISTINCT FROM NEW.credited)
    EXECUTE FUNCTION payment_order_settles_discount();

-- Erasure of an account (PRV): nobody sees what it wore any more.
CREATE OR REPLACE FUNCTION users_forget_cosmetics()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM player_cosmetics WHERE user_id = NEW.id;
    DELETE FROM matrix_progress WHERE user_id = NEW.id;
    DELETE FROM matrix_claims WHERE user_id = NEW.id;
    DELETE FROM promotion_attempts WHERE user_id = NEW.id;
    UPDATE shop_discount_uses
    SET user_id = NULL, command_id = NULL, answer = '{}', updated_at = now()
    WHERE user_id = NEW.id;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS users_forget_cosmetics ON users;
CREATE TRIGGER users_forget_cosmetics AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW WHEN (OLD.privacy_erased_at IS NULL AND NEW.privacy_erased_at IS NOT NULL)
    EXECUTE FUNCTION users_forget_cosmetics();
