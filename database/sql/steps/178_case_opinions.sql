-- What a language model said about a case when a staff member asked it (ANT-014
-- to ANT-018). Nothing reads this table to decide about an account.
CREATE TABLE IF NOT EXISTS antiabuse_opinions (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    case_id BIGINT NOT NULL REFERENCES moderation_cases (id) ON DELETE CASCADE,
    requested_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    command_id VARCHAR(64) NOT NULL,
    provider VARCHAR(50) NOT NULL,
    model VARCHAR(200) NOT NULL,
    state VARCHAR(10) NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'done', 'failed')),
    -- 0 is certainly honest, 100 certainly cheating.
    score INTEGER CHECK (score BETWEEN 0 AND 100),
    opinion VARCHAR(2000),
    -- Why there is no answer: a fixed word, never what the provider said.
    error VARCHAR(50),
    -- Exactly what was sent, without names.
    facts JSONB NOT NULL,
    input_tokens BIGINT CHECK (input_tokens >= 0),
    output_tokens BIGINT CHECK (output_tokens >= 0),
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    UNIQUE (requested_by, command_id),
    CHECK ((state = 'pending') = (finished_at IS NULL)),
    CHECK ((state = 'done') = (score IS NOT NULL AND opinion IS NOT NULL)),
    CHECK ((state = 'failed') = (error IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_antiabuse_opinions_case ON antiabuse_opinions (case_id, id);
CREATE INDEX IF NOT EXISTS idx_antiabuse_opinions_time ON antiabuse_opinions (requested_at);

-- Erasure keeps a pseudonymous users row, so the foreign keys do not help. What
-- the rules noted about others goes too if it names this account.
CREATE OR REPLACE FUNCTION users_erase_antiabuse()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM antiabuse_access WHERE user_id = NEW.id;
    DELETE FROM household_declarations
    WHERE user_id = NEW.id OR declared_name = lower(OLD.username);
    DELETE FROM antiabuse_opinions WHERE case_id IN (
        SELECT id FROM moderation_cases WHERE accused_id = NEW.id
        UNION
        SELECT case_id FROM antiabuse_findings WHERE other_id = NEW.id
    );
    DELETE FROM antiabuse_findings WHERE user_id = NEW.id OR other_id = NEW.id;
    UPDATE moderation_cases SET status = 'closed', closed_at = now()
    WHERE accused_id = NEW.id AND subject_kind = 'anticheat' AND status = 'open';
    UPDATE ban_appeals SET appeal_text = NULL WHERE user_id = NEW.id;
    RETURN NULL;
END;
$$;
DROP TRIGGER IF EXISTS users_erase_antiabuse ON users;
CREATE TRIGGER users_erase_antiabuse
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (OLD.privacy_erased_at IS NULL AND NEW.privacy_erased_at IS NOT NULL)
    EXECUTE FUNCTION users_erase_antiabuse();
