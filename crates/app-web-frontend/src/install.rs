//! The player site as an installed app: what a browser needs to install it, the
//! service worker, and the page for the time without a connection (UIX-020 to
//! UIX-023).
//!
//! Nothing here names a player, so none of it looks at a session. Pages for
//! staff who look at a player's game, and the admin site, link to none of it.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Extension, Path, Query};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::json;

use crate::i18n::{self, Locale};
use crate::layout::{brand, Document};
use crate::pages::public::local_path;
use crate::static_files::{url, VERSION};
use crate::styles::BACKGROUND;
use crate::{client, pages, AppState};

/// `off` takes a faulty worker out of every browser: see
/// docs/server-admin/troubleshooting.md.
pub(crate) const SETTING: &str = "SERVICE_WORKER";

/// What a long press on the icon of the app offers.
const SHORTCUTS: [&str; 4] = ["/buildings", "/fleet", "/galaxy", "/messages"];

pub(crate) fn routes() -> Router {
    Router::new()
        .route("/sw.js", get(worker))
        .route("/app/manifest/:file", get(manifest))
        .route("/app/offline/:tag", get(offline_page))
        .route("/app/enter", get(enter))
}

/// Whether browsers may use the worker. Anything but `off` means yes.
pub(crate) fn worker_wanted(setting: Option<&str>) -> bool {
    match setting.map(str::trim) {
        Some("off") => false,
        None | Some("" | "on") => true,
        Some(_) => {
            tracing::error!("{SETTING} must be on or off; it counts as on");
            true
        }
    }
}

/// For `<head>`. The manifest is asked for with cookies and passwords, so that
/// it also comes through a password in front of the site.
pub(crate) fn head(state: &AppState, locale: &Locale) -> String {
    format!(
        r#"<link rel="manifest" href="/app/manifest/{tag}.webmanifest" crossorigin="use-credentials">
  <link rel="apple-touch-icon" href="{apple}">
  <meta name="mobile-web-app-capable" content="yes">
  <meta name="apple-mobile-web-app-capable" content="yes">
  <meta name="apple-mobile-web-app-title" content="Universus">
  <meta name="apple-mobile-web-app-status-bar-style" content="black">
  <meta name="service-worker" content="{worker}">"#,
        tag = locale.tag,
        apple = url("apple-180.png"),
        worker = if state.service_worker { "on" } else { "off" },
    )
}

/// Not kept without asking: a new build must be seen at once.
const ASK_AGAIN: (axum::http::HeaderName, &str) = (CACHE_CONTROL, "no-cache");

async fn worker(Extension(state): Extension<Arc<AppState>>) -> Response {
    let script = if state.service_worker {
        worker_script()
    } else {
        include_str!("client/worker_off.js").to_string()
    };
    ([(CONTENT_TYPE, "text/javascript"), ASK_AGAIN], script).into_response()
}

fn worker_script() -> String {
    let shell = [
        "site.css",
        "offline.js",
        "icons.svg",
        "archivo.woff2",
        "inter.woff2",
        "world-0.webp",
    ]
    .map(url);
    // Not the way back from a provider, and not the pages for staff.
    let pages: Vec<_> = pages::routes()
        .iter()
        .map(|entry| entry.path)
        .filter(|path| !path.starts_with("/oauth") && *path != "/staff-view")
        .collect();
    let languages: BTreeMap<_, _> = i18n::offered(false)
        .iter()
        .map(|locale| (locale.tag, format!("/app/offline/{}", locale.tag)))
        .collect();
    format!(
        "const BUILD={};const SHELL={};const PAGES={};const LANGUAGES={};\n{}",
        json!(*VERSION),
        json!(shell),
        json!(pages),
        json!(languages),
        client::WORKER_JS,
    )
}

async fn manifest(Path(file): Path<String>) -> Response {
    let locale = file
        .strip_suffix(".webmanifest")
        .and_then(|tag| i18n::find(tag, false));
    let Some(locale) = locale else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let app_picture = |name: &str, size: &str, purpose: &str| json!({"src": url(name), "sizes": size, "type": "image/png", "purpose": purpose});
    let screenshot = |name: &str, size: &str, form: &str, page: &str| json!({"src": url(name), "sizes": size, "type": "image/webp", "form_factor": form, "label": locale.page_title(page)});
    let shortcuts: Vec<_> = SHORTCUTS
        .iter()
        .map(|path| {
            json!({
                "name": locale.page_title(path),
                "url": path,
                "icons": [app_picture("icon-192.png", "192x192", "any")],
            })
        })
        .collect();
    let manifest = json!({
        // Stays the same for good: a browser knows the app by it.
        "id": "/",
        "name": "Universus",
        "short_name": "Universus",
        "description": locale.text("shell.app.about"),
        "lang": locale.tag,
        "dir": "ltr",
        "start_url": "/overview",
        "scope": "/",
        "display": "standalone",
        "background_color": BACKGROUND,
        "theme_color": BACKGROUND,
        "categories": ["games", "entertainment"],
        "icons": [
            app_picture("icon-192.png", "192x192", "any"),
            app_picture("icon-512.png", "512x512", "any"),
            app_picture("icon-maskable-192.png", "192x192", "maskable"),
            app_picture("icon-maskable-512.png", "512x512", "maskable"),
            app_picture("icon-mono-512.png", "512x512", "monochrome"),
        ],
        "screenshots": [
            screenshot("overview-wide.webp", "1280x800", "wide", "/overview"),
            screenshot("overview-narrow.webp", "750x1334", "narrow", "/overview"),
        ],
        "shortcuts": shortcuts,
    });
    (
        [(CONTENT_TYPE, "application/manifest+json"), ASK_AGAIN],
        manifest.to_string(),
    )
        .into_response()
}

/// What the worker shows when a page cannot be loaded. It knows nobody.
async fn offline_page(Path(tag): Path<String>) -> Response {
    let Some(locale) = i18n::find(&tag, false) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let body = locale
        .render(
            r#"<header class="public-header">@brand</header>
<main id="content" class="public-page" tabindex="-1">
  <h1>{{shell.app.offline.title}}</h1>
  <p>{{shell.app.offline.text}}</p>
  <p><button type="button" data-retry>{{shell.view.retry}}</button></p>
</main>"#,
        )
        .replace("@brand", &brand("/"));
    let html = Document {
        locale,
        title: locale.text("shell.app.offline.title"),
        meta: "",
        attributes: r#"class="public auth-page""#,
        body: &body,
        script: "offline.js",
    }
    .render();
    ([ASK_AGAIN], Html(html)).into_response()
}

#[derive(Default, Deserialize)]
struct Entrance {
    #[serde(default)]
    next: String,
}

/// Where a password in front of the site is asked for: browsers do that only
/// for an address that the worker leaves alone.
async fn enter(Query(entrance): Query<Entrance>) -> Redirect {
    Redirect::to(local_path(&entrance.next).unwrap_or("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn get_from(state: AppState, path: &str) -> (Response, String) {
        let response = crate::build_router_with_state(state)
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        let bytes = hyper::body::to_bytes(body).await.unwrap();
        (
            Response::from_parts(parts, axum::body::boxed(Body::empty())),
            String::from_utf8(bytes.to_vec()).unwrap(),
        )
    }

    #[tokio::test]
    async fn every_language_has_a_manifest_that_browsers_can_install() {
        for locale in i18n::offered(false) {
            let path = format!("/app/manifest/{}.webmanifest", locale.tag);
            let (response, text) = get_from(test_state(), &path).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.headers()[CONTENT_TYPE],
                "application/manifest+json"
            );
            let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(manifest["lang"], locale.tag);
            assert_eq!(manifest["id"], "/");
            assert!(manifest["description"].as_str().unwrap().len() > 20);
            for shortcut in manifest["shortcuts"].as_array().unwrap() {
                let path = shortcut["url"].as_str().unwrap();
                assert!(pages::routes().iter().any(|entry| entry.path == path));
            }
            let sizes: Vec<_> = manifest["icons"]
                .as_array()
                .unwrap()
                .iter()
                .map(|icon| {
                    (
                        icon["purpose"].as_str().unwrap(),
                        icon["sizes"].as_str().unwrap(),
                    )
                })
                .collect();
            for needed in [
                ("any", "192x192"),
                ("any", "512x512"),
                ("maskable", "512x512"),
            ] {
                assert!(sizes.contains(&needed), "{needed:?}");
            }
        }
        let (response, _) = get_from(test_state(), "/app/manifest/xx.webmanifest").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    /// Width and height are in the files as the manifest says.
    #[test]
    fn icons_have_their_size_and_stay_small() {
        for (name, bytes, size) in [
            (
                "192",
                &include_bytes!("../static/app/icon-192.png")[..],
                192,
            ),
            ("512", include_bytes!("../static/app/icon-512.png"), 512),
            (
                "maskable 192",
                include_bytes!("../static/app/icon-maskable-192.png"),
                192,
            ),
            (
                "maskable 512",
                include_bytes!("../static/app/icon-maskable-512.png"),
                512,
            ),
            (
                "monochrome",
                include_bytes!("../static/app/icon-mono-512.png"),
                512,
            ),
            ("Apple", include_bytes!("../static/app/apple-180.png"), 180),
        ] {
            assert_eq!(&bytes[1..4], b"PNG", "{name}");
            for at in [16, 20] {
                let side = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
                assert_eq!(side, size, "{name}");
            }
            assert!(bytes.len() < 200 * 1024, "{name}: {} bytes", bytes.len());
        }
    }

    #[tokio::test]
    async fn the_worker_names_public_files_only_and_can_be_switched_off() {
        let (response, script) = get_from(test_state(), "/sw.js").await;
        assert_eq!(response.headers()[CONTENT_TYPE], "text/javascript");
        assert_eq!(response.headers()[CACHE_CONTROL], "no-cache");
        let (lists, code) = script.split_once('\n').unwrap();
        for word in ["game-api", "oauth", "staff-view", "/ws", "assets"] {
            assert!(!lists.contains(word), "{word}");
        }
        assert!(lists.contains("\"/overview\"") && code.contains("'fetch'"));

        let mut state = test_state();
        state.service_worker = false;
        let (_, script) = get_from(state, "/sw.js").await;
        assert!(script.contains("unregister") && !script.contains("'fetch'"));

        assert!(worker_wanted(None) && worker_wanted(Some("")) && worker_wanted(Some("on")));
        assert!(worker_wanted(Some("no")) && !worker_wanted(Some(" off ")));
    }

    #[tokio::test]
    async fn the_offline_page_exists_in_every_language_and_names_nobody() {
        for locale in i18n::offered(false) {
            let (response, html) =
                get_from(test_state(), &format!("/app/offline/{}", locale.tag)).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(html.contains(&format!(r#"<html lang="{}""#, locale.tag)));
            assert!(html.contains("data-retry") && !html.contains("rel=\"manifest\""));
            assert!(!html.contains("text-"), "its script needs no texts");
        }
    }

    #[tokio::test]
    async fn the_way_past_the_worker_leads_to_this_site_only() {
        for (next, target) in [
            ("%2Ffleet%3Fa%3D1", "/fleet?a=1"),
            ("%2F%2Fevil.example", "/"),
            ("https%3A%2F%2Fevil.example", "/"),
        ] {
            let (response, _) = get_from(test_state(), &format!("/app/enter?next={next}")).await;
            assert_eq!(response.headers()["location"], target);
        }
    }
}
