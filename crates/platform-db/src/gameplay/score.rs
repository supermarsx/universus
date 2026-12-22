//! Player score and profile reads.

use game_economy::Unit;
use tokio_postgres::Transaction;

use super::types::{
    map_write_db_error, parse_optional_id, GameplayCompletionKind, GameplayProfileMetaRow,
    GameplayScoreRow, GameplayWriteError,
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

/// Resources that earn one point.
const RESOURCES_PER_POINT: i128 = 1_000;

/// Adds `resources` spent on finished work to a player's score, or takes them
/// back if negative. Returns the change in points. What does not fill a point
/// is remembered, so spending and losing the same amount cancel out exactly.
///
/// Locks the player's score row until the transaction ends. A transaction that
/// changes several players must go through them in the order of their ids.
pub async fn change_score(
    transaction: &Transaction<'_>,
    user_id: i32,
    kind: GameplayCompletionKind,
    resources: i128,
) -> Result<i64, GameplayWriteError> {
    let category = match kind {
        GameplayCompletionKind::Building => "economy",
        GameplayCompletionKind::Research => "research",
        GameplayCompletionKind::Shipyard => "military",
    };
    transaction
        .execute(
            "INSERT INTO player_scores (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING",
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    let row = transaction
        .query_one(
            &format!(
                "SELECT total_score, {category}_score AS score, {category}_remainder AS remainder
                 FROM player_scores WHERE user_id = $1 FOR UPDATE"
            ),
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    let score = row.get::<_, i64>("score");
    let (new_score, remainder) = add_resources_to_score(score, row.get("remainder"), resources);
    let change = new_score.saturating_sub(score);
    let total = row
        .get::<_, i64>("total_score")
        .saturating_add(change)
        .max(0);
    transaction
        .execute(
            &format!(
                "UPDATE player_scores
                 SET total_score = $2, {category}_score = $3, {category}_remainder = $4,
                     last_updated = now()
                 WHERE user_id = $1"
            ),
            &[&user_id, &total, &new_score, &remainder],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(change)
}

/// Lowers a player's score for units that were destroyed, by what they gave
/// when they were built (D14). Returns the change in points, 0 or negative.
///
/// Call it in the transaction that removes the units, once for each side of a
/// battle, in the order of the players' ids.
pub async fn lower_score_for_units(
    transaction: &Transaction<'_>,
    user_id: i32,
    destroyed: &[(Unit, i64)],
) -> Result<i64, GameplayWriteError> {
    let mut resources = 0_i128;
    for (unit, count) in destroyed {
        if *count < 0 {
            return Err(GameplayWriteError::Invalid(format!(
                "negative number of destroyed units: {unit}"
            )));
        }
        let cost = unit.spec().cost;
        resources +=
            (i128::from(cost.metal) + i128::from(cost.crystal) + i128::from(cost.deuterium))
                * i128::from(*count);
    }
    if resources == 0 {
        return Ok(0);
    }
    change_score(
        transaction,
        user_id,
        GameplayCompletionKind::Shipyard,
        -resources,
    )
    .await
}

fn add_resources_to_score(score: i64, remainder: i32, resources: i128) -> (i64, i32) {
    let highest = i128::from(i64::MAX) * RESOURCES_PER_POINT + RESOURCES_PER_POINT - 1;
    let spent = (i128::from(score) * RESOURCES_PER_POINT + i128::from(remainder))
        .saturating_add(resources)
        .clamp(0, highest);
    (
        (spent / RESOURCES_PER_POINT) as i64,
        (spent % RESOURCES_PER_POINT) as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn losing_units_takes_back_exactly_what_they_gave() {
        // Three satellites of 2,500 built one by one, then lost together.
        let mut state = (7, 300);
        for _ in 0..3 {
            state = add_resources_to_score(state.0, state.1, 2_500);
        }
        assert_eq!(state, (14, 800));
        assert_eq!(add_resources_to_score(state.0, state.1, -7_500), (7, 300));
    }

    #[test]
    fn a_score_stays_within_its_column() {
        assert_eq!(add_resources_to_score(3, 0, -10_000), (0, 0));
        assert_eq!(
            add_resources_to_score(i64::MAX, 999, i128::from(i64::MAX)),
            (i64::MAX, 999)
        );
    }
}
