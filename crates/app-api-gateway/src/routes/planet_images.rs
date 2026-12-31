//! Pictures of planets and moons (IMG-010 to IMG-015).
//!
//! An address holds everything a picture shows, sealed with a key of the
//! server. So the same planet has the same address on every gateway, nobody can
//! read the seed or the state of construction from it, and nobody can make up
//! an address and with it work for the renderer.
//!
//! Nothing is drawn here. A picture that is not there yet is ordered from
//! app-planet-worker, and a stand-in is sent that browsers do not keep.

mod cache;

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use axum::body::Bytes;
use axum::extract::{Path, Query};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use game_planet_visuals::{
    known_archetype, known_planet_archetype_keys, moon_archetype, GlobePhase, PictureKind,
    PictureSpec, Scenery, WorldKind, GLOBE_RENDERER_VERSION, MAX_DEVELOPMENT, MOON_ARCHETYPES,
};
use hmac::{Hmac, Mac};
use platform_db::{Database, PictureKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::accounts::AccountRepository;
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, service_unavailable, success};

const PREFIX: &str = "/assets/planets/";
const SUFFIX: &str = ".webp";
const NONCE_BYTES: usize = 12;
const SPEC_BYTES: usize = 17;
const SEALED_BYTES: usize = NONCE_BYTES + SPEC_BYTES + 16;
const TOKEN_LENGTH: usize = SEALED_BYTES.div_ceil(3) * 4;

/// Pictures do not change under their address.
const KEEP: &str = "public, max-age=31536000, immutable";
const DO_NOT_KEEP: &str = "no-store";
/// An answer of the game does not wait longer than this for the pictures.
const LOOKUP_LIMIT: Duration = Duration::from_millis(400);
const MAX_ASKED: usize = 40;

const FIRST: i16 = 0;
const LATER: i16 = 1;

const PHASES: [GlobePhase; 4] = [
    GlobePhase::Day,
    GlobePhase::Quarter,
    GlobePhase::Crescent,
    GlobePhase::Night,
];

/// Pictures share the connections of the directory with signing in.
static READS: Semaphore = Semaphore::const_new(6);
static CONVERSIONS: Semaphore = Semaphore::const_new(2);

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/assets/planets/:image", ActorPolicy::Public),
    rule!("GET", "/api/planet-images", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route(
            "/assets/planets/:image",
            get(picture_handler).layer(Extension(cache::Cache::configured())),
        )
        .route("/api/planet-images", get(drawn_handler))
}

// ----- Addresses -----------------------------------------------------------

struct Seal {
    cipher: Aes256Gcm,
    nonce_key: [u8; 32],
}

static SEAL: LazyLock<Seal> = LazyLock::new(|| {
    // `validate_runtime_configuration` refuses to start without this key
    // outside local development.
    let secret = std::env::var(platform_auth::ACTION_TOKEN_KEY_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "universus-local-action-token-key-v1".to_string());
    Seal::new(secret.as_bytes())
});

impl Seal {
    fn new(secret: &[u8]) -> Self {
        let derive = |purpose: &[u8]| keyed_digest(secret, purpose);
        Self {
            cipher: Aes256Gcm::new(&derive(b"universus:planet-image:seal:v1").into()),
            nonce_key: derive(b"universus:planet-image:nonce:v1"),
        }
    }

    /// The nonce follows from the contents, so equal pictures have equal
    /// addresses and different ones never share a nonce.
    fn close(&self, spec: &[u8; SPEC_BYTES]) -> String {
        let mut sealed = keyed_digest(&self.nonce_key, spec)[..NONCE_BYTES].to_vec();
        let body = self
            .cipher
            .encrypt(Nonce::from_slice(&sealed), spec.as_slice())
            .expect("a few bytes can be encrypted");
        sealed.extend(body);
        URL_SAFE_NO_PAD.encode(sealed)
    }

    fn open(&self, token: &str) -> Option<[u8; SPEC_BYTES]> {
        if token.len() != TOKEN_LENGTH {
            return None;
        }
        let sealed = URL_SAFE_NO_PAD.decode(token).ok()?;
        let (nonce, body) = sealed.split_at_checked(NONCE_BYTES)?;
        self.cipher
            .decrypt(Nonce::from_slice(nonce), body)
            .ok()?
            .try_into()
            .ok()
    }
}

fn keyed_digest(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut mac =
        <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC takes keys of any length");
    mac.update(message);
    mac.finalize().into_bytes().into()
}

/// Stands for [`PictureSpec::body`] in an address.
fn body_code(body: &str) -> [u8; 4] {
    let digest = Sha256::digest(body.as_bytes());
    [digest[0], digest[1], digest[2], digest[3]]
}

type Body = (&'static str, Option<&'static str>);

/// Everything that pictures show, by its code: every archetype, and every kind of
/// moon with every kind of planet.
static BODIES: LazyLock<HashMap<[u8; 4], Body>> = LazyLock::new(|| {
    let planets = known_planet_archetype_keys()
        .filter_map(known_archetype)
        .collect::<Vec<_>>();
    let mut bodies = HashMap::new();
    for planet in planets {
        bodies.insert(body_code(planet), (planet, None));
        for moon in MOON_ARCHETYPES {
            bodies.insert(body_code(&format!("{moon}@{planet}")), (moon, Some(planet)));
        }
    }
    bodies
});

fn pack(version: u16, spec: &PictureSpec) -> [u8; SPEC_BYTES] {
    let kind = PictureKind::ALL.iter().position(|kind| *kind == spec.kind);
    let phase = PHASES.iter().position(|phase| *phase == spec.phase);
    let mut packed = [0; SPEC_BYTES];
    packed[..2].copy_from_slice(&version.to_be_bytes());
    packed[2] = kind.expect("every kind is listed") as u8;
    packed[3] = phase.expect("every phase is listed") as u8;
    packed[4] = spec.development;
    packed[5..13].copy_from_slice(&spec.seed.to_be_bytes());
    packed[13..].copy_from_slice(&body_code(&spec.body()));
    packed
}

fn unpack(packed: &[u8; SPEC_BYTES]) -> Option<(u16, PictureSpec)> {
    let mut seed = [0; 8];
    seed.copy_from_slice(&packed[5..13]);
    let (archetype, parent) = *BODIES.get(&packed[13..])?;
    let spec = PictureSpec {
        kind: *PictureKind::ALL.get(usize::from(packed[2]))?,
        archetype,
        parent,
        seed: u64::from_be_bytes(seed),
        phase: *PHASES.get(usize::from(packed[3]))?,
        development: packed[4],
    };
    Some((u16::from_be_bytes([packed[0], packed[1]]), spec))
}

fn address(spec: &PictureSpec) -> String {
    let token = SEAL.close(&pack(GLOBE_RENDERER_VERSION as u16, spec));
    format!("{PREFIX}{token}{SUFFIX}")
}

fn read_name(name: &str) -> Option<(u16, PictureSpec)> {
    unpack(&SEAL.open(name.strip_suffix(SUFFIX)?)?)
}

fn key_of(version: u16, spec: &PictureSpec) -> PictureKey {
    PictureKey {
        renderer_version: i32::from(version),
        image: spec.kind.key().to_string(),
        archetype: spec.body(),
        seed: spec.seed as i64,
        phase: spec.phase.key().to_string(),
        development: i16::from(spec.development),
    }
}

// ----- Pictures of the API answers -----------------------------------------

/// A place with a stored seed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Subject {
    archetype: &'static str,
    parent: Option<&'static str>,
    seed: u64,
}

fn drawable(archetype: &str) -> &'static str {
    known_archetype(archetype).unwrap_or_else(|| {
        tracing::error!(archetype, "planet of a kind the renderer does not know");
        "mercury-like"
    })
}

impl Subject {
    pub(super) fn planet(archetype: &str, seed: i64) -> Self {
        Self {
            archetype: drawable(archetype),
            parent: None,
            seed: seed.unsigned_abs(),
        }
    }

    pub(super) fn moon(seed: i64) -> Self {
        let seed = seed.unsigned_abs();
        Self {
            archetype: moon_archetype(seed),
            parent: None,
            seed,
        }
    }

    /// For the wide views, which show the planet of the moon too.
    pub(super) fn moon_of(planet: &str, seed: i64) -> Self {
        Self {
            parent: Some(drawable(planet)),
            ..Self::moon(seed)
        }
    }

    fn view(self, kind: PictureKind, phase: GlobePhase, development: u8) -> PictureSpec {
        PictureSpec {
            kind,
            archetype: self.archetype,
            // A globe is alone, and has one address for everybody.
            parent: self.parent.filter(|_| !kind.is_globe()),
            seed: self.seed,
            phase,
            development,
        }
    }
}

/// The key of the name that belongs to a picture.
fn world_kind(spec: &PictureSpec) -> &'static str {
    WorldKind::of(spec.archetype)
        .expect("pictures are only made of known archetypes")
        .key()
}

/// What everybody may see. It never depends on construction, which players
/// must find out by espionage.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PublicPictures {
    /// Local time is the same on the map and in orbit. Neither the seed nor
    /// the development of a colony belongs in a public picture.
    day: DayPayload,
    /// What a player calls it, told by the picture alone (IMG-037).
    world_kind: &'static str,
    /// 128 pixels, transparent.
    icon_url: String,
    /// 512 pixels, transparent.
    globe_url: String,
    /// Names of the fields above whose picture is still being drawn. Until then
    /// the address gives a typical planet of the same kind.
    pictures_pending: Vec<&'static str>,
}

/// For the owner. The wide pictures show how far the place is built up.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OwnPictures {
    world_kind: &'static str,
    icon_url: String,
    globe_url: String,
    globe_night_url: String,
    /// The place from orbit, 1280 by 480.
    banner_url: String,
    /// The same, 1920 by 720.
    banner_large_url: String,
    /// The same two at night.
    banner_night_url: String,
    banner_night_large_url: String,
    /// The landscape, in the same two sizes, by day and at night.
    surface_url: String,
    surface_large_url: String,
    surface_night_url: String,
    surface_night_large_url: String,
    /// The globe with 64, 256 and 1,024 pixels. Drawn when somebody asks for them.
    globe_64_url: String,
    globe_256_url: String,
    globe_1024_url: String,
    pictures_pending: Vec<&'static str>,
    day: DayPayload,
    scenery: SceneryPayload,
}

/// How long the day of a place is, and how far it was at Unix time 0. The hour
/// there follows from it and the clock of the server (IMG-017).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DayPayload {
    length_seconds: u32,
    offset_seconds: u32,
    tidally_locked: bool,
    moon: bool,
}

impl From<game_planet_visuals::DayCycle> for DayPayload {
    fn from(day: game_planet_visuals::DayCycle) -> Self {
        Self {
            length_seconds: day.length_seconds,
            offset_seconds: day.offset_seconds,
            tidally_locked: day.tidally_locked,
            moon: day.moon,
        }
    }
}

/// Where things are in the wide pictures, in shares of their width and height,
/// for what the page lays over them.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SceneryPayload {
    disc_x: f32,
    disc_y: f32,
    /// In heights of the picture.
    disc_radius: f32,
    ringed: bool,
    horizon: f32,
    sun_right: bool,
    clouds: f32,
    solid: bool,
}

impl From<Scenery> for SceneryPayload {
    fn from(scenery: Scenery) -> Self {
        Self {
            disc_x: scenery.disc_x,
            disc_y: scenery.disc_y,
            disc_radius: scenery.disc_radius,
            ringed: scenery.ringed,
            horizon: scenery.horizon,
            sun_right: scenery.sun_right,
            clouds: scenery.clouds,
            solid: scenery.solid,
        }
    }
}

const OWN_FIELDS: [&str; 14] = [
    "iconUrl",
    "globeUrl",
    "globeNightUrl",
    "bannerUrl",
    "bannerLargeUrl",
    "bannerNightUrl",
    "bannerNightLargeUrl",
    "surfaceUrl",
    "surfaceLargeUrl",
    "surfaceNightUrl",
    "surfaceNightLargeUrl",
    "globe64Url",
    "globe256Url",
    "globe1024Url",
];
const PUBLIC_FIELDS: [&str; 2] = ["iconUrl", "globeUrl"];

/// Visible steps of construction (IMG-009): the most building levels of a
/// planet at which the step before the next one still shows.
pub(super) fn planet_development(levels: i32) -> u8 {
    step(levels, [1, 10, 40, 90, 150])
}

/// A moon has far fewer fields.
pub(super) fn moon_development(levels: i32) -> u8 {
    step(levels, [1, 3, 6, 10, 15])
}

fn step(levels: i32, from: [i32; MAX_DEVELOPMENT as usize]) -> u8 {
    from.iter().filter(|least| levels >= **least).count() as u8
}

/// The store of pictures of all shards.
#[derive(Clone)]
pub(super) struct Pictures {
    database: Option<Database>,
}

impl Pictures {
    pub(super) fn new(accounts: &AccountRepository, database: &Option<Database>) -> Self {
        Self {
            database: match accounts.several_shards() {
                Some(router) => Some(router.directory().clone()),
                None => database.clone(),
            },
        }
    }

    /// Addresses for the owner, with the present step of construction. Those
    /// that every page shows are ordered at once, so a new colony or a new step
    /// is drawn before its page is opened.
    pub(super) async fn own(&self, places: &[(Subject, u8)]) -> Vec<OwnPictures> {
        let specs = places
            .iter()
            .map(|(place, development)| {
                let (day, night) = (GlobePhase::Day, GlobePhase::Night);
                [
                    place.view(PictureKind::Globe128, day, 0),
                    place.view(PictureKind::Globe512, day, 0),
                    place.view(PictureKind::Globe512, night, *development),
                    place.view(PictureKind::Orbit1280, day, *development),
                    place.view(PictureKind::Orbit1920, day, *development),
                    place.view(PictureKind::Orbit1280, night, *development),
                    place.view(PictureKind::Orbit1920, night, *development),
                    place.view(PictureKind::Surface1280, day, *development),
                    place.view(PictureKind::Surface1920, day, *development),
                    place.view(PictureKind::Surface1280, night, *development),
                    place.view(PictureKind::Surface1920, night, *development),
                    place.view(PictureKind::Globe64, day, 0),
                    place.view(PictureKind::Globe256, day, 0),
                    place.view(PictureKind::Globe1024, day, 0),
                ]
            })
            .collect::<Vec<_>>();
        let drawn = self.drawn(&specs.concat()).await;
        let mut wanted = Vec::new();
        let answer = specs
            .iter()
            .zip(drawn.chunks(OWN_FIELDS.len()))
            .map(|(specs, drawn)| {
                wanted.extend([0, 3].into_iter().filter(|at| !drawn[*at]).map(|at| {
                    key_of(GLOBE_RENDERER_VERSION as u16, &specs[at])
                }));
                let scenery = specs[0].scenery().into();
                let [icon_url, globe_url, globe_night_url, banner_url, banner_large_url, banner_night_url, banner_night_large_url, surface_url, surface_large_url, surface_night_url, surface_night_large_url, globe_64_url, globe_256_url, globe_1024_url] =
                    specs.each_ref().map(address);
                OwnPictures {
                    world_kind: world_kind(&specs[0]),
                    icon_url,
                    globe_url,
                    globe_night_url,
                    banner_url,
                    banner_large_url,
                    banner_night_url,
                    banner_night_large_url,
                    surface_url,
                    surface_large_url,
                    surface_night_url,
                    surface_night_large_url,
                    globe_64_url,
                    globe_256_url,
                    globe_1024_url,
                    pictures_pending: pending(&OWN_FIELDS, drawn),
                    day: specs[0].day_cycle().into(),
                    scenery,
                }
            })
            .collect();
        self.order(&wanted, FIRST).await;
        answer
    }

    pub(super) async fn public(&self, places: &[Subject]) -> Vec<PublicPictures> {
        let specs = places
            .iter()
            .map(|place| {
                [PictureKind::Globe128, PictureKind::Globe512]
                    .map(|kind| place.view(kind, GlobePhase::Day, 0))
            })
            .collect::<Vec<_>>();
        let drawn = self.drawn(&specs.concat()).await;
        specs
            .iter()
            .zip(drawn.chunks(PUBLIC_FIELDS.len()))
            .map(|(specs, drawn)| {
                let [icon_url, globe_url] = specs.each_ref().map(address);
                PublicPictures {
                    day: specs[0].day_cycle().into(),
                    world_kind: world_kind(&specs[0]),
                    icon_url,
                    globe_url,
                    pictures_pending: pending(&PUBLIC_FIELDS, drawn),
                }
            })
            .collect()
    }

    /// Which pictures are there. The game goes on without the store of
    /// pictures, so a fault counts as "not yet".
    async fn drawn(&self, specs: &[PictureSpec]) -> Vec<bool> {
        let keys = specs
            .iter()
            .map(|spec| key_of(GLOBE_RENDERER_VERSION as u16, spec))
            .collect::<Vec<_>>();
        match self.try_drawn(&keys).await {
            Ok(drawn) => drawn,
            Err(error) => {
                tracing::warn!(%error, "pictures are unavailable");
                vec![false; keys.len()]
            }
        }
    }

    async fn try_drawn(&self, keys: &[PictureKey]) -> Result<Vec<bool>, String> {
        let database = self.database.as_ref().ok_or("no database")?;
        tokio::time::timeout(LOOKUP_LIMIT, database.planet_pictures_drawn(keys))
            .await
            .map_err(|_| "no answer in time".to_string())?
    }

    async fn order(&self, keys: &[PictureKey], priority: i16) {
        let Some(database) = &self.database else {
            return;
        };
        let ordered =
            tokio::time::timeout(LOOKUP_LIMIT, database.order_planet_pictures(keys, priority))
                .await
                .unwrap_or_else(|_| Err("no answer in time".to_string()));
        if let Err(error) = ordered {
            tracing::warn!(%error, "pictures could not be ordered");
        }
    }
}

fn pending(fields: &[&'static str], drawn: &[bool]) -> Vec<&'static str> {
    fields
        .iter()
        .zip(drawn)
        .filter(|(_, drawn)| !**drawn)
        .map(|(field, _)| *field)
        .collect()
}

fn priority_of(kind: PictureKind) -> i16 {
    // Only owners are given these, and each looks at one at a time.
    if matches!(kind, PictureKind::Orbit1280 | PictureKind::Surface1280) {
        FIRST
    } else {
        LATER
    }
}

// ----- Handlers ------------------------------------------------------------

async fn picture_handler(
    Path(name): Path<String>,
    headers: HeaderMap,
    Extension(cache): Extension<cache::Cache>,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some((version, spec)) = read_name(&name) else {
        return (
            StatusCode::NOT_FOUND,
            [(header::CACHE_CONTROL, DO_NOT_KEEP)],
            "There is no such picture",
        )
            .into_response();
    };
    // Validate the sealed address even on a hit. Only two possible variants,
    // regardless of the number of different Accept headers sent by clients.
    let variant = cache::Variant {
        name: name.into(),
        webp: takes_webp(&headers),
    };
    let read = async {
        let pictures = Pictures::new(&accounts, &database);
        let key = key_of(version, &spec);
        let stored = match pictures.stored(&key).await {
            Ok(stored) => stored,
            Err(error) => {
                // The stand-in says honestly what it is, and is not kept.
                tracing::warn!(%error, "pictures are unavailable");
                return picture(base_picture(&spec).to_vec(), "base", &variant, &cache).await;
            }
        };
        if let Some(platform_db::StoredPicture {
            exact: true,
            content,
        }) = stored
        {
            return picture(content, "own", &variant, &cache).await;
        }
        // Nobody draws for an older renderer any more.
        if version == GLOBE_RENDERER_VERSION as u16 {
            pictures.order(&[key], priority_of(spec.kind)).await;
        }
        match stored {
            Some(earlier) => picture(earlier.content, "earlier", &variant, &cache).await,
            None => picture(base_picture(&spec).to_vec(), "base", &variant, &cache).await,
        }
    };
    picture_response(cache.load(&variant, read).await, variant.webp)
}

impl Pictures {
    async fn stored(&self, key: &PictureKey) -> Result<Option<platform_db::StoredPicture>, String> {
        let database = self.database.as_ref().ok_or("no database")?;
        tokio::time::timeout(Duration::from_secs(3), async {
            let _permit = READS.acquire().await.map_err(|error| error.to_string())?;
            database.planet_picture(key).await
        })
        .await
        .map_err(|_| "no answer in time".to_string())?
    }
}

/// `source`: `own`, `earlier` (the same place as it looked before) or `base`
/// (a typical planet of the family).
async fn picture(
    webp: Vec<u8>,
    source: &'static str,
    variant: &cache::Variant,
    cache: &cache::Cache,
) -> cache::Picture {
    let bytes = if variant.webp {
        webp
    } else {
        match to_png(webp).await {
            Ok(png) => png,
            Err(error) => {
                tracing::error!(%error, "a stored picture could not be converted");
                return None;
            }
        }
    };
    let bytes = Bytes::from(bytes.into_boxed_slice());
    if source == "own" {
        cache.insert(variant, bytes.clone());
    }
    Some((bytes, source))
}

fn picture_response(image: cache::Picture, webp: bool) -> Response {
    match image {
        Some((bytes, source)) => reply(bytes, source, webp),
        None => service_unavailable("The picture is unavailable"),
    }
}

fn reply(bytes: Bytes, source: &'static str, webp: bool) -> Response {
    let kind = if webp { "image/webp" } else { "image/png" };
    (
        [
            (header::CONTENT_TYPE, kind),
            (
                header::CACHE_CONTROL,
                if source == "own" { KEEP } else { DO_NOT_KEEP },
            ),
            (header::VARY, "accept"),
            (header::HeaderName::from_static("x-planet-image"), source),
        ],
        bytes,
    )
        .into_response()
}

/// Browsers without WebP list the image types they know and leave it out.
fn takes_webp(headers: &HeaderMap) -> bool {
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    accept.contains("image/webp") || !accept.contains("image/")
}

/// Only the server's own pictures come here.
async fn to_png(webp: Vec<u8>) -> Result<Vec<u8>, String> {
    let _permit = CONVERSIONS
        .acquire()
        .await
        .map_err(|error| error.to_string())?;
    tokio::task::spawn_blocking(move || {
        let image = image::load_from_memory_with_format(&webp, image::ImageFormat::WebP)
            .map_err(|error| error.to_string())?;
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|error| error.to_string())?;
        Ok(png.into_inner())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Debug, Deserialize)]
struct DrawnQuery {
    names: String,
}

#[derive(Debug, Serialize)]
struct DrawnPayload {
    /// Those of the names asked for whose picture is there now.
    drawn: Vec<String>,
}

/// A page asks here whether the pictures it is waiting for are there, all in
/// one request. This also keeps them in the queue.
async fn drawn_handler(
    AuthUser(_): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
    Query(query): Query<DrawnQuery>,
) -> Response {
    let names = query.names.split(',').collect::<Vec<_>>();
    if names.len() > MAX_ASKED {
        return bad_request("At most 40 names at a time");
    }
    let known = names
        .into_iter()
        .filter_map(|name| {
            let (version, spec) = read_name(name)?;
            Some((name, key_of(version, &spec), priority_of(spec.kind)))
        })
        .filter(|(_, key, _)| key.renderer_version == GLOBE_RENDERER_VERSION as i32)
        .collect::<Vec<_>>();
    let pictures = Pictures::new(&accounts, &database);
    let keys = known
        .iter()
        .map(|(_, key, _)| key.clone())
        .collect::<Vec<_>>();
    let drawn = match pictures.try_drawn(&keys).await {
        Ok(drawn) => drawn,
        Err(error) => {
            tracing::warn!(%error, "pictures are unavailable");
            return service_unavailable("Pictures are unavailable");
        }
    };
    for priority in [FIRST, LATER] {
        let open = known
            .iter()
            .zip(&drawn)
            .filter(|((_, _, own), drawn)| *own == priority && !**drawn)
            .map(|((_, key, _), _)| key.clone())
            .collect::<Vec<_>>();
        pictures.order(&open, priority).await;
    }
    success(DrawnPayload {
        drawn: known
            .iter()
            .zip(drawn)
            .filter(|(_, drawn)| *drawn)
            .map(|((name, _, _), _)| name.to_string())
            .collect(),
    })
}

// ----- Stand-ins -----------------------------------------------------------

struct BasePictures {
    family: &'static str,
    small: &'static [u8],
    globe: &'static [u8],
    globe_night: &'static [u8],
    orbit: &'static [u8],
    orbit_night: &'static [u8],
    surface: &'static [u8],
    surface_night: &'static [u8],
}

/// Drawn by `app-planet-worker base-set crates/app-api-gateway/planet_base`.
macro_rules! base_pictures {
    ($($family:literal)*) => {
        [$(BasePictures {
            family: $family,
            small: include_bytes!(concat!("../../planet_base/", $family, "-globe-128.webp")),
            globe: include_bytes!(concat!("../../planet_base/", $family, "-globe-512.webp")),
            globe_night: include_bytes!(concat!("../../planet_base/", $family, "-globe-512-night.webp")),
            orbit: include_bytes!(concat!("../../planet_base/", $family, "-orbit-1280.webp")),
            orbit_night: include_bytes!(concat!("../../planet_base/", $family, "-orbit-1280-night.webp")),
            surface: include_bytes!(concat!("../../planet_base/", $family, "-surface-1280.webp")),
            surface_night: include_bytes!(concat!("../../planet_base/", $family, "-surface-1280-night.webp")),
        }),*]
    };
}

static BASE: [BasePictures; 15] = base_pictures! {
    "rocky" "moon" "temperate" "ocean" "desert" "ice" "gas-giant" "ice-giant" "lava" "sulfur"
    "clouded" "carbon" "exotic" "eyeball" "city"
};

fn base_picture(spec: &PictureSpec) -> &'static [u8] {
    let family = spec.family();
    let base = BASE
        .iter()
        .find(|base| base.family == family.key())
        .unwrap_or(&BASE[0]);
    let (day, night) = match spec.kind {
        PictureKind::Globe64 | PictureKind::Globe128 => (base.small, base.small),
        PictureKind::Globe256 | PictureKind::Globe512 | PictureKind::Globe1024 => {
            (base.globe, base.globe_night)
        }
        PictureKind::Orbit1280 | PictureKind::Orbit1920 => (base.orbit, base.orbit_night),
        PictureKind::Surface1280 | PictureKind::Surface1920 => (base.surface, base.surface_night),
    };
    if spec.phase == GlobePhase::Night {
        night
    } else {
        day
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_planet_visuals::GlobeFamily;
    use std::collections::BTreeSet;

    fn spec(seed: u64, development: u8) -> PictureSpec {
        PictureSpec {
            kind: PictureKind::Orbit1280,
            archetype: "ocean",
            parent: None,
            seed,
            phase: GlobePhase::Day,
            development,
        }
    }

    #[test]
    fn an_address_gives_back_what_it_was_made_from() {
        for kind in PictureKind::ALL {
            for phase in PHASES {
                let spec = PictureSpec {
                    kind,
                    phase,
                    ..spec((1 << 52) - 1, 5)
                };
                let address = address(&spec);
                assert_eq!(
                    address,
                    super::address(&spec),
                    "equal pictures, equal address"
                );
                let name = address.strip_prefix(PREFIX).unwrap();
                assert_eq!(read_name(name), Some((GLOBE_RENDERER_VERSION as u16, spec)));
            }
        }
    }

    #[tokio::test]
    async fn only_finished_variants_are_reusable_after_address_validation() {
        let cache = cache::Cache::new(4 * 1024 * 1024);
        let request = |name: &str, accept: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT, header::HeaderValue::from_static(accept));
            picture_handler(
                Path(name.to_owned()),
                headers,
                Extension(cache.clone()),
                Extension(AccountRepository::in_memory()),
                Extension(None),
            )
        };
        let place = PictureSpec {
            kind: PictureKind::Globe128,
            ..spec(77, 1)
        };
        let url = address(&place);
        let name = url.strip_prefix(PREFIX).unwrap();
        let webp = cache::Variant {
            name: name.into(),
            webp: true,
        };
        let png = cache::Variant {
            name: name.into(),
            webp: false,
        };
        for source in ["earlier", "base"] {
            let fallback = picture_response(picture(vec![1], source, &webp, &cache).await, true);
            assert_eq!(fallback.headers()[header::CACHE_CONTROL], DO_NOT_KEEP);
            assert!(cache.get(&webp).is_none());
        }

        // Simulate the renderer finishing, then serve a hit with no database.
        let data = base_picture(&place);
        let _ = picture(data.to_vec(), "own", &webp, &cache).await;
        let hit = request(name, "image/webp,*/*").await;
        assert_eq!(hit.headers()[header::CACHE_CONTROL], KEEP);
        assert_eq!(hit.headers()[header::VARY], "accept");
        assert_eq!(hit.headers()["x-planet-image"], "own");
        assert_eq!(hit.headers()[header::CONTENT_TYPE], "image/webp");
        assert_eq!(hyper::body::to_bytes(hit.into_body()).await.unwrap(), data);
        assert!(cache.get(&png).is_none());
        let failed = picture_response(picture(vec![1], "own", &png, &cache).await, false);
        assert_eq!(failed.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(cache.get(&png).is_none());
        let _ = picture(data.to_vec(), "own", &png, &cache).await;
        let hit = request(name, "image/png").await;
        assert_eq!(hit.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(hit.headers()[header::CACHE_CONTROL], KEEP);
        assert!(hyper::body::to_bytes(hit.into_body())
            .await
            .unwrap()
            .starts_with(b"\x89PNG"));

        let changed = address(&PictureSpec {
            development: 2,
            ..place
        });
        let miss = request(changed.strip_prefix(PREFIX).unwrap(), "*/*").await;
        assert_eq!(miss.headers()["x-planet-image"], "base");
        assert_eq!(miss.headers()[header::CACHE_CONTROL], DO_NOT_KEEP);
        let bad = cache::Variant {
            name: "bad.webp".into(),
            webp: true,
        };
        cache.insert(&bad, Bytes::from_static(b"never served"));
        assert_eq!(
            request(&bad.name, "*/*").await.status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn a_changed_or_foreign_address_is_refused() {
        let address = address(&spec(77, 2));
        let name = address.strip_prefix(PREFIX).unwrap();
        for at in 0..name.len() - SUFFIX.len() {
            let mut bytes = name.as_bytes().to_vec();
            bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
            let changed = String::from_utf8(bytes).unwrap();
            assert_eq!(read_name(&changed), None, "{changed}");
        }
        let other = Seal::new(b"another key").close(&pack(34, &spec(77, 2)));
        for bad in [
            &format!("{other}{SUFFIX}"),
            "",
            ".webp",
            "x.webp",
            &name.repeat(500),
        ] {
            assert_eq!(read_name(bad), None);
        }
    }

    #[test]
    fn neighbouring_planets_have_unrelated_addresses() {
        let first = address(&spec(1000, 0));
        let second = address(&spec(1001, 0));
        let same = first
            .bytes()
            .zip(second.bytes())
            .filter(|(a, b)| a == b)
            .count();
        assert!(same < PREFIX.len() + SUFFIX.len() + 12, "{first} {second}");
    }

    #[test]
    fn archetypes_have_different_codes() {
        let keys = known_planet_archetype_keys()
            .filter_map(known_archetype)
            .collect::<BTreeSet<_>>();
        assert_eq!(BODIES.len(), keys.len() * (1 + MOON_ARCHETYPES.len()));
    }

    #[test]
    fn tidal_lock_and_moon_clock_are_distinct_on_the_wire() {
        let clock = |place: Subject| {
            let spec = place.view(PictureKind::Globe128, GlobePhase::Day, 0);
            serde_json::to_value(DayPayload::from(spec.day_cycle())).unwrap()
        };
        let planet = clock(Subject::planet("twilight-belt", 19));
        assert_eq!(planet["tidallyLocked"], true);
        assert_eq!(planet["moon"], false);
        let moon = clock(Subject::moon_of("twilight-belt", 19));
        assert_eq!(moon["tidallyLocked"], false);
        assert_eq!(moon["moon"], true);
    }

    #[test]
    fn a_moon_has_its_planet_beside_it_in_the_wide_views_only() {
        let moon = Subject::moon_of("ocean", 77);
        for kind in PictureKind::ALL {
            let spec = moon.view(kind, GlobePhase::Day, 0);
            assert_eq!(spec.parent, (!kind.is_globe()).then_some("ocean"));
            let name = address(&spec);
            let read = read_name(name.strip_prefix(PREFIX).unwrap());
            assert_eq!(read, Some((GLOBE_RENDERER_VERSION as u16, spec.clone())));
            let everybody = Subject::moon(77).view(kind, GlobePhase::Day, 0);
            assert_eq!(everybody == spec, kind.is_globe());
        }
    }

    #[test]
    fn every_family_has_its_own_stand_ins() {
        for family in GlobeFamily::ALL {
            let base = BASE.iter().find(|base| base.family == family.key());
            let base = base.unwrap_or_else(|| panic!("{}", family.key()));
            for (bytes, width) in [
                (base.small, 128),
                (base.globe, 512),
                (base.orbit, 1280),
                (base.surface, 1280),
            ] {
                let image =
                    image::load_from_memory_with_format(bytes, image::ImageFormat::WebP).unwrap();
                assert_eq!(image.width(), width);
            }
        }
    }

    #[test]
    fn construction_shows_in_five_steps() {
        let steps = [0, 1, 9, 10, 40, 90, 150, 400].map(planet_development);
        assert_eq!(steps, [0, 1, 1, 2, 3, 4, 5, 5]);
        assert_eq!(moon_development(0), 0);
        assert_eq!(moon_development(20), MAX_DEVELOPMENT);
    }

    #[test]
    fn webp_unless_a_browser_lists_images_without_it() {
        let takes = |accept: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT, accept.parse().unwrap());
            takes_webp(&headers)
        };
        assert!(takes("image/avif,image/webp,image/apng,*/*;q=0.8"));
        assert!(takes("*/*"));
        assert!(takes_webp(&HeaderMap::new()));
        assert!(!takes(
            "image/png,image/svg+xml,image/*;q=0.8,video/*;q=0.8,*/*;q=0.5"
        ));
    }
}
