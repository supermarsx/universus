//! Linked players in regular and seasonal universes stay on the owner's shard but start with independent
//! stock, research, currency and credentials. Only the owner can select one.
use crate::{
    AccountCreateError, AccountCreateInput, AccountRow, Database, DbResult, RegistrationDetails,
    RegistrationUniverseError,
};
use serde_json::{json, Value};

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
                         AND universe_next_open_at(u.play_hours,statement_timestamp()) IS NULL
                         AND eligible_season_character(c) AND NOT COALESCE(c.is_locked,false)
                         AND c.deleted_at IS NULL AS can_enter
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

    /// One snapshot of the public universe directory and this owner's
    /// characters. Never accept a current player from a different identity.
    /// The home row is for returning to a browser session, not a way to
    /// mint a primary session from the linked player's credentials.
    pub async fn lobby_worlds(&self, owner: i32, current: i32) -> DbResult<Value> {
        let mut client = self.pool.get().await.map_err(|e| e.to_string())?;
        let tx = client
            .build_transaction()
            .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await
            .map_err(|e| e.to_string())?;
        let principal = tx
            .query_opt(
                "SELECT p.universe_id, eligible_season_owner(p) AND NOT COALESCE(p.is_locked,false)
                    AND p.deleted_at IS NULL AS eligible
             FROM users p JOIN users active ON active.id=$2
             WHERE p.id=$1 AND p.universe_id>0 AND p.season_owner_id IS NULL AND p.privacy_erased_at IS NULL
               AND (active.id=p.id OR (active.season_owner_id=p.id AND eligible_season_owner(p)
                 AND eligible_season_character(active) AND NOT COALESCE(active.is_locked,false)
                 AND active.deleted_at IS NULL))",
                &[&owner, &current],
            )
            .await
            .map_err(|e| e.to_string())?
            .ok_or("Unknown lobby identity")?;
        let home: i64 = principal.get("universe_id");
        let eligible: bool = principal.get("eligible");
        let members = tx
            .query(
                "SELECT u.id, u.season_id, season_access(u.id,c.id) AS access,
                    c.id IS NULL AS vacant,
                    c.id IS NOT NULL AND c.privacy_erased_at IS NULL AS joined,
                    c.id = $2 AS selected, c.username, c.registration_review,
                    COALESCE((SELECT total_score FROM player_scores WHERE user_id=c.id),0)::bigint AS points,
                    (SELECT COUNT(*) FROM planets WHERE user_id=c.id AND universe_id=u.id) AS planets,
                    (SELECT COUNT(*) FROM moons WHERE user_id=c.id AND destroyed_at IS NULL) AS moons,
                    (c.id=$1 OR (eligible_season_character(c) AND NOT COALESCE(c.is_locked,false)
                         AND c.deleted_at IS NULL)) AS allowed
             FROM universes u LEFT JOIN users c ON c.universe_id=u.id AND
                  (c.id=$1 OR (c.season_owner_id=$1 AND c.universe_id<>$3))
             WHERE u.id>0 ORDER BY u.id",
                &[&owner, &current, &home],
            )
            .await
            .map_err(|e| e.to_string())?;
        let public = super::universe_rows(&*tx, None).await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        if members.len() != public.len() {
            return Err("Inconsistent universe directory".into());
        }
        let mut worlds = Vec::with_capacity(members.len());
        for (u, m) in public.into_iter().zip(members) {
            if m.get::<_, i64>("id") != u.id {
                return Err("Inconsistent universe identity".into());
            }
            let season = m.get::<_, Option<i32>>("season_id");
            let access = m.get::<_, String>("access");
            let joined = m.get::<_, bool>("joined");
            let selected = m.get::<_, Option<bool>>("selected").unwrap_or(false);
            let available = eligible
                && u.state == game_universe::UniverseState::Online
                && u.merged_into.is_none();
            let can_join = available
                && u.id != home
                && m.get::<_, bool>("vacant")
                && u.accepts_registrations()
                && access != "ended"
                && (access != "pending" || u.launch_pending);
            let can_enter = available
                && joined
                && !selected
                && !u.launch_pending
                && u.next_open_at.is_none()
                && access != "pending"
                && m.get::<_, Option<bool>>("allowed") == Some(true);
            worlds.push(json!({
                "universeId":u.id, "name":u.name, "description":u.description, "speed":u.speed,
                "createdAt":u.created_at,
                "progress":(joined && (can_enter || selected)).then(||json!({
                    "points":m.get::<_,i64>("points"), "planets":m.get::<_,i64>("planets"),
                    "moons":m.get::<_,i64>("moons")
                })),
                "season":u.season, "seasonId":season.unwrap_or(0), "state":u.state.as_str(),
                "invitationOnly":u.invitation_only, "approvalRequired":u.approval_required,
                "preregistration":u.launch_pending, "launchAt":u.launch_at, "launchPending":u.launch_pending,
                "registrationOpen":u.accepts_registrations(), "preregistrationOpen":u.preregistration_open,
                "signupAnnouncement":u.signup_announcement, "playerCount":u.player_count,
                "nextOpenAt":u.next_open_at, "playHours":u.play_hours, "rules":u.public_rules,
                "fleetFactor":f64::from(u.fleet_speed_multiplier_milli)/1000.0,
                "fleetSpeedMultiplierMilli":u.fleet_speed_multiplier_milli, "paidBoosts":u.paid_boosts,
                "joined":joined, "username":joined.then(||m.get::<_,String>("username")),
                "review":if joined {m.get::<_,Option<String>>("registration_review")} else {None},
                "access":access, "canJoin":can_join, "canEnter":can_enter, "current":selected, "home":u.id==home
            }));
        }
        Ok(json!({"worlds":worlds,"eligible":eligible,"isSeasonPlayer":current!=owner}))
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
        if world <= 0
            || season_id < 0
            || details.provider.is_some()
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
                 AND NOT COALESCE(p.is_locked,false) AND p.deleted_at IS NULL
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
             FROM universes u
             WHERE u.id=$1 AND u.state='online' AND u.merged_into IS NULL
               AND CASE WHEN u.launch_at>now() THEN u.preregistration_open ELSE u.registration_open END
               AND (($2::INTEGER=0 AND u.season_id IS NULL) OR ($2>0 AND u.season_id=$2 AND EXISTS (
                 SELECT 1 FROM ladders l WHERE l.id=u.season_id AND l.universe_id=u.id
                   AND l.cancelled_at IS NULL AND l.closed_at IS NULL AND l.end_time > now() AT TIME ZONE 'UTC'
                   AND (u.launch_at>now() OR l.start_time <= now() AT TIME ZONE 'UTC')
                 FOR SHARE OF l)))
             FOR SHARE OF u", &[&world,&season_id],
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
             WHERE p.id=$1 AND u.id=$2 AND p.universe_id<>u.id AND eligible_season_owner(p)
               AND eligible_season_character(c) AND u.state='online' AND u.merged_into IS NULL
               AND NOT COALESCE(p.is_locked,false) AND p.deleted_at IS NULL
               AND NOT COALESCE(c.is_locked,false) AND c.deleted_at IS NULL
               AND universe_next_open_at(u.play_hours,statement_timestamp()) IS NULL
               AND (u.season_id IS NULL OR EXISTS (SELECT FROM ladders l
                     WHERE l.id=u.season_id AND l.universe_id=u.id))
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
