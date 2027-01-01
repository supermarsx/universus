//! Rankings and what others see of a player (RNK-001 to RNK-010).
//!
//! PostgreSQL calculates every order from `player_scores`. A cache may keep an
//! order, which is only who stands where, with the snapshot it was read in.
//! Names and scores always come from here, and an order that is not current any
//! more is not used, so the answer is the same with and without a cache.

mod recount;

pub use recount::*;

use game_leaderboard::{page_of_rank, Board, ScoreCategory, MAX_PAGE_SIZE};
use tokio_postgres::{IsolationLevel, Row};

use crate::achievements::badge_row;
use crate::cached::{Cached, Transaction};
use crate::{BadgeRow, Database, DbResult};

/// Shared population for personal position and universe achievement rates.
/// Requires `users AS player`; the caller scopes that player to the viewer's universe.
const ACTIVE_PLAYER: &str = "COALESCE(player.account_status, 'active') = 'active'
     AND player.deleted_at IS NULL AND NOT player.is_banned
     AND player.privacy_erased_at IS NULL AND NOT player.privacy_erasure_pending
     AND NOT player.privacy_restriction_active
     AND NOT EXISTS (SELECT 1 FROM account_suspensions AS ban
         WHERE ban.user_id = player.id AND ban.is_active
           AND ban.lifted_at IS NULL AND ban.expires_at IS NULL)
     AND EXISTS (SELECT 1 FROM planets AS planet
         WHERE planet.user_id = player.id AND planet.universe_id = player.universe_id)";
const HUMAN_PLAYER: &str = "NOT player.is_bot
     AND NOT EXISTS (SELECT 1 FROM generated_bots WHERE user_id = player.id)";

pub(crate) fn achievement_population() -> String {
    format!("{ACTIVE_PLAYER} AND {HUMAN_PLAYER}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RankingQuery {
    pub universe_id: i64,
    pub board: Board,
    pub category: ScoreCategory,
    /// From 1. `None` is the page with the viewer, or the first one.
    pub page: Option<i64>,
    pub page_size: i64,
    /// Whose own place to add; on the alliance board that of the alliance.
    pub viewer: Option<i32>,
}

/// Points per category in the order of [`ScoreCategory::ALL`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scores {
    pub total: i64,
    pub economy: i64,
    pub research: i64,
    pub military: i64,
}

impl Scores {
    pub const fn get(&self, category: ScoreCategory) -> i64 {
        match category {
            ScoreCategory::Total => self.total,
            ScoreCategory::Economy => self.economy,
            ScoreCategory::Research => self.research,
            ScoreCategory::Military => self.military,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankingEntry {
    pub rank: i64,
    /// Of the player or the alliance.
    pub id: i32,
    pub name: String,
    pub avatar: Option<String>,
    pub staff_badge: Option<String>,
    /// Of an alliance its own, of a player that of the alliance.
    pub alliance: Option<(i32, String)>,
    pub scores: Scores,
    /// Rank in the last daily snapshot before today.
    pub previous_rank: Option<i32>,
    pub on_vacation: bool,
    /// Only of an alliance.
    pub members: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankingPage {
    pub entries: Vec<RankingEntry>,
    pub page: i64,
    pub total: i64,
    /// `None` if the viewer is not ranked.
    pub own_rank: Option<i64>,
}

/// Everybody who is ranked, best first, and the moment for which that is true.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankingOrder {
    pub snapshot: String,
    pub ids: Vec<i32>,
}

/// Part of an order that a cache returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedRanking {
    pub snapshot: String,
    pub total: i64,
    /// Rank of the viewer, or of their alliance.
    pub own_rank: Option<i64>,
    pub page: i64,
    pub ids: Vec<i32>,
}

/// Where a player stands in each category; ranks are `None` if not ranked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerStanding {
    pub scores: Scores,
    pub ranks: [Option<i64>; 4],
}

/// What any player of the universe may see (RNK-009). Nothing private belongs
/// in here: no address, no sign-in time and no location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerProfileRow {
    pub bio: String,
    pub profile_flag: Option<String>,
    pub id: i32,
    pub username: String,
    pub avatar: Option<String>,
    pub staff_badge: Option<String>,
    pub alliance: Option<(i32, String, String)>,
    pub on_vacation: bool,
    pub standing: PlayerStanding,
    pub achievement_points: i64,
    pub achievements_earned: i64,
    pub recent_achievements: Vec<serde_json::Value>,
    /// All public badges, a hand-picked set, or none.
    pub badges: Vec<BadgeRow>,
}

/// The player's own account, for `/api/users/me`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnAccountRow {
    pub galaxy_shape: String,
    pub quick_start: serde_json::Value,
    pub review_mode: String,
    pub can_review_player: bool,
    pub can_review_chat: bool,
    pub badge_visibility: String,
    pub combat_styles: serde_json::Value,
    pub visual_styles: serde_json::Value,
    pub id: i32,
    pub universe_id: i64,
    pub username: String,
    pub avatar: Option<String>,
    pub email: String,
    pub dark_matter: i64,
    /// Column of `research` and level.
    pub research: serde_json::Value,
}

/// One day of the history of a player or an alliance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankingDay {
    pub day: String,
    pub scores: Scores,
    pub ranks: [Option<i32>; 4],
}

/// `id`, `points` and `rank` of everybody on a board; `$1` is the universe.
/// Equal scores: who reached the score first is first (RNK-005).
fn order_sql(board: Board, category: ScoreCategory) -> String {
    let category = category.key();
    match board {
        Board::Players => format!(
            "SELECT score.user_id AS id,
                    ROW_NUMBER() OVER (ORDER BY score.{category}_score DESC,
                                       score.{category}_reached_at, score.user_id) AS rank
             FROM leaderboard_accounts AS ranked
             JOIN player_scores AS score ON score.user_id = ranked.user_id
             WHERE ranked.universe_id = $1"
        ),
        // All members count, whether they are ranked themselves or not (RNK-004).
        Board::Alliances => format!(
            "SELECT alliance.id,
                    ROW_NUMBER() OVER (ORDER BY SUM(score.{category}_score) DESC,
                                       MAX(score.{category}_reached_at), alliance.id) AS rank
             FROM alliances AS alliance
             JOIN users AS founder ON founder.id = alliance.founder_id
             JOIN alliance_members AS member ON member.alliance_id = alliance.id
             JOIN player_scores AS score ON score.user_id = member.user_id
             WHERE founder.universe_id = $1 AND alliance.disbanded_at IS NULL
             GROUP BY alliance.id"
        ),
    }
}

impl Database {
    /// Resolve the viewer's own universe rather than trusting a request parameter.
    pub async fn honor_board(
        &self,
        viewer: i32,
        bandits: bool,
        page: Option<i64>,
    ) -> DbResult<serde_json::Value> {
        let client = self.pool.get().await.map_err(text)?;
        let row = client.query_one(
            "WITH rules AS MATERIALIZED (
                 SELECT u.universe_id, c.*, u.honor_points FROM users u
                 CROSS JOIN LATERAL combat_policy(u.universe_id) c
                 WHERE u.id = $1 AND u.privacy_erased_at IS NULL
             ), ranked AS MATERIALIZED (
                 SELECT u.id, u.username, u.honor_points,
                        ROW_NUMBER() OVER (ORDER BY CASE WHEN $2 THEN u.honor_points ELSE -u.honor_points END, u.id) AS place
                 FROM rules r JOIN leaderboard_accounts a ON a.universe_id = r.universe_id
                 JOIN users u ON u.id = a.user_id
                 WHERE r.honor_enabled AND NOT u.is_bot
                   AND CASE WHEN $2 THEN u.honor_points <= -r.bandit_threshold ELSE u.honor_points > 0 END
             ), totals AS (
                 SELECT COUNT(*) AS n, MAX(place) FILTER (WHERE id = $1) AS own FROM ranked
             ), summary AS (
                 SELECT *, (n+$4::bigint-1)/$4 AS pages,
                     GREATEST(1, LEAST((n+$4-1)/$4, COALESCE($3::bigint,(own-1)/$4+1,1))) AS page
                 FROM totals
             )
             SELECT jsonb_build_object(
                 'scope','players','category',CASE WHEN $2 THEN 'bandit' ELSE 'honor' END,
                 'page',s.page,'pages',s.pages,'total',s.n,'pageSize',$4,'ownRank',s.own,
                 'honorEnabled',r.honor_enabled,'honorRatio',r.honor_ratio,'honorCap',r.honor_cap,
                 'banditThreshold',r.bandit_threshold,'honorPoints',CASE WHEN r.honor_enabled THEN r.honor_points END,
                 'entries',COALESCE((SELECT jsonb_agg(jsonb_build_object(
                      'id', id, 'name', username, 'rank', place, 'points', honor_points) ORDER BY place)
                    FROM ranked WHERE place > (s.page-1)*$4 AND place <= s.page*$4),'[]'::jsonb)
             ) FROM rules r CROSS JOIN summary s",
            &[&viewer, &bandits, &page, &game_leaderboard::PAGE_SIZE],
        ).await.map_err(text)?;
        Ok(row.get(0))
    }

    pub async fn honor_enabled(&self, user: &str) -> DbResult<bool> {
        let id = user.parse::<i32>().map_err(text)?;
        let client = self.pool.get().await.map_err(text)?;
        client.query_one("SELECT c.honor_enabled FROM users u CROSS JOIN LATERAL combat_policy(u.universe_id) c WHERE u.id=$1", &[&id]).await.map(|row| row.get(0)).map_err(text)
    }

    /// The caller's private position among people playing in their universe.
    /// Includes players with planets even without a score row. Use the same tie-break as the board, with
    /// missing scores behind recorded zeroes and then ordered by account id.
    pub async fn personal_ranking(
        &self,
        user_id: &str,
        category: ScoreCategory,
    ) -> DbResult<Option<(i64, i64)>> {
        let user_id = user_id.parse::<i32>().map_err(text)?;
        let key = category.key();
        let client = self.pool.get().await.map_err(text)?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT 1 + COUNT(*) FILTER (
                         WHERE COALESCE(score.{key}_score, 0) > COALESCE(mine.{key}_score, 0)
                            OR (COALESCE(score.{key}_score, 0) = COALESCE(mine.{key}_score, 0)
                                AND (COALESCE(score.{key}_reached_at, 'infinity'), player.id)
                                  < (COALESCE(mine.{key}_reached_at, 'infinity'), viewer.id))
                     ) AS position, COUNT(*) AS total
                     FROM users AS viewer
                     LEFT JOIN player_scores AS mine ON mine.user_id = viewer.id
                     JOIN users AS player ON player.universe_id = viewer.universe_id
                     LEFT JOIN player_scores AS score ON score.user_id = player.id
                     WHERE viewer.id = $1
                       AND {ACTIVE_PLAYER}
                       AND NOT player.leaderboard_hidden
                       AND (({HUMAN_PLAYER}) OR player.universe_id IN (SELECT universe_id FROM bot_leaderboard_worlds))
                     HAVING BOOL_OR(player.id = $1)"
                ),
                &[&user_id],
            )
            .await
            .map_err(text)?;
        Ok(row.map(|row| (row.get("position"), row.get("total"))))
    }

    /// A page of a ranking, calculated now.
    pub async fn ranking_page(&self, query: &RankingQuery) -> DbResult<RankingPage> {
        let size = query.page_size.clamp(1, MAX_PAGE_SIZE);
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = read_only(&mut client).await?;
        let own_id = own_id(&transaction, query).await?;
        let row = transaction
            .query_one(
                &format!(
                    "WITH board AS MATERIALIZED ({order}),
                     summary AS MATERIALIZED (
                         SELECT COUNT(*) AS total,
                                MAX(rank) FILTER (WHERE id = $2::INTEGER) AS own_rank FROM board
                     ),
                     wanted AS (
                         SELECT GREATEST(COALESCE($3::BIGINT, (own_rank - 1) / $4 + 1, 1), 1)
                             AS page
                         FROM summary
                     )
                     SELECT summary.total, summary.own_rank, wanted.page,
                            ARRAY(SELECT id FROM board
                                  WHERE rank > (wanted.page - 1) * $4
                                    AND rank <= wanted.page * $4
                                  ORDER BY rank) AS ids
                     FROM summary, wanted",
                    order = order_sql(query.board, query.category)
                ),
                &[
                    &query.universe_id,
                    &own_id,
                    &page_in_range(query.page),
                    &size,
                ],
            )
            .await
            .map_err(text)?;
        let page = row.get("page");
        let ids: Vec<i32> = row.get("ids");
        Ok(RankingPage {
            entries: entries(&transaction, query, &ids, (page - 1) * size).await?,
            page,
            total: row.get("total"),
            own_rank: row.get("own_rank"),
        })
    }

    /// The same page from a cached order, or `None` if that is out of date.
    pub async fn ranking_page_from_cache(
        &self,
        query: &RankingQuery,
        cached: &CachedRanking,
    ) -> DbResult<Option<RankingPage>> {
        let size = query.page_size.clamp(1, MAX_PAGE_SIZE);
        let client = self.pool.get().await.map_err(text)?;
        // Validate and hydrate under a single statement snapshot. An empty
        // page still needs validation, but has no entries to fetch.
        let entries = if cached.ids.is_empty() {
            let current: bool = client
                .query_one(
                    "SELECT ranking_order_is_current($1::TEXT::PG_SNAPSHOT)",
                    &[&cached.snapshot],
                )
                .await
                .map_err(text)?
                .get(0);
            if !current {
                return Ok(None);
            }
            Vec::new()
        } else {
            let rows = client
                .query(&entry_sql(query, true), &[&cached.ids, &cached.snapshot])
                .await
                .map_err(text)?;
            read_entries(&rows, (cached.page - 1) * size)
        };
        // Never a hole: an id without a row was not from this database.
        if entries.len() != cached.ids.len() {
            return Ok(None);
        }
        Ok(Some(RankingPage {
            entries,
            page: cached.page,
            total: cached.total,
            own_rank: cached.own_rank,
        }))
    }

    /// The whole order, for a cache.
    pub async fn ranking_order(
        &self,
        universe_id: i64,
        board: Board,
        category: ScoreCategory,
    ) -> DbResult<RankingOrder> {
        let client = self.pool.get().await.map_err(text)?;
        let row = client
            .query_one(
                &format!(
                    "SELECT pg_current_snapshot()::TEXT AS snapshot,
                            ARRAY(SELECT id FROM ({}) AS board ORDER BY rank) AS ids",
                    order_sql(board, category)
                ),
                &[&universe_id],
            )
            .await
            .map_err(text)?;
        Ok(RankingOrder {
            snapshot: row.get("snapshot"),
            ids: row.get("ids"),
        })
    }

    /// On the alliance board the own place is that of the alliance.
    pub async fn own_ranking_id(&self, query: &RankingQuery) -> DbResult<Option<i32>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = read_only(&mut client).await?;
        own_id(&transaction, query).await
    }

    /// Scores and ranks of one player, by one look at the universe.
    pub async fn player_standing(&self, user_id: i32) -> DbResult<Option<PlayerStanding>> {
        let client = self.pool.get().await.map_err(text)?;
        let row = client
            .query_opt(&STANDING_SQL, &[&user_id])
            .await
            .map_err(text)?;
        Ok(row.as_ref().map(read_standing))
    }

    /// Only the signed-in player's own public card. The inner error is safe
    /// to show, whereas database failures are internal.
    pub async fn update_player_bio(
        &self,
        user_id: i32,
        input: &str,
        flag: Option<&str>,
    ) -> DbResult<Result<String, String>> {
        // XP is a private-use code for the game's pirate flag.
        const FLAGS: &str = "XP AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";
        if let Some(code) = flag {
            if !code.is_empty()
                && !FLAGS
                    .split_ascii_whitespace()
                    .any(|allowed| allowed == code)
            {
                return Ok(Err("Invalid profile flag".into()));
            }
        }
        let bio = match game_messaging::check_profile_text(input, 5_000) {
            Ok(bio) => bio,
            Err(error) => return Ok(Err(error)),
        };
        let client = self.pool.get().await.map_err(text)?;
        let changed = client
            .execute(
                "UPDATE users SET bio = $2,
                 profile_flag = NULLIF(COALESCE($3::text, profile_flag), '')
                 WHERE id = $1 AND account_status = 'active'
               AND NOT is_banned AND NOT privacy_erasure_pending
               AND NOT privacy_restriction_active AND privacy_erased_at IS NULL
               AND deleted_at IS NULL",
                &[&user_id, &bio, &flag],
            )
            .await
            .map_err(text)?;
        Ok(if changed == 1 {
            Ok(bio)
        } else {
            Err("No such player".to_string())
        })
    }

    /// `None` for an account of another universe and for one that is erased,
    /// being erased, deleted or restricted. The player always sees the own one.
    pub async fn player_profile(
        &self,
        universe_id: i64,
        user_id: i32,
        viewer: i32,
    ) -> DbResult<Option<PlayerProfileRow>> {
        Ok(self
            .player_profile_for_viewer(universe_id, user_id, viewer, false)
            .await?
            .map(|(profile, _)| profile))
    }

    /// Keep a reader's private references separate from the public profile.
    /// Both reads share the same snapshot of the target's visibility.
    pub async fn player_profile_for_viewer(
        &self,
        universe_id: i64,
        user_id: i32,
        viewer: i32,
        include_reports: bool,
    ) -> DbResult<Option<(PlayerProfileRow, Vec<serde_json::Value>)>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = read_only(&mut client).await?;
        let Some(row) = transaction
            .query_opt(
                "SELECT account.id, account.username, account.bio, account.profile_flag,
                    visible_staff_badge(account.id, 'profile') AS staff_badge,
                    (SELECT cosmetic_code FROM player_cosmetics
                     WHERE user_id = account.id AND kind = 'avatar' AND worn) AS avatar, account.vacation_mode,
                        alliance.id AS alliance_id, alliance.tag, alliance.name,
                        COALESCE(earned.points, 0) AS points, COALESCE(earned.number, 0) AS number,
                        ARRAY(SELECT jsonb_strip_nulls(jsonb_build_object('code', a.code, 'name', a.name, 'points', mine.points,
                                                   'art', a.art, 'names', (SELECT jsonb_object_agg(key, value -> 'name')
                                                       FROM jsonb_each(a.translations) WHERE value ? 'name')))
                              FROM user_achievements mine JOIN achievements a ON a.id=mine.achievement_id
                              WHERE mine.user_id=account.id AND mine.unlocked_at IS NOT NULL
                                AND a.is_active AND NOT a.is_secret
                                AND (account.badge_visibility='auto' OR (account.badge_visibility='selected'
                                    AND a.badge_id IN (SELECT badge_id FROM shown_player_badges(account.id))))
                              ORDER BY mine.unlocked_at DESC, a.id DESC) AS recent
                 FROM users AS account
                 LEFT JOIN alliance_members AS member ON member.user_id = account.id
                 LEFT JOIN alliances AS alliance
                     ON alliance.id = member.alliance_id AND alliance.disbanded_at IS NULL
                 LEFT JOIN LATERAL (
                     SELECT SUM(points)::BIGINT AS points, COUNT(*) AS number
                     FROM user_achievements
                     WHERE user_id = account.id AND unlocked_at IS NOT NULL
                 ) AS earned ON TRUE
                 WHERE account.id = $1 AND account.universe_id = $2
                   AND account.privacy_erased_at IS NULL
                   AND (account.id = $3 OR (
                       NOT account.privacy_erasure_pending
                       AND NOT account.privacy_restriction_active
                       AND account.deleted_at IS NULL
                       AND account.account_status IS DISTINCT FROM 'deleted'))",
                &[&user_id, &universe_id, &viewer],
            )
            .await
            .map_err(text)?
        else {
            return Ok(None);
        };
        // Only after visibility is established, pipeline the independent
        // details in the same repeatable-read snapshot. Never issue an intel
        // query on public-only requests or when viewing one's own profile.
        const BADGES: &str = "SELECT badges.id, badges.code, badges.name, badges.description,
                        EXTRACT(EPOCH FROM mine.earned_at)::BIGINT AS earned_at, mine.display_slot,
                        TRUE AS public_badge, NULL::TEXT AS badge_visibility
                 FROM shown_player_badges($1) AS mine JOIN badges ON badges.id = mine.badge_id
                 ORDER BY mine.display_slot, mine.earned_at DESC, badges.id";
        const REPORTS: &str = "SELECT jsonb_build_object('id',r.id,'createdAt',EXTRACT(EPOCH FROM r.created_at)::BIGINT,
                          'targetKind',r.target_kind,'galaxy',r.target_galaxy,
                          'system',r.target_system,'position',r.target_position)
                 FROM espionage_reports r
                 JOIN users spy ON spy.id=r.spy_id AND spy.universe_id=r.universe_id
                 WHERE r.universe_id=$1 AND r.spy_id=$2 AND r.target_owner_id=$3
                 ORDER BY r.created_at DESC, r.id DESC LIMIT 10";
        let args: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[&user_id];
        let badges_query = (BADGES, args);
        let standing_query = (STANDING_SQL.as_str(), args);
        let (badges, scores, reports) = if include_reports && user_id != viewer {
            let [badges, scores, scans] = transaction
                .query_together([
                    badges_query,
                    standing_query,
                    (REPORTS, &[&universe_id, &viewer, &user_id]),
                ])
                .await
                .map_err(text)?;
            (
                badges,
                scores,
                scans.into_iter().map(|r| r.get(0)).collect(),
            )
        } else {
            let [badges, scores] = transaction
                .query_together([badges_query, standing_query])
                .await
                .map_err(text)?;
            (badges, scores, Vec::new())
        };
        Ok(Some((
            PlayerProfileRow {
                recent_achievements: row.get("recent"),
                bio: row.get("bio"),
                profile_flag: row.get("profile_flag"),
                id: row.get("id"),
                username: row.get("username"),
                avatar: row.get("avatar"),
                staff_badge: row.get("staff_badge"),
                alliance: row
                    .get::<_, Option<i32>>("alliance_id")
                    .map(|id| (id, row.get("tag"), row.get("name"))),
                on_vacation: row.get("vacation_mode"),
                standing: scores.first().map(read_standing).unwrap_or_default(),
                achievement_points: row.get("points"),
                achievements_earned: row.get("number"),
                badges: badges.iter().map(badge_row).collect(),
            },
            reports,
        )))
    }

    pub async fn mark_quick_start_seen(&self, user: i32) -> DbResult<()> {
        self.pool
            .get()
            .await
            .map_err(text)?
            .execute(
                "UPDATE users SET quick_start_seen = TRUE WHERE id = $1 AND NOT quick_start_seen",
                &[&user],
            )
            .await
            .map_err(text)?;
        Ok(())
    }

    pub async fn own_account(&self, user_id: i32) -> DbResult<Option<OwnAccountRow>> {
        let client = self.pool.get().await.map_err(text)?;
        let row = client
            .query_opt(
                "SELECT account.id, account.universe_id, account.username, account.email, account.badge_visibility,
                    COALESCE(scope.game_settings->>'gameplay.galaxy_shape',
                        (SELECT current_value FROM config_parameters WHERE parameter_key='gameplay.galaxy_shape' AND retired_at IS NULL),'flocculent') AS galaxy_shape,
                    jsonb_build_object('seen',account.quick_start_seen,
                        'enabled',COALESCE(scope.game_settings->>'navigation.quick_start_enabled',
                            (SELECT current_value FROM config_parameters WHERE parameter_key = 'navigation.quick_start_enabled' AND retired_at IS NULL),'false')='true',
                        'automatic',COALESCE(scope.game_settings->>'navigation.quick_start_automatic',
                            (SELECT current_value FROM config_parameters WHERE parameter_key = 'navigation.quick_start_automatic' AND retired_at IS NULL),'false')='true'
                    ) AS quick_start,
                    staff_review_permissions(account.id, account.universe_id) AS own_permissions,
                    COALESCE((SELECT review_mode FROM theme_preferences WHERE user_id = account.id), 'normal') AS review_mode,
                    COALESCE((SELECT jsonb_object_agg(kind, cosmetic_code)
                              FROM player_cosmetics WHERE user_id = account.id AND worn
                                AND kind IN ('fleet_beam','defense_beam','dome_shield')), '{}'::jsonb) AS combat_styles,
                    COALESCE((SELECT jsonb_object_agg(kind, cosmetic_code)
                              FROM player_cosmetics WHERE user_id = account.id AND worn
                                AND kind IN ('ship_skin','building_skin','decoration')), '{}'::jsonb) AS visual_styles,
                    (SELECT cosmetic_code FROM player_cosmetics
                     WHERE user_id = account.id AND kind = 'avatar' AND worn) AS avatar,
                        COALESCE(account.dark_matter, 0)::BIGINT AS dark_matter,
                        COALESCE(to_jsonb(research) - 'user_id' - 'created_at', '{}') AS research
                 FROM users AS account LEFT JOIN research ON research.user_id = account.id
                 JOIN universes scope ON scope.id = account.universe_id
                 WHERE account.id = $1 AND account.privacy_erased_at IS NULL",
                &[&user_id],
            )
            .await
            .map_err(text)?;
        Ok(row.map(|row| {
            let held: Vec<String> = row.get("own_permissions");
            OwnAccountRow {
                galaxy_shape: row.get("galaxy_shape"),
                quick_start: row.get("quick_start"),
                review_mode: row.get("review_mode"),
                can_review_player: platform_auth::Permission::UserRead.granted_by(&held),
                can_review_chat: platform_auth::Permission::ContentModerate.granted_by(&held),
                badge_visibility: row.get("badge_visibility"),
                combat_styles: row.get("combat_styles"),
                visual_styles: row.get("visual_styles"),
                id: row.get("id"),
                universe_id: row.get("universe_id"),
                username: row.get("username"),
                avatar: row.get("avatar"),
                email: row.get("email"),
                dark_matter: row.get("dark_matter"),
                research: row.get("research"),
            }
        }))
    }

    /// Stores today's scores and ranks of every universe unless that is done,
    /// and deletes what is older than six months (RNK-007). Returns the rows
    /// added.
    pub async fn take_ranking_snapshot(&self) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(text)?;
        let place = |category: &str, partition: &str| {
            format!(
                "ROW_NUMBER() OVER ({partition} ORDER BY {category}_score DESC,
                                    {category}_reached_at, id)"
            )
        };
        let ranks = |partition: &str| {
            ScoreCategory::ALL
                .map(|category| place(category.key(), partition))
                .join(", ")
        };
        let players = client
            .execute(
                &format!(
                    "WITH source AS (
                         SELECT score.*, score.user_id AS id, account.universe_id,
                                ranked.user_id IS NOT NULL AS is_ranked
                         FROM player_scores AS score
                         JOIN users AS account ON account.id = score.user_id
                             AND account.privacy_erased_at IS NULL
                         LEFT JOIN leaderboard_accounts AS ranked ON ranked.user_id = score.user_id
                         WHERE NOT EXISTS (
                             SELECT 1 FROM player_ranking_history
                             WHERE taken_on = (now() AT TIME ZONE 'UTC')::DATE)
                     ), places (id, total, economy, research, military) AS (
                         SELECT id, {} FROM source WHERE is_ranked
                     )
                     INSERT INTO player_ranking_history
                     SELECT source.id, (now() AT TIME ZONE 'UTC')::DATE, total_score,
                            economy_score, research_score, military_score,
                            places.total, places.economy, places.research, places.military
                     FROM source
                     LEFT JOIN places ON places.id = source.id
                     ORDER BY source.id
                     ON CONFLICT DO NOTHING",
                    ranks("PARTITION BY universe_id")
                ),
                &[],
            )
            .await
            .map_err(text)?;
        let sums = ScoreCategory::ALL
            .map(|category| {
                let key = category.key();
                format!(
                    "SUM(score.{key}_score)::BIGINT AS {key}_score,
                     MAX(score.{key}_reached_at) AS {key}_reached_at"
                )
            })
            .join(", ");
        let alliances = client
            .execute(
                &format!(
                    "INSERT INTO alliance_ranking_history
                     SELECT id, (now() AT TIME ZONE 'UTC')::DATE, members, total_score,
                            economy_score, research_score, military_score, {}
                     FROM (
                         SELECT alliance.id, founder.universe_id, COUNT(*) AS members, {sums}
                         FROM alliances AS alliance
                         JOIN users AS founder ON founder.id = alliance.founder_id
                         JOIN alliance_members AS member ON member.alliance_id = alliance.id
                         JOIN player_scores AS score ON score.user_id = member.user_id
                         WHERE alliance.disbanded_at IS NULL AND NOT EXISTS (
                             SELECT 1 FROM alliance_ranking_history
                             WHERE taken_on = (now() AT TIME ZONE 'UTC')::DATE)
                         GROUP BY alliance.id, founder.universe_id
                     ) AS source
                     ON CONFLICT DO NOTHING",
                    ranks("PARTITION BY universe_id")
                ),
                &[],
            )
            .await
            .map_err(text)?;
        for table in ["player_ranking_history", "alliance_ranking_history"] {
            client
                .execute(
                    &format!(
                        "DELETE FROM {table}
                         WHERE taken_on < (now() AT TIME ZONE 'UTC')::DATE - INTERVAL '6 months'"
                    ),
                    &[],
                )
                .await
                .map_err(text)?;
        }
        // A cache keeps an order for minutes.
        client
            .execute(
                "DELETE FROM ranking_changes WHERE created_at < now() - INTERVAL '1 day'",
                &[],
            )
            .await
            .map_err(text)?;
        Ok(players + alliances)
    }

    /// Oldest first, at most six months. For an alliance, `id` is its number.
    pub async fn ranking_history(&self, board: Board, id: i32) -> DbResult<Vec<RankingDay>> {
        let (table, key) = match board {
            Board::Players => ("player_ranking_history", "user_id"),
            Board::Alliances => ("alliance_ranking_history", "alliance_id"),
        };
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                &format!(
                    "SELECT taken_on::TEXT AS day, total_score, economy_score, research_score,
                            military_score, total_rank, economy_rank, research_rank, military_rank
                     FROM {table} WHERE {key} = $1 ORDER BY taken_on"
                ),
                &[&id],
            )
            .await
            .map_err(text)?;
        Ok(rows
            .iter()
            .map(|row| RankingDay {
                day: row.get("day"),
                scores: scores_of(row),
                ranks: ScoreCategory::ALL
                    .map(|category| row.get(format!("{}_rank", category.key()).as_str())),
            })
            .collect())
    }
}

/// All statements see the same moment.
async fn read_only<'a>(
    client: &'a mut deadpool_postgres::Client,
) -> DbResult<deadpool_postgres::Transaction<'a>> {
    client
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .read_only(true)
        .start()
        .await
        .map_err(text)
}

/// Far beyond any ranking, and small enough to multiply.
fn page_in_range(page: Option<i64>) -> Option<i64> {
    page.map(|page| page.clamp(1, 1_000_000_000))
}

async fn own_id(transaction: &Transaction<'_>, query: &RankingQuery) -> DbResult<Option<i32>> {
    match (query.board, query.viewer) {
        (_, None) => Ok(None),
        (Board::Players, viewer) => Ok(viewer),
        (Board::Alliances, Some(viewer)) => transaction
            .query_opt(
                "SELECT alliance_id FROM alliance_members WHERE user_id = $1",
                &[&viewer],
            )
            .await
            .map(|row| row.map(|row| row.get("alliance_id")))
            .map_err(text),
    }
}

/// The rows of these players or alliances, the first with rank `before + 1`.
async fn entries(
    transaction: &Transaction<'_>,
    query: &RankingQuery,
    ids: &[i32],
    before: i64,
) -> DbResult<Vec<RankingEntry>> {
    let rows = transaction
        .query(&entry_sql(query, false), &[&ids])
        .await
        .map_err(text)?;
    Ok(read_entries(&rows, before))
}

fn entry_sql(query: &RankingQuery, validate: bool) -> String {
    // When the cached order has expired, unnest produces no rows. The
    // missing entries trigger the normal ranking recalculation.
    let ids = if validate {
        "CASE WHEN ranking_order_is_current($2::TEXT::PG_SNAPSHOT) THEN $1::INTEGER[] END"
    } else {
        "$1::INTEGER[]"
    };
    let category = query.category.key();
    match query.board {
        Board::Players => format!(
            "SELECT wanted.place, account.id, account.username AS name,
                    visible_staff_badge(account.id, 'leaderboard') AS staff_badge,
                    (SELECT cosmetic_code FROM player_cosmetics
                     WHERE user_id = account.id AND kind = 'avatar' AND worn) AS avatar,
                    alliance.id AS alliance_id, alliance.tag, score.total_score,
                    score.economy_score, score.research_score, score.military_score,
                    account.vacation_mode, NULL::BIGINT AS members, past.rank AS previous_rank
             FROM unnest({ids}) WITH ORDINALITY AS wanted (id, place)
             JOIN users AS account ON account.id = wanted.id AND NOT account.leaderboard_hidden
             JOIN player_scores AS score ON score.user_id = wanted.id
             LEFT JOIN alliance_members AS member ON member.user_id = wanted.id
             LEFT JOIN alliances AS alliance
                 ON alliance.id = member.alliance_id AND alliance.disbanded_at IS NULL
             LEFT JOIN LATERAL (
                 SELECT {category}_rank AS rank FROM player_ranking_history
                 WHERE user_id = wanted.id AND taken_on < (now() AT TIME ZONE 'UTC')::DATE
                 ORDER BY taken_on DESC LIMIT 1
             ) AS past ON TRUE
             ORDER BY wanted.place"
        ),
        Board::Alliances => format!(
            "SELECT wanted.place, alliance.id, alliance.name, NULL::TEXT AS avatar,
                    NULL::TEXT AS staff_badge, alliance.id AS alliance_id,
                    alliance.tag, sums.*, FALSE AS vacation_mode, past.rank AS previous_rank
             FROM unnest({ids}) WITH ORDINALITY AS wanted (id, place)
             JOIN alliances AS alliance ON alliance.id = wanted.id
             JOIN LATERAL (
                 SELECT SUM(score.total_score)::BIGINT AS total_score,
                        SUM(score.economy_score)::BIGINT AS economy_score,
                        SUM(score.research_score)::BIGINT AS research_score,
                        SUM(score.military_score)::BIGINT AS military_score,
                        COUNT(*) AS members
                 FROM alliance_members AS member
                 JOIN player_scores AS score ON score.user_id = member.user_id
                 WHERE member.alliance_id = wanted.id
             ) AS sums ON sums.members > 0
             LEFT JOIN LATERAL (
                 SELECT {category}_rank AS rank FROM alliance_ranking_history
                 WHERE alliance_id = wanted.id AND taken_on < (now() AT TIME ZONE 'UTC')::DATE
                 ORDER BY taken_on DESC LIMIT 1
             ) AS past ON TRUE
             ORDER BY wanted.place"
        ),
    }
}

fn read_entries(rows: &[Row], before: i64) -> Vec<RankingEntry> {
    rows.iter()
        .map(|row| RankingEntry {
            rank: before + row.get::<_, i64>("place"),
            id: row.get("id"),
            name: row.get("name"),
            avatar: row.get("avatar"),
            staff_badge: row.get("staff_badge"),
            alliance: row
                .get::<_, Option<i32>>("alliance_id")
                .map(|id| (id, row.get("tag"))),
            scores: scores_of(row),
            previous_rank: row.get("previous_rank"),
            on_vacation: row.get("vacation_mode"),
            members: row.get("members"),
        })
        .collect()
}

static STANDING_SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let ahead = ScoreCategory::ALL
        .map(|category| {
            let key = category.key();
            format!(
                "COUNT(*) FILTER (WHERE score.{key}_score > mine.{key}_score
                     OR (score.{key}_score = mine.{key}_score
                         AND (score.{key}_reached_at, score.user_id)
                             < (mine.{key}_reached_at, mine.user_id))) AS {key}_ahead"
            )
        })
        .join(", ");
    format!(
        "SELECT mine.total_score, mine.economy_score, mine.research_score,
                        mine.military_score, ahead.*,
                        EXISTS (SELECT 1 FROM leaderboard_accounts WHERE user_id = mine.user_id)
                            AS is_ranked
                 FROM player_scores AS mine
                 JOIN users AS account ON account.id = mine.user_id
                 JOIN LATERAL (
                     SELECT {ahead}
                     FROM leaderboard_accounts AS ranked
                     JOIN player_scores AS score ON score.user_id = ranked.user_id
                     WHERE ranked.universe_id = account.universe_id
                 ) AS ahead ON TRUE
                 WHERE mine.user_id = $1"
    )
});

fn read_standing(row: &Row) -> PlayerStanding {
    let is_ranked: bool = row.get("is_ranked");
    PlayerStanding {
        scores: scores_of(row),
        ranks: ScoreCategory::ALL.map(|category| {
            is_ranked.then(|| 1 + row.get::<_, i64>(format!("{}_ahead", category.key()).as_str()))
        }),
    }
}

fn scores_of(row: &Row) -> Scores {
    Scores {
        total: row.get("total_score"),
        economy: row.get("economy_score"),
        research: row.get("research_score"),
        military: row.get("military_score"),
    }
}

/// The page a cached order has to be read at.
pub fn wanted_ranking_page(query: &RankingQuery, own_rank: Option<i64>) -> i64 {
    let size = query.page_size.clamp(1, MAX_PAGE_SIZE);
    page_in_range(query.page)
        .or_else(|| own_rank.map(|rank| page_of_rank(rank, size)))
        .unwrap_or(1)
}

fn text(error: impl std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        text = format!("{text}: {error}");
        cause = error.source();
    }
    text
}
