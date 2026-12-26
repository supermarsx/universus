-- Player history is bounded per channel. Keep the existing separate moderation
-- and privacy retention policies, including when a parent is erased.
ALTER TABLE chat_messages ADD COLUMN IF NOT EXISTS reply_to_id INTEGER
    REFERENCES chat_messages(id) ON DELETE SET NULL DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX IF NOT EXISTS chat_messages_reply_parent
    ON chat_messages (reply_to_id) WHERE reply_to_id IS NOT NULL;

-- Apply the window before cursor and block filters, so going back another
-- page or hiding an author can never reveal earlier conversation.
CREATE OR REPLACE FUNCTION chat_history_window(p_channel INTEGER)
RETURNS SETOF chat_messages LANGUAGE sql STABLE AS $$
    SELECT * FROM chat_messages
    WHERE channel_id = p_channel AND NOT is_deleted
      AND sent_at >= statement_timestamp() - INTERVAL '48 hours'
    ORDER BY sent_at DESC, id DESC
    LIMIT 5000
$$;
