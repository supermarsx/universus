//! The Matrix: points from play and purchases, ten levels, one reward each.

use serde_json::{json, Value};
use tokio_postgres::{GenericClient, Transaction};

use super::{give_cosmetic, lock_player};
use crate::premium::start_effect;
use crate::promotions::{effect_item, lock_buyer, refuse_own_price};
use crate::{Database, PremiumShopError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixLevel {
    pub level: i32,
    /// Points needed.
    pub points: i64,
    pub cosmetic: Option<String>,
    pub booster: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixSource {
    /// visit, score or purchase.
    pub source: String,
    pub points: i32,
    pub per: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixProgress {
    pub points: i64,
    /// 0 before the first one.
    pub level: i32,
    pub next_level_at: Option<i64>,
    /// Whether today's visit is counted.
    pub visited_today: bool,
    pub levels: Vec<MatrixLevel>,
    /// Levels whose reward was taken.
    pub claimed: Vec<i32>,
    pub sources: Vec<MatrixSource>,
    /// Points by source.
    pub earned: Vec<(String, i64)>,
}

pub(crate) async fn read_levels(
    client: &(impl GenericClient + Sync),
) -> Result<Vec<MatrixLevel>, PremiumShopError> {
    Ok(client
        .query(
            "SELECT level, points, cosmetic_code, booster_code FROM matrix_levels ORDER BY level",
            &[],
        )
        .await?
        .iter()
        .map(|row| MatrixLevel {
            level: row.get("level"),
            points: row.get("points"),
            cosmetic: row.get("cosmetic_code"),
            booster: row.get("booster_code"),
        })
        .collect())
}

pub(crate) async fn read_sources(
    client: &(impl GenericClient + Sync),
) -> Result<Vec<MatrixSource>, PremiumShopError> {
    Ok(client
        .query(
            "SELECT source, points, per FROM matrix_sources ORDER BY source",
            &[],
        )
        .await?
        .iter()
        .map(|row| MatrixSource {
            source: row.get("source"),
            points: row.get("points"),
            per: row.get("per"),
        })
        .collect())
}

async fn total_points(
    client: &(impl GenericClient + Sync),
    user_id: i32,
) -> Result<i64, PremiumShopError> {
    Ok(client
        .query_one(
            "SELECT COALESCE(SUM(points), 0)::BIGINT AS total FROM matrix_progress
             WHERE user_id = $1",
            &[&user_id],
        )
        .await?
        .get("total"))
}

pub(crate) async fn matrix_level(
    client: &(impl GenericClient + Sync),
    user_id: i32,
) -> Result<i32, PremiumShopError> {
    Ok(client
        .query_one(
            "SELECT COALESCE(MAX(level), 0) AS level FROM matrix_levels
             WHERE points <= (SELECT COALESCE(SUM(points), 0) FROM matrix_progress
                              WHERE user_id = $1)",
            &[&user_id],
        )
        .await?
        .get("level"))
}

/// Points for Dark Matter paid. They are noted at the purchase, so that a
/// refund takes the same number whatever the settings are then.
pub(crate) async fn add_purchase_points(
    transaction: &Transaction<'_>,
    user_id: i32,
    purchase_id: i64,
    paid: i32,
) -> Result<(), PremiumShopError> {
    let points: i32 = transaction
        .query_one(
            "UPDATE premium_purchases
             SET matrix_points = LEAST(1000000000, COALESCE(
                 (SELECT ($2::BIGINT / per) * points FROM matrix_sources
                  WHERE source = 'purchase'), 0))::INTEGER
             WHERE id = $1 RETURNING matrix_points",
            &[&purchase_id, &i64::from(paid)],
        )
        .await?
        .get("matrix_points");
    if points > 0 {
        transaction
            .execute(
                "INSERT INTO matrix_progress AS held (user_id, source, points)
                 VALUES ($1, 'purchase', $2)
                 ON CONFLICT (user_id, source) DO UPDATE
                 SET points = held.points + EXCLUDED.points",
                &[&user_id, &i64::from(points)],
            )
            .await?;
    }
    Ok(())
}

/// Takes back the points of a purchase, and the cosmetics of the levels that
/// were reached only with them. Those levels can be claimed again. A booster
/// that has run cannot be taken back, so its level stays paid. The caller has
/// locked the player.
pub(crate) async fn take_purchase_points(
    transaction: &Transaction<'_>,
    user_id: i32,
    points: i64,
) -> Result<(), PremiumShopError> {
    if points <= 0 {
        return Ok(());
    }
    let before = total_points(transaction, user_id).await?;
    transaction
        .execute(
            "UPDATE matrix_progress SET points = GREATEST(0, points - $2)
             WHERE user_id = $1 AND source = 'purchase'",
            &[&user_id, &points],
        )
        .await?;
    let after = total_points(transaction, user_id).await?;
    transaction
        .execute(
            "WITH lost AS (
                 DELETE FROM matrix_claims AS claim USING matrix_levels AS step
                 WHERE claim.user_id = $1 AND step.level = claim.level
                   AND step.points > $2 AND step.points <= $3
                   AND claim.answer->'reward'->>'type' = 'cosmetic'
                 RETURNING claim.level::TEXT AS level
             )
             DELETE FROM player_cosmetics AS owned USING lost
             WHERE owned.user_id = $1 AND owned.source = 'matrix'
               AND owned.reference = lost.level",
            &[&user_id, &after, &before],
        )
        .await?;
    Ok(())
}

async fn check_matrix_plan(
    tx: &Transaction<'_>,
    user: i32,
    level: Option<i32>,
) -> Result<(), PremiumShopError> {
    let kind = if level.is_some() {
        "matrix_claim"
    } else {
        "matrix_visit"
    };
    let allowed: bool = tx
        .query_one(
            "SELECT CASE WHEN NOT is_bot THEN TRUE ELSE COALESCE(
           bot_society_planned(id,$2,bot_matrix_next(id)) AND
           (bot_matrix_next(id)->>'level')::integer IS NOT DISTINCT FROM $3::integer, FALSE)
         END FROM users WHERE id=$1",
            &[&user, &kind, &level],
        )
        .await?
        .get(0);
    if !allowed {
        return Err(PremiumShopError::Conflict("not_allowed"));
    }
    Ok(())
}

impl Database {
    pub async fn bot_matrix_plan(
        &self,
        turn: &crate::BotTurn,
    ) -> crate::DbResult<Option<crate::BotPlan>> {
        if !turn.capabilities.daily || turn.alert || turn.removing {
            return Ok(None);
        }
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let action: Option<Value> = client
            .query_one("SELECT bot_matrix_next($1)", &[&turn.user_id])
            .await
            .map_err(|e| e.to_string())?
            .get(0);
        Ok(action.map(|action| {
            let (kind, key) = if let Some(level) = action["level"].as_i64() {
                ("matrix_claim", format!("matrix-reward-{level}"))
            } else {
                (
                    "matrix_visit",
                    format!(
                        "matrix-visit-{}",
                        action["day"].as_str().unwrap_or_default()
                    ),
                )
            };
            crate::BotPlan {
                kind,
                key,
                action,
                why: "follow_the_signal",
            }
        }))
    }

    pub async fn matrix_progress(&self, user_id: i32) -> Result<MatrixProgress, PremiumShopError> {
        let client = self.cosmetic_client().await?;
        let levels = read_levels(&**client).await?;
        let sources = read_sources(&**client).await?;
        let rows = client
            .query(
                "SELECT source, points,
                        COALESCE(last_day = (clock_timestamp() AT TIME ZONE 'UTC')::DATE, FALSE)
                            AS today
                 FROM matrix_progress WHERE user_id = $1 ORDER BY source",
                &[&user_id],
            )
            .await?;
        let claimed = client
            .query(
                "SELECT level FROM matrix_claims WHERE user_id = $1 ORDER BY level",
                &[&user_id],
            )
            .await?;
        let earned: Vec<(String, i64)> = rows
            .iter()
            .map(|row| (row.get("source"), row.get("points")))
            .collect();
        let points = earned.iter().map(|(_, points)| points).sum();
        Ok(MatrixProgress {
            points,
            level: levels
                .iter()
                .filter(|level| level.points <= points)
                .map(|level| level.level)
                .max()
                .unwrap_or(0),
            next_level_at: levels
                .iter()
                .map(|level| level.points)
                .find(|needed| *needed > points),
            visited_today: rows.iter().any(|row| row.get("today")),
            levels,
            claimed: claimed.iter().map(|row| row.get("level")).collect(),
            sources,
            earned,
        })
    }

    /// Counts today's visit, once a day, and what the score has grown since
    /// the last one.
    pub async fn visit_matrix(&self, user_id: i32) -> Result<MatrixProgress, PremiumShopError> {
        {
            let mut client = self.cosmetic_client().await?;
            let transaction = client.transaction().await?;
            lock_player(&transaction, user_id).await?;
            check_matrix_plan(&transaction, user_id, None).await?;
            transaction
                .execute(
                    "INSERT INTO matrix_progress AS held (user_id, source, points, last_day)
                     SELECT $1, 'visit', points, (clock_timestamp() AT TIME ZONE 'UTC')::DATE
                     FROM matrix_sources WHERE source = 'visit'
                     ON CONFLICT (user_id, source) DO UPDATE
                     SET points = held.points + EXCLUDED.points, last_day = EXCLUDED.last_day
                     WHERE held.last_day IS NULL OR held.last_day < EXCLUDED.last_day",
                    &[&user_id],
                )
                .await?;
            // By the highest score so far: losing ships and building them again
            // gives nothing (the score falls when units are destroyed).
            transaction
                .execute(
                    "INSERT INTO matrix_progress AS held (user_id, source, points, measure)
                     SELECT $1, 'score', (score.total_score::BIGINT / rule.per) * rule.points,
                            score.total_score::BIGINT
                     FROM player_scores AS score
                     CROSS JOIN (SELECT points, per FROM matrix_sources WHERE source = 'score')
                         AS rule
                     WHERE score.user_id = $1 AND score.total_score > 0
                     ON CONFLICT (user_id, source) DO UPDATE
                     SET points = held.points + (
                             SELECT (EXCLUDED.measure / per - held.measure / per) * points
                             FROM matrix_sources WHERE source = 'score'),
                         measure = EXCLUDED.measure
                     WHERE EXCLUDED.measure > held.measure",
                    &[&user_id],
                )
                .await?;
            transaction.commit().await?;
        }
        self.matrix_progress(user_id).await
    }

    /// Takes the reward of a level that is reached. It is given once; asking
    /// again returns the first answer.
    pub async fn claim_matrix_level(
        &self,
        user_id: i32,
        level: i32,
    ) -> Result<Value, PremiumShopError> {
        let mut client = self.cosmetic_client().await?;
        let transaction = client.transaction().await?;
        lock_buyer(&transaction, user_id).await?;
        if let Some(claim) = transaction
            .query_opt(
                "SELECT answer FROM matrix_claims WHERE user_id = $1 AND level = $2",
                &[&user_id, &level],
            )
            .await?
        {
            return Ok(claim.get("answer"));
        }
        check_matrix_plan(&transaction, user_id, Some(level)).await?;
        let step = read_levels(&*transaction)
            .await?
            .into_iter()
            .find(|step| step.level == level)
            .ok_or(PremiumShopError::NotFound("level"))?;
        if total_points(&*transaction, user_id).await? < step.points {
            return Err(PremiumShopError::Conflict("level_not_reached"));
        }
        refuse_own_price(&transaction, user_id, "matrix", "").await?;
        let reward = match (&step.cosmetic, &step.booster) {
            (Some(code), _) => {
                let is_new =
                    give_cosmetic(&transaction, user_id, code, "matrix", &level.to_string())
                        .await?;
                json!({ "type": "cosmetic", "code": code, "alreadyOwned": !is_new })
            }
            (None, Some(code)) => {
                let item = effect_item(&transaction, code).await?;
                let ends_at = start_effect(&transaction, user_id, None, &item).await?;
                json!({ "type": "booster", "code": code, "endsAt": ends_at })
            }
            (None, None) => return Err(PremiumShopError::Conflict("no_reward")),
        };
        let answer = json!({ "level": level, "reward": reward });
        transaction
            .execute(
                "INSERT INTO matrix_claims (user_id, level, answer) VALUES ($1, $2, $3)",
                &[&user_id, &level, &answer],
            )
            .await?;
        transaction.commit().await?;
        Ok(answer)
    }
}
