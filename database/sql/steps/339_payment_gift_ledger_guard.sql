-- A worker from before step 338 would apply a gift payment, refund or dispute
-- to the buyer. Abort that transaction so a gift-aware worker can retry it.
CREATE OR REPLACE FUNCTION payment_gift_ledger_recipient()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF EXISTS (
        SELECT 1
        FROM payment_orders o LEFT JOIN payment_gifts g ON g.order_id = o.id
        WHERE o.reference = split_part(NEW.reference, ':', 1)
          AND o.terms->>'giftMode' IS NOT NULL
          AND (g.recipient_id IS DISTINCT FROM NEW.user_id
               OR g.mode IS DISTINCT FROM (o.terms->>'giftMode')
               OR g.universe_id IS DISTINCT FROM o.universe_id)
    ) THEN
        RAISE EXCEPTION 'wrong recipient for a payment gift' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS payment_gift_ledger_recipient ON dark_matter_ledger;
CREATE TRIGGER payment_gift_ledger_recipient
    BEFORE INSERT ON dark_matter_ledger
    FOR EACH ROW
    WHEN (NEW.kind IN ('purchase', 'purchase_refund', 'purchase_dispute'))
    EXECUTE FUNCTION payment_gift_ledger_recipient();
