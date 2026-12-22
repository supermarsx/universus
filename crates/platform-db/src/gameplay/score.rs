//! Player score and profile reads.

use tokio_postgres::Transaction;

use super::types::{
    map_process_db_error, parse_optional_id, GameplayCompletionKind, GameplayProfileMetaRow,
    GameplayScoreRow,
};
use crate::{Database, DbResult};

impl Database {
    pub async fn gameplay_score_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Option<GameplayScoreRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT user_id::TEXT AS user_id,
                        total_score::BIGINT AS total_score,
                        economy_score::BIGINT AS economy_score,
                        research_score::BIGINT AS research_score,
                        military_score::BIGINT AS military_score
                 FROM player_scores
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| GameplayScoreRow {
            user_id: row.get("user_id"),
            total_score: row.get("total_score"),
            economy_score: row.get("economy_score"),
            research_score: row.get("research_score"),
            military_score: row.get("military_score"),
        }))
    }

    pub async fn gameplay_profile_meta_for_user(
        &self,
        user_id: &str,
    ) -> DbResult<Option<GameplayProfileMetaRow>> {
        let Some(user_id) = parse_optional_id(user_id) else {
            return Ok(None);
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                "SELECT
                    (1 + (
                        SELECT COUNT(*) FROM player_scores other
                        WHERE other.total_score > score.total_score
                    ))::BIGINT AS rank,
                    alliance.tag AS alliance_tag
                 FROM users account
                 JOIN player_scores score ON score.user_id = account.id
                 LEFT JOIN alliances alliance ON alliance.id = account.alliance_id
                 WHERE account.id = $1",
                &[&user_id],
            )
            .await
            .map(|row| {
                row.map(|row| GameplayProfileMetaRow {
                    rank: row.get("rank"),
                    alliance_tag: row.get("alliance_tag"),
                })
            })
            .map_err(|error| error.to_string())
    }
}

pub(crate) fn queue_score_delta(row: &tokio_postgres::Row) -> i64 {
    let spent = i128::from(row.get::<_, i64>("metal_cost"))
        + i128::from(row.get::<_, i64>("crystal_cost"))
        + i128::from(row.get::<_, i64>("deuterium_cost"));
    (spent.max(0) / 1_000).min(i128::from(i64::MAX)) as i64
}

pub(crate) async fn apply_score_delta(
    transaction: &Transaction<'_>,
    user_id: i32,
    kind: GameplayCompletionKind,
    score_delta: i64,
) -> DbResult<()> {
    let score_column = match kind {
        GameplayCompletionKind::Building => "economy_score",
        GameplayCompletionKind::Research => "research_score",
        GameplayCompletionKind::Shipyard => "military_score",
    };
    transaction
        .execute(
            &format!(
                "INSERT INTO player_scores
                    (user_id, total_score, {score_column}, last_updated)
                 VALUES ($1, $2, $2, now())
                 ON CONFLICT (user_id) DO UPDATE
                 SET total_score = LEAST(
                        9223372036854775807::NUMERIC,
                        player_scores.total_score::NUMERIC + EXCLUDED.total_score
                     )::BIGINT,
                     {score_column} = LEAST(
                        9223372036854775807::NUMERIC,
                        player_scores.{score_column}::NUMERIC + EXCLUDED.{score_column}
                     )::BIGINT,
                     last_updated = now()"
            ),
            &[&user_id, &score_delta],
        )
        .await
        .map(|_| ())
        .map_err(map_process_db_error)
}
