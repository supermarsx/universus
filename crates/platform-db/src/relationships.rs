//! Optional profile connections. These do not modify game diplomacy.
use crate::{notify, Database, DbResult, NotificationInput};
use serde_json::{json, Value};

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Database {
    /// Count one visit per UTC day. Lock in account order, then check blocks
    /// in a fresh statement, after any concurrent changes have committed.
    pub async fn record_profile_visit(
        &self,
        viewer: i32,
        profile: i32,
        universe: i64,
    ) -> DbResult<()> {
        if viewer == profile {
            return Ok(());
        }
        let mut client = self.pool.get().await.map_err(text)?;
        let tx = client.transaction().await.map_err(text)?;
        let eligible = tx
            .query(
                "SELECT id FROM users WHERE id IN ($1,$2) AND universe_id=$3
               AND (id<>$2 OR profile_view_visibility<>'off')
               AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
               AND NOT privacy_restriction_active AND deleted_at IS NULL
               AND account_status='active' AND NOT is_banned AND NOT is_bot
               AND NOT COALESCE(is_locked,FALSE)
               AND COALESCE(registration_review,'approved')='approved'
             ORDER BY id FOR NO KEY UPDATE",
                &[&viewer, &profile, &universe],
            )
            .await
            .map_err(text)?;
        if eligible.len() != 2 {
            return Ok(());
        }
        tx.execute(
            "WITH counted AS (
                INSERT INTO profile_daily_visits(viewer_id,profile_id)
                SELECT $1::integer,$2::integer
                WHERE NOT EXISTS (SELECT FROM player_blocks
                    WHERE (user_id=$1 AND blocked_user_id=$2)
                       OR (user_id=$2 AND blocked_user_id=$1))
                ON CONFLICT DO NOTHING RETURNING profile_id
             )
             UPDATE users SET profile_views=profile_views+1
             FROM counted WHERE users.id=counted.profile_id",
            &[&viewer, &profile],
        )
        .await
        .map_err(text)?;
        tx.commit().await.map_err(text)
    }

    /// A busy shard drains yesterday's keys in bounded batches. No attempt to
    /// reconstruct viewer identities is needed to serve the aggregate.
    pub async fn purge_profile_visits(&self) -> DbResult<u64> {
        self.pool
            .get()
            .await
            .map_err(text)?
            .execute(
                "DELETE FROM profile_daily_visits WHERE ctid IN (
                SELECT ctid FROM profile_daily_visits
                WHERE visited_on < (statement_timestamp() AT TIME ZONE 'UTC')::date
                ORDER BY visited_on,profile_id,viewer_id LIMIT 10000
             )",
                &[],
            )
            .await
            .map_err(text)
    }

    pub async fn set_profile_visibility(
        &self,
        viewer: i32,
        universe: i64,
        views: &str,
        relationships: bool,
    ) -> DbResult<bool> {
        if !matches!(views, "off" | "private" | "public") {
            return Ok(false);
        }
        let client = self.pool.get().await.map_err(text)?;
        let changed = client
            .execute(
                "UPDATE users SET profile_view_visibility=$3, show_relationships=$4
             WHERE id=$1 AND universe_id=$2 AND privacy_erased_at IS NULL
               AND NOT privacy_erasure_pending AND NOT privacy_restriction_active
               AND deleted_at IS NULL AND account_status='active' AND NOT is_banned AND NOT is_bot
               AND NOT COALESCE(is_locked,FALSE)
               AND COALESCE(registration_review,'approved')='approved'",
                &[&viewer, &universe, &views, &relationships],
            )
            .await
            .map_err(text)?;
        Ok(changed == 1)
    }

    pub async fn profile_visibility(
        &self,
        viewer: i32,
        profile: i32,
        universe: i64,
    ) -> DbResult<Value> {
        use crate::cached::Cached;
        let client = self.pool.get().await.map_err(text)?;
        let row = client.query_opt(
            "SELECT owner.profile_views, owner.profile_view_visibility, owner.show_relationships
             FROM users owner JOIN users viewer ON viewer.id=$1
             WHERE owner.id=$2 AND owner.universe_id=$3 AND viewer.universe_id=$3
               AND owner.privacy_erased_at IS NULL AND NOT owner.privacy_erasure_pending
               AND NOT owner.privacy_restriction_active AND owner.deleted_at IS NULL
               AND owner.account_status='active' AND NOT owner.is_banned AND NOT owner.is_bot
               AND NOT COALESCE(owner.is_locked,FALSE)
               AND COALESCE(owner.registration_review,'approved')='approved'
               AND viewer.privacy_erased_at IS NULL AND NOT viewer.privacy_erasure_pending
               AND NOT viewer.privacy_restriction_active AND viewer.deleted_at IS NULL
               AND viewer.account_status='active' AND NOT viewer.is_banned AND NOT viewer.is_bot
               AND NOT COALESCE(viewer.is_locked,FALSE)
               AND COALESCE(viewer.registration_review,'approved')='approved'
               AND NOT EXISTS (SELECT FROM player_blocks
                   WHERE (user_id=$1 AND blocked_user_id=$2)
                      OR (user_id=$2 AND blocked_user_id=$1))",
            &[&viewer,&profile,&universe],
        ).await.map_err(text)?;
        let mut info = json!({});
        if let Some(row) = row {
            let mode: &str = row.get("profile_view_visibility");
            if viewer == profile {
                info["viewVisibility"] = json!(mode);
                info["showRelationships"] = json!(row.get::<_, bool>("show_relationships"));
            }
            if mode == "public" || (viewer == profile && mode != "off") {
                info["profileViews"] = json!(row.get::<_, i64>("profile_views"));
            }
        }
        Ok(info)
    }

    /// The viewer's own list includes requests. Other profiles expose only the
    /// viewer's relationship and entries that both players made public.
    pub async fn player_relationships(
        &self,
        viewer: i32,
        profile: i32,
        universe: i64,
    ) -> DbResult<Option<Value>> {
        use crate::cached::Cached;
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
                   'public', owner.show_relationships AND peer.show_relationships
                     AND r.user_public AND r.other_public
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
                     OR (r.state<>'request' AND r.user_public AND r.other_public
                       AND owner.show_relationships AND peer.show_relationships))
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
