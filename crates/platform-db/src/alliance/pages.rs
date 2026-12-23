//! What the alliance pages show.

use std::collections::BTreeSet;

use game_alliance::{AllianceRank, AllianceRight};
use tokio_postgres::Row;

use super::{alliance_chat_membership, rank_of, rights_of_rank, AllianceError, AllianceResult};
use crate::Database;

pub const ALLIANCE_PAGE_SIZE: i64 = 50;
/// A session used within this time counts as online.
const ONLINE_SECONDS: i64 = 900;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceProfileRow {
    pub id: i32,
    pub universe_id: i64,
    pub name: String,
    pub tag: String,
    /// Text of a player: escape it where it is shown.
    pub description: String,
    pub logo_preset: String,
    pub has_uploaded_logo: bool,
    pub applications_open: bool,
    pub founder_id: i32,
    pub founder_name: String,
    pub member_count: i64,
    pub score: i64,
    pub rank: i64,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceHome {
    pub profile: AllianceProfileRow,
    pub my_rank: AllianceRank,
    pub my_rights: BTreeSet<AllianceRight>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceMemberRow {
    pub user_id: i32,
    pub username: String,
    pub rank: AllianceRank,
    pub score: i64,
    pub joined_at_unix: i64,
    /// `None` when the reader is not a member.
    pub online: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceApplicationRow {
    pub id: i32,
    pub alliance_id: i32,
    pub alliance_tag: String,
    pub alliance_name: String,
    pub user_id: i32,
    pub username: String,
    pub score: i64,
    pub message: String,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceInvitationRow {
    pub id: i32,
    pub alliance_id: i32,
    pub alliance_tag: String,
    pub alliance_name: String,
    pub user_id: i32,
    pub username: String,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlliancePactRow {
    pub alliance_id: i32,
    pub tag: String,
    pub name: String,
    pub since_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceWarRow {
    pub id: i32,
    pub alliance_id: i32,
    pub tag: String,
    pub name: String,
    pub declared_by_us: bool,
    pub declaration: String,
    pub active: bool,
    /// Resources of the units that each side destroyed.
    pub destroyed_by_us: i64,
    pub destroyed_by_them: i64,
    pub battles: i32,
    pub started_at_unix: i64,
    pub ends_at_unix: Option<i64>,
    pub ended_at_unix: Option<i64>,
    pub end_reason: Option<String>,
    /// After the end: `None` is a draw.
    pub won: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllianceProposalRow {
    pub id: i32,
    pub alliance_id: i32,
    pub tag: String,
    pub name: String,
    /// `pact` or `peace`.
    pub kind: String,
    pub incoming: bool,
    pub expires_at_unix: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllianceDiplomacyView {
    pub pacts: Vec<AlliancePactRow>,
    pub wars: Vec<AllianceWarRow>,
    /// Empty without the right to manage diplomacy.
    pub proposals: Vec<AllianceProposalRow>,
}

impl Database {
    /// The caller's own alliance.
    pub async fn alliance_home(&self, user_id: i32) -> AllianceResult<AllianceHome> {
        let alliance_id = self.own_alliance(user_id).await?;
        let profile = self.alliance_profile(user_id, alliance_id).await?;
        let (my_rank, my_rights) = self.own_rights(user_id).await?;
        Ok(AllianceHome {
            profile,
            my_rank,
            my_rights,
        })
    }

    /// An alliance of the reader's universe.
    pub async fn alliance_profile(
        &self,
        reader_id: i32,
        alliance_id: i32,
    ) -> AllianceResult<AllianceProfileRow> {
        self.refresh_alliance(alliance_id).await?;
        let client = self.pool.get().await?;
        client
            .query_opt(
                "WITH scores AS (
                    SELECT alliance.id, COUNT(member.user_id) AS member_count,
                           COALESCE(SUM(score.total_score), 0)::BIGINT AS score
                    FROM alliances AS alliance
                    JOIN users AS founder ON founder.id = alliance.founder_id
                    JOIN users AS reader ON reader.id = $1
                                        AND reader.universe_id = founder.universe_id
                    JOIN alliance_members AS member ON member.alliance_id = alliance.id
                    LEFT JOIN player_scores AS score ON score.user_id = member.user_id
                    WHERE alliance.disbanded_at IS NULL
                    GROUP BY alliance.id
                 ), ranked AS (
                    SELECT id, member_count, score, RANK() OVER (ORDER BY score DESC) AS rank
                    FROM scores
                 )
                 SELECT alliance.id, alliance.name, alliance.tag,
                        COALESCE(alliance.description, '') AS description,
                        alliance.logo_preset, alliance.is_recruiting,
                        EXISTS (SELECT 1 FROM alliance_logos AS logo
                                WHERE logo.alliance_id = alliance.id) AS has_uploaded_logo,
                        founder.universe_id,
                        alliance.founder_id, founder.username AS founder_name,
                        ranked.member_count, ranked.score, ranked.rank,
                        EXTRACT(EPOCH FROM alliance.created_at::TIMESTAMPTZ)::BIGINT
                            AS created_at_unix
                 FROM ranked
                 JOIN alliances AS alliance ON alliance.id = ranked.id
                 JOIN users AS founder ON founder.id = alliance.founder_id
                 WHERE alliance.id = $2",
                &[&reader_id, &alliance_id],
            )
            .await?
            .as_ref()
            .map(map_profile)
            .ok_or(AllianceError::NotFound("Alliance"))
    }

    /// Alliances of the reader's universe by score. `search` matches a part of
    /// the name or the tag. Pages start at 1.
    pub async fn alliance_directory(
        &self,
        reader_id: i32,
        search: &str,
        page: i64,
    ) -> AllianceResult<(Vec<AllianceProfileRow>, i64)> {
        let client = self.pool.get().await?;
        let offset = (page.max(1) - 1).saturating_mul(ALLIANCE_PAGE_SIZE);
        let search = search.trim();
        let rows = client
            .query(
                "WITH scores AS (
                    SELECT alliance.id, COUNT(member.user_id) AS member_count,
                           COALESCE(SUM(score.total_score), 0)::BIGINT AS score
                    FROM alliances AS alliance
                    JOIN users AS founder ON founder.id = alliance.founder_id
                    JOIN users AS reader ON reader.id = $1
                                        AND reader.universe_id = founder.universe_id
                    JOIN alliance_members AS member ON member.alliance_id = alliance.id
                    LEFT JOIN player_scores AS score ON score.user_id = member.user_id
                    WHERE alliance.disbanded_at IS NULL
                    GROUP BY alliance.id
                 ), ranked AS (
                    SELECT id, member_count, score, RANK() OVER (ORDER BY score DESC) AS rank
                    FROM scores
                 )
                 SELECT alliance.id, alliance.name, alliance.tag,
                        COALESCE(alliance.description, '') AS description,
                        alliance.logo_preset, alliance.is_recruiting,
                        EXISTS (SELECT 1 FROM alliance_logos AS logo
                                WHERE logo.alliance_id = alliance.id) AS has_uploaded_logo,
                        founder.universe_id,
                        alliance.founder_id, founder.username AS founder_name,
                        ranked.member_count, ranked.score, ranked.rank,
                        EXTRACT(EPOCH FROM alliance.created_at::TIMESTAMPTZ)::BIGINT
                            AS created_at_unix,
                        COUNT(*) OVER () AS total
                 FROM ranked
                 JOIN alliances AS alliance ON alliance.id = ranked.id
                 JOIN users AS founder ON founder.id = alliance.founder_id
                 WHERE $2 = '' OR position(lower($2) IN lower(alliance.name)) > 0
                    OR position(lower($2) IN lower(alliance.tag)) > 0
                 ORDER BY ranked.rank, alliance.id LIMIT $3 OFFSET $4",
                &[&reader_id, &search, &ALLIANCE_PAGE_SIZE, &offset],
            )
            .await?;
        let total = rows.first().map_or(0, |row| row.get("total"));
        Ok((rows.iter().map(map_profile).collect(), total))
    }

    /// Members by rank, then score. Only members see who is online.
    pub async fn alliance_roster(
        &self,
        reader_id: i32,
        alliance_id: i32,
    ) -> AllianceResult<Vec<AllianceMemberRow>> {
        self.alliance_profile(reader_id, alliance_id).await?;
        let client = self.pool.get().await?;
        let is_member = alliance_chat_membership(&**client, reader_id).await? == Some(alliance_id);
        client
            .query(
                "SELECT member.user_id, account.username, member.rank::TEXT AS rank,
                        COALESCE(score.total_score, 0)::BIGINT AS score,
                        EXTRACT(EPOCH FROM member.joined_at::TIMESTAMPTZ)::BIGINT
                            AS joined_at_unix,
                        CASE WHEN $2 THEN EXISTS (
                            SELECT 1 FROM auth_sessions AS session
                            WHERE session.user_id = member.user_id
                              AND session.revoked_at IS NULL AND session.expires_at > now()
                              AND session.last_used_at
                                  > now() - $3::BIGINT * INTERVAL '1 second') END AS online
                 FROM alliance_members AS member
                 JOIN users AS account ON account.id = member.user_id
                 LEFT JOIN player_scores AS score ON score.user_id = member.user_id
                 WHERE member.alliance_id = $1
                 ORDER BY member.rank, score DESC, member.user_id",
                &[&alliance_id, &is_member, &ONLINE_SECONDS],
            )
            .await?
            .iter()
            .map(|row| {
                Ok(AllianceMemberRow {
                    user_id: row.get("user_id"),
                    username: row.get("username"),
                    rank: rank_of(row)?,
                    score: row.get("score"),
                    joined_at_unix: row.get("joined_at_unix"),
                    online: row.get("online"),
                })
            })
            .collect()
    }

    /// Rights of every rank, from the highest down. For members.
    pub async fn alliance_rank_rights(
        &self,
        user_id: i32,
    ) -> AllianceResult<Vec<(AllianceRank, BTreeSet<AllianceRight>)>> {
        let alliance_id = self.own_alliance(user_id).await?;
        let client = self.pool.get().await?;
        let mut ranks = Vec::new();
        for rank in AllianceRank::ALL {
            ranks.push((rank, rights_of_rank(&**client, alliance_id, rank).await?));
        }
        Ok(ranks)
    }

    /// Applications waiting for the caller's alliance.
    pub async fn alliance_applications(
        &self,
        user_id: i32,
    ) -> AllianceResult<Vec<AllianceApplicationRow>> {
        let alliance_id = self
            .own_alliance_with(user_id, AllianceRight::ManageMembers)
            .await?;
        self.applications(Some(alliance_id), None).await
    }

    /// The caller's own applications that wait for an answer.
    pub async fn own_alliance_applications(
        &self,
        user_id: i32,
    ) -> AllianceResult<Vec<AllianceApplicationRow>> {
        self.applications(None, Some(user_id)).await
    }

    async fn applications(
        &self,
        alliance_id: Option<i32>,
        user_id: Option<i32>,
    ) -> AllianceResult<Vec<AllianceApplicationRow>> {
        let client = self.pool.get().await?;
        Ok(client
            .query(
                "SELECT application.id, application.alliance_id,
                        alliance.tag AS alliance_tag, alliance.name AS alliance_name,
                        application.user_id, account.username,
                        COALESCE(score.total_score, 0)::BIGINT AS score,
                        COALESCE(application.message, '') AS message,
                        EXTRACT(EPOCH FROM application.created_at::TIMESTAMPTZ)::BIGINT
                            AS created_at_unix
                 FROM alliance_applications AS application
                 JOIN alliances AS alliance ON alliance.id = application.alliance_id
                 JOIN users AS account ON account.id = application.user_id
                 LEFT JOIN player_scores AS score ON score.user_id = account.id
                 WHERE application.status = 'pending'
                   AND ($1::INTEGER IS NULL OR application.alliance_id = $1)
                   AND ($2::INTEGER IS NULL OR application.user_id = $2)
                   AND NOT account_is_gone_for_good(account.id)
                 ORDER BY application.created_at, application.id LIMIT 200",
                &[&alliance_id, &user_id],
            )
            .await?
            .iter()
            .map(|row| AllianceApplicationRow {
                id: row.get("id"),
                alliance_id: row.get("alliance_id"),
                alliance_tag: row.get("alliance_tag"),
                alliance_name: row.get("alliance_name"),
                user_id: row.get("user_id"),
                username: row.get("username"),
                score: row.get("score"),
                message: row.get("message"),
                created_at_unix: row.get("created_at_unix"),
            })
            .collect())
    }

    /// Invitations the caller can accept.
    pub async fn received_alliance_invitations(
        &self,
        user_id: i32,
    ) -> AllianceResult<Vec<AllianceInvitationRow>> {
        self.invitations(None, Some(user_id)).await
    }

    /// Invitations of the caller's alliance that wait for an answer.
    pub async fn sent_alliance_invitations(
        &self,
        user_id: i32,
    ) -> AllianceResult<Vec<AllianceInvitationRow>> {
        let alliance_id = self
            .own_alliance_with(user_id, AllianceRight::ManageMembers)
            .await?;
        self.invitations(Some(alliance_id), None).await
    }

    async fn invitations(
        &self,
        alliance_id: Option<i32>,
        user_id: Option<i32>,
    ) -> AllianceResult<Vec<AllianceInvitationRow>> {
        let client = self.pool.get().await?;
        Ok(client
            .query(
                "SELECT invitation.id, invitation.alliance_id,
                        alliance.tag AS alliance_tag, alliance.name AS alliance_name,
                        invitation.user_id, account.username,
                        EXTRACT(EPOCH FROM invitation.created_at)::BIGINT AS created_at_unix,
                        EXTRACT(EPOCH FROM invitation.expires_at)::BIGINT AS expires_at_unix
                 FROM alliance_invitations AS invitation
                 JOIN alliances AS alliance ON alliance.id = invitation.alliance_id
                 JOIN users AS account ON account.id = invitation.user_id
                 WHERE invitation.status = 'pending' AND invitation.expires_at > now()
                   AND ($1::INTEGER IS NULL OR invitation.alliance_id = $1)
                   AND ($2::INTEGER IS NULL OR invitation.user_id = $2)
                 ORDER BY invitation.created_at, invitation.id LIMIT 200",
                &[&alliance_id, &user_id],
            )
            .await?
            .iter()
            .map(|row| AllianceInvitationRow {
                id: row.get("id"),
                alliance_id: row.get("alliance_id"),
                alliance_tag: row.get("alliance_tag"),
                alliance_name: row.get("alliance_name"),
                user_id: row.get("user_id"),
                username: row.get("username"),
                created_at_unix: row.get("created_at_unix"),
                expires_at_unix: row.get("expires_at_unix"),
            })
            .collect())
    }

    /// Pacts and wars of the caller's alliance, the latest wars first.
    pub async fn alliance_diplomacy(&self, user_id: i32) -> AllianceResult<AllianceDiplomacyView> {
        let alliance_id = self.own_alliance(user_id).await?;
        self.refresh_alliance(alliance_id).await?;
        let (_, rights) = self.own_rights(user_id).await?;
        let client = self.pool.get().await?;
        let pacts = client
            .query(
                "SELECT other.id AS alliance_id, other.tag, other.name,
                        EXTRACT(EPOCH FROM relation.established_at::TIMESTAMPTZ)::BIGINT
                            AS since_unix
                 FROM diplomatic_relations AS relation
                 JOIN alliances AS other
                   ON other.id IN (relation.alliance_id, relation.target_alliance_id)
                  AND other.id <> $1
                 WHERE $1 IN (relation.alliance_id, relation.target_alliance_id)
                   AND relation.status = 'alliance' AND relation.terminated_at IS NULL
                 ORDER BY lower(other.tag)",
                &[&alliance_id],
            )
            .await?
            .iter()
            .map(|row| AlliancePactRow {
                alliance_id: row.get("alliance_id"),
                tag: row.get("tag"),
                name: row.get("name"),
                since_unix: row.get("since_unix"),
            })
            .collect();
        let wars = client
            .query(
                "SELECT war.id, other.id AS alliance_id, other.tag, other.name,
                        war.attacker_alliance_id = $1 AS declared_by_us,
                        COALESCE(war.declaration_message, '') AS declaration,
                        war.status <> 'ended' AS active,
                        CASE WHEN war.attacker_alliance_id = $1 THEN war.attacker_destroyed
                             ELSE war.defender_destroyed END AS destroyed_by_us,
                        CASE WHEN war.attacker_alliance_id = $1 THEN war.defender_destroyed
                             ELSE war.attacker_destroyed END AS destroyed_by_them,
                        COALESCE(war.total_battles, 0) AS battles,
                        EXTRACT(EPOCH FROM COALESCE(war.started_at, war.declared_at)
                            ::TIMESTAMPTZ)::BIGINT AS started_at_unix,
                        EXTRACT(EPOCH FROM war.ends_at)::BIGINT AS ends_at_unix,
                        EXTRACT(EPOCH FROM war.ended_at::TIMESTAMPTZ)::BIGINT AS ended_at_unix,
                        war.end_reason, war.winner_alliance_id = $1 AS won
                 FROM alliance_wars AS war
                 JOIN alliances AS other
                   ON other.id IN (war.attacker_alliance_id, war.defender_alliance_id)
                  AND other.id <> $1
                 WHERE $1 IN (war.attacker_alliance_id, war.defender_alliance_id)
                 ORDER BY war.status = 'ended', war.declared_at DESC NULLS LAST, war.id DESC
                 LIMIT 100",
                &[&alliance_id],
            )
            .await?
            .iter()
            .map(|row| AllianceWarRow {
                id: row.get("id"),
                alliance_id: row.get("alliance_id"),
                tag: row.get("tag"),
                name: row.get("name"),
                declared_by_us: row.get("declared_by_us"),
                declaration: row.get("declaration"),
                active: row.get("active"),
                destroyed_by_us: row.get("destroyed_by_us"),
                destroyed_by_them: row.get("destroyed_by_them"),
                battles: row.get("battles"),
                started_at_unix: row.get("started_at_unix"),
                ends_at_unix: row.get("ends_at_unix"),
                ended_at_unix: row.get("ended_at_unix"),
                end_reason: row.get("end_reason"),
                won: row.get("won"),
            })
            .collect();
        let proposals = if rights.contains(&AllianceRight::ManageDiplomacy) {
            client
                .query(
                    "SELECT proposal.id, other.id AS alliance_id, other.tag, other.name,
                            CASE WHEN proposal.proposed_status = 'alliance'
                                 THEN 'pact' ELSE 'peace' END AS kind,
                            proposal.to_alliance_id = $1 AS incoming,
                            EXTRACT(EPOCH FROM proposal.expires_at::TIMESTAMPTZ)::BIGINT
                                AS expires_at_unix
                     FROM diplomatic_proposals AS proposal
                     JOIN alliances AS other
                       ON other.id IN (proposal.from_alliance_id, proposal.to_alliance_id)
                      AND other.id <> $1
                     WHERE $1 IN (proposal.from_alliance_id, proposal.to_alliance_id)
                       AND proposal.status = 'pending'
                       AND proposal.expires_at > CURRENT_TIMESTAMP
                     ORDER BY proposal.created_at, proposal.id",
                    &[&alliance_id],
                )
                .await?
                .iter()
                .map(|row| AllianceProposalRow {
                    id: row.get("id"),
                    alliance_id: row.get("alliance_id"),
                    tag: row.get("tag"),
                    name: row.get("name"),
                    kind: row.get("kind"),
                    incoming: row.get("incoming"),
                    expires_at_unix: row.get("expires_at_unix"),
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(AllianceDiplomacyView {
            pacts,
            wars,
            proposals,
        })
    }

    /// Content type and bytes of an uploaded logo.
    pub async fn alliance_logo(&self, alliance_id: i32) -> AllianceResult<(String, Vec<u8>)> {
        let client = self.pool.get().await?;
        client
            .query_opt(
                "SELECT content_type, image FROM alliance_logos WHERE alliance_id = $1",
                &[&alliance_id],
            )
            .await?
            .map(|row| (row.get("content_type"), row.get("image")))
            .ok_or(AllianceError::NotFound("Logo"))
    }

    async fn own_alliance(&self, user_id: i32) -> AllianceResult<i32> {
        let client = self.pool.get().await?;
        alliance_chat_membership(&**client, user_id)
            .await?
            .ok_or(AllianceError::NotMember)
    }

    async fn own_rights(
        &self,
        user_id: i32,
    ) -> AllianceResult<(AllianceRank, BTreeSet<AllianceRight>)> {
        let client = self.pool.get().await?;
        let row = client
            .query_opt(
                "SELECT alliance_id, rank::TEXT AS rank FROM alliance_members WHERE user_id = $1",
                &[&user_id],
            )
            .await?
            .ok_or(AllianceError::NotMember)?;
        let rank = rank_of(&row)?;
        let rights = rights_of_rank(&**client, row.get("alliance_id"), rank).await?;
        Ok((rank, rights))
    }

    async fn own_alliance_with(&self, user_id: i32, right: AllianceRight) -> AllianceResult<i32> {
        let (_, rights) = self.own_rights(user_id).await?;
        if !rights.contains(&right) {
            return Err(AllianceError::Forbidden(
                "Your rank in the alliance does not allow this",
            ));
        }
        self.own_alliance(user_id).await
    }
}

fn map_profile(row: &Row) -> AllianceProfileRow {
    AllianceProfileRow {
        id: row.get("id"),
        name: row.get("name"),
        tag: row.get("tag"),
        description: row.get("description"),
        logo_preset: row.get("logo_preset"),
        universe_id: row.get("universe_id"),
        has_uploaded_logo: row.get("has_uploaded_logo"),
        applications_open: row.get("is_recruiting"),
        founder_id: row.get("founder_id"),
        founder_name: row.get("founder_name"),
        member_count: row.get("member_count"),
        score: row.get("score"),
        rank: row.get("rank"),
        created_at_unix: row.get("created_at_unix"),
    }
}
