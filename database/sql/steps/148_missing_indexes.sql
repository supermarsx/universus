-- Migration 148: indexes that were missing (DB-8)
--
-- Each of these columns refers to another table and had no index of its own, so
-- deleting or looking up the other row read the whole table. The indexes for
-- messages are in step 146, the one for analytics_events is in step 109.

CREATE INDEX IF NOT EXISTS idx_users_alliance ON users (alliance_id);
CREATE INDEX IF NOT EXISTS idx_fleets_origin_planet ON fleets (origin_planet_id);
CREATE INDEX IF NOT EXISTS idx_research_queue_planet ON research_queue (planet_id);
CREATE INDEX IF NOT EXISTS idx_alliance_chat_alliance ON alliance_chat (alliance_id);
CREATE INDEX IF NOT EXISTS idx_alliance_chat_user ON alliance_chat (user_id);
CREATE INDEX IF NOT EXISTS idx_private_messages_sender ON private_messages (sender_id);
CREATE INDEX IF NOT EXISTS idx_private_conversations_user2 ON private_conversations (user2_id);

-- Step 21 asked for this one under the name idx_purchases_status, which step 10
-- had already given to an index of shop_purchases_enhanced. It was skipped.
CREATE INDEX IF NOT EXISTS idx_shop_purchases_status ON purchases (status);
