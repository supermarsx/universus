-- Keep the original category for deadlines, receipts and staff workflows.
CREATE OR REPLACE FUNCTION support_default_subject(kind TEXT)
RETURNS TEXT LANGUAGE SQL IMMUTABLE STRICT AS $$
    SELECT CASE WHEN kind IN ('withdrawal','refund','nonconformity') THEN kind ELSE 'other' END
$$;

ALTER TABLE support_cases ADD COLUMN IF NOT EXISTS subject TEXT;
UPDATE support_cases SET subject = support_default_subject(category) WHERE subject IS NULL;

-- A rolling deploy or rollback can still receive inserts from a 422 writer.
-- Leave any submitted value untouched so the pair constraint checks it.
CREATE OR REPLACE FUNCTION support_fill_subject()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    NEW.subject := support_default_subject(NEW.category);
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS support_legacy_subject ON support_cases;
CREATE TRIGGER support_legacy_subject BEFORE INSERT ON support_cases
    FOR EACH ROW WHEN (NEW.subject IS NULL) EXECUTE FUNCTION support_fill_subject();

ALTER TABLE support_cases
    ALTER COLUMN subject SET NOT NULL,
    DROP CONSTRAINT IF EXISTS support_cases_category_check,
    DROP CONSTRAINT IF EXISTS support_cases_subject_check;
ALTER TABLE support_cases ADD CONSTRAINT support_cases_subject_check CHECK (
    (category IN ('withdrawal','refund','nonconformity') AND subject = category)
    OR (category = 'sales' AND subject IN (
        'payment_error','duplicate_charge','missing_delivery','unauthorized_charge','other'))
    OR (category = 'privacy' AND subject IN (
        'access','correction','erasure','portability','restriction','objection','consent','other'))
    OR (category = 'abuse' AND subject IN (
        'harassment','cheating','impersonation','phishing','spam','inappropriate_content','other'))
    OR (category = 'other' AND subject IN ('account','technical','gameplay','other'))
);
