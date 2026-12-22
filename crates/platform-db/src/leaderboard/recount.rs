//! Scores calculated from what players own (RNK-010).
//!
//! A score is changed whenever something is finished or lost. This adds up the
//! same thing from the start, by other means, and says where they differ.

use game_economy::Unit;
use game_leaderboard::RESOURCES_PER_POINT;

use super::text;
use crate::{Database, DbResult};

/// In resources, 1,000 to a point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreDifference {
    pub user_id: i32,
    /// `economy`, `research` or `military`.
    pub category: String,
    pub stored: i64,
    pub recounted: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreRecount {
    pub players: i64,
    pub differences: Vec<ScoreDifference>,
}

/// The latest checks, for staff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreCheckRow {
    pub checked_on: String,
    pub finished_at_unix: i64,
    pub players: i32,
    pub differences: i64,
}

impl Database {
    /// Buildings and research count what their finished orders cost, as when
    /// they were finished. Units count at their price wherever they are: on
    /// planets and moons (their columns are named like the units), in fleets
    /// and missiles on their way, and reserved for a trade. The ship that
    /// founded a colony is used up, not destroyed, and keeps its points.
    pub async fn recount_scores(&self, universe_id: Option<i64>) -> DbResult<ScoreRecount> {
        let (keys, prices): (Vec<&str>, Vec<i64>) = Unit::ALL
            .iter()
            .map(|unit| {
                let cost = unit.spec().cost;
                (unit.key(), cost.metal + cost.crystal + cost.deuterium)
            })
            .unzip();
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                "WITH price AS (
                         SELECT * FROM unnest($2::TEXT[], $3::BIGINT[]) AS price (unit, worth)
                     ), owned AS (
                         SELECT planet.user_id, 'economy' AS category,
                                (queue.metal_cost + queue.crystal_cost + queue.deuterium_cost)
                                    ::NUMERIC AS worth
                         FROM construction_queue AS queue
                         JOIN planets AS planet ON planet.id = queue.planet_id
                         WHERE queue.location_type = 'planet' AND queue.status = 'completed'
                         UNION ALL
                         SELECT moon.user_id, 'economy',
                                queue.metal_cost + queue.crystal_cost + queue.deuterium_cost
                         FROM construction_queue AS queue
                         JOIN moons AS moon ON moon.id = queue.moon_id
                         WHERE queue.location_type = 'moon' AND queue.status = 'completed'
                           AND moon.destroyed_at IS NULL
                         UNION ALL
                         SELECT user_id, 'research', metal_cost + crystal_cost + deuterium_cost
                         FROM research_queue WHERE status = 'completed'
                         UNION ALL
                         SELECT planets.user_id, 'military', held.amount::NUMERIC * price.worth
                         FROM planets
                         CROSS JOIN LATERAL jsonb_each_text(to_jsonb(planets)) AS held (unit, amount)
                         JOIN price USING (unit)
                         UNION ALL
                         SELECT moons.user_id, 'military', held.amount::NUMERIC * price.worth
                         FROM moons
                         CROSS JOIN LATERAL jsonb_each_text(to_jsonb(moons)) AS held (unit, amount)
                         JOIN price USING (unit)
                         WHERE moons.destroyed_at IS NULL
                         UNION ALL
                         SELECT fleets.user_id, 'military', ship.current_count * price.worth
                         FROM fleets
                         JOIN fleet_mission_ships AS ship ON ship.fleet_id = fleets.id
                         JOIN price ON price.unit = ship.ship_type
                         WHERE fleets.status IN ('outbound', 'holding', 'returning')
                         UNION ALL
                         SELECT attacker_id, 'military', missiles * price.worth
                         FROM missile_attacks JOIN price ON price.unit = 'interplanetary_missile'
                         WHERE status = 'in_flight'
                         UNION ALL
                         SELECT seller_id, 'military', small_cargo * price.worth
                         FROM market_listings JOIN price ON price.unit = 'small_cargo'
                         WHERE status = 'open'
                         UNION ALL
                         SELECT seller_id, 'military', large_cargo * price.worth
                         FROM market_listings JOIN price ON price.unit = 'large_cargo'
                         WHERE status = 'open'
                         UNION ALL
                         SELECT user_id, 'military', value * price.worth
                         FROM player_statistics JOIN price ON price.unit = 'colony_ship'
                         WHERE stat = 'colonies_founded'
                         UNION ALL
                         SELECT user_id, 'military', amount * price.worth
                         FROM player_events JOIN price ON price.unit = 'colony_ship'
                         WHERE stat = 'colonies_founded' AND processed_at IS NULL
                     ), recount AS (
                         SELECT user_id, category, SUM(worth) AS worth
                         FROM owned GROUP BY user_id, category
                     ), stored AS (
                         SELECT score.user_id, kind.category, kind.worth
                         FROM player_scores AS score
                         JOIN users ON users.id = score.user_id
                         CROSS JOIN LATERAL (VALUES
                             ('economy', score.economy_score::NUMERIC * $4::BIGINT
                                         + score.economy_remainder),
                             ('research', score.research_score::NUMERIC * $4::BIGINT
                                          + score.research_remainder),
                             ('military', score.military_score::NUMERIC * $4::BIGINT
                                          + score.military_remainder)
                         ) AS kind (category, worth)
                         WHERE $1::BIGINT IS NULL OR users.universe_id = $1
                     )
                     SELECT (SELECT COUNT(*) / 3 FROM stored) AS players, found.*
                     FROM (SELECT 1) AS always
                     LEFT JOIN (
                         SELECT stored.user_id, stored.category,
                                stored.worth::BIGINT AS stored,
                                COALESCE(recount.worth, 0)::BIGINT AS recounted
                         FROM stored LEFT JOIN recount USING (user_id, category)
                         WHERE stored.worth <> COALESCE(recount.worth, 0)
                     ) AS found ON TRUE
                     ORDER BY found.user_id, found.category",
                &[&universe_id, &keys, &prices, &RESOURCES_PER_POINT],
            )
            .await
            .map_err(text)?;
        Ok(ScoreRecount {
            players: rows.first().map_or(0, |row| row.get("players")),
            differences: rows
                .iter()
                .filter_map(|row| {
                    Some(ScoreDifference {
                        user_id: row.get::<_, Option<i32>>("user_id")?,
                        category: row.get("category"),
                        stored: row.get("stored"),
                        recounted: row.get("recounted"),
                    })
                })
                .collect(),
        })
    }

    /// The nightly check: once a day, kept for six months. Returns `None` if
    /// today's exists. It reports and corrects nothing.
    pub async fn check_scores(&self) -> DbResult<Option<ScoreRecount>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let done = client
            .query_opt(
                "SELECT id FROM score_checks WHERE checked_on = (now() AT TIME ZONE 'UTC')::DATE",
                &[],
            )
            .await
            .map_err(text)?;
        if done.is_some() {
            return Ok(None);
        }
        let recount = self.recount_scores(None).await?;
        let transaction = client.transaction().await.map_err(text)?;
        let Some(check) = transaction
            .query_opt(
                "INSERT INTO score_checks (checked_on, players)
                 VALUES ((now() AT TIME ZONE 'UTC')::DATE, $1)
                 ON CONFLICT (checked_on) DO NOTHING RETURNING id",
                &[&i32::try_from(recount.players).unwrap_or(i32::MAX)],
            )
            .await
            .map_err(text)?
        else {
            return Ok(None);
        };
        for found in &recount.differences {
            transaction
                .execute(
                    "INSERT INTO score_check_differences
                         (check_id, user_id, category, stored, recounted)
                     SELECT $1, id, $3, $4::BIGINT, $5::BIGINT FROM users
                     WHERE id = $2 AND privacy_erased_at IS NULL",
                    &[
                        &check.get::<_, i64>("id"),
                        &found.user_id,
                        &found.category,
                        &found.stored,
                        &found.recounted,
                    ],
                )
                .await
                .map_err(text)?;
        }
        transaction
            .execute(
                "DELETE FROM score_checks
                 WHERE checked_on < (now() AT TIME ZONE 'UTC')::DATE - INTERVAL '6 months'",
                &[],
            )
            .await
            .map_err(text)?;
        transaction.commit().await.map_err(text)?;
        Ok(Some(recount))
    }

    pub async fn score_checks(&self) -> DbResult<Vec<ScoreCheckRow>> {
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                "SELECT checked_on::TEXT AS checked_on, players,
                        EXTRACT(EPOCH FROM finished_at)::BIGINT AS finished_at,
                        (SELECT COUNT(*) FROM score_check_differences
                         WHERE check_id = score_checks.id) AS differences
                 FROM score_checks ORDER BY id DESC LIMIT 31",
                &[],
            )
            .await
            .map_err(text)?;
        Ok(rows
            .iter()
            .map(|row| ScoreCheckRow {
                checked_on: row.get("checked_on"),
                finished_at_unix: row.get("finished_at"),
                players: row.get("players"),
                differences: row.get("differences"),
            })
            .collect())
    }

    /// Differences found by the latest check in one universe.
    pub async fn latest_score_differences(
        &self,
        universe_id: i64,
    ) -> DbResult<Vec<ScoreDifference>> {
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                "SELECT found.user_id, found.category, found.stored::BIGINT AS stored,
                        found.recounted::BIGINT AS recounted
                 FROM score_check_differences AS found
                 JOIN users ON users.id = found.user_id
                 WHERE found.check_id = (SELECT MAX(id) FROM score_checks)
                   AND users.universe_id = $1
                 ORDER BY abs(found.stored - found.recounted) DESC, found.user_id LIMIT 200",
                &[&universe_id],
            )
            .await
            .map_err(text)?;
        Ok(rows
            .iter()
            .map(|row| ScoreDifference {
                user_id: row.get("user_id"),
                category: row.get("category"),
                stored: row.get("stored"),
                recounted: row.get("recounted"),
            })
            .collect())
    }
}
