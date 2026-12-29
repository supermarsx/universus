//! Registration policy and bounded invitation use. The caller holds the
//! universe lock for each write. No invitation digest enters either history.
use super::{UniverseChange, UniverseRow, UniverseWriteError};
use crate::{Database, DbResult};
use serde_json::{json, Value};
use tokio_postgres::Transaction;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UniverseInvitation {
    pub id: i64,
    pub expires_at: i64,
    pub max_uses: i32,
    pub uses: i32,
    pub revoked: bool,
}

impl Database {
    pub async fn registration_queue(&self, id: i64) -> DbResult<Value> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        client.query_one("SELECT jsonb_build_object(
            'announcement',signup_announcement,'approvalRequired',approval_required,
            'registrationOpen',registration_open,'preregistrationOpen',preregistration_open,
            'launchAt',extract(epoch FROM launch_at)::BIGINT,'requests',
            COALESCE((SELECT jsonb_agg(item) FROM (
                SELECT id, username, extract(epoch FROM created_at)::BIGINT AS \"createdAt\", registration_review AS status
                FROM users WHERE universe_id=$1 AND registration_review IS NOT NULL
                  AND privacy_erased_at IS NULL AND NOT is_bot
                ORDER BY (registration_review='pending') DESC, id LIMIT 250
            ) AS item),'[]'::jsonb)) FROM universes WHERE id=$1", &[&id])
            .await.map(|row| row.get(0)).map_err(|e| e.to_string())
    }

    pub async fn universe_invitations(
        &self,
        universe_id: i64,
    ) -> DbResult<Vec<UniverseInvitation>> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let rows = client
            .query(
                "SELECT id, EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at,
                        max_uses, uses, revoked
                 FROM universe_invitations WHERE universe_id = $1 ORDER BY id DESC",
                &[&universe_id],
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(rows
            .iter()
            .map(|row| UniverseInvitation {
                id: row.get("id"),
                expires_at: row.get("expires_at"),
                max_uses: row.get("max_uses"),
                uses: row.get("uses"),
                revoked: row.get("revoked"),
            })
            .collect())
    }

    /// The database clock also decides whether play and signup are open.
    pub async fn pending_universe_launch(
        &self,
        universe_id: i64,
        user: &str,
    ) -> DbResult<(Option<i64>, Option<String>, Option<i64>)> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        client
            .query_one(
                "SELECT CASE WHEN launch_at > statement_timestamp()
                        THEN EXTRACT(EPOCH FROM launch_at)::BIGINT END, registration_review,
                        universe_next_open_at(universes.play_hours,statement_timestamp())
                 FROM universes JOIN users ON users.universe_id=universes.id
                 WHERE universes.id=$1 AND users.id=$2::TEXT::INTEGER",
                &[&universe_id, &user],
            )
            .await
            .map(|row| (row.get(0), row.get(1), row.get(2)))
            .map_err(|e| e.to_string())
    }
}

pub(super) async fn apply_access(
    transaction: &Transaction<'_>,
    current: &UniverseRow,
    change: &UniverseChange,
) -> Result<(&'static str, Value, Value), UniverseWriteError> {
    let id = current.id;
    match change {
        UniverseChange::SignupPolicy {
            announcement,
            approval_required,
            registration_open,
            preregistration_open,
        } => {
            if announcement.chars().count() > 1000
                || (*preregistration_open && current.launch_at.is_none())
            {
                return Err(UniverseWriteError::Invalid(
                    "Invalid signup policy or missing launch date".into(),
                ));
            }
            transaction
                .execute(
                    "UPDATE universes SET signup_announcement=$2, approval_required=$3,
                registration_open=$4, preregistration_open=$5, updated_at=now() WHERE id=$1",
                    &[
                        &current.id,
                        announcement,
                        approval_required,
                        registration_open,
                        preregistration_open,
                    ],
                )
                .await?;
            Ok((
                "registration",
                json!({"announcement": current.signup_announcement, "approvalRequired":current.approval_required,
                "registrationOpen":current.registration_open, "preregistrationOpen":current.preregistration_open}),
                json!({"announcement":announcement,"approvalRequired":approval_required,"registrationOpen":registration_open,
                    "preregistrationOpen":preregistration_open}),
            ))
        }
        UniverseChange::RegistrationReview { user_id, approve } => {
            let status = if *approve { "approved" } else { "rejected" };
            if transaction
                .execute(
                    "UPDATE users SET registration_review=$3 WHERE id=$1 AND universe_id=$2
                AND registration_review='pending' AND NOT is_bot AND privacy_erased_at IS NULL",
                    &[user_id, &current.id, &status],
                )
                .await?
                != 1
            {
                return Err(UniverseWriteError::Conflict(
                    "No pending registration in this universe".into(),
                ));
            }
            Ok((
                "registration",
                json!({"userId":user_id,"status":"pending"}),
                json!({"userId":user_id,"status":status}),
            ))
        }
        UniverseChange::Access {
            launch_at,
            preregistration_open,
            invitation_only,
            show_selector_when_single,
        } => {
            if launch_at.is_some_and(|t| !(1..=253402300799).contains(&t))
                || (*preregistration_open && launch_at.is_none())
            {
                return Err(UniverseWriteError::Invalid("Invalid launch time".into()));
            }
            transaction
                .execute(
                    "UPDATE universes SET launch_at = to_timestamp($2::BIGINT::DOUBLE PRECISION),
                        preregistration_open = $3, invitation_only = $4,
                        show_selector_when_single = $5, updated_at = now()
                     WHERE id = $1",
                    &[
                        &id,
                        launch_at,
                        preregistration_open,
                        invitation_only,
                        show_selector_when_single,
                    ],
                )
                .await?;
            // Move each reserved home world's first production tick along
            // with a postponed, expedited or cancelled launch.
            if current.launch_pending && current.launch_at != *launch_at {
                transaction
                    .execute(
                        "UPDATE planets SET last_resource_update = GREATEST(clock_timestamp(),
                                to_timestamp($3::BIGINT::DOUBLE PRECISION))
                         WHERE universe_id = $1
                           AND last_resource_update = to_timestamp($2::BIGINT::DOUBLE PRECISION)",
                        &[&id, &current.launch_at, launch_at],
                    )
                    .await?;
            }
            Ok((
                "access",
                json!({
                    "launchAt": current.launch_at,
                    "preregistrationOpen": current.preregistration_open,
                    "invitationOnly": current.invitation_only,
                    "showSelectorWhenSingle": current.show_selector_when_single
                }),
                json!({
                    "launchAt": launch_at,
                    "preregistrationOpen": preregistration_open,
                    "invitationOnly": invitation_only,
                    "showSelectorWhenSingle": show_selector_when_single
                }),
            ))
        }
        UniverseChange::IssueInvitation {
            expires_at,
            max_uses,
            token_hash,
        } => {
            if !(1..=10000).contains(max_uses)
                || !(1..=253402300799).contains(expires_at)
                || token_hash.len() != 32
            {
                return Err(UniverseWriteError::Invalid("Invalid invitation".into()));
            }
            let invitation: i64 = transaction
                .query_opt(
                    "INSERT INTO universe_invitations(universe_id,expires_at,max_uses,token_hash)
                 SELECT $1,to_timestamp($2::BIGINT::DOUBLE PRECISION),$3,$4
                 WHERE to_timestamp($2::BIGINT::DOUBLE PRECISION)>clock_timestamp()
                 ON CONFLICT DO NOTHING RETURNING id",
                    &[&id, expires_at, max_uses, token_hash],
                )
                .await?
                .ok_or_else(|| {
                    UniverseWriteError::Invalid(
                        "Invitation must be new and expire in the future".into(),
                    )
                })?
                .get(0);
            Ok((
                "invitation_issued",
                Value::Null,
                json!({"id":invitation,"expiresAt":expires_at,"maxUses":max_uses}),
            ))
        }
        UniverseChange::RevokeInvitation { id: invitation } => {
            let changed = transaction
                .execute(
                    "UPDATE universe_invitations SET revoked = TRUE
                     WHERE universe_id = $1 AND id = $2 AND NOT revoked",
                    &[&id, invitation],
                )
                .await?;
            if changed != 1 {
                return Err(UniverseWriteError::NotFound);
            }
            Ok((
                "invitation_revoked",
                json!({"id":invitation,"revoked":false}),
                json!({"id":invitation,"revoked":true}),
            ))
        }
        _ => unreachable!(),
    }
}

impl Database {
    pub async fn season_access(&self, world: i64, user: i32) -> DbResult<String> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row = client
            .query_one("SELECT season_access($1,$2)", &[&world, &user])
            .await
            .map_err(|e| e.to_string())?;
        row.try_get(0).map_err(|e| e.to_string())
    }

    pub async fn player_season(&self, user: i32) -> DbResult<Value> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let row=client.query_one(
          "SELECT CASE WHEN u.season_id IS NULL THEN 'null'::jsonb ELSE season_details(u.id) ||
            jsonb_build_object('access',season_access(u.id,p.id),'balance',p.dark_matter,
                'paidBoosts',paid_boosts_policy(u.id),'speed',u.speed) END
           FROM users p JOIN universes u ON u.id=p.universe_id WHERE p.id=$1", &[&user]).await.map_err(|e|e.to_string())?;
        Ok(row.get(0))
    }

    pub async fn buy_season_pass(
        &self,
        user: i32,
        ladder: i32,
        price: i32,
    ) -> Result<i32, crate::PremiumShopError> {
        use crate::PremiumShopError as Error;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| Error::Database(e.to_string()))?;
        let tx = client.transaction().await?;
        let row=tx.query_opt("SELECT p.dark_matter,p.email_verified,season_access(u.id,p.id) AS access
          FROM users p JOIN universes u ON u.id=p.universe_id JOIN ladders l ON l.id=u.season_id
          WHERE p.id=$1 AND u.season_id=$2 AND u.season_price=$3 AND u.state='online' AND u.merged_into IS NULL
          AND NOT p.is_banned AND NOT p.is_bot AND p.privacy_erased_at IS NULL
          FOR NO KEY UPDATE OF p FOR SHARE OF u,l",&[&user,&ladder,&price]).await?.ok_or(Error::Conflict("season_unavailable"))?;
        if !row.get::<_, bool>("email_verified") {
            return Err(Error::EmailUnverified);
        }
        match row.get::<_, &str>("access") {
            "open" => return Ok(row.get("dark_matter")),
            "pass" if price > 0 => {}
            _ => return Err(Error::Conflict("season_unavailable")),
        }
        let inserted=tx.execute("INSERT INTO season_passes(ladder_id,user_id,price) VALUES($1,$2,$3) ON CONFLICT DO NOTHING",&[&ladder,&user,&price]).await?;
        if inserted == 0 {
            return Ok(row.get("dark_matter"));
        }
        let balance =
            crate::spend_dark_matter(&tx, user, price, "season_pass", &format!("{ladder}:{user}"))
                .await?;
        tx.commit().await?;
        Ok(balance)
    }
}
