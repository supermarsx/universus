//! Seasons: a ranking with a start, an end and rewards (ACH-008, ACH-009).

use game_leaderboard::{ScoreCategory, SeasonBasis, SeasonReward};
use serde_json::json;
use tokio_postgres::types::Json;
use tokio_postgres::Row;

use super::{lock_account, text};
use crate::{notify, post_dark_matter, Database, DbResult, NotificationInput};

/// Rewards paid in one run. The next one goes on.
const REWARDS_AT_ONCE: i64 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeasonState {
    Scheduled,
    Running,
    /// The time is over. `ranking_is_final` says whether it has been frozen.
    Closed,
    Cancelled,
}

impl SeasonState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Running => "running",
            Self::Closed => "closed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonRow {
    pub id: i32,
    pub universe_id: i64,
    pub name: String,
    pub description: String,
    pub category: ScoreCategory,
    pub basis: SeasonBasis,
    pub rewards: Vec<SeasonReward>,
    pub starts_at_unix: i64,
    pub ends_at_unix: i64,
    pub state: SeasonState,
    pub ranking_is_final: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonStandingRow {
    pub rank: i64,
    pub score: i64,
    /// `None` for an account that is not shown any more, such as an erased one.
    /// Its place in a closed season stays.
    pub player: Option<(i32, String)>,
    pub reward_dark_matter: Option<i32>,
    pub reward_cosmetic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonStandings {
    pub season: SeasonRow,
    pub top: Vec<SeasonStandingRow>,
    pub own: Option<SeasonStandingRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeasonRun {
    pub closed: u64,
    pub rewards_paid: u64,
    pub failed: u64,
}

const SEASON: &str = "SELECT ladders.id, ladders.universe_id, ladders.name, ladders.description,
        ladders.category, ladders.basis, ladders.rewards,
        EXTRACT(EPOCH FROM ladders.start_time)::BIGINT AS starts_at,
        EXTRACT(EPOCH FROM ladders.end_time)::BIGINT AS ends_at,
        ladders.closed_at IS NOT NULL AS is_final,
        CASE WHEN ladders.cancelled_at IS NOT NULL THEN 'cancelled'
             WHEN ladders.closed_at IS NOT NULL
                  OR ladders.end_time <= now() AT TIME ZONE 'UTC' THEN 'closed'
             WHEN ladders.start_time <= now() AT TIME ZONE 'UTC' THEN 'running'
             ELSE 'scheduled' END AS state
     FROM ladders";

/// What each participant has: `$1` is the season. Nobody without a point won.
const LIVE_RANKING: &str = "SELECT standing.*,
        ROW_NUMBER() OVER (ORDER BY points DESC, reached_at, user_id) AS rank
     FROM (
         SELECT entry.user_id,
                CASE ladders.category WHEN 'economy' THEN score.economy_score
                                      WHEN 'research' THEN score.research_score
                                      WHEN 'military' THEN score.military_score
                                      ELSE score.total_score END
                - CASE ladders.basis WHEN 'gain' THEN entry.baseline ELSE 0 END AS points,
                CASE ladders.category WHEN 'economy' THEN score.economy_reached_at
                                      WHEN 'research' THEN score.research_reached_at
                                      WHEN 'military' THEN score.military_reached_at
                                      ELSE score.total_reached_at END AS reached_at
         FROM ladders
         JOIN ladder_entries AS entry ON entry.ladder_id = ladders.id
         JOIN ranked_accounts AS ranked ON ranked.user_id = entry.user_id
             AND ranked.universe_id = ladders.universe_id
         JOIN player_scores AS score ON score.user_id = entry.user_id
         WHERE ladders.id = $1
     ) AS standing WHERE points > 0";

impl Database {
    /// Active permanent looks that can be awarded at their shop value.
    pub async fn season_cosmetics(&self) -> DbResult<Vec<serde_json::Value>> {
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                "SELECT code, name, price FROM cosmetics
            WHERE active AND price IS NOT NULL ORDER BY name, code",
                &[],
            )
            .await
            .map_err(text)?;
        Ok(rows
            .iter()
            .map(|row| {
                json!({
                    "code": row.get::<_, &str>("code"),
                    "name": row.get::<_, &str>("name"),
                    "price": row.get::<_, i32>("price")
                })
            })
            .collect())
    }

    /// Newest first. Cancelled ones only for staff.
    pub async fn seasons(&self, universe_id: i64, for_staff: bool) -> DbResult<Vec<SeasonRow>> {
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                &format!(
                    "{SEASON} WHERE ladders.universe_id = $1 AND ($2 OR ladders.cancelled_at IS NULL)
                     ORDER BY ladders.start_time DESC, ladders.id DESC LIMIT 100"
                ),
                &[&universe_id, &for_staff],
            )
            .await
            .map_err(text)?;
        rows.iter().map(season_row).collect()
    }

    /// The best `limit` of a season and the place of `viewer`. `None` if this
    /// universe has no such season.
    pub async fn season_standings(
        &self,
        universe_id: i64,
        season_id: i32,
        viewer: Option<i32>,
        limit: i64,
    ) -> DbResult<Option<SeasonStandings>> {
        let client = self.pool.get().await.map_err(text)?;
        let Some(row) = client
            .query_opt(
                &format!(
                    "{SEASON} WHERE ladders.id = $1 AND ladders.universe_id = $2
                     AND ladders.cancelled_at IS NULL"
                ),
                &[&season_id, &universe_id],
            )
            .await
            .map_err(text)?
        else {
            return Ok(None);
        };
        let season = season_row(&row)?;
        let rows = client
            .query(
                &format!(
                    "SELECT standing.user_id, standing.points, standing.rank,
                            standing.reward_dark_matter, standing.reward_cosmetic,
                            CASE WHEN ranked.user_id IS NOT NULL AND NOT account.leaderboard_hidden THEN account.username END
                                AS username
                     FROM (
                         SELECT user_id, score AS points, rank::BIGINT AS rank,
                                reward_dark_matter, reward_cosmetic
                         FROM ladder_entries
                         WHERE ladder_id = $1 AND rank IS NOT NULL AND $4::BOOLEAN
                         UNION ALL
                         SELECT user_id, points, rank, NULL, NULL
                         FROM ({LIVE_RANKING}) AS live WHERE NOT $4::BOOLEAN
                     ) AS standing
                     JOIN users AS account ON account.id = standing.user_id
                     LEFT JOIN ranked_accounts AS ranked ON ranked.user_id = standing.user_id
                     WHERE standing.rank <= $2 OR standing.user_id = $3
                     ORDER BY standing.rank"
                ),
                &[&season_id, &limit, &viewer, &season.ranking_is_final],
            )
            .await
            .map_err(text)?;
        let (mut top, mut own) = (Vec::new(), None);
        for row in &rows {
            let user_id: i32 = row.get("user_id");
            let standing = SeasonStandingRow {
                rank: row.get("rank"),
                score: row.get("points"),
                player: row
                    .get::<_, Option<String>>("username")
                    .map(|name| (user_id, name)),
                reward_dark_matter: row.get("reward_dark_matter"),
                reward_cosmetic: row.get("reward_cosmetic"),
            };
            if Some(user_id) == viewer {
                own = Some(standing.clone());
            }
            if standing.rank <= limit {
                top.push(standing);
            }
        }
        Ok(Some(SeasonStandings { season, top, own }))
    }

    /// Notes the scores at the start, freezes rankings at the end, and pays.
    pub async fn advance_seasons(&self) -> DbResult<SeasonRun> {
        let mut run = SeasonRun::default();
        let mut client = self.pool.get().await.map_err(text)?;
        // In maintenance a merge may have moved the players and not yet the
        // season.
        let open = client
            .query(
                "SELECT ladders.id FROM ladders
                 JOIN universes ON universes.id = ladders.universe_id
                 WHERE ladders.closed_at IS NULL AND ladders.cancelled_at IS NULL
                   AND ladders.start_time <= now() AT TIME ZONE 'UTC'
                   AND universes.state <> 'maintenance'
                 ORDER BY ladders.id",
                &[],
            )
            .await
            .map_err(text)?;
        for row in open {
            let season_id: i32 = row.get("id");
            // Whoever comes later starts from the score of that moment, and a
            // new account from nothing.
            client
                .execute(
                    "INSERT INTO ladder_entries (ladder_id, user_id, baseline)
                     SELECT ladders.id, ranked.user_id,
                            CASE WHEN account.created_at >= ladders.start_time THEN 0
                                 ELSE CASE ladders.category
                                          WHEN 'economy' THEN score.economy_score
                                          WHEN 'research' THEN score.research_score
                                          WHEN 'military' THEN score.military_score
                                          ELSE score.total_score END END
                     FROM ladders
                     JOIN universes ON universes.id=ladders.universe_id
                     JOIN ranked_accounts AS ranked ON ranked.universe_id = ladders.universe_id
                     JOIN users AS account ON account.id = ranked.user_id
                     JOIN player_scores AS score ON score.user_id = ranked.user_id
                     WHERE ladders.id = $1 AND ladders.closed_at IS NULL
                       AND (universes.season_id IS DISTINCT FROM ladders.id OR universes.season_price = 0
                            OR EXISTS (SELECT FROM season_passes sp
                                       WHERE sp.ladder_id=ladders.id AND sp.user_id=ranked.user_id))
                       AND NOT EXISTS (
                         SELECT 1 FROM ladder_entries AS known
                         WHERE known.ladder_id = ladders.id AND known.user_id = ranked.user_id)
                     ON CONFLICT DO NOTHING",
                    &[&season_id],
                )
                .await
                .map_err(text)?;
            if freeze(&mut client, season_id).await? {
                run.closed += 1;
            }
        }
        let owed = client
            .query(
                "SELECT entry.ladder_id, entry.user_id FROM ladder_entries AS entry
                 JOIN users ON users.id = entry.user_id
                 WHERE (entry.reward_dark_matter > 0 OR entry.reward_cosmetic IS NOT NULL) AND entry.reward_paid_at IS NULL
                   AND users.privacy_erased_at IS NULL
                 ORDER BY entry.ladder_id, entry.rank LIMIT $1",
                &[&REWARDS_AT_ONCE],
            )
            .await
            .map_err(text)?;
        for row in owed {
            let (season_id, user_id) = (row.get("ladder_id"), row.get("user_id"));
            match pay(&mut client, season_id, user_id).await {
                Ok(paid) => run.rewards_paid += u64::from(paid),
                Err(error) => {
                    run.failed += 1;
                    tracing::error!(season_id, user_id, %error, "season reward was not paid");
                }
            }
        }
        Ok(run)
    }
}

/// Stores the ranking of a season whose time is over. Once: the row is locked,
/// and a frozen one is not found again.
async fn freeze(client: &mut deadpool_postgres::Client, season_id: i32) -> DbResult<bool> {
    let transaction = client.transaction().await.map_err(text)?;
    let due = transaction
        .query_opt(
            "SELECT id FROM ladders
             WHERE id = $1 AND closed_at IS NULL AND cancelled_at IS NULL
               AND end_time <= now() AT TIME ZONE 'UTC'
             FOR UPDATE SKIP LOCKED",
            &[&season_id],
        )
        .await
        .map_err(text)?;
    if due.is_none() {
        return Ok(false);
    }
    transaction
        .execute(
            &format!(
                "UPDATE ladder_entries AS entry
                 SET score = live.points, rank = live.rank, updated_at = now(),
                     (reward_dark_matter, reward_cosmetic) = (
                         SELECT (step.value ->> 'darkMatter')::INTEGER, step.value ->> 'cosmetic'
                         FROM ladders,
                              jsonb_array_elements(ladders.rewards) WITH ORDINALITY AS step
                         WHERE ladders.id = $1 AND live.rank <= (step.value ->> 'toRank')::INTEGER
                         ORDER BY step.ordinality LIMIT 1)
                 FROM ({LIVE_RANKING}) AS live
                 WHERE entry.ladder_id = $1 AND entry.user_id = live.user_id"
            ),
            &[&season_id],
        )
        .await
        .map_err(text)?;
    // Staff who made the season, and their household, keep their place in it but
    // get nothing (ACT-023).
    transaction
        .execute(
            "UPDATE ladder_entries AS entry SET reward_dark_matter = NULL, reward_cosmetic = NULL FROM ladders
             WHERE ladders.id = $1 AND entry.ladder_id = $1 AND (entry.reward_dark_matter > 0 OR entry.reward_cosmetic IS NOT NULL)
               AND (same_household(ladders.created_by, entry.user_id)
                    OR same_household(ladders.approved_by, entry.user_id))",
            &[&season_id],
        )
        .await
        .map_err(text)?;
    transaction
        .execute(
            "INSERT INTO player_events (user_id, stat, source, amount)
             SELECT user_id, 'season_podiums', 'season:' || ladder_id, 1
             FROM ladder_entries WHERE ladder_id = $1 AND rank <= 3
             ON CONFLICT DO NOTHING",
            &[&season_id],
        )
        .await
        .map_err(text)?;
    transaction
        .execute(
            "UPDATE ladders SET closed_at = now() WHERE id = $1",
            &[&season_id],
        )
        .await
        .map_err(text)?;
    transaction.commit().await.map_err(text)?;
    Ok(true)
}

async fn pay(
    client: &mut deadpool_postgres::Client,
    season_id: i32,
    user_id: i32,
) -> DbResult<bool> {
    let transaction = client.transaction().await.map_err(text)?;
    let Some(universe_id) = lock_account(&transaction, user_id).await? else {
        return Ok(false);
    };
    let Some(entry) = transaction
        .query_opt(
            "UPDATE ladder_entries SET reward_paid_at = now()
             FROM ladders
             WHERE ladders.id = ladder_id AND ladder_id = $1 AND user_id = $2
               AND reward_paid_at IS NULL AND (reward_dark_matter > 0 OR reward_cosmetic IS NOT NULL)
             RETURNING COALESCE(reward_dark_matter,0) AS reward_dark_matter, reward_cosmetic, rank, ladders.name",
            &[&season_id, &user_id],
        )
        .await
        .map_err(text)?
    else {
        return Ok(false);
    };
    let amount: i32 = entry.get("reward_dark_matter");
    let (rank, name): (i32, String) = (entry.get("rank"), entry.get("name"));
    let cosmetic: Option<String> = entry.get("reward_cosmetic");
    let mut granted = false;
    if let Some(code) = &cosmetic {
        granted = crate::cosmetics::give_cosmetic(
            &transaction,
            user_id,
            code,
            "season",
            &season_id.to_string(),
        )
        .await
        .or_else(|error| match error {
            crate::PremiumShopError::Conflict("cosmetic_sold_out") => Ok(false),
            other => Err(other),
        })
        .map_err(text)?;
        if granted {
            transaction
                .execute(
                    "UPDATE ladder_entries SET reward_cosmetic_granted = TRUE
                WHERE ladder_id = $1 AND user_id = $2",
                    &[&season_id, &user_id],
                )
                .await
                .map_err(text)?;
        }
    }
    if amount > 0 {
        post_dark_matter(
            &transaction,
            universe_id,
            user_id,
            i64::from(amount),
            "season",
            &format!("season:{season_id}"),
        )
        .await?;
    }
    notify(
        &transaction,
        &NotificationInput {
            reference: Some(("season", season_id)),
            metadata: Some(json!({
                "event": "season_reward", "seasonId": season_id, "season": name,
                "rank": rank, "darkMatter": amount, "cosmetic": cosmetic, "cosmeticGranted":granted
            })),
            ..NotificationInput::of(user_id, "achievement_unlocked")
        },
    )
    .await
    .map_err(text)?;
    transaction.commit().await.map_err(text)?;
    Ok(true)
}

pub(crate) fn season_row(row: &Row) -> DbResult<SeasonRow> {
    let category: String = row.get("category");
    let basis: String = row.get("basis");
    Ok(SeasonRow {
        id: row.get("id"),
        universe_id: row.get("universe_id"),
        name: row.get("name"),
        description: row.get("description"),
        category: ScoreCategory::parse(&category)
            .ok_or_else(|| format!("unknown category {category}"))?,
        basis: SeasonBasis::parse(&basis).ok_or_else(|| format!("unknown basis {basis}"))?,
        rewards: row
            .try_get::<_, Json<Vec<SeasonReward>>>("rewards")
            .map_err(text)?
            .0,
        starts_at_unix: row.get("starts_at"),
        ends_at_unix: row.get("ends_at"),
        state: match row.get::<_, &str>("state") {
            "scheduled" => SeasonState::Scheduled,
            "running" => SeasonState::Running,
            "cancelled" => SeasonState::Cancelled,
            _ => SeasonState::Closed,
        },
        ranking_is_final: row.get("is_final"),
    })
}
