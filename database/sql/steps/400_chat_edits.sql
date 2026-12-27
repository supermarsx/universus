-- The original post time never changes. Prior filtered versions stay with
-- the original for moderation and follow its erasure and retention policy.
ALTER TABLE chat_messages
    ADD COLUMN IF NOT EXISTS edit_history JSONB NOT NULL DEFAULT '[]'::jsonb
        CHECK (jsonb_typeof(edit_history) = 'array');

-- Keep text out of the journal. Delivery resolves the current line and
-- reapplies membership, blocking and deletion checks just like a new post.
CREATE OR REPLACE FUNCTION live_chat_edited() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (chat_channel_id, chat_line_id, event_type, payload)
    VALUES (NEW.channel_id, NEW.id, 'chat.edited',
            jsonb_build_object('channelId', NEW.channel_id, 'lineId', NEW.id));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS live_chat_edited ON chat_messages;
CREATE TRIGGER live_chat_edited AFTER UPDATE OF edited_at ON chat_messages
FOR EACH ROW WHEN (NOT NEW.is_deleted AND NEW.edited_at IS DISTINCT FROM OLD.edited_at)
EXECUTE FUNCTION live_chat_edited();
