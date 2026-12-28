//! Optional profile connections. These do not modify game diplomacy.
use crate::{notify, Database, DbResult, NotificationInput};
use serde_json::{json, Value};

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Database {
    /// The viewer's own list includes requests. Other profiles expose only the
    /// viewer's relationship and entries that both players made public.
    pub async fn player_relationships(
        &self,
        viewer: i32,
        profile: i32,
        universe: i64,
    ) -> DbResult<Option<Value>> {
        let client = self.pool.get().await.map_err(text)?;
        let result = client.query_opt(
            "SELECT jsonb_build_object(
               'canContact', owner.id <> $1 AND player_contact_allowed($1, owner.id)
                 AND NOT EXISTS (SELECT FROM player_relationships r
                   WHERE ((r.user_id=$1 AND r.other_id=$2) OR (r.user_id=$2 AND r.other_id=$1))
                     AND (r.cancelled_at IS NULL OR (r.user_id=$1 AND r.cancelled_at>now()-interval '1 day'))),
               'entries', COALESCE((
                 SELECT jsonb_agg(jsonb_build_object(
                   'id', peer.id, 'username', peer.username, 'state', r.state,
                   'public', r.user_public AND r.other_public
                 ) || CASE WHEN $1 IN (r.user_id,r.other_id) THEN jsonb_build_object(
                   'revision', r.id, 'incoming', r.other_id=$1,
                   'sharing', CASE WHEN r.user_id=$1 THEN r.user_public ELSE r.other_public END
                 ) ELSE '{}'::jsonb END ORDER BY r.created_at DESC, r.id DESC)
                 FROM player_relationships r
                 JOIN users peer ON peer.id=CASE WHEN r.user_id=$2 THEN r.other_id ELSE r.user_id END
                 WHERE $2 IN (r.user_id,r.other_id) AND r.cancelled_at IS NULL
                   AND peer.universe_id=$3 AND peer.privacy_erased_at IS NULL
                   AND NOT peer.privacy_restriction_active AND NOT peer.privacy_erasure_pending
                   AND peer.deleted_at IS NULL AND peer.account_status='active'
                   AND NOT peer.is_banned AND NOT peer.is_bot
                   AND ($1 IN (r.user_id,r.other_id)
                     OR (r.state<>'request' AND r.user_public AND r.other_public))
                   AND NOT EXISTS (SELECT FROM player_blocks b WHERE
                     (b.user_id=$1 AND b.blocked_user_id IN (peer.id,owner.id)) OR
                     (b.blocked_user_id=$1 AND b.user_id IN (peer.id,owner.id)))
               ), '[]'::jsonb))
             FROM users owner JOIN users viewer ON viewer.id=$1
             WHERE owner.id=$2 AND owner.universe_id=$3 AND viewer.universe_id=$3
               AND owner.privacy_erased_at IS NULL AND NOT owner.privacy_erasure_pending
               AND NOT owner.privacy_restriction_active AND owner.deleted_at IS NULL
               AND owner.account_status='active' AND NOT owner.is_banned AND NOT owner.is_bot
               AND NOT viewer.privacy_restriction_active AND NOT viewer.privacy_erasure_pending
               AND viewer.privacy_erased_at IS NULL AND NOT viewer.is_banned AND NOT viewer.is_bot",
            &[&viewer,&profile,&universe],
        ).await.map_err(text)?;
        Ok(result.map(|row| row.get(0)))
    }

    pub async fn change_player_relationship(
        &self,
        viewer: i32,
        peer: i32,
        universe: i64,
        action: &str,
        revision: Option<i32>,
    ) -> DbResult<bool> {
        if viewer == peer {
            return Ok(false);
        }
        let mut client = self.pool.get().await.map_err(text)?;
        let tx = client.transaction().await.map_err(text)?;
        // Both directions use the same lock order. Blocks lock their owner.
        if tx
            .query(
                "SELECT id FROM users WHERE id IN ($1,$2) AND universe_id=$3
              AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
              AND NOT privacy_restriction_active AND deleted_at IS NULL
              AND account_status='active' AND NOT is_banned AND NOT is_bot
             ORDER BY id FOR NO KEY UPDATE",
                &[&viewer, &peer, &universe],
            )
            .await
            .map_err(text)?
            .len()
            != 2
        {
            return Ok(false);
        }
        if matches!(action, "request" | "war") && revision.is_none() {
            // A declined or cancelled request cannot immediately be resent.
            // Either player can still initiate a new contact in the other direction.
            tx.execute(
                "DELETE FROM player_relationships WHERE cancelled_at IS NOT NULL AND
                  ((user_id=$1 AND cancelled_at<=now()-interval '1 day') OR
                   (user_id=$2 AND other_id=$1))",
                &[&viewer, &peer],
            )
            .await
            .map_err(text)?;
            let inserted = tx.execute(
                "INSERT INTO player_relationships (user_id, other_id, state)
                 SELECT $1::integer,$2::integer,$3::text
                 WHERE player_contact_allowed($1,$2)
                   AND (SELECT count(*) FROM player_relationships WHERE user_id=$1
                         AND created_at>now()-interval '1 day') < 20
                   AND (SELECT count(*) FROM player_relationships WHERE user_id=$1 AND cancelled_at IS NULL) < 100
                   AND (SELECT count(*) FROM player_relationships WHERE other_id=$2 AND cancelled_at IS NULL) < 100
                 ON CONFLICT DO NOTHING",
                &[&viewer,&peer,&action],
            ).await.map_err(text)?;
            if inserted != 1 {
                return Ok(false);
            }
            let event = if action == "war" {
                "player_war"
            } else {
                "player_friend_request"
            };
            notify(
                &tx,
                &NotificationInput {
                    metadata: Some(json!({"event":event})),
                    ..NotificationInput::of(peer, "private_message")
                },
            )
            .await
            .map_err(text)?;
        } else {
            let Some(revision) = revision else {
                return Ok(false);
            };
            let updated = tx.execute(
                "UPDATE player_relationships SET
                   state=CASE WHEN $4='accept' THEN 'friends' ELSE state END,
                   user_public=CASE WHEN $4='cancel' THEN FALSE WHEN user_id=$1 THEN $4='share' ELSE user_public END,
                   other_public=CASE WHEN $4='cancel' THEN FALSE WHEN other_id=$1 THEN $4='share' ELSE other_public END,
                   cancelled_at=CASE WHEN $4='cancel' THEN now() END
                 WHERE id=$3 AND cancelled_at IS NULL
                   AND ((user_id=$1 AND other_id=$2) OR (user_id=$2 AND other_id=$1))
                   AND ($4='cancel' OR ($4='accept' AND state='request' AND other_id=$1
                        AND player_contact_allowed(user_id,other_id) AND player_contact_allowed(other_id,user_id))
                     OR ($4 IN ('share','hide') AND state<>'request'))",
                &[&viewer,&peer,&revision,&action],
            ).await.map_err(text)?;
            if updated != 1 {
                return Ok(false);
            }
        }
        tx.commit().await.map_err(text)?;
        Ok(true)
    }
}
