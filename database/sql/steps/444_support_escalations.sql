-- Store conflict metadata privately, separately from the player's receipt.
ALTER TABLE support_cases
    ADD COLUMN IF NOT EXISTS moderator_name TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS related_case_id BIGINT REFERENCES support_cases(id) ON DELETE CASCADE,
    ADD COLUMN IF NOT EXISTS excluded_reviewers INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS reviewed_by INTEGER[] NOT NULL DEFAULT '{}',
    DROP CONSTRAINT IF EXISTS support_cases_subject_check;
ALTER TABLE support_cases ADD CONSTRAINT support_cases_subject_check CHECK (
    (category IN ('suggestion','moderator_report','resolution_report','appeal')
        AND subject = category AND btrim(details) <> ''
        AND (category <> 'moderator_report' OR length(btrim(moderator_name)) BETWEEN 1 AND 64)
        AND (category NOT IN ('resolution_report','appeal') OR related_case_id IS NOT NULL))
    OR (category IN ('withdrawal','refund','nonconformity') AND subject = category)
    OR (category = 'sales' AND subject IN (
        'payment_error','duplicate_charge','missing_delivery','unauthorized_charge','other'))
    OR (category = 'privacy' AND subject IN (
        'access','correction','erasure','portability','restriction','objection','consent','other'))
    OR (category = 'abuse' AND subject IN (
        'harassment','cheating','impersonation','phishing','spam','inappropriate_content','other'))
    OR (category = 'other' AND subject IN ('account','technical','gameplay','other'))
);
-- Retain conflict protection after ordinary audit retention expires. Only
-- successful changes count. A refused attempt must not disqualify a reviewer.
UPDATE support_cases c SET reviewed_by = previous.reviewers
FROM (SELECT target_id, array_agg(DISTINCT actor_user_id) AS reviewers
    FROM staff_audit_log WHERE action='support.answer' AND target_type='support_case'
      AND result='done' AND actor_user_id IS NOT NULL GROUP BY target_id) previous
WHERE previous.target_id=c.id::text AND cardinality(c.reviewed_by)=0;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='universus_app') THEN
        GRANT UPDATE(excluded_reviewers,reviewed_by,moderator_name) ON support_cases TO universus_app;
    END IF;
END $$;

-- Use the same rule for inbox visibility and for the locked reply path.
CREATE OR REPLACE FUNCTION support_may_review(ticket support_cases, reviewer INTEGER)
RETURNS BOOLEAN LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN ticket.category IN ('moderator_report','resolution_report','appeal')
        THEN reviewer IS NOT NULL AND reviewer <> ticket.user_id
            AND NOT (reviewer = ANY(ticket.excluded_reviewers))
            AND staff_can(reviewer,ticket.universe_id,'admin:manage')
        ELSE TRUE END
$$;
