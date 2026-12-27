-- Only an existing moderation case can retain the pre-change text. Snapshots
-- disappear with the case or message through the existing cascading keys.
ALTER TABLE moderation_case_messages
    ADD COLUMN IF NOT EXISTS evidence_subject TEXT,
    ADD COLUMN IF NOT EXISTS evidence_content TEXT;
