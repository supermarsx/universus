//! Merging one universe into another (UNI-008 to UNI-010).
//!
//! `plan_universe_merge` lists every effect and changes nothing.
//! `merge_universes` makes the same plan again under locks, refuses if it is
//! not the one that was reviewed, moves everything in one transaction and
//! commits only if nothing was gained or lost.

use std::collections::{BTreeMap, HashSet};

use game_galaxy::{nearest_free_position, Coordinates, GalaxyConfig};
use game_universe::UniverseState;
use serde_json::{json, Value};
use tokio_postgres::{IsolationLevel, Transaction};

use super::{
    one_universe, record_change, settle_universe, UniverseActor, UniverseRow, UniverseWriteError,
};
use crate::{load_balance_settings, notify, Database, NotificationInput};

/// Largest map the planets table accepts.
const TABLE_BOUNDS: GalaxyConfig = GalaxyConfig {
    max_galaxies: 9,
    max_systems: 499,
    max_positions: 15,
};
const MAX_ALLIANCE_TAG: usize = 10;
const MAX_ALLIANCE_NAME: usize = 100;
/// Planets named in the text of a notice. Its data has all of them.
const LISTED_PLANETS: usize = 10;

/// Why a merge cannot start. `$1` is the source and `$2` the target.
const BLOCKERS: &[(&str, &str, &str)] = &[
    (
        "fleets_in_flight",
        "Fleets are in flight",
        "SELECT COUNT(*) FROM fleets
         WHERE universe_id IN ($1::BIGINT, $2::BIGINT)
           AND status IN ('outbound', 'holding', 'returning')",
    ),
    (
        "missiles_in_flight",
        "Missiles are in flight",
        "SELECT COUNT(*) FROM missile_attacks
         WHERE universe_id IN ($1::BIGINT, $2::BIGINT) AND status = 'in_flight'",
    ),
    (
        "joint_attacks_open",
        "Joint missions are being prepared or fought",
        "SELECT COUNT(*) FROM acs_groups
         WHERE universe_id IN ($1::BIGINT, $2::BIGINT)
           AND status IN ('forming', 'launched', 'arrived')",
    ),
    (
        "moon_attacks_open",
        "Attacks on moons are unresolved",
        "SELECT COUNT(*) FROM rip_attack AS attack
         JOIN users AS attacker ON attacker.id = attack.attacker_id
         WHERE attacker.universe_id IN ($1::BIGINT, $2::BIGINT)
           AND attack.status = 'scheduled'",
    ),
    (
        "trades_open",
        "Trades are open",
        "SELECT COUNT(*) FROM trade_offers AS offer
         JOIN users AS seller ON seller.id = offer.seller_id
         WHERE seller.universe_id IN ($1::BIGINT, $2::BIGINT)
           AND offer.status = 'active'",
    ),
    (
        // The stored correction is encrypted for its universe and could not be
        // read in another one.
        "privacy_requests_open",
        "Privacy requests are being carried out",
        "SELECT COUNT(*) FROM gdpr_requests
         WHERE universe_id = $1::BIGINT AND $2::BIGINT IS NOT NULL
           AND (status = 'processing' OR request_payload_ciphertext IS NOT NULL)",
    ),
    (
        "deliveries_running",
        "Messages are being delivered by a worker",
        "SELECT (SELECT COUNT(*) FROM communication_outbox
                 WHERE universe_id = $1::BIGINT AND state = 'leased')
              + (SELECT COUNT(*) FROM privacy_outbox
                 WHERE universe_id = $1 AND $2::BIGINT IS NOT NULL
                   AND status = 'processing')",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeBlocker {
    pub code: &'static str,
    pub message: &'static str,
    pub count: i64,
}

/// A planet whose position is taken in the target. Its moon moves with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRelocation {
    pub planet_id: i32,
    pub planet_name: String,
    pub owner_id: i32,
    pub owner_name: String,
    pub from: Coordinates,
    pub to: Coordinates,
}

/// An alliance whose name or tag differs only in case from one in the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAllianceChange {
    pub alliance_id: i32,
    pub founder_id: i32,
    pub old_name: String,
    pub new_name: String,
    pub old_tag: String,
    pub new_tag: String,
}

/// Debris at a position where the target has a field too. The sums are added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeDebris {
    pub at: Coordinates,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UniverseMergePlan {
    pub source: UniverseRow,
    pub target: UniverseRow,
    pub blockers: Vec<MergeBlocker>,
    pub relocations: Vec<MergeRelocation>,
    pub alliance_changes: Vec<MergeAllianceChange>,
    /// Player names in both universes. Always empty while names are unique on a
    /// shard; a merge never renames an account.
    pub player_name_collisions: Vec<String>,
    pub debris_merges: Vec<MergeDebris>,
    pub players_moving: i64,
    pub planets_moving: i64,
    pub moons_moving: i64,
    /// Players of the source who are signed in and have to sign in again.
    pub sessions_ending: i64,
    /// Rows of the source per table, all of which move.
    pub rows: Value,
    /// Names exactly these relocations, renames and numbers of objects.
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UniverseMergeResult {
    pub merge_id: i64,
    pub plan: UniverseMergePlan,
    pub moved_rows: Value,
    /// Sum of every stock, unit and level in both universes together, equal
    /// before and after.
    pub totals: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UniverseMergeError {
    SameUniverse,
    NotFound,
    /// See `blockers` of the plan.
    Blocked(Box<UniverseMergePlan>),
    /// The universes changed since the plan was reviewed. The new plan.
    PlanChanged(Box<UniverseMergePlan>),
    /// A total or a planet would have changed. Nothing was merged.
    NotConserved(String),
    Busy,
    Database(String),
}

impl From<UniverseWriteError> for UniverseMergeError {
    fn from(error: UniverseWriteError) -> Self {
        match error {
            UniverseWriteError::NotFound => Self::NotFound,
            UniverseWriteError::Busy => Self::Busy,
            UniverseWriteError::Invalid(message)
            | UniverseWriteError::Conflict(message)
            | UniverseWriteError::Database(message) => Self::Database(message),
        }
    }
}

impl From<tokio_postgres::Error> for UniverseMergeError {
    fn from(error: tokio_postgres::Error) -> Self {
        UniverseWriteError::from(error).into()
    }
}

impl Database {
    /// What merging `source` into `target` would do. Read only.
    pub async fn plan_universe_merge(
        &self,
        source_id: i64,
        target_id: i64,
    ) -> Result<UniverseMergePlan, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        make_plan(&transaction, source_id, target_id).await
    }

    /// Merge `source` into `target` as described by the plan with this digest.
    /// Everything is saved, or nothing.
    pub async fn merge_universes(
        &self,
        source_id: i64,
        target_id: i64,
        digest: &str,
        actor: UniverseActor,
    ) -> Result<UniverseMergeResult, UniverseMergeError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
        let transaction = client.transaction().await?;
        // Every writer on this shard waits until the merge ends. Give up
        // rather than wait long behind one, because others queue behind us.
        transaction
            .batch_execute(
                "SET LOCAL lock_timeout = '10s';
                 LOCK TABLE universes, alliances, users, planets, moons, debris_fields, fleets,
                            missile_attacks
                 IN SHARE ROW EXCLUSIVE MODE",
            )
            .await?;
        let plan = make_plan(&transaction, source_id, target_id).await?;
        if !plan.blockers.is_empty() {
            return Err(UniverseMergeError::Blocked(Box::new(plan)));
        }
        if plan.digest != digest {
            return Err(UniverseMergeError::PlanChanged(Box::new(plan)));
        }

        // Production so far belongs to the speed of the old universe.
        settle_universe(&transaction, source_id).await?;
        let both = [source_id, target_id];
        let before = holdings(&transaction, &both).await?;

        let merge_id = transaction
            .query_one(
                "INSERT INTO universe_merges
                    (source_id, target_id, actor_user_id, actor_universe_id, plan)
                 VALUES ($1, $2, $3, $4, $5)
                 RETURNING id",
                &[
                    &source_id,
                    &target_id,
                    &actor.user_id,
                    &actor.universe_id,
                    &plan.record(),
                ],
            )
            .await?
            .get::<_, i64>("id");
        relocate_planets(&transaction, &plan.relocations).await?;
        combine_debris(&transaction, source_id, target_id).await?;
        rename_alliances(&transaction, &plan.alliance_changes).await?;
        // Their tokens name the old universe. A new epoch ends the sessions.
        transaction
            .execute(
                "UPDATE users SET auth_epoch = auth_epoch + 1 WHERE universe_id = $1",
                &[&source_id],
            )
            .await?;
        let moved_rows = transaction
            .query_one("SELECT universe_move_rows($1) AS moved", &[&merge_id])
            .await?
            .get::<_, Value>("moved");

        let after = holdings(&transaction, &both).await?;
        if let Some(difference) = before.difference(&after) {
            return Err(UniverseMergeError::NotConserved(difference));
        }
        let left = transaction
            .query_one("SELECT universe_row_counts($1) AS counts", &[&source_id])
            .await?
            .get::<_, Value>("counts");
        if left != json!({}) {
            return Err(UniverseMergeError::NotConserved(format!(
                "rows stayed in the old universe: {left}"
            )));
        }

        transaction
            .execute(
                "UPDATE universes
                 SET state = 'closed', registration_open = FALSE, merged_into = $2,
                     maintenance_started_at = NULL, maintenance_notice = NULL,
                     closed_at = now(), updated_at = now()
                 WHERE id = $1",
                &[&source_id, &target_id],
            )
            .await?;
        transaction
            .execute(
                "UPDATE universe_merges SET completed_at = now(), totals = $2 WHERE id = $1",
                &[&merge_id, &json!(after.totals)],
            )
            .await?;
        let record = json!({"mergeId": merge_id, "source": source_id, "target": target_id});
        for universe_id in both {
            record_change(
                &transaction,
                universe_id,
                "merged",
                actor,
                None,
                Some(record.clone()),
            )
            .await?;
        }
        tell_owners(&transaction, &plan).await?;
        transaction.commit().await?;
        Ok(UniverseMergeResult {
            merge_id,
            plan,
            moved_rows,
            totals: after.totals,
        })
    }
}

impl UniverseMergePlan {
    /// The effects that a person reviews, for the digest and the history.
    fn effects(&self) -> Value {
        json!({
            "source": self.source.id,
            "target": self.target.id,
            "players": self.players_moving,
            "planets": self.planets_moving,
            "moons": self.moons_moving,
            "relocations": self.relocations.iter().map(|planet| json!({
                "planetId": planet.planet_id,
                "from": planet.from.to_string(),
                "to": planet.to.to_string(),
            })).collect::<Vec<_>>(),
            "alliances": self.alliance_changes.iter().map(|change| json!({
                "allianceId": change.alliance_id,
                "oldName": change.old_name, "newName": change.new_name,
                "oldTag": change.old_tag, "newTag": change.new_tag,
            })).collect::<Vec<_>>(),
            "debris": self.debris_merges.iter()
                .map(|field| field.at.to_string()).collect::<Vec<_>>(),
            "speed": [self.source.speed, self.target.speed],
            "fleetSpeed": [self.source.fleet_speed_multiplier_milli,
                           self.target.fleet_speed_multiplier_milli],
        })
    }

    fn record(&self) -> Value {
        let mut record = self.effects();
        record["digest"] = json!(self.digest);
        record["rows"] = self.rows.clone();
        record
    }
}

async fn make_plan(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<UniverseMergePlan, UniverseMergeError> {
    if source_id == target_id {
        return Err(UniverseMergeError::SameUniverse);
    }
    let source = one_universe(transaction, source_id).await?;
    let target = one_universe(transaction, target_id).await?;

    let mut blockers = Vec::new();
    for (universe, code, message) in [
        (
            &source,
            "source_not_in_maintenance",
            "The universe to dissolve is not in maintenance",
        ),
        (
            &target,
            "target_not_in_maintenance",
            "The receiving universe is not in maintenance",
        ),
    ] {
        if universe.state != UniverseState::Maintenance {
            blockers.push(MergeBlocker {
                code,
                message,
                count: 1,
            });
        }
    }
    for (code, message, sql) in BLOCKERS {
        let count = transaction
            .query_one(*sql, &[&source_id, &target_id])
            .await?
            .get::<_, i64>(0);
        if count > 0 {
            blockers.push(MergeBlocker {
                code,
                message,
                count,
            });
        }
    }

    let player_name_collisions = transaction
        .query(
            "SELECT mine.username FROM users AS mine
             JOIN users AS theirs
               ON lower(btrim(theirs.username)) = lower(btrim(mine.username))
              AND theirs.universe_id = $2
             WHERE mine.universe_id = $1 ORDER BY mine.username",
            &[&source_id, &target_id],
        )
        .await?
        .iter()
        .map(|row| row.get::<_, String>("username"))
        .collect::<Vec<_>>();
    if !player_name_collisions.is_empty() {
        blockers.push(MergeBlocker {
            code: "player_names_collide",
            message: "Players in both universes have the same name",
            count: player_name_collisions.len() as i64,
        });
    }

    let (relocations, without_place) = plan_relocations(transaction, source_id, target_id).await?;
    if without_place > 0 {
        blockers.push(MergeBlocker {
            code: "no_free_position",
            message: "The receiving universe has no room for all planets",
            count: without_place,
        });
    }
    let alliance_changes = plan_alliances(transaction, source_id, target_id).await?;
    let debris_merges = transaction
        .query(
            "SELECT mine.galaxy, mine.system, mine.position,
                    COALESCE(mine.metal, 0) AS metal, COALESCE(mine.crystal, 0) AS crystal,
                    mine.deuterium
             FROM debris_fields AS mine
             JOIN debris_fields AS theirs USING (galaxy, system, position)
             WHERE mine.universe_id = $1 AND theirs.universe_id = $2
             ORDER BY 1, 2, 3",
            &[&source_id, &target_id],
        )
        .await?
        .iter()
        .map(|row| MergeDebris {
            at: coordinates(row),
            metal: row.get("metal"),
            crystal: row.get("crystal"),
            deuterium: row.get("deuterium"),
        })
        .collect();
    let counts = transaction
        .query_one(
            "SELECT (SELECT COUNT(*) FROM users WHERE universe_id = $1) AS players,
                    (SELECT COUNT(*) FROM planets WHERE universe_id = $1) AS planets,
                    (SELECT COUNT(*) FROM moons WHERE universe_id = $1
                       AND destroyed_at IS NULL) AS moons,
                    (SELECT COUNT(*) FROM auth_sessions WHERE universe_id = $1
                       AND revoked_at IS NULL) AS sessions,
                    universe_row_counts($1) AS rows",
            &[&source_id],
        )
        .await?;

    let mut plan = UniverseMergePlan {
        source,
        target,
        blockers,
        relocations,
        alliance_changes,
        player_name_collisions,
        debris_merges,
        players_moving: counts.get("players"),
        planets_moving: counts.get("planets"),
        moons_moving: counts.get("moons"),
        sessions_ending: counts.get("sessions"),
        rows: counts.get("rows"),
        digest: String::new(),
    };
    plan.digest = transaction
        .query_one(
            "SELECT encode(sha256(convert_to($1::TEXT, 'UTF8')), 'hex') AS digest",
            &[&plan.effects().to_string()],
        )
        .await?
        .get("digest");
    Ok(plan)
}

fn coordinates(row: &tokio_postgres::Row) -> Coordinates {
    Coordinates::new(row.get("galaxy"), row.get("system"), row.get("position"))
}

/// New places for the planets that collide, and how many found none. Every
/// planet that can stay where it is does.
async fn plan_relocations(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<(Vec<MergeRelocation>, i64), UniverseMergeError> {
    let mut occupied = transaction
        .query(
            "SELECT DISTINCT galaxy, system, position FROM planets
             WHERE universe_id IN ($1, $2)",
            &[&source_id, &target_id],
        )
        .await?
        .iter()
        .map(coordinates)
        .collect::<HashSet<_>>();
    let fleet = load_balance_settings(transaction)
        .await
        .map_err(|error| UniverseMergeError::Database(error.to_string()))?
        .fleet;
    let bounds = GalaxyConfig {
        max_galaxies: fleet.max_galaxies.min(TABLE_BOUNDS.max_galaxies),
        max_systems: fleet.max_systems.min(TABLE_BOUNDS.max_systems),
        max_positions: fleet.max_positions.min(TABLE_BOUNDS.max_positions),
    };
    let colliding = transaction
        .query(
            "SELECT mine.id, mine.name, mine.galaxy, mine.system, mine.position,
                    mine.user_id, owner.username
             FROM planets AS mine
             JOIN planets AS theirs USING (galaxy, system, position)
             JOIN users AS owner ON owner.id = mine.user_id
             WHERE mine.universe_id = $1 AND theirs.universe_id = $2
             ORDER BY mine.id",
            &[&source_id, &target_id],
        )
        .await?;
    let mut relocations = Vec::with_capacity(colliding.len());
    let mut without_place = 0;
    for row in &colliding {
        let from = coordinates(row);
        let Some(to) = nearest_free_position(from, &bounds, |at| !occupied.contains(&at)) else {
            without_place += 1;
            continue;
        };
        occupied.insert(to);
        relocations.push(MergeRelocation {
            planet_id: row.get("id"),
            planet_name: row.get("name"),
            owner_id: row.get("user_id"),
            owner_name: row.get("username"),
            from,
            to,
        });
    }
    Ok((relocations, without_place))
}

/// An alliance belongs to the universe of its founder. The one that joins gets
/// a number behind its name or tag, whichever collides.
async fn plan_alliances(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<Vec<MergeAllianceChange>, UniverseMergeError> {
    // `disbanded_at` is read through JSON because it arrives with a later step.
    let rows = transaction
        .query(
            "SELECT alliance.id, alliance.name, alliance.tag, alliance.founder_id,
                    founder.universe_id
             FROM alliances AS alliance
             JOIN users AS founder ON founder.id = alliance.founder_id
             WHERE to_jsonb(alliance)->>'disbanded_at' IS NULL
             ORDER BY alliance.id",
            &[],
        )
        .await?;
    // Names are unique on the whole shard, so new ones must be as well.
    let mut names = HashSet::new();
    let mut tags = HashSet::new();
    let (mut target_names, mut target_tags) = (HashSet::new(), HashSet::new());
    for row in &rows {
        let name = row.get::<_, String>("name").to_lowercase();
        let tag = row.get::<_, String>("tag").to_lowercase();
        if row.get::<_, i64>("universe_id") == target_id {
            target_names.insert(name.clone());
            target_tags.insert(tag.clone());
        }
        names.insert(name);
        tags.insert(tag);
    }
    let mut changes = Vec::new();
    for row in &rows {
        if row.get::<_, i64>("universe_id") != source_id {
            continue;
        }
        let old_name = row.get::<_, String>("name");
        let old_tag = row.get::<_, String>("tag");
        let new_name = if target_names.contains(&old_name.to_lowercase()) {
            numbered(&old_name, " ", MAX_ALLIANCE_NAME, &mut names)
        } else {
            old_name.clone()
        };
        let new_tag = if target_tags.contains(&old_tag.to_lowercase()) {
            numbered(&old_tag, "", MAX_ALLIANCE_TAG, &mut tags)
        } else {
            old_tag.clone()
        };
        if new_name != old_name || new_tag != old_tag {
            changes.push(MergeAllianceChange {
                alliance_id: row.get("id"),
                founder_id: row.get("founder_id"),
                old_name,
                new_name,
                old_tag,
                new_tag,
            });
        }
    }
    Ok(changes)
}

/// `text` with the lowest number from 2 that is not taken, within `limit`
/// characters. The result is added to `taken`.
fn numbered(text: &str, separator: &str, limit: usize, taken: &mut HashSet<String>) -> String {
    let mut number = 2_u32;
    loop {
        let suffix = format!("{separator}{number}");
        let kept = text.chars().take(limit - suffix.len()).collect::<String>();
        let candidate = format!("{}{suffix}", kept.trim_end());
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        number += 1;
    }
}

async fn relocate_planets(
    transaction: &Transaction<'_>,
    relocations: &[MergeRelocation],
) -> Result<(), UniverseMergeError> {
    for planet in relocations {
        transaction
            .execute(
                "UPDATE planets SET galaxy = $2, system = $3, position = $4 WHERE id = $1",
                &[
                    &planet.planet_id,
                    &planet.to.galaxy,
                    &planet.to.system,
                    &planet.to.position,
                ],
            )
            .await?;
    }
    Ok(())
}

async fn combine_debris(
    transaction: &Transaction<'_>,
    source_id: i64,
    target_id: i64,
) -> Result<(), UniverseMergeError> {
    transaction
        .execute(
            "WITH taken AS (
                 DELETE FROM debris_fields AS mine
                 USING debris_fields AS theirs
                 WHERE mine.universe_id = $1 AND theirs.universe_id = $2
                   AND (mine.galaxy, mine.system, mine.position)
                     = (theirs.galaxy, theirs.system, theirs.position)
                 RETURNING theirs.id, mine.metal, mine.crystal, mine.deuterium
             )
             UPDATE debris_fields AS field
             SET metal = COALESCE(field.metal, 0) + COALESCE(taken.metal, 0),
                 crystal = COALESCE(field.crystal, 0) + COALESCE(taken.crystal, 0),
                 deuterium = field.deuterium + taken.deuterium,
                 updated_at = now()
             FROM taken WHERE field.id = taken.id",
            &[&source_id, &target_id],
        )
        .await?;
    Ok(())
}

async fn rename_alliances(
    transaction: &Transaction<'_>,
    changes: &[MergeAllianceChange],
) -> Result<(), UniverseMergeError> {
    for change in changes {
        transaction
            .execute(
                "UPDATE alliances SET name = $2, tag = $3 WHERE id = $1",
                &[&change.alliance_id, &change.new_name, &change.new_tag],
            )
            .await?;
    }
    Ok(())
}

/// Everything two universes hold.
struct Holdings {
    /// Sum of each numeric column that is a stock, unit, level or score.
    totals: BTreeMap<String, String>,
    /// All planets and moons without their universe and position.
    fingerprint: String,
}

impl Holdings {
    fn difference(&self, after: &Self) -> Option<String> {
        let keys = self.totals.keys().chain(after.totals.keys());
        for key in keys {
            let (before, after) = (self.totals.get(key), after.totals.get(key));
            if before != after {
                return Some(format!("{key} was {before:?} and would be {after:?}"));
            }
        }
        (self.fingerprint != after.fingerprint).then(|| "a planet or moon would change".to_string())
    }
}

/// Columns are found in the rows themselves, so units and buildings added later
/// are covered.
async fn holdings(
    transaction: &Transaction<'_>,
    universes: &[i64],
) -> Result<Holdings, UniverseMergeError> {
    let totals = transaction
        .query(
            "WITH entry AS (
                 SELECT 'planets' AS kind,
                        to_jsonb(planet) - ARRAY['id', 'user_id', 'universe_id',
                                                 'galaxy', 'system', 'position'] AS body
                 FROM planets AS planet WHERE universe_id = ANY($1)
                 UNION ALL
                 SELECT 'moons', to_jsonb(moon) - ARRAY['id', 'user_id', 'planet_id', 'universe_id']
                 FROM moons AS moon WHERE universe_id = ANY($1)
                 UNION ALL
                 SELECT 'debris', jsonb_build_object('metal', COALESCE(metal, 0),
                            'crystal', COALESCE(crystal, 0), 'deuterium', deuterium)
                 FROM debris_fields WHERE universe_id = ANY($1)
                 UNION ALL
                 SELECT 'players', jsonb_build_object('darkMatter', COALESCE(player.dark_matter, 0),
                            'score', COALESCE(score.total_score, 0))
                 FROM users AS player
                 LEFT JOIN player_scores AS score ON score.user_id = player.id
                 WHERE player.universe_id = ANY($1)
             )
             SELECT kind || '.' || field.key AS name, SUM((field.value #>> '{}')::NUMERIC)::TEXT AS total
             FROM entry, jsonb_each(entry.body) AS field
             WHERE jsonb_typeof(field.value) = 'number'
             GROUP BY 1
             UNION ALL
             SELECT kind || '.count', COUNT(*)::TEXT FROM entry WHERE kind <> 'debris' GROUP BY 1
             ORDER BY 1",
            &[&universes],
        )
        .await?
        .iter()
        .map(|row| (row.get("name"), row.get("total")))
        .collect();
    let fingerprint = transaction
        .query_one(
            "SELECT md5(
                 COALESCE((SELECT string_agg(md5((to_jsonb(planet)
                       - ARRAY['universe_id', 'galaxy', 'system', 'position'])::TEXT), '' ORDER BY id)
                  FROM planets AS planet WHERE universe_id = ANY($1)), '')
                 || '/' ||
                 COALESCE((SELECT string_agg(md5((to_jsonb(moon) - 'universe_id')::TEXT), '' ORDER BY id)
                  FROM moons AS moon WHERE universe_id = ANY($1)), '')
             ) AS fingerprint",
            &[&universes],
        )
        .await?
        .get("fingerprint");
    Ok(Holdings {
        totals,
        fingerprint,
    })
}

/// One notice per person who has a planet elsewhere or a renamed alliance.
async fn tell_owners(
    transaction: &Transaction<'_>,
    plan: &UniverseMergePlan,
) -> Result<(), UniverseMergeError> {
    let mut moved = BTreeMap::<i32, Vec<&MergeRelocation>>::new();
    for planet in &plan.relocations {
        moved.entry(planet.owner_id).or_default().push(planet);
    }
    let universe = json!({"id": plan.target.id, "name": plan.target.name});
    let mut notices = Vec::new();
    for (owner_id, planets) in moved {
        let mut list = planets
            .iter()
            .take(LISTED_PLANETS)
            .map(|planet| {
                format!(
                    "{} moved from {} to {}",
                    planet.planet_name, planet.from, planet.to
                )
            })
            .collect::<Vec<_>>();
        if planets.len() > LISTED_PLANETS {
            list.push(format!("and {} more", planets.len() - LISTED_PLANETS));
        }
        notices.push((
            owner_id,
            "Your planets moved",
            format!(
                "Your universe joined {}. Positions there were taken: {}.",
                plan.target.name,
                list.join("; ")
            ),
            json!({"event": "planets_relocated", "universe": universe,
                   "planets": planets.iter().map(|planet| json!({
                       "id": planet.planet_id, "name": planet.planet_name,
                       "from": planet.from, "to": planet.to,
                   })).collect::<Vec<_>>()}),
        ));
    }
    for change in &plan.alliance_changes {
        notices.push((
            change.founder_id,
            "Your alliance was renamed",
            format!(
                "Your universe joined {}, where the name was taken. {} [{}] is now {} [{}].",
                plan.target.name, change.old_name, change.old_tag, change.new_name, change.new_tag
            ),
            json!({"event": "alliance_renamed", "universe": universe,
                   "allianceId": change.alliance_id,
                   "oldName": change.old_name, "newName": change.new_name,
                   "oldTag": change.old_tag, "newTag": change.new_tag}),
        ));
    }
    for (user_id, title, message, metadata) in notices {
        notify(
            transaction,
            &NotificationInput {
                metadata: Some(metadata),
                ..NotificationInput::new(user_id, "universe_merged", title, &message)
            },
        )
        .await
        .map_err(|error| UniverseMergeError::Database(error.to_string()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_numbered_name_is_free_and_fits() {
        let mut taken = HashSet::from(["star".to_string(), "star2".to_string()]);
        assert_eq!(numbered("STAR", "", 10, &mut taken), "STAR3");
        assert_eq!(numbered("Star", "", 10, &mut taken), "Star4");
        assert_eq!(numbered("ABCDEFGHIJ", "", 10, &mut taken), "ABCDEFGHI2");
        assert_eq!(numbered("Dark Star", " ", 100, &mut taken), "Dark Star 2");
        assert_eq!(numbered("Örbit", "", 5, &mut taken), "Örbi2");
    }
}
