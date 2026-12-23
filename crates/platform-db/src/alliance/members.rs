//! Founding, joining, ranks, leaving and the end of an alliance.

use std::collections::BTreeSet;

use game_alliance::{
    check_logo, check_name, check_tag, check_text, may_change_rank, AllianceRank, AllianceRight,
    APPLICATION_MAX_CHARS, CIRCULAR_SUBJECT_MAX_CHARS, CIRCULAR_TEXT_MAX_CHARS,
    DESCRIPTION_MAX_CHARS, LOGO_PRESETS,
};
use tokio_postgres::error::SqlState;

use super::{
    alliance_chat_membership, alliance_setting, diplomacy, lock_actor, lock_alliance, member_ids,
    members_with_right, rank_of, rights_of_rank, tell, tell_with, treasury, AllianceError,
    AllianceResult, Notice,
};
use crate::cached::Transaction;
use crate::gameplay::lock_planet;
use crate::{player_has_blocked, BlockArea, Database};

/// Applications one player can have open at a time.
const MAX_OPEN_APPLICATIONS: i64 = 5;
/// Invitations one alliance can have open at a time.
const MAX_OPEN_INVITATIONS: i64 = 100;
const CIRCULAR_PAUSE_SECONDS: i64 = 60;
const COMMAND_ID_MAX_CHARS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceFoundInput {
    pub name: String,
    pub tag: String,
    pub description: String,
    /// Pays the crystal.
    pub planet_id: i32,
}

/// Fields that are `None` keep their value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlliancePageChange {
    pub description: Option<String>,
    /// Replaces an uploaded logo.
    pub logo_preset: Option<String>,
    pub applications_open: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceCircularInput {
    /// Chosen by the caller, so that a repeated request sends nothing twice.
    pub command_id: String,
    pub subject: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllianceCircularResult {
    pub id: i32,
    pub recipients: i32,
    pub already_sent: bool,
}

impl Database {
    /// ALL-001. Returns the number of the new alliance.
    pub async fn found_alliance(
        &self,
        user_id: i32,
        input: &AllianceFoundInput,
    ) -> AllianceResult<i32> {
        let name = check_name(&input.name).map_err(invalid)?;
        let tag = check_tag(&input.tag).map_err(invalid)?;
        let description = check_text(&input.description, DESCRIPTION_MAX_CHARS)
            .map_err(AllianceError::Invalid)?;
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        lock_player(&transaction, user_id).await?;
        if alliance_chat_membership(&*transaction, user_id)
            .await?
            .is_some()
        {
            return Err(AllianceError::Conflict("You are already in an alliance"));
        }
        let cost = alliance_setting(&*transaction, "alliance.creation_cost").await?;
        let planet = lock_planet(&transaction, user_id, input.planet_id, None).await?;
        if planet.crystal < cost {
            return Err(AllianceError::InsufficientResources);
        }
        treasury::change_planet(&transaction, input.planet_id, [0, -cost, 0]).await?;
        let inserted = transaction
            .query_one(
                "INSERT INTO alliances (name, tag, description, founder_id, is_recruiting)
                 VALUES ($1, $2, $3, $4, TRUE) RETURNING id",
                &[&name, &tag, &description, &user_id],
            )
            .await;
        // A second foundation waits here for the first and is then refused.
        let alliance_id = match inserted {
            Ok(row) => row.get::<_, i32>("id"),
            Err(error) if error.code() == Some(&SqlState::UNIQUE_VIOLATION) => {
                let constraint = error.as_db_error().and_then(|error| error.constraint());
                return Err(AllianceError::Conflict(
                    if constraint == Some("alliances_live_tag") {
                        "This alliance tag is taken"
                    } else {
                        "This alliance name is taken"
                    },
                ));
            }
            Err(error) => return Err(error.into()),
        };
        for rank in [
            AllianceRank::Officer,
            AllianceRank::Member,
            AllianceRank::Recruit,
        ] {
            store_rights(&transaction, alliance_id, rank, &rank.default_rights()).await?;
        }
        add_member(&transaction, alliance_id, user_id, AllianceRank::Founder).await?;
        transaction.commit().await?;
        Ok(alliance_id)
    }

    pub async fn change_alliance_page(
        &self,
        user_id: i32,
        change: &AlliancePageChange,
    ) -> AllianceResult<()> {
        let description = change
            .description
            .as_deref()
            .map(|text| check_text(text, DESCRIPTION_MAX_CHARS))
            .transpose()
            .map_err(AllianceError::Invalid)?;
        if let Some(preset) = &change.logo_preset {
            if !LOGO_PRESETS.contains(&preset.as_str()) {
                return Err(invalid("Unknown logo"));
            }
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require_rank(AllianceRank::Leader)?;
        transaction
            .execute(
                "UPDATE alliances
                 SET description = COALESCE($2, description),
                     logo_preset = COALESCE($3, logo_preset),
                     is_recruiting = COALESCE($4, is_recruiting),
                     updated_at = CURRENT_TIMESTAMP
                 WHERE id = $1",
                &[
                    &actor.alliance_id,
                    &description,
                    &change.logo_preset,
                    &change.applications_open,
                ],
            )
            .await?;
        if change.logo_preset.is_some() {
            transaction
                .execute(
                    "DELETE FROM alliance_logos WHERE alliance_id = $1",
                    &[&actor.alliance_id],
                )
                .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    /// Stores a cleaned copy of the picture, never the uploaded bytes.
    pub async fn upload_alliance_logo(&self, user_id: i32, bytes: &[u8]) -> AllianceResult<()> {
        let (format, image) =
            check_logo(bytes).map_err(|error| AllianceError::Invalid(error.to_string()))?;
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require_rank(AllianceRank::Leader)?;
        transaction
            .execute(
                "INSERT INTO alliance_logos (alliance_id, content_type, image, uploaded_by)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (alliance_id) DO UPDATE
                 SET content_type = EXCLUDED.content_type, image = EXCLUDED.image,
                     uploaded_by = EXCLUDED.uploaded_by, uploaded_at = now()",
                &[&actor.alliance_id, &format.content_type(), &image, &user_id],
            )
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    // -- applications -------------------------------------------------------

    pub async fn apply_to_alliance(
        &self,
        user_id: i32,
        alliance_id: i32,
        message: &str,
    ) -> AllianceResult<i32> {
        let message = check_text(message, APPLICATION_MAX_CHARS).map_err(AllianceError::Invalid)?;
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        lock_alliance(&transaction, alliance_id).await?;
        let player = lock_player(&transaction, user_id).await?;
        require_same_universe(&transaction, alliance_id, player.universe_id).await?;
        if player.alliance_id.is_some() {
            return Err(AllianceError::Conflict("You are already in an alliance"));
        }
        let state = transaction
            .query_one(
                "SELECT alliance.is_recruiting,
                        EXISTS (SELECT 1 FROM alliance_applications AS mine
                                WHERE mine.alliance_id = alliance.id AND mine.user_id = $2
                                  AND mine.status = 'pending') AS pending,
                        EXISTS (SELECT 1 FROM alliance_applications AS mine
                                WHERE mine.alliance_id = alliance.id AND mine.user_id = $2
                                  AND mine.status = 'rejected'
                                  AND mine.reviewed_at > CURRENT_TIMESTAMP - INTERVAL '24 hours'
                        ) AS refused_lately,
                        (SELECT COUNT(*) FROM alliance_applications AS mine
                         WHERE mine.user_id = $2 AND mine.status = 'pending') AS open
                 FROM alliances AS alliance WHERE alliance.id = $1",
                &[&alliance_id, &user_id],
            )
            .await?;
        if !state.get::<_, bool>("is_recruiting") {
            return Err(AllianceError::Conflict(
                "This alliance does not take applications",
            ));
        }
        if state.get("pending") {
            return Err(AllianceError::Conflict(
                "You have already applied to this alliance",
            ));
        }
        if state.get("refused_lately") {
            return Err(AllianceError::Conflict(
                "This alliance refused you less than 24 hours ago",
            ));
        }
        if state.get::<_, i64>("open") >= MAX_OPEN_APPLICATIONS {
            return Err(AllianceError::Conflict(
                "You have too many applications open",
            ));
        }
        let id = transaction
            .query_one(
                "INSERT INTO alliance_applications (alliance_id, user_id, message, status)
                 VALUES ($1, $2, $3, 'pending') RETURNING id",
                &[&alliance_id, &user_id, &message],
            )
            .await?
            .get("id");
        let reviewers =
            members_with_right(&transaction, alliance_id, AllianceRight::ManageMembers).await?;
        tell(
            &transaction,
            &reviewers,
            &Notice {
                kind: "alliance_application",
                event: "application_received",
                title: "New application",
                message: &format!("{} wants to join your alliance.", player.username),
                alliance_id,
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(id)
    }

    pub async fn withdraw_alliance_application(
        &self,
        user_id: i32,
        application_id: i32,
    ) -> AllianceResult<()> {
        let client = self.pool.get().await?;
        let changed = client
            .execute(
                "UPDATE alliance_applications SET status = 'withdrawn'
                 WHERE id = $1 AND user_id = $2 AND status = 'pending'",
                &[&application_id, &user_id],
            )
            .await?;
        found(changed, "Application")
    }

    pub async fn answer_alliance_application(
        &self,
        user_id: i32,
        application_id: i32,
        accept: bool,
    ) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::ManageMembers)?;
        let applicant_id = transaction
            .query_opt(
                "UPDATE alliance_applications
                 SET status = CASE WHEN $3 THEN 'accepted' ELSE 'rejected' END,
                     reviewed_by = $4, reviewed_at = CURRENT_TIMESTAMP
                 WHERE id = $1 AND alliance_id = $2 AND status = 'pending'
                 RETURNING user_id",
                &[&application_id, &actor.alliance_id, &accept, &user_id],
            )
            .await?
            .ok_or(AllianceError::NotFound("Application"))?
            .get::<_, i32>("user_id");
        if accept {
            admit(&transaction, actor.alliance_id, applicant_id).await?;
        }
        let (event, message) = if accept {
            (
                "application_accepted",
                format!("[{}] accepted your application.", actor.tag),
            )
        } else {
            (
                "application_refused",
                format!("[{}] refused your application.", actor.tag),
            )
        };
        tell(
            &transaction,
            &[applicant_id],
            &Notice {
                kind: "alliance_membership",
                event,
                title: "Your application",
                message: &message,
                alliance_id: actor.alliance_id,
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    // -- invitations --------------------------------------------------------

    pub async fn invite_to_alliance(&self, user_id: i32, username: &str) -> AllianceResult<i32> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::ManageMembers)?;
        let invited = transaction
            .query_opt(
                "SELECT invited.id, invited.alliance_id
                 FROM users AS invited
                 JOIN users AS inviter ON inviter.id = $1
                 WHERE lower(invited.username) = lower($2)
                   AND invited.universe_id = inviter.universe_id
                   AND NOT account_is_gone_for_good(invited.id)
                 ORDER BY invited.username = $2 DESC, invited.id LIMIT 1",
                &[&user_id, &username.trim()],
            )
            .await?
            .ok_or(AllianceError::NotFound("Player"))?;
        let invited_id = invited.get::<_, i32>("id");
        // The same answer as for an unknown name: a block is never revealed.
        if player_has_blocked(&*transaction, invited_id, user_id, BlockArea::Invitations).await? {
            return Err(AllianceError::NotFound("Player"));
        }
        if invited.get::<_, Option<i32>>("alliance_id").is_some() {
            return Err(AllianceError::Conflict(
                "This player is already in an alliance",
            ));
        }
        transaction
            .execute(
                "UPDATE alliance_invitations SET status = 'withdrawn', answered_at = now()
                 WHERE alliance_id = $1 AND status = 'pending' AND expires_at <= now()",
                &[&actor.alliance_id],
            )
            .await?;
        let state = transaction
            .query_one(
                "SELECT COUNT(*) FILTER (WHERE status = 'pending') AS open,
                        COALESCE(BOOL_OR(user_id = $2 AND status = 'pending'), FALSE) AS pending,
                        COALESCE(BOOL_OR(user_id = $2 AND status = 'declined'
                            AND answered_at > now() - INTERVAL '24 hours'), FALSE)
                            AS declined_lately
                 FROM alliance_invitations WHERE alliance_id = $1",
                &[&actor.alliance_id, &invited_id],
            )
            .await?;
        if state.get("pending") {
            return Err(AllianceError::Conflict("This player is already invited"));
        }
        if state.get("declined_lately") {
            return Err(AllianceError::Conflict(
                "This player declined less than 24 hours ago",
            ));
        }
        if state.get::<_, i64>("open") >= MAX_OPEN_INVITATIONS {
            return Err(AllianceError::Conflict(
                "The alliance has too many invitations open",
            ));
        }
        let id = transaction
            .query_one(
                "INSERT INTO alliance_invitations (alliance_id, user_id, invited_by)
                 VALUES ($1, $2, $3) RETURNING id",
                &[&actor.alliance_id, &invited_id, &user_id],
            )
            .await?
            .get("id");
        tell(
            &transaction,
            &[invited_id],
            &Notice {
                kind: "alliance_invite",
                event: "invited",
                title: "Alliance invitation",
                message: &format!("[{}] invites you to join.", actor.tag),
                alliance_id: actor.alliance_id,
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(id)
    }

    pub async fn withdraw_alliance_invitation(
        &self,
        user_id: i32,
        invitation_id: i32,
    ) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::ManageMembers)?;
        let changed = transaction
            .execute(
                "UPDATE alliance_invitations SET status = 'withdrawn', answered_at = now()
                 WHERE id = $1 AND alliance_id = $2 AND status = 'pending'",
                &[&invitation_id, &actor.alliance_id],
            )
            .await?;
        found(changed, "Invitation")?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn answer_alliance_invitation(
        &self,
        user_id: i32,
        invitation_id: i32,
        accept: bool,
    ) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let alliance_id = transaction
            .query_opt(
                "SELECT alliance_id FROM alliance_invitations
                 WHERE id = $1 AND user_id = $2 AND status = 'pending' AND expires_at > now()",
                &[&invitation_id, &user_id],
            )
            .await?
            .ok_or(AllianceError::NotFound("Invitation"))?
            .get::<_, i32>("alliance_id");
        lock_alliance(&transaction, alliance_id).await?;
        // It may have been withdrawn while this waited for the lock.
        let changed = transaction
            .execute(
                "UPDATE alliance_invitations
                 SET status = CASE WHEN $2 THEN 'accepted' ELSE 'declined' END,
                     answered_at = now()
                 WHERE id = $1 AND status = 'pending'",
                &[&invitation_id, &accept],
            )
            .await?;
        found(changed, "Invitation")?;
        if accept {
            let username = admit(&transaction, alliance_id, user_id).await?;
            let reviewers =
                members_with_right(&transaction, alliance_id, AllianceRight::ManageMembers).await?;
            tell(
                &transaction,
                &reviewers,
                &Notice {
                    kind: "alliance_membership",
                    event: "invitation_accepted",
                    title: "New member",
                    message: &format!("{username} joined your alliance."),
                    alliance_id,
                },
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    // -- members and ranks --------------------------------------------------

    pub async fn kick_alliance_member(&self, user_id: i32, member_id: i32) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::KickMembers)?;
        let rank = rank_of_member(&transaction, actor.alliance_id, member_id).await?;
        if rank >= actor.rank {
            return Err(AllianceError::Forbidden(
                "You cannot act on a member of equal or higher rank",
            ));
        }
        remove_member(&transaction, actor.alliance_id, member_id).await?;
        tell(
            &transaction,
            &[member_id],
            &Notice {
                kind: "alliance_membership",
                event: "kicked",
                title: "Removed from the alliance",
                message: &format!("You are no longer a member of [{}].", actor.tag),
                alliance_id: actor.alliance_id,
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn change_alliance_rank(
        &self,
        user_id: i32,
        member_id: i32,
        rank: AllianceRank,
    ) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::ManageRanks)?;
        let current = rank_of_member(&transaction, actor.alliance_id, member_id).await?;
        let rights = rights_of_rank(&*transaction, actor.alliance_id, rank).await?;
        if !may_change_rank(actor.rank, &actor.rights, current, rank, &rights) {
            return Err(AllianceError::Forbidden(
                "You cannot act on a member of equal or higher rank, or give rights you lack",
            ));
        }
        if current == rank {
            return Ok(());
        }
        set_rank(&transaction, actor.alliance_id, member_id, rank).await?;
        tell_with(
            &transaction,
            &[member_id],
            &Notice {
                kind: "alliance_membership",
                event: "rank_changed",
                title: "New rank",
                message: &format!("Your rank in [{}] is now: {rank}.", actor.tag),
                alliance_id: actor.alliance_id,
            },
            serde_json::json!({"rank": rank.to_string()}),
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Sets what a rank below leader may do. Founder only (ALL-005).
    pub async fn set_alliance_rank_rights(
        &self,
        user_id: i32,
        rank: AllianceRank,
        rights: &BTreeSet<AllianceRight>,
    ) -> AllianceResult<()> {
        if rank.has_every_right() {
            return Err(invalid("The founder and leaders always have every right"));
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require_rank(AllianceRank::Founder)?;
        store_rights(&transaction, actor.alliance_id, rank, rights).await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Hands the alliance to another member. The old founder becomes a leader.
    pub async fn transfer_alliance(&self, user_id: i32, member_id: i32) -> AllianceResult<()> {
        if user_id == member_id {
            return Err(invalid("You are already the founder"));
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require_rank(AllianceRank::Founder)?;
        rank_of_member(&transaction, actor.alliance_id, member_id).await?;
        let gone = transaction
            .query_one("SELECT account_is_gone_for_good($1) AS gone", &[&member_id])
            .await?
            .get::<_, bool>("gone");
        if gone {
            return Err(AllianceError::Conflict(
                "This member cannot lead the alliance",
            ));
        }
        make_founder(&transaction, actor.alliance_id, member_id).await?;
        tell(
            &transaction,
            &[member_id],
            &Notice {
                kind: "alliance_membership",
                event: "founder_changed",
                title: "You lead the alliance",
                message: &format!("You are now the founder of [{}].", actor.tag),
                alliance_id: actor.alliance_id,
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// The founder must transfer first, unless nobody else is left: then the
    /// alliance ends and what is in the treasury goes to them.
    pub async fn leave_alliance(&self, user_id: i32) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        if actor.rank == AllianceRank::Founder {
            if member_ids(&transaction, actor.alliance_id).await?.len() > 1 {
                return Err(AllianceError::Conflict(
                    "Transfer the alliance to another member before you leave",
                ));
            }
            dissolve(&transaction, actor.alliance_id, Some(user_id)).await?;
        } else {
            remove_member(&transaction, actor.alliance_id, user_id).await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    pub async fn disband_alliance(&self, user_id: i32, typed_tag: &str) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require_rank(AllianceRank::Founder)?;
        if typed_tag.trim() != actor.tag {
            return Err(invalid("Type the tag of your alliance to disband it"));
        }
        dissolve(&transaction, actor.alliance_id, Some(user_id)).await?;
        transaction.commit().await?;
        Ok(())
    }

    // -- circulars ----------------------------------------------------------

    /// One message in the inbox of every member, the sender included.
    pub async fn send_alliance_circular(
        &self,
        user_id: i32,
        input: &AllianceCircularInput,
    ) -> AllianceResult<AllianceCircularResult> {
        let subject = check_subject(&input.subject)?;
        let text =
            check_text(&input.text, CIRCULAR_TEXT_MAX_CHARS).map_err(AllianceError::Invalid)?;
        if text.is_empty() {
            return Err(invalid("The circular has no text"));
        }
        let command_id = check_command_id(&input.command_id)?;
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, None).await?;
        actor.require(AllianceRight::SendAnnouncements)?;
        let earlier = transaction
            .query_opt(
                "SELECT id, recipients FROM alliance_circulars
                 WHERE alliance_id = $1 AND sender_id = $2 AND command_id = $3",
                &[&actor.alliance_id, &user_id, &command_id],
            )
            .await?;
        if let Some(row) = earlier {
            return Ok(AllianceCircularResult {
                id: row.get("id"),
                recipients: row.get("recipients"),
                already_sent: true,
            });
        }
        let too_soon = transaction
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM alliance_circulars
                    WHERE alliance_id = $1
                      AND created_at > now() - $2::BIGINT * INTERVAL '1 second') AS too_soon",
                &[&actor.alliance_id, &CIRCULAR_PAUSE_SECONDS],
            )
            .await?
            .get::<_, bool>("too_soon");
        if too_soon {
            return Err(AllianceError::Conflict(
                "Wait a minute between two circulars",
            ));
        }
        let members = member_ids(&transaction, actor.alliance_id).await?;
        let recipients = i32::try_from(members.len()).unwrap_or(i32::MAX);
        let id = transaction
            .query_one(
                "INSERT INTO alliance_circulars (alliance_id, sender_id, command_id, recipients)
                 VALUES ($1, $2, $3, $4) RETURNING id",
                &[&actor.alliance_id, &user_id, &command_id, &recipients],
            )
            .await?
            .get::<_, i32>("id");
        let metadata = serde_json::json!({
            "allianceId": actor.alliance_id,
            "allianceTag": actor.tag,
            "circularId": id
        });
        transaction
            .execute(
                "INSERT INTO messages
                    (from_user_id, to_user_id, subject, content, message_type, metadata)
                 SELECT $2, member.user_id, $3, $4, 'alliance_circular', $5
                 FROM alliance_members AS member WHERE member.alliance_id = $1",
                &[&actor.alliance_id, &user_id, &subject, &text, &metadata],
            )
            .await?;
        let others = members
            .into_iter()
            .filter(|member| *member != user_id)
            .collect::<Vec<_>>();
        tell(
            &transaction,
            &others,
            &Notice {
                kind: "alliance_message",
                event: "circular",
                title: "Alliance circular",
                message: &subject,
                alliance_id: actor.alliance_id,
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(AllianceCircularResult {
            id,
            recipients,
            already_sent: false,
        })
    }

    /// Brings one alliance up to date outside an action, for pages. Locks it only
    /// if there is something to do.
    pub(super) async fn refresh_alliance(&self, alliance_id: i32) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let stale = client
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM alliance_wars
                    WHERE status <> 'ended' AND ends_at <= now()
                      AND (attacker_alliance_id = $1 OR defender_alliance_id = $1)
                 ) OR EXISTS (
                    SELECT 1 FROM alliance_members AS member
                    JOIN users AS account ON account.id = member.user_id
                    WHERE member.alliance_id = $1
                      AND (account.privacy_erased_at IS NOT NULL
                           OR account.account_status = 'deleted'
                           OR (member.rank = 'founder'
                               AND account_is_gone_for_good(member.user_id)))
                 ) AS stale",
                &[&alliance_id],
            )
            .await?
            .get::<_, bool>("stale");
        if !stale {
            return Ok(());
        }
        let transaction = client.transaction().await?;
        let found = transaction
            .query_opt(
                "SELECT id FROM alliances WHERE id = $1 AND disbanded_at IS NULL FOR NO KEY UPDATE",
                &[&alliance_id],
            )
            .await?;
        if found.is_some() {
            diplomacy::end_due_wars(&transaction, alliance_id).await?;
            replace_departed(&transaction, alliance_id).await?;
            transaction.commit().await?;
        }
        Ok(())
    }
}

/// Takes an erased account out of its alliance, or the rank of founder from one
/// that is banned for good, and finds the next founder (ALL-012).
///
/// Call it in the transaction that erases or bans, after that is saved in
/// `users` and `account_suspensions`. An alliance also repairs itself at the
/// next action or page view, but until then it shows the old founder.
pub async fn release_departed_member(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> AllianceResult<()> {
    if let Some(alliance_id) = alliance_chat_membership(&**transaction, user_id).await? {
        transaction
            .query_opt(
                "SELECT id FROM alliances WHERE id = $1 FOR NO KEY UPDATE",
                &[&alliance_id],
            )
            .await?;
        replace_departed(transaction, alliance_id).await?;
    }
    // What the player wrote and is not part of anyone else's record.
    transaction
        .execute(
            "DELETE FROM alliance_applications AS application USING users AS account
             WHERE application.user_id = $1 AND account.id = $1
               AND account.privacy_erased_at IS NOT NULL",
            &[&user_id],
        )
        .await?;
    transaction
        .execute(
            "DELETE FROM alliance_invitations AS invitation USING users AS account
             WHERE invitation.user_id = $1 AND account.id = $1
               AND account.privacy_erased_at IS NOT NULL",
            &[&user_id],
        )
        .await?;
    Ok(())
}

/// Removes erased members and replaces a founder who is gone for good. False if
/// that left nobody and the alliance has ended. The alliance must be locked.
pub(super) async fn replace_departed(
    transaction: &Transaction<'_>,
    alliance_id: i32,
) -> AllianceResult<bool> {
    let erased = transaction
        .query(
            "SELECT member.user_id FROM alliance_members AS member
             JOIN users AS account ON account.id = member.user_id
             WHERE member.alliance_id = $1
               AND (account.privacy_erased_at IS NOT NULL
                    OR account.account_status = 'deleted')",
            &[&alliance_id],
        )
        .await?;
    for row in &erased {
        remove_member(transaction, alliance_id, row.get("user_id")).await?;
    }
    let has_founder = transaction
        .query_one(
            "SELECT EXISTS (
                SELECT 1 FROM alliance_members AS member
                WHERE member.alliance_id = $1 AND member.rank = 'founder'
                  AND NOT account_is_gone_for_good(member.user_id)) AS has_founder",
            &[&alliance_id],
        )
        .await?
        .get::<_, bool>("has_founder");
    if has_founder {
        return Ok(true);
    }
    let successor = transaction
        .query_opt(
            "SELECT member.user_id FROM alliance_members AS member
             WHERE member.alliance_id = $1 AND NOT account_is_gone_for_good(member.user_id)
             ORDER BY member.rank, member.joined_at, member.user_id LIMIT 1",
            &[&alliance_id],
        )
        .await?;
    match successor {
        Some(row) => {
            let successor_id = row.get::<_, i32>("user_id");
            make_founder(transaction, alliance_id, successor_id).await?;
            tell(
                transaction,
                &[successor_id],
                &Notice {
                    kind: "alliance_membership",
                    event: "founder_changed",
                    title: "You lead the alliance",
                    message: "The founder is gone. You are now the founder of your alliance.",
                    alliance_id,
                },
            )
            .await?;
            Ok(true)
        }
        // Only banned members are left. They may still win an appeal.
        None if !member_ids(transaction, alliance_id).await?.is_empty() => Ok(true),
        None => {
            dissolve(transaction, alliance_id, None).await?;
            Ok(false)
        }
    }
}

/// Ends an alliance that is locked. Its row stays for the record of its wars.
async fn dissolve(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    initiator: Option<i32>,
) -> AllianceResult<()> {
    let tag = transaction
        .query_one("SELECT tag FROM alliances WHERE id = $1", &[&alliance_id])
        .await?
        .get::<_, String>("tag");
    let members = member_ids(transaction, alliance_id).await?;
    // Planets before wars, as a battle takes them.
    treasury::pay_out(transaction, alliance_id, &members).await?;
    diplomacy::end_all_relations(transaction, alliance_id).await?;
    for member in &members {
        remove_member(transaction, alliance_id, *member).await?;
    }
    transaction
        .execute(
            "UPDATE alliance_applications SET status = 'withdrawn'
             WHERE alliance_id = $1 AND status = 'pending'",
            &[&alliance_id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE alliance_invitations SET status = 'withdrawn', answered_at = now()
             WHERE alliance_id = $1 AND status = 'pending'",
            &[&alliance_id],
        )
        .await?;
    transaction
        .execute(
            "DELETE FROM alliance_logos WHERE alliance_id = $1",
            &[&alliance_id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE alliances SET disbanded_at = CURRENT_TIMESTAMP, is_recruiting = FALSE
             WHERE id = $1",
            &[&alliance_id],
        )
        .await?;
    let others = members
        .into_iter()
        .filter(|member| Some(*member) != initiator)
        .collect::<Vec<_>>();
    tell(
        transaction,
        &others,
        &Notice {
            kind: "alliance_membership",
            event: "disbanded",
            title: "Alliance disbanded",
            message: &format!("[{tag}] no longer exists."),
            alliance_id,
        },
    )
    .await
}

struct Player {
    username: String,
    alliance_id: Option<i32>,
    universe_id: i64,
}

async fn lock_player(transaction: &Transaction<'_>, user_id: i32) -> AllianceResult<Player> {
    // Not FOR UPDATE: rows that refer to the account can still be added.
    let row = transaction
        .query_opt(
            "SELECT username, alliance_id, universe_id, account_is_gone_for_good(id) AS gone
             FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .filter(|row| !row.get::<_, bool>("gone"))
        .ok_or(AllianceError::NotFound("Player"))?;
    Ok(Player {
        username: row.get("username"),
        alliance_id: row.get("alliance_id"),
        universe_id: row.get("universe_id"),
    })
}

async fn require_same_universe(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    universe_id: i64,
) -> AllianceResult<()> {
    transaction
        .query_opt(
            "SELECT alliance.id FROM alliances AS alliance
             JOIN users AS founder ON founder.id = alliance.founder_id
             WHERE alliance.id = $1 AND founder.universe_id = $2",
            &[&alliance_id, &universe_id],
        )
        .await?
        .map(|_| ())
        .ok_or(AllianceError::NotFound("Alliance"))
}

/// Makes a player a recruit of an alliance that is locked. Returns their name.
async fn admit(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
) -> AllianceResult<String> {
    let player = lock_player(transaction, user_id).await?;
    require_same_universe(transaction, alliance_id, player.universe_id).await?;
    if player.alliance_id.is_some() {
        return Err(AllianceError::Conflict(
            "This player is already in an alliance",
        ));
    }
    let limit = alliance_setting(&**transaction, "alliance.max_members").await?;
    let members = member_ids(transaction, alliance_id).await?.len();
    if i64::try_from(members).unwrap_or(i64::MAX) >= limit {
        return Err(AllianceError::Conflict("The alliance is full"));
    }
    add_member(transaction, alliance_id, user_id, AllianceRank::Recruit).await?;
    Ok(player.username)
}

/// The only place that puts a player into an alliance.
async fn add_member(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
    rank: AllianceRank,
) -> AllianceResult<()> {
    transaction
        .execute(
            "INSERT INTO alliance_members (alliance_id, user_id, rank, role)
             VALUES ($1, $2, ($3::TEXT)::alliance_rank, $4)",
            &[&alliance_id, &user_id, &rank.key(), &legacy_role(rank)],
        )
        .await?;
    transaction
        .execute(
            "UPDATE users SET alliance_id = $2 WHERE id = $1",
            &[&user_id, &alliance_id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE alliance_applications SET status = 'withdrawn'
             WHERE user_id = $1 AND status = 'pending'",
            &[&user_id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE alliance_invitations SET status = 'withdrawn', answered_at = now()
             WHERE user_id = $1 AND status = 'pending'",
            &[&user_id],
        )
        .await?;
    Ok(())
}

/// The only place that takes a player out of an alliance.
async fn remove_member(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
) -> AllianceResult<()> {
    let removed = transaction
        .execute(
            "DELETE FROM alliance_members WHERE alliance_id = $1 AND user_id = $2",
            &[&alliance_id, &user_id],
        )
        .await?;
    found(removed, "Member")?;
    transaction
        .execute(
            "UPDATE users SET alliance_id = NULL WHERE id = $1 AND alliance_id = $2",
            &[&user_id, &alliance_id],
        )
        .await?;
    Ok(())
}

async fn make_founder(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
) -> AllianceResult<()> {
    transaction
        .execute(
            "UPDATE alliance_members
             SET rank = 'leader', role = 'leader', promoted_at = CURRENT_TIMESTAMP
             WHERE alliance_id = $1 AND rank = 'founder'",
            &[&alliance_id],
        )
        .await?;
    set_rank(transaction, alliance_id, user_id, AllianceRank::Founder).await?;
    transaction
        .execute(
            "UPDATE alliances SET founder_id = $2, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
            &[&alliance_id, &user_id],
        )
        .await?;
    Ok(())
}

async fn rank_of_member(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
) -> AllianceResult<AllianceRank> {
    let row = transaction
        .query_opt(
            "SELECT rank::TEXT AS rank FROM alliance_members
             WHERE alliance_id = $1 AND user_id = $2",
            &[&alliance_id, &user_id],
        )
        .await?
        .ok_or(AllianceError::NotFound("Member"))?;
    rank_of(&row)
}

async fn set_rank(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    user_id: i32,
    rank: AllianceRank,
) -> AllianceResult<()> {
    let changed = transaction
        .execute(
            "UPDATE alliance_members
             SET rank = ($3::TEXT)::alliance_rank, role = $4, promoted_at = CURRENT_TIMESTAMP
             WHERE alliance_id = $1 AND user_id = $2",
            &[&alliance_id, &user_id, &rank.key(), &legacy_role(rank)],
        )
        .await?;
    found(changed, "Member")
}

async fn store_rights(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    rank: AllianceRank,
    rights: &BTreeSet<AllianceRight>,
) -> AllianceResult<()> {
    let granted = rights
        .iter()
        .map(|right| right.key().to_string())
        .collect::<Vec<_>>();
    transaction
        .execute(
            "INSERT INTO alliance_rank_permissions (alliance_id, rank, permission, granted)
             SELECT $1, ($2::TEXT)::alliance_rank, permission, permission::TEXT = ANY($3)
             FROM unnest(enum_range(NULL::alliance_permission)) AS permission
             ON CONFLICT (alliance_id, rank, permission) DO UPDATE
             SET granted = EXCLUDED.granted",
            &[&alliance_id, &rank.key(), &granted],
        )
        .await?;
    Ok(())
}

/// `alliance_members.role` is older than `rank` and knows no recruits.
fn legacy_role(rank: AllianceRank) -> &'static str {
    match rank {
        AllianceRank::Recruit => AllianceRank::Member.key(),
        other => other.key(),
    }
}

fn check_subject(subject: &str) -> AllianceResult<String> {
    let subject = subject.split_whitespace().collect::<Vec<_>>().join(" ");
    if subject.is_empty() {
        return Err(invalid("The circular has no subject"));
    }
    check_text(&subject, CIRCULAR_SUBJECT_MAX_CHARS).map_err(AllianceError::Invalid)
}

pub(super) fn check_command_id(value: &str) -> AllianceResult<String> {
    let value = value.trim();
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    if value.is_empty() || value.len() > COMMAND_ID_MAX_CHARS || !value.bytes().all(allowed) {
        return Err(invalid(
            "commandId must have 1 to 64 letters, digits, - or _",
        ));
    }
    Ok(value.to_string())
}

pub(super) fn invalid(message: &str) -> AllianceError {
    AllianceError::Invalid(message.to_string())
}

pub(super) fn found(changed: u64, what: &'static str) -> AllianceResult<()> {
    if changed == 0 {
        Err(AllianceError::NotFound(what))
    } else {
        Ok(())
    }
}
