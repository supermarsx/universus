//! Pictures of planets and moons: the finished ones and those waiting to be
//! drawn (IMG-010 to IMG-015).
//!
//! With several shards all of this is in the directory database, so that every
//! gateway and every worker sees the same table. The table is a cache: losing a
//! row costs one drawing.

use tokio_postgres::types::ToSql;
use tokio_postgres::Row;

use crate::{Database, DbResult};

/// Orders beyond this are not taken. The page asks again while it is open.
const MAX_WAITING: i64 = 5_000;
/// How long a worker has a picture before others may take it.
pub const PICTURE_CLAIM_SECONDS: f64 = 60.0;

/// What a picture shows and which renderer drew it. The texts are keys of
/// `game-planet-visuals`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PictureKey {
    pub renderer_version: i32,
    pub image: String,
    pub archetype: String,
    pub seed: i64,
    pub phase: String,
    pub development: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPicture {
    /// WebP.
    pub content: Vec<u8>,
    /// Exactly what was asked for. Otherwise an earlier look of the same place.
    pub exact: bool,
}

/// A picture this worker, and no other, is drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedPicture {
    pub id: i64,
    claim: i64,
    pub key: PictureKey,
    /// Including this one.
    pub attempts: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PictureStats {
    pub waiting: i64,
    /// Waiting after at least three attempts.
    pub failing: i64,
    /// Waiting for a renderer other than the one named.
    pub other_versions: i64,
    pub oldest_waiting_seconds: i64,
    pub stored: i64,
    pub stored_bytes: i64,
}

fn map_key(row: &Row) -> PictureKey {
    PictureKey {
        renderer_version: row.get("renderer_version"),
        image: row.get("image"),
        archetype: row.get("archetype"),
        seed: row.get("seed"),
        phase: row.get("phase"),
        development: row.get("development"),
    }
}

/// Keys as one array per column, for `unnest`.
struct Columns<'a> {
    versions: Vec<i32>,
    images: Vec<&'a str>,
    archetypes: Vec<&'a str>,
    seeds: Vec<i64>,
    phases: Vec<&'a str>,
    developments: Vec<i16>,
}

impl<'a> Columns<'a> {
    fn new(keys: &'a [PictureKey]) -> Self {
        Self {
            versions: keys.iter().map(|key| key.renderer_version).collect(),
            images: keys.iter().map(|key| key.image.as_str()).collect(),
            archetypes: keys.iter().map(|key| key.archetype.as_str()).collect(),
            seeds: keys.iter().map(|key| key.seed).collect(),
            phases: keys.iter().map(|key| key.phase.as_str()).collect(),
            developments: keys.iter().map(|key| key.development).collect(),
        }
    }

    fn parameters(&self) -> [&(dyn ToSql + Sync); 6] {
        [
            &self.versions,
            &self.images,
            &self.archetypes,
            &self.seeds,
            &self.phases,
            &self.developments,
        ]
    }
}

impl Database {
    /// The picture, or the latest earlier one of the same place and view. Wide
    /// views from before renderer version 36 are never shown again: they had
    /// moons that do not exist in the game (IMG-018).
    pub async fn planet_picture(&self, key: &PictureKey) -> DbResult<Option<StoredPicture>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT id, content, renderer_version = $5 AND development = $6 AS exact,
                        used_at < now() - INTERVAL '1 day' AS long_unused
                 FROM planet_images
                 WHERE seed = $1 AND archetype = $2 AND image = $3 AND phase = $4
                   AND content IS NOT NULL
                   AND (renderer_version >= 36 OR image LIKE 'globe-%')
                 ORDER BY exact DESC, renderer_version DESC, drawn_at DESC
                 LIMIT 1",
                &[
                    &key.seed,
                    &key.archetype,
                    &key.image,
                    &key.phase,
                    &key.renderer_version,
                    &key.development,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        let Some(row) = row else {
            return Ok(None);
        };
        if row.get("long_unused") {
            client
                .execute(
                    "UPDATE planet_images SET used_at = now() WHERE id = $1",
                    &[&row.get::<_, i64>("id")],
                )
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(Some(StoredPicture {
            content: row.get("content"),
            exact: row.get("exact"),
        }))
    }

    /// For each key whether the picture itself is there, in the same order.
    pub async fn planet_pictures_drawn(&self, keys: &[PictureKey]) -> DbResult<Vec<bool>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let columns = Columns::new(keys);
        let rows = client
            .query(
                "SELECT EXISTS (
                     SELECT 1 FROM planet_images AS stored
                     WHERE stored.seed = wanted.seed AND stored.archetype = wanted.archetype
                       AND stored.image = wanted.image AND stored.phase = wanted.phase
                       AND stored.development = wanted.development
                       AND stored.renderer_version = wanted.renderer_version
                       AND stored.content IS NOT NULL) AS drawn
                 FROM unnest($1::INTEGER[], $2::TEXT[], $3::TEXT[], $4::BIGINT[], $5::TEXT[],
                             $6::SMALLINT[]) WITH ORDINALITY
                   AS wanted (renderer_version, image, archetype, seed, phase, development, place)
                 ORDER BY wanted.place",
                &columns.parameters(),
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.iter().map(|row| row.get("drawn")).collect())
    }

    /// Puts pictures in the queue, or to its front if they wait already. Those
    /// that are drawn are left alone. Lower priorities are drawn first.
    pub async fn order_planet_pictures(&self, keys: &[PictureKey], priority: i16) -> DbResult<u64> {
        if keys.is_empty() {
            return Ok(0);
        }
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let columns = Columns::new(keys);
        let mut parameters = columns.parameters().to_vec();
        parameters.push(&priority);
        parameters.push(&MAX_WAITING);
        // Sorted, so that two orders of the same pictures cannot deadlock.
        client
            .execute(
                "INSERT INTO planet_images AS picture
                     (renderer_version, image, archetype, seed, phase, development, priority)
                 SELECT DISTINCT wanted.*, $7::SMALLINT
                 FROM unnest($1::INTEGER[], $2::TEXT[], $3::TEXT[], $4::BIGINT[], $5::TEXT[],
                             $6::SMALLINT[])
                   AS wanted (renderer_version, image, archetype, seed, phase, development)
                 WHERE (SELECT COUNT(*) FROM (
                            SELECT 1 FROM planet_images WHERE content IS NULL LIMIT $8
                        ) AS waiting) < $8
                 ORDER BY 1, 2, 3, 4, 5, 6
                 ON CONFLICT ON CONSTRAINT planet_images_once DO UPDATE
                 SET asked_at = now(), priority = LEAST(picture.priority, EXCLUDED.priority)
                 WHERE picture.content IS NULL
                   AND (picture.asked_at < now() - INTERVAL '10 seconds'
                        OR picture.priority > EXCLUDED.priority)",
                &parameters,
            )
            .await
            .map_err(|error| error.to_string())
    }

    /// Takes the next picture for a renderer of this version. If the worker
    /// disappears, another one gets the picture after a while; the wait doubles
    /// each time, so a picture that kills workers cannot keep them all down.
    pub async fn claim_planet_picture(
        &self,
        renderer_version: i32,
    ) -> DbResult<Option<ClaimedPicture>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let claim = i64::from(rand::random::<u32>()) << 31 | i64::from(rand::random::<u32>() >> 1);
        let row = client
            .query_opt(
                "UPDATE planet_images
                 SET claim = $2, attempts = attempts + 1,
                     try_after = now() + make_interval(secs => $3 * power(2, LEAST(attempts, 6)))
                 WHERE id = (SELECT id FROM planet_images
                             WHERE content IS NULL AND renderer_version = $1
                               AND try_after <= now()
                             ORDER BY priority, asked_at DESC, id
                             LIMIT 1 FOR UPDATE SKIP LOCKED)
                 RETURNING id, renderer_version, image, archetype, seed, phase, development,
                           attempts",
                &[&renderer_version, &claim, &PICTURE_CLAIM_SECONDS],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| ClaimedPicture {
            id: row.get("id"),
            claim,
            key: map_key(&row),
            attempts: row.get("attempts"),
        }))
    }

    /// Call well within [`PICTURE_CLAIM_SECONDS`]. `false`: somebody else has it.
    pub async fn keep_planet_picture(&self, picture: &ClaimedPicture) -> DbResult<bool> {
        self.change_claimed(
            "UPDATE planet_images
             SET try_after = now() + make_interval(secs => $3 * power(2, LEAST(attempts - 1, 6)))
             WHERE id = $1 AND claim = $2",
            picture,
            &[&PICTURE_CLAIM_SECONDS],
        )
        .await
    }

    /// Stores a drawn picture in one step. `false`: it had been given to another
    /// worker meanwhile, and nothing was changed.
    pub async fn finish_planet_picture(
        &self,
        picture: &ClaimedPicture,
        content: &[u8],
    ) -> DbResult<bool> {
        self.change_claimed(
            "UPDATE planet_images
             SET content = $3, drawn_at = now(), used_at = now(), claim = NULL, last_error = NULL
             WHERE id = $1 AND claim = $2",
            picture,
            &[&content],
        )
        .await
    }

    /// The picture is tried again later: after 30 seconds, then after longer and
    /// longer times, up to six hours.
    pub async fn fail_planet_picture(
        &self,
        picture: &ClaimedPicture,
        error: &str,
    ) -> DbResult<bool> {
        let error = error.chars().take(500).collect::<String>();
        self.change_claimed(
            "UPDATE planet_images
             SET claim = NULL, last_error = $3,
                 try_after = now() + make_interval(
                     secs => LEAST(15 * power(2, LEAST(attempts, 20)), 21600))
             WHERE id = $1 AND claim = $2",
            picture,
            &[&error],
        )
        .await
    }

    /// Gives a picture back without a mark against it, before a worker stops.
    pub async fn release_planet_picture(&self, picture: &ClaimedPicture) -> DbResult<bool> {
        self.change_claimed(
            "UPDATE planet_images
             SET claim = NULL, attempts = attempts - 1, try_after = now()
             WHERE id = $1 AND claim = $2",
            picture,
            &[],
        )
        .await
    }

    async fn change_claimed(
        &self,
        statement: &str,
        picture: &ClaimedPicture,
        more: &[&(dyn ToSql + Sync)],
    ) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let mut parameters: Vec<&(dyn ToSql + Sync)> = vec![&picture.id, &picture.claim];
        parameters.extend_from_slice(more);
        client
            .execute(statement, &parameters)
            .await
            .map(|changed| changed == 1)
            .map_err(|error| error.to_string())
    }

    /// Removes orders nobody waits for any more, pictures that newer ones have
    /// replaced, and the longest unused ones above `max_bytes`. Returns how many
    /// rows went.
    pub async fn clean_planet_pictures(
        &self,
        renderer_version: i32,
        max_bytes: i64,
    ) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let mut removed = client
            .execute(
                "DELETE FROM planet_images
                 WHERE content IS NULL AND asked_at < now() - INTERVAL '1 hour'
                   AND (claim IS NULL OR try_after < now())",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        // An earlier look stays until the present one is there, as a stand-in.
        removed += client
            .execute(
                "DELETE FROM planet_images AS old
                 WHERE old.content IS NOT NULL
                   AND (old.renderer_version < $1 AND old.used_at < now() - INTERVAL '30 days'
                        OR EXISTS (
                            SELECT 1 FROM planet_images AS new
                            WHERE new.seed = old.seed AND new.archetype = old.archetype
                              AND new.image = old.image AND new.phase = old.phase
                              AND new.content IS NOT NULL
                              AND (old.renderer_version < $1 AND new.renderer_version = $1
                                   OR new.renderer_version = old.renderer_version
                                      AND new.development <> old.development
                                      AND new.drawn_at > old.drawn_at
                                      AND old.used_at < now() - INTERVAL '7 days')))",
                &[&renderer_version],
            )
            .await
            .map_err(|error| error.to_string())?;
        removed += client
            .execute(
                "DELETE FROM planet_images
                 WHERE id IN (SELECT id FROM (
                     SELECT id, SUM(octet_length(content)) OVER (ORDER BY used_at DESC, id DESC)
                              AS bytes
                     FROM planet_images WHERE content IS NOT NULL) AS stored
                     WHERE bytes > $1)",
                &[&max_bytes],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(removed)
    }

    pub async fn planet_picture_stats(&self, renderer_version: i32) -> DbResult<PictureStats> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT COUNT(*) FILTER (WHERE content IS NULL) AS waiting,
                        COUNT(*) FILTER (WHERE content IS NULL AND attempts >= 3) AS failing,
                        COUNT(*) FILTER (WHERE content IS NULL AND renderer_version <> $1)
                          AS other_versions,
                        COALESCE(EXTRACT(EPOCH FROM now() - MIN(asked_at)
                          FILTER (WHERE content IS NULL)), 0)::BIGINT AS oldest,
                        COUNT(content) AS stored,
                        COALESCE(SUM(octet_length(content)), 0)::BIGINT AS stored_bytes
                 FROM planet_images",
                &[&renderer_version],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(PictureStats {
            waiting: row.get("waiting"),
            failing: row.get("failing"),
            other_versions: row.get("other_versions"),
            oldest_waiting_seconds: row.get("oldest"),
            stored: row.get("stored"),
            stored_bytes: row.get("stored_bytes"),
        })
    }
}
