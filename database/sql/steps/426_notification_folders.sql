-- Outbound-only notifications were inserted as archived and read in the
-- same statement. They belong to the delivery worker, not the player archive.
ALTER TABLE notifications ADD COLUMN IF NOT EXISTS delivery_only BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE notifications SET delivery_only = TRUE
WHERE NOT delivery_only AND is_archived AND is_read
  AND read_at = created_at AND archived_at = created_at;

CREATE INDEX IF NOT EXISTS idx_notifications_folder_cursor
    ON notifications (user_id, (COALESCE(is_archived, FALSE)), created_at DESC, id DESC)
    WHERE NOT delivery_only;

-- A transactional email resolves its facts from the notification at dispatch.
-- Protect that source through retries without storing a second copy of the receipt.
CREATE INDEX IF NOT EXISTS idx_pending_notification_receipt
    ON communication_outbox (user_id, idempotency_key)
    WHERE channel = 'email' AND template_key = 'receipt'
      AND state IN ('pending', 'leased', 'retry');

CREATE OR REPLACE FUNCTION notification_receipt_pending(owner_id INTEGER, notice_id INTEGER)
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM communication_outbox AS job
        WHERE job.user_id = owner_id AND job.channel = 'email' AND job.template_key = 'receipt'
          AND job.state IN ('pending', 'leased', 'retry')
          AND job.idempotency_key = 'notice.email.' || notice_id
          AND job.payload_identity = 'game_event:' || notice_id
    )
$$;

CREATE OR REPLACE FUNCTION clean_old_notifications(days_to_keep INTEGER DEFAULT 30)
RETURNS INTEGER LANGUAGE plpgsql AS $$
DECLARE
    deleted_count INTEGER;
BEGIN
    DELETE FROM notifications
    WHERE is_archived = TRUE
      AND archived_at < CURRENT_TIMESTAMP - make_interval(days => days_to_keep)
      AND NOT notification_receipt_pending(user_id, id);
    GET DIAGNOSTICS deleted_count = ROW_COUNT;
    RETURN deleted_count;
END;
$$;
