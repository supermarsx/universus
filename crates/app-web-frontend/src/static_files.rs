//! Style sheet, scripts, font and artwork, embedded in the program.
//!
//! Each name contains a digest of the contents, so browsers may keep a file
//! for good and still get a new version at once.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, LazyLock};

use app_admin_web::PackedFile;
use axum::body::Body;
use axum::extract::{Extension, FromRequestParts, Path};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::{client, i18n, objects, styles, AppState};

pub(crate) const ROUTE: &str = "/static/:file";
const PREFIX: &str = "/static/";

struct StaticFile {
    contents: PackedFile,
    /// Exists only where developer pages do.
    developer: bool,
}

#[derive(Default)]
struct StaticFiles {
    /// By name with digest.
    files: HashMap<String, StaticFile>,
    /// Address by plain name.
    urls: HashMap<String, String>,
}

impl StaticFiles {
    fn add(&mut self, name: &str, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        let (stem, extension) = name.rsplit_once('.').expect("file name with extension");
        // Its keys are fixed, so every instance of a build agrees.
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let file = format!("{stem}.{:016x}.{extension}", hasher.finish());
        self.urls
            .insert(name.to_string(), format!("{PREFIX}{file}"));
        #[cfg(debug_assertions)]
        let developer = name == "gallery.js"
            || name.starts_with(format!("text-{}.", i18n::PSEUDO_TAG).as_str());
        #[cfg(not(debug_assertions))]
        let developer = false;
        let contents = PackedFile::new(extension, bytes);
        self.files.insert(
            file,
            StaticFile {
                contents,
                developer,
            },
        );
    }
}

macro_rules! add_embedded {
    ($files:ident, $($path:literal => $name:literal),+ $(,)?) => {
        $($files.add($name, &include_bytes!(concat!("../static/", $path))[..]);)+
    };
}

static FILES: LazyLock<StaticFiles> = LazyLock::new(|| {
    let mut files = StaticFiles::default();
    add_embedded!(files,
        "icons.svg" => "icons.svg",
        "icons/icons-core-1.webp" => "icons-core-1.webp",
        "icons/icons-core-2.webp" => "icons-core-2.webp",
        "icons/icons-core-3.webp" => "icons-core-3.webp",
        "icons/icons-things-3.webp" => "icons-things-3.webp",
        "icons/icons-things-1.webp" => "icons-things-1.webp",
        "icons/icons-things-2.webp" => "icons-things-2.webp",
        "fonts/archivo.woff2" => "archivo.woff2",
        "fonts/inter.woff2" => "inter.woff2",
        "art/first-light.webp" => "first-light.webp",
        "art/horizon.webp" => "horizon.webp",
        "art/shop-premium.webp" => "shop-premium.webp",
        "art/profile-flags.webp" => "profile-flags.webp",
        "art/shop-beams.webp" => "shop-beams.webp",
        "art/alliance-pins.webp" => "alliance-pins.webp",
        "art/service-pins.webp" => "service-pins.webp",
        "art/shop-pins.webp" => "shop-pins.webp",
        "art/shop-legends.webp" => "shop-legends.webp",
        "art/matrix-sentinel.webp" => "matrix-sentinel.webp",
        "art/event-horizon.webp" => "event-horizon.webp",
        "art/void-whale.webp" => "void-whale.webp",
        "art/archivist.webp" => "archivist.webp",
        "art/spore.webp" => "spore.webp",
        "art/solaris.webp" => "solaris.webp",
        "art/eclipse.webp" => "eclipse.webp",
        "art/solar-foundry.webp" => "solar-foundry.webp",
        "art/solar-crystal.webp" => "solar-crystal.webp",
        "art/solar-deuterium.webp" => "solar-deuterium.webp",
        "art/uwu.webp" => "uwu.webp",
        "art/empty-bag.webp" => "empty-bag.webp",
        "art/office-outlaw.webp" => "office-outlaw.webp",
        "art/space-mate.webp" => "space-mate.webp",
        "art/programmer-socks.webp" => "programmer-socks.webp",
        "art/shop-avatars.webp" => "shop-avatars.webp",
        "art/shop-matrix.webp" => "shop-matrix.webp",
        "art/first-signal.webp" => "first-signal.webp",
        "art/shop-matter.webp" => "shop-matter.webp",
        "art/horizon-small.webp" => "horizon-small.webp",
        "art/fleet-960.webp" => "fleet-960.webp",
        "art/fleet-1920.webp" => "fleet-1920.webp",
        "art/galaxy-960.webp" => "galaxy-960.webp",
        "art/galaxy-1920.webp" => "galaxy-1920.webp",
        "art/moons-960.webp" => "moons-960.webp",
        "art/moons-1920.webp" => "moons-1920.webp",
        "art/missiles-960.webp" => "missiles-960.webp",
        "art/missiles-1920.webp" => "missiles-1920.webp",
        "art/reports-960.webp" => "reports-960.webp",
        "art/reports-1920.webp" => "reports-1920.webp",
        "art/achievements-960.webp" => "achievements-960.webp",
        "art/achievements-1920.webp" => "achievements-1920.webp",
        "art/fleet-night-960.webp" => "fleet-night-960.webp",
        "art/fleet-night-1920.webp" => "fleet-night-1920.webp",
        "art/moons-night-960.webp" => "moons-night-960.webp",
        "art/moons-night-1920.webp" => "moons-night-1920.webp",
        "art/missiles-night-960.webp" => "missiles-night-960.webp",
        "art/missiles-night-1920.webp" => "missiles-night-1920.webp",
        "art/reports-night-960.webp" => "reports-night-960.webp",
        "art/reports-night-1920.webp" => "reports-night-1920.webp",
        "art/lobby-960.webp" => "lobby-960.webp",
        "art/lobby-1920.webp" => "lobby-1920.webp",
        "art/lobby-night-960.webp" => "lobby-night-960.webp",
        "art/lobby-night-1920.webp" => "lobby-night-1920.webp",
        "art/support-960.webp" => "support-960.webp",
        "art/support-1920.webp" => "support-1920.webp",
        "art/support-night-960.webp" => "support-night-960.webp",
        "art/support-night-1920.webp" => "support-night-1920.webp",
        "art/announcements-960.webp" => "announcements-960.webp",
        "art/announcements-1920.webp" => "announcements-1920.webp",
        "art/announcements-night-960.webp" => "announcements-night-960.webp",
        "art/announcements-night-1920.webp" => "announcements-night-1920.webp",
        "art/notifications-960.webp" => "notifications-960.webp",
        "art/notifications-1920.webp" => "notifications-1920.webp",
        "art/notifications-night-960.webp" => "notifications-night-960.webp",
        "art/notifications-night-1920.webp" => "notifications-night-1920.webp",
        "art/simulator-960.webp" => "simulator-960.webp",
        "art/simulator-1920.webp" => "simulator-1920.webp",
        "art/alliance-960.webp" => "alliance-960.webp",
        "art/alliance-night-960.webp" => "alliance-night-960.webp",
        "art/alliance-night-1920.webp" => "alliance-night-1920.webp",
        "art/find-night-960.webp" => "find-night-960.webp",
        "art/find-night-1920.webp" => "find-night-1920.webp",
        "art/manage-night-960.webp" => "manage-night-960.webp",
        "art/manage-night-1920.webp" => "manage-night-1920.webp",
        "art/diplomacy-night-960.webp" => "diplomacy-night-960.webp",
        "art/diplomacy-night-1920.webp" => "diplomacy-night-1920.webp",
        "art/wars-night-960.webp" => "wars-night-960.webp",
        "art/wars-night-1920.webp" => "wars-night-1920.webp",
        "art/depot-night-960.webp" => "depot-night-960.webp",
        "art/depot-night-1920.webp" => "depot-night-1920.webp",
        "art/buildings-night-960.webp" => "buildings-night-960.webp",
        "art/treasury-night-960.webp" => "treasury-night-960.webp",
        "art/buildings-night-1920.webp" => "buildings-night-1920.webp",
        "art/treasury-night-1920.webp" => "treasury-night-1920.webp",
        "art/marketplace-night-960.webp" => "marketplace-night-960.webp",
        "art/marketplace-night-1920.webp" => "marketplace-night-1920.webp",
        "art/alliance-1920.webp" => "alliance-1920.webp",
        "art/diplomacy-960.webp" => "diplomacy-960.webp",
        "art/diplomacy-1920.webp" => "diplomacy-1920.webp",
        "art/buildings-960.webp" => "buildings-960.webp",
        "art/treasury-960.webp" => "treasury-960.webp",
        "art/buildings-1920.webp" => "buildings-1920.webp",
        "art/treasury-1920.webp" => "treasury-1920.webp",
        "art/depot-960.webp" => "depot-960.webp",
        "art/depot-1920.webp" => "depot-1920.webp",
        "art/wars-960.webp" => "wars-960.webp",
        "art/wars-1920.webp" => "wars-1920.webp",
        "art/manage-960.webp" => "manage-960.webp",
        "art/manage-1920.webp" => "manage-1920.webp",
        "art/find-960.webp" => "find-960.webp",
        "art/find-1920.webp" => "find-1920.webp",
        "art/marketplace-960.webp" => "marketplace-960.webp",
        "art/marketplace-1920.webp" => "marketplace-1920.webp",
        "art/shop-960.webp" => "shop-960.webp",
        "art/shop-1920.webp" => "shop-1920.webp",
        "art/matrix-shop-960.webp" => "matrix-shop-960.webp",
        "art/matrix-shop-1920.webp" => "matrix-shop-1920.webp",
        "art/matrix-shop-night-960.webp" => "matrix-shop-night-960.webp",
        "art/matrix-shop-night-1920.webp" => "matrix-shop-night-1920.webp",
        "art/command-console.webp" => "command-console.webp",
        "art/shop-themes.webp" => "shop-themes.webp",
        "art/settings-notifications-960.webp" => "settings-notifications-960.webp",
        "art/settings-notifications-1920.webp" => "settings-notifications-1920.webp",
        "art/settings-appearance-960.webp" => "settings-appearance-960.webp",
        "art/settings-appearance-1920.webp" => "settings-appearance-1920.webp",
        "art/settings-security-960.webp" => "settings-security-960.webp",
        "art/settings-security-1920.webp" => "settings-security-1920.webp",
        "art/settings-2fa-960.webp" => "settings-2fa-960.webp",
        "art/settings-2fa-1920.webp" => "settings-2fa-1920.webp",
        "art/settings-password-960.webp" => "settings-password-960.webp",
        "art/settings-password-1920.webp" => "settings-password-1920.webp",
        "art/settings-email-960.webp" => "settings-email-960.webp",
        "art/settings-email-1920.webp" => "settings-email-1920.webp",
        "art/settings-phone-960.webp" => "settings-phone-960.webp",
        "art/settings-phone-1920.webp" => "settings-phone-1920.webp",
        "art/settings-assistants-960.webp" => "settings-assistants-960.webp",
        "art/settings-assistants-1920.webp" => "settings-assistants-1920.webp",
        "art/settings-privacy-960.webp" => "settings-privacy-960.webp",
        "art/settings-privacy-1920.webp" => "settings-privacy-1920.webp",
        "art/settings-960.webp" => "settings-960.webp",
        "art/settings-1920.webp" => "settings-1920.webp",
        "art/vacation-960.webp" => "vacation-960.webp",
        "art/vacation-1920.webp" => "vacation-1920.webp",
        "art/vacation-night-960.webp" => "vacation-night-960.webp",
        "art/vacation-night-1920.webp" => "vacation-night-1920.webp",
        "art/leaderboard-960.webp" => "leaderboard-960.webp",
        "art/leaderboard-1920.webp" => "leaderboard-1920.webp",
        "art/secret.webp" => "secret.webp",
        "art/goals-a.webp" => "goals-a.webp",
        "art/goals-b.webp" => "goals-b.webp",
        "art/research-day-960.webp" => "research-day-960.webp",
        "art/research-day-1920.webp" => "research-day-1920.webp",
        "art/research-night-960.webp" => "research-night-960.webp",
        "art/research-night-1920.webp" => "research-night-1920.webp",
        "art/shipyard-day-960.webp" => "shipyard-day-960.webp",
        "art/shipyard-day-1920.webp" => "shipyard-day-1920.webp",
        "art/shipyard-night-960.webp" => "shipyard-night-960.webp",
        "art/shipyard-night-1920.webp" => "shipyard-night-1920.webp",
        "art/defences-day-960.webp" => "defences-day-960.webp",
        "art/defences-day-1920.webp" => "defences-day-1920.webp",
        "art/defences-night-960.webp" => "defences-night-960.webp",
        "art/defences-night-1920.webp" => "defences-night-1920.webp",
        "art/button-grain.webp" => "button-grain.webp",
        "art/brushed-metal.webp" => "brushed-metal.webp",
        "art/sky-surface.webp" => "sky-surface.webp",
        "art/sky-band.webp" => "sky-band.webp",
        "art/sky-moon.webp" => "sky-moon.webp",
        "art/lunar-disc.webp" => "lunar-disc.webp",
        "art/sky-still.webp" => "sky-still.webp",
        "art/sky-uhd.webp" => "sky-uhd.webp",
        "art/sky-still-globe.webp" => "sky-still-globe.webp",
        "art/world-0.webp" => "world-0.webp",
        "art/world-1.webp" => "world-1.webp",
        "art/world-2.webp" => "world-2.webp",
        "art/world-3.webp" => "world-3.webp",
        "art/world-4.webp" => "world-4.webp",
        "art/world-5.webp" => "world-5.webp",
        "art/clouds.webp" => "clouds.webp",
        // Of the installed app, see `install.rs`.
        "app/icon-192.png" => "icon-192.png",
        "app/icon-512.png" => "icon-512.png",
        "app/icon-maskable-192.png" => "icon-maskable-192.png",
        "app/icon-maskable-512.png" => "icon-maskable-512.png",
        "app/icon-mono-512.png" => "icon-mono-512.png",
        "app/apple-180.png" => "apple-180.png",
        "app/overview-wide.webp" => "overview-wide.webp",
        "app/overview-narrow.webp" => "overview-narrow.webp",
        // Brightness only, for masks in the colours of a theme.
        "space/space-nebula-960.webp" => "space-nebula-960.webp",
        "space/space-nebula-1920.webp" => "space-nebula-1920.webp",
        "space/space-nebula-2880.webp" => "space-nebula-2880.webp",
        "space/space-veil-960.webp" => "space-veil-960.webp",
        "space/space-veil-1920.webp" => "space-veil-1920.webp",
        "space/space-veil-2880.webp" => "space-veil-2880.webp",
        "space/space-stars-960.webp" => "space-stars-960.webp",
        "space/space-stars-1920.webp" => "space-stars-1920.webp",
        "space/space-stars-2880.webp" => "space-stars-2880.webp",
        "space/space-stars-warm-960.webp" => "space-stars-warm-960.webp",
        "space/space-stars-warm-1920.webp" => "space-stars-warm-1920.webp",
        "space/space-stars-warm-2880.webp" => "space-stars-warm-2880.webp",
    );
    files.add("offline.js", client::OFFLINE_JS.as_bytes());
    let css = styles::shared_sheet(|name| files.urls[name].clone());
    files.add("site.css", css.into_bytes());
    let game = styles::game_sheet(|name| files.urls[name].clone());
    files.add("play.css", game.into_bytes());
    files.add("picker.css", include_bytes!("styles/picker.css").as_slice());
    for (file, bytes) in objects::files() {
        let contents = PackedFile::new("webp", bytes.into());
        let developer = false;
        files.files.insert(
            file,
            StaticFile {
                contents,
                developer,
            },
        );
    }
    files.add("site.js", objects::filled(&client::CLIENT_JS).into_bytes());
    files.add(
        "public.js",
        objects::filled(&client::PUBLIC_JS).into_bytes(),
    );
    files.add("sky.js", client::SKY_JS.as_bytes());
    #[cfg(debug_assertions)]
    files.add(
        "gallery.js",
        objects::filled(&client::GALLERY_JS).into_bytes(),
    );
    for (name, script) in i18n::scripts() {
        files.add(&name, script.into_bytes());
    }
    files.add("guide.js", game_guide::site::SCRIPT.as_bytes());
    for (name, index) in crate::pages::help::indexes() {
        files.add(&name, index.into_bytes());
    }
    files
});

/// Changes with any of the files that make up a page. An open page that learns
/// of another version loads its next page whole (UIX-017).
pub(crate) static VERSION: LazyLock<String> = LazyLock::new(|| {
    let mut names: Vec<_> = FILES.files.keys().collect();
    names.sort();
    let mut hasher = DefaultHasher::new();
    names.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
});

/// Packs the files, so that the first visitor does not wait for it.
pub(crate) fn prepare() {
    LazyLock::force(&FILES);
}

/// Address of an embedded file, by its plain name.
pub(crate) fn url(name: &str) -> &'static str {
    FILES
        .urls
        .get(name)
        .unwrap_or_else(|| panic!("{name} is not in static_files.rs"))
}

pub(crate) async fn serve(
    Extension(state): Extension<Arc<AppState>>,
    request: Request<Body>,
) -> Response {
    // All generated URLs are plain ASCII. Borrow the key and headers directly:
    // extracting HeaderMap clones even the cookies for each portrait or tile.
    if let Some(name) = request.uri().path().strip_prefix(PREFIX) {
        if !name.contains('%') {
            return answer(name, state.developer_pages, request.headers());
        }
    }
    // Preserve Axum's decoding and rejection of invalid UTF-8 for escaped URLs.
    let (mut parts, _) = request.into_parts();
    match Path::<String>::from_request_parts(&mut parts, &()).await {
        Ok(Path(name)) => answer(&name, state.developer_pages, &parts.headers),
        Err(error) => error.into_response(),
    }
}

fn answer(name: &str, developer: bool, asked: &HeaderMap) -> Response {
    match FILES.files.get(name) {
        Some(file) if developer || !file.developer => (
            [(CACHE_CONTROL, "public, max-age=31536000, immutable")],
            file.contents.answer(asked),
        )
            .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE};
    use axum::{routing::get, Router};
    use tower::ServiceExt;

    async fn fetch(path: &str, developer: bool) -> Response {
        let mut state = crate::test_support::test_state();
        state.developer_pages = developer;
        Router::new()
            .route(ROUTE, get(serve))
            .layer(Extension(Arc::new(state)))
            .oneshot(
                Request::get(path)
                    .header(ACCEPT_ENCODING, "gzip")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn static_delivery_preserves_encoding_and_escapes() {
        let image = objects::resource_url("metal").unwrap();
        let response = fetch(&format!("{image}?v=1"), false).await;
        assert_eq!(response.headers()[CONTENT_TYPE], "image/webp");
        assert!(!response.headers().contains_key(CONTENT_ENCODING));
        for path in [
            url("site.js").to_owned(),
            url("site.js").replace("site.", "%73ite."),
        ] {
            let response = fetch(&path, false).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[CONTENT_ENCODING], "gzip");
            assert_eq!(
                response.headers()[CACHE_CONTROL],
                "public, max-age=31536000, immutable"
            );
        }
        assert_eq!(
            fetch("/static/%FF", false).await.status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            fetch("/static/unknown.js", false).await.status(),
            StatusCode::NOT_FOUND
        );
    }

    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn static_delivery_protects_developer_assets() {
        for path in [
            url("gallery.js").to_owned(),
            url("gallery.js").replace("gallery.", "%67allery."),
        ] {
            assert_eq!(fetch(&path, false).await.status(), StatusCode::NOT_FOUND);
            assert_eq!(fetch(&path, true).await.status(), StatusCode::OK);
        }
    }
}
