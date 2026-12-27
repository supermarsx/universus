//! Linked season players stay on the owner's shard but start with independent
//! stock, research, currency and credentials. Only the owner can select one.
use crate::{
    AccountCreateError, AccountCreateInput, AccountRow, Database, DbResult, RegistrationDetails,
    RegistrationUniverseError,
};
use serde_json::Value;

fn database_error(error: impl std::fmt::Display) -> AccountCreateError {
    AccountCreateError::Database(error.to_string())
}

const REFUSED: AccountCreateError =
    AccountCreateError::RegistrationRefused(RegistrationUniverseError::Unknown);

impl Database {
    pub async fn season_worlds(&self, owner: i32) -> DbResult<Value> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row = client.query_one(
            "WITH principal AS (
                 SELECT id, universe_id, season_owner_id IS NOT NULL AS linked,
                        eligible_season_owner(p) AS eligible FROM users p WHERE p.id=$1
             ), worlds AS (
                 SELECT u.id, u.name, u.speed, u.invitation_only, u.approval_required,
                        season_details(u.id) AS season, season_access(u.id, c.id) AS access,
                        coalesce(u.launch_at > now(), false) AS prereg,
                        c.id IS NOT NULL AS joined, c.username, c.registration_review AS review,
                        (p.eligible AND u.state='online' AND u.merged_into IS NULL
                         AND c.id IS NULL AND season_access(u.id, 0) <> 'ended'
                         AND CASE WHEN u.launch_at > now() THEN u.preregistration_open
                                  ELSE u.registration_open AND l.start_time <= now() AT TIME ZONE 'UTC' END
                        ) AS can_join,
                        p.eligible AND c.id IS NOT NULL AND u.state='online' AND u.merged_into IS NULL
                         AND coalesce(u.launch_at <= now(), true) AND season_access(u.id,c.id)<>'pending'
                         AND eligible_season_character(c) AS can_enter
                 FROM principal p CROSS JOIN universes u JOIN ladders l
                    ON l.id=u.season_id AND l.universe_id=u.id
                 LEFT JOIN users c ON c.season_owner_id=p.id AND c.universe_id=u.id
                    AND c.privacy_erased_at IS NULL
                 WHERE u.id<>p.universe_id AND NOT p.linked
             )
             SELECT jsonb_build_object('eligible', p.eligible, 'isSeasonPlayer',p.linked,
                 'worlds', coalesce((SELECT jsonb_agg(jsonb_build_object(
                    'universeId',id,'name',name,'speed',speed,'season',season,
                    'invitationOnly',invitation_only,'approvalRequired',approval_required,
                    'preregistration',prereg,'joined',joined,'username',username,
                    'review',review,'access',access,'canJoin',can_join,'canEnter',can_enter
                 ) ORDER BY joined DESC,id) FROM worlds WHERE joined OR can_join), '[]'::jsonb))
             FROM principal p", &[&owner]).await.map_err(|e| e.to_string())?;
        Ok(row.get(0))
    }

    pub async fn join_season_world(
        &self,
        owner: i32,
        world: i64,
        season_id: i32,
        name: &str,
        details: &RegistrationDetails,
    ) -> Result<(), AccountCreateError> {
        let name = name.trim();
        if details.provider.is_some()
            || details.accepted_terms.is_none()
            || !(3..=32).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(REFUSED);
        }
        let mut client = self.pool.get().await.map_err(database_error)?;
        let tx = client.transaction().await.map_err(database_error)?;
        // Lock the owner before checking duplicates. Concurrent joins using
        // different aliases cannot spend a second invitation or issue stock twice.
        tx.query_opt(
            "SELECT p.id FROM users p WHERE p.id=$1 AND eligible_season_owner(p)
                 AND p.universe_id<>$2 FOR UPDATE",
            &[&owner, &world],
        )
        .await
        .map_err(database_error)?
        .ok_or(REFUSED)?;
        if tx
            .query_opt(
                "SELECT id FROM users WHERE season_owner_id=$1 AND universe_id=$2",
                &[&owner, &world],
            )
            .await
            .map_err(database_error)?
            .is_some()
        {
            return Err(AccountCreateError::Duplicate);
        }
        let email: String = tx.query_opt(
            "SELECT gen_random_uuid()::text || '@season.invalid'
             FROM universes u JOIN ladders l ON l.id=u.season_id AND l.universe_id=u.id
             WHERE u.id=$1 AND l.id=$2 AND u.state='online' AND u.merged_into IS NULL
               AND l.cancelled_at IS NULL AND l.closed_at IS NULL AND l.end_time > now() AT TIME ZONE 'UTC'
               AND CASE WHEN u.launch_at>now() THEN u.preregistration_open
                        ELSE l.start_time <= now() AT TIME ZONE 'UTC' AND u.registration_open END
             FOR SHARE OF u,l", &[&world,&season_id],
        ).await.map_err(database_error)?.ok_or(REFUSED)?.get(0);
        let account = Self::register_account_in(
            &tx,
            AccountCreateInput {
                username: name.to_owned(),
                email,
                password_hash: "!season!".into(),
            },
            Some(world),
            details,
        )
        .await?;
        let child = account.id.parse::<i32>().map_err(database_error)?;
        tx.execute(
            "UPDATE users SET season_owner_id=$1,email_verified=true,email_verified_at=now()
             WHERE id=$2",
            &[&owner, &child],
        )
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)
    }

    pub async fn season_character(&self, owner: i32, world: i64) -> DbResult<Option<AccountRow>> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row = client
            .query_opt(
                "SELECT c.id::text, c.username, c.email, c.password_hash
             FROM users p JOIN users c ON c.season_owner_id=p.id
             JOIN universes u ON u.id=c.universe_id
             JOIN ladders l ON l.id=u.season_id AND l.universe_id=u.id
             WHERE p.id=$1 AND u.id=$2 AND p.universe_id<>u.id AND eligible_season_owner(p)
               AND eligible_season_character(c) AND u.state='online' AND u.merged_into IS NULL
               AND coalesce(u.launch_at<=now(),true) AND season_access(u.id,c.id)<>'pending'",
                &[&owner, &world],
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.map(|row| AccountRow {
            id: row.get(0),
            username: row.get(1),
            email: row.get(2),
            password_hash: row.get(3),
            role: "player".into(),
            universe_id: Some(world),
            is_banned: false,
        }))
    }
}
