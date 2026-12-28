-- The submitted declaration is independent of payment and privacy execution.
-- An account's order number survives the payment retention window.
CREATE TABLE IF NOT EXISTS support_cases (
    id BIGSERIAL PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id),
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    category TEXT NOT NULL CHECK (category IN ('withdrawal','refund','nonconformity','privacy','other')),
    order_id BIGINT CHECK (order_id > 0),
    contract TEXT NOT NULL DEFAULT '' CHECK (length(contract) <= 240),
    full_name TEXT NOT NULL DEFAULT '' CHECK (length(full_name) <= 150),
    confirmation_email TEXT NOT NULL DEFAULT '' CHECK (length(confirmation_email) <= 254),
    details TEXT NOT NULL DEFAULT '' CHECK (length(details) <= 2000),
    email_queued BOOLEAN NOT NULL DEFAULT FALSE,
    submitted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    acknowledged_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    due_at TIMESTAMPTZ,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','reviewing','resolved','declined')),
    response TEXT NOT NULL DEFAULT '' CHECK (length(response) <= 2000),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (category <> 'withdrawal' OR ((order_id IS NOT NULL OR btrim(contract) <> '')
        AND btrim(full_name) <> '' AND btrim(confirmation_email) <> '')),
    CHECK (status NOT IN ('resolved','declined') OR btrim(response) <> '')
);
INSERT INTO communication_templates (channel,template_key,category,provider_template_key)
VALUES ('email','withdrawal_receipt','transactional','universus.email.withdrawal_receipt.v1')
ON CONFLICT (channel,template_key) DO NOTHING;
CREATE INDEX IF NOT EXISTS support_cases_inbox ON support_cases (universe_id,status,id);
CREATE INDEX IF NOT EXISTS support_cases_owner ON support_cases (user_id,id DESC);
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        REVOKE UPDATE ON support_cases FROM universus_app;
        GRANT SELECT, INSERT, DELETE ON support_cases TO universus_app;
        GRANT UPDATE(status, response, updated_at) ON support_cases TO universus_app;
        GRANT USAGE ON SEQUENCE support_cases_id_seq TO universus_app;
    END IF;
END $$;
