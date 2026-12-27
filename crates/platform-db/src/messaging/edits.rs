//! Sender corrections keep the original message id, send time and command
//! fingerprint. Neither a correction nor a replay delivers a second copy.

use super::{
    check_body, check_subject, email_is_verified, ensure_delivery, lock_player, Database,
    MessagingError, MessagingResult,
};

impl Database {
    pub async fn edit_player_message(
        &self,
        sender: i32,
        id: i32,
        subject: &str,
        body: &str,
    ) -> MessagingResult<String> {
        let subject = check_subject(subject).map_err(MessagingError::Invalid)?;
        let body = check_body(body).map_err(MessagingError::Invalid)?;
        self.change_sent_message(sender, id, Some((subject, body)))
            .await
    }

    pub async fn retract_player_message(&self, sender: i32, id: i32) -> MessagingResult<()> {
        self.change_sent_message(sender, id, None).await.map(|_| ())
    }

    async fn change_sent_message(
        &self,
        sender: i32,
        id: i32,
        replacement: Option<(String, String)>,
    ) -> MessagingResult<String> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let recipient: i32 = tx
            .query_opt(
                "SELECT to_user_id FROM messages WHERE id=$1 AND from_user_id=$2
               AND message_type='player_message' AND sender_deleted_at IS NULL",
                &[&id, &sender],
            )
            .await?
            .ok_or(MessagingError::NotFound("Message"))?
            .get(0);

        // Same user locks as changes to blocks and DM preferences. Take both in
        // numeric order so simultaneous edits in opposite directions serialize.
        tx.query(
            "SELECT id FROM users WHERE id IN ($1,$2) ORDER BY id FOR NO KEY UPDATE",
            &[&sender, &recipient],
        )
        .await?;
        let universe = lock_player(&tx, sender).await?;
        if replacement.is_some() {
            if !email_is_verified(&*tx, sender).await? {
                return Err(MessagingError::EmailUnverified);
            }
            if tx.query_opt("SELECT id FROM users WHERE id=$1 AND universe_id=$2 AND privacy_erased_at IS NULL
                   AND account_status IS DISTINCT FROM 'deleted'", &[&recipient,&universe]).await?.is_none() {
                return Err(MessagingError::Undeliverable);
            }
            ensure_delivery(&tx, sender, recipient).await?;
        }

        // Reports hold a share lock on the subject and each context row. A
        // committed report is visible to the next statement after we lock.
        tx.query_opt(
            "SELECT id FROM messages WHERE id=$1 AND from_user_id=$2 AND to_user_id=$3
             AND message_type='player_message' AND sender_deleted_at IS NULL FOR UPDATE",
            &[&id, &sender, &recipient],
        )
        .await?
        .ok_or(MessagingError::NotFound("Message"))?;
        tx.execute(
            "UPDATE moderation_case_messages AS item
                   SET evidence_subject=m.subject,evidence_content=m.content FROM messages m
                   WHERE m.id=$1 AND item.message_id=m.id AND item.evidence_content IS NULL",
            &[&id],
        )
        .await?;
        let (event, changed_at) = if let Some((subject, body)) = replacement {
            let row=tx.query_opt(
                "WITH stamp AS MATERIALIZED (SELECT clock_timestamp() AS ts)
                 UPDATE messages SET subject=$2,content=$3,
                    metadata=COALESCE(metadata,'{}'::jsonb) || jsonb_build_object('editedAt',
                    to_char(stamp.ts AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'))
                 FROM stamp WHERE id=$1 AND sent_at<=stamp.ts AND sent_at>stamp.ts-interval '30 minutes'
                 RETURNING metadata->>'editedAt'",
                &[&id,&subject,&body]).await?.ok_or(MessagingError::Conflict("message_edit_expired"))?;
            ("message.edited", row.get::<_, String>(0))
        } else {
            // A nonempty tombstone keeps the original idempotency key and
            // rate-limit record valid under the messages table constraint.
            let row=tx.query_opt(
                "WITH stamp AS MATERIALIZED (SELECT clock_timestamp() AS ts)
                 UPDATE messages SET sender_deleted_at=stamp.ts,
                    recipient_deleted_at=COALESCE(recipient_deleted_at,stamp.ts),
                    subject='-',content='-',metadata=jsonb_build_object('retractedAt',stamp.ts)
                 FROM stamp WHERE id=$1 AND sent_at<=stamp.ts AND sent_at>stamp.ts-interval '5 minutes'
                 RETURNING metadata->>'retractedAt'",
                &[&id]).await?.ok_or(MessagingError::Conflict("message_delete_expired"))?;
            tx.execute("DELETE FROM notifications WHERE user_id=$1 AND reference_type='message' AND reference_id=$2",
                &[&recipient,&id]).await?;
            ("message.retracted", row.get::<_, String>(0))
        };
        tx.execute(
            "INSERT INTO live_events (user_id,event_type,payload)
                    SELECT person,$3,jsonb_build_object('messageId',$4::integer)
                    FROM unnest(ARRAY[$1::integer,$2::integer]) AS person",
            &[&sender, &recipient, &event, &id],
        )
        .await?;
        tx.commit().await?;
        Ok(changed_at)
    }
}
