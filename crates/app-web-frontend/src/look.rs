//! Themes and a player's own CSS (UIX-010 to UIX-012).
//!
//! The site has the colours of each theme; the gateway knows which one a player
//! uses and has filtered the player's CSS. A page links to one of two small
//! style sheets, which are made for the person who asks:
//! - `/look/page.css`: theme, contrast and motion;
//! - `/look/game.css`: the same and the player's own CSS.
//!
//! Only pages of the game link to the second one, and put what they show into
//! [`SKIN`], the only thing that CSS can reach. Pages for signing in, security,
//! payment, privacy, the account and appeals never do.

use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Form, Path};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use crate::i18n::{Language, Locale};
use crate::layout::escape;
use crate::pages::public::local_path;
use crate::proxy::mutation_origin_allowed;
use crate::{session, AppState};

pub(crate) const ROUTE: &str = "/look/:name";
pub(crate) const OWN_OFF: &str = "/look/own/off";
/// More weight than the rule of the site's own sheet.
const SHOW_OFF_BUTTON: &str = "html:root .own-css-off{display:block}\n";
/// The class around what a player's own CSS can change.
const SKIN: &str = "game-skin";
/// A page waits for its style sheets, so not for long.
const PATIENCE: Duration = Duration::from_secs(2);

struct Theme {
    style: &'static str,
    /// Backgrounds, from the page to a control under the mouse.
    void: &'static str,
    deck: &'static str,
    surface: &'static str,
    raised: &'static str,
    hover: &'static str,
    line: &'static str,
    /// Borders of controls.
    strong: &'static str,
    text: &'static str,
    muted: &'static str,
    /// Main buttons and what is chosen.
    sun: &'static str,
    bright: &'static str,
    on_sun: &'static str,
    /// Links.
    ice: &'static str,
}

const THEMES: [Theme; 6] = [
    // The same as in tokens.css, for the pictures of the themes.
    Theme {
        style: "command",
        void: "#08080f",
        deck: "#0c0c15",
        surface: "#11111c",
        raised: "#1a1a29",
        hover: "#232336",
        line: "#29293c",
        strong: "#74729a",
        text: "#ece7e4",
        muted: "#aaa5b8",
        sun: "#f3c8a4",
        bright: "#ffddc0",
        on_sun: "#24140a",
        ice: "#b8bef8",
    },
    Theme {
        style: "polar",
        void: "#050d12",
        deck: "#081218",
        surface: "#0c1920",
        raised: "#13252e",
        hover: "#1b323d",
        line: "#203a46",
        strong: "#5d8798",
        text: "#e6f0f2",
        muted: "#9db3bb",
        sun: "#a9e3ea",
        bright: "#d0f5f9",
        on_sun: "#062024",
        ice: "#9ec8ff",
    },
    Theme {
        style: "ember",
        void: "#0f0806",
        deck: "#150c09",
        surface: "#1d110d",
        raised: "#2a1a14",
        hover: "#38241c",
        line: "#402a21",
        strong: "#9a7361",
        text: "#f3e8e1",
        muted: "#bfa79b",
        sun: "#ffa36b",
        bright: "#ffc39d",
        on_sun: "#2a1003",
        ice: "#f5c98a",
    },
    Theme {
        style: "verdant",
        void: "#060d09",
        deck: "#09130d",
        surface: "#0d1a12",
        raised: "#15271c",
        hover: "#1e3527",
        line: "#243d2d",
        strong: "#658a72",
        text: "#e8f0e6",
        muted: "#a1b5a4",
        sun: "#c5dd86",
        bright: "#e0f1b0",
        on_sun: "#1a2406",
        ice: "#93d9c0",
    },
    Theme {
        style: "matrix-complete",
        void: "#07060f",
        deck: "#0c0a18",
        surface: "#120f22",
        raised: "#1d1834",
        hover: "#292246",
        line: "#322a53",
        strong: "#8173b8",
        text: "#efeafa",
        muted: "#afa6c9",
        sun: "#d3b0ff",
        bright: "#e7d3ff",
        on_sun: "#1c0a36",
        ice: "#8fd8ff",
    },
    Theme {
        style: "architect-theme",
        void: "#071019",
        deck: "#0a1622",
        surface: "#0f1e2d",
        raised: "#172b3e",
        hover: "#20394f",
        line: "#28435a",
        strong: "#6189a8",
        text: "#eef3f6",
        muted: "#a6b8c6",
        sun: "#f5cf6b",
        bright: "#ffe5a0",
        on_sun: "#251a02",
        ice: "#8fc6f5",
    },
];

/// For people who need more contrast: black, white and no shades between.
const HIGH_CONTRAST: &str = "--void:#000000;--deck:#000000;--surface:#000000;--raised:#14141a;\
--hover:#22222c;--line:#8f8f9c;--line-strong:#ffffff;--text:#ffffff;--muted:#dedee6;--ice:#cfd8ff;\
--edge:#ffffff80;--tint:#ffffff1a;--lit:none;--danger:#ffb3ab;--warn:#ffdc8a;--good:#a8f0c6;";

/// `--calm` tells the scripts, which draw the maps, the same.
const CALM: &str = "html:root{--calm:1}\n*,*::before,*::after{scroll-behavior:auto!important;\
animation-duration:.01ms!important;animation-iteration-count:1!important;\
transition:none!important}\n";

impl Theme {
    fn find(style: &str) -> Option<&'static Self> {
        THEMES.iter().find(|theme| theme.style == style)
    }

    fn tokens(&self) -> String {
        let Self {
            void,
            deck,
            surface,
            raised,
            hover,
            line,
            strong,
            text,
            muted,
            sun,
            bright,
            on_sun,
            ice,
            ..
        } = self;
        format!(
            "--void:{void};--deck:{deck};--surface:{surface};--raised:{raised};--hover:{hover};\
             --line:{line};--line-strong:{strong};--text:{text};--muted:{muted};--sun:{sun};\
             --sun-bright:{bright};--on-sun:{on_sun};--ice:{ice};--limb:{sun}66;--glow:{sun}1f;\
             --star:{text}59;--tint:{ice}14;--edge:{ice}2e;--more:{ice}38;"
        )
    }
}

/// Rules for the small pictures of the themes, part of the site's style sheet.
pub(crate) fn swatches() -> String {
    THEMES
        .iter()
        .map(|theme| format!(".swatch-{}{{{}}}\n", theme.style, theme.tokens()))
        .collect()
}

/// Whether pages of this section show the player's own CSS.
pub(crate) fn has_skin(section: &str) -> bool {
    matches!(section, "game" | "alliance" | "social")
}

/// The link to the style sheet of a signed-in page.
pub(crate) fn link(section: &str) -> String {
    let name = if has_skin(section) { "game" } else { "page" };
    format!(r#"<link rel="stylesheet" href="/look/{name}.css">"#)
}

/// Turns the player's own CSS off (UIX-012). It works without scripts, and
/// stands outside of [`SKIN`], so that no CSS of theirs can hide it. The site
/// hides it until `/look/game.css` brings such CSS.
pub(crate) fn own_off_button(locale: &Locale, section: &str, path: &str) -> String {
    if !has_skin(section) {
        return String::new();
    }
    format!(
        r#"<form method="post" action="{OWN_OFF}" class="own-css-off"><input type="hidden" name="next" value="{}"><button type="submit" class="link-button">{}</button></form>"#,
        escape(path),
        escape(locale.text("shell.own_css.off")),
    )
}

#[derive(Deserialize)]
pub(crate) struct Back {
    #[serde(default)]
    next: String,
}

#[derive(Deserialize)]
struct OwnAnswer {
    data: Own,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Own {
    custom_css: String,
}

/// Changes the setting of the player, who can turn it on again under
/// Appearance. The CSS itself stays.
pub(crate) async fn turn_own_off(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
    headers: HeaderMap,
    Form(back): Form<Back>,
) -> Response {
    if !mutation_origin_allowed(&Method::POST, &headers, state.secure_cookies) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let next = local_path(&back.next).unwrap_or("/overview");
    let Some(token) = session::bearer_value(&headers) else {
        return Redirect::to("/login").into_response();
    };
    let address = format!("{}/api/themes/user/custom-css", state.api_gateway_url);
    let request = |method| {
        state
            .http_client
            .request(method, &address)
            .bearer_auth(token)
            .timeout(PATIENCE)
    };
    let changed = async {
        let own = request(reqwest::Method::GET).send().await?;
        let own: OwnAnswer = own.error_for_status()?.json().await?;
        request(reqwest::Method::PUT)
            .json(&serde_json::json!({ "css": own.data.custom_css, "enabled": false }))
            .send()
            .await?
            .error_for_status()
    };
    match changed.await {
        Ok(_) => Redirect::to(next).into_response(),
        Err(error) => {
            tracing::warn!(error = %error.without_url(), "own CSS could not be turned off");
            crate::pages::errors::busy_page(locale, state.developer_pages)
        }
    }
}

/// The contents of a page, inside what the player's own CSS can change if the
/// page allows that.
pub(crate) fn skin(section: &str, body: &str) -> String {
    if has_skin(section) {
        format!(r#"<div class="{SKIN}">{body}</div>"#)
    } else {
        body.to_string()
    }
}

#[derive(Deserialize)]
struct Answer {
    data: Look,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Look {
    style: String,
    high_contrast: bool,
    reduce_motion: bool,
    custom_css: String,
}

impl Look {
    fn css(&self, with_own: bool) -> String {
        let mut css = String::new();
        // More weight than `:root` in the site's own sheet.
        let mut root = |tokens: &str| {
            let _ = writeln!(css, "html:root{{{tokens}}}");
        };
        if let Some(theme) = Theme::find(&self.style) {
            root(&theme.tokens());
        }
        if self.high_contrast {
            root(HIGH_CONTRAST);
        }
        if self.reduce_motion {
            css.push_str(CALM);
        }
        if with_own && !self.custom_css.trim().is_empty() && is_filtered(&self.custom_css) {
            css.push_str(&self.custom_css);
            css.push_str(SHOW_OFF_BUTTON);
        }
        css
    }
}

/// The gateway filters with a parser. This only makes sure that nothing that it
/// can never write is passed on.
fn is_filtered(css: &str) -> bool {
    let lower = css.to_ascii_lowercase();
    let passed = !["@", "\\", "<", "url", "!", "[", "\"", "'"]
        .iter()
        .any(|sign| lower.contains(sign));
    if !passed {
        tracing::error!("the gateway sent CSS that no filter has seen; it is left out");
    }
    passed
}

fn answer(status: StatusCode, css: String) -> Response {
    (
        status,
        [
            (CONTENT_TYPE, "text/css; charset=utf-8"),
            (CACHE_CONTROL, "private, no-store"),
        ],
        css,
    )
        .into_response()
}

/// The style sheet of the person who asks. Without an answer of the gateway the
/// page has the usual look.
pub(crate) async fn style_sheet(
    Path(name): Path<String>,
    Extension(state): Extension<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let with_own = match name.as_str() {
        "page.css" => false,
        "game.css" => true,
        _ => return answer(StatusCode::NOT_FOUND, String::new()),
    };
    let Some(token) = session::bearer_value(&headers) else {
        return answer(StatusCode::OK, String::new());
    };
    let look = state
        .http_client
        .get(format!("{}/api/themes/current", state.api_gateway_url))
        .bearer_auth(token)
        .timeout(PATIENCE)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    let look = match look {
        Ok(look) => look.json::<Answer>().await,
        Err(error) => Err(error),
    };
    match look {
        Ok(look) => answer(StatusCode::OK, look.data.css(with_own)),
        Err(error) => {
            tracing::warn!(error = %error.without_url(), "a page is shown in the usual look");
            answer(StatusCode::SERVICE_UNAVAILABLE, String::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::json;
    use std::collections::HashMap;
    use tower::ServiceExt;

    fn luminance(colour: &str) -> f64 {
        let part = |at: usize| {
            let value = f64::from(u8::from_str_radix(&colour[at..at + 2], 16).unwrap()) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
    }

    fn contrast(one: &str, two: &str) -> f64 {
        let (one, two) = (luminance(one), luminance(two));
        (one.max(two) + 0.05) / (one.min(two) + 0.05)
    }

    fn read(tokens: &str) -> HashMap<String, String> {
        tokens
            .split(';')
            .filter_map(|token| token.split_once(':'))
            .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
            .collect()
    }

    /// Text 4.5 to 1, borders of controls 3 to 1, in every theme, with high
    /// contrast and without (A11).
    #[test]
    fn every_theme_can_be_read() {
        let site = include_str!("styles/tokens.css")
            .split(":root {")
            .nth(1)
            .unwrap();
        let site = read(site.split("/* Type").next().unwrap());
        for theme in &THEMES {
            for high in [false, true] {
                let mut tokens = site.clone();
                tokens.extend(read(&theme.tokens()));
                if high {
                    tokens.extend(read(HIGH_CONTRAST));
                }
                let least = if high { 7.0 } else { 4.5 };
                for text in [
                    "text",
                    "muted",
                    "sun",
                    "sun-bright",
                    "ice",
                    "good",
                    "warn",
                    "danger",
                    "metal",
                    "crystal",
                    "deuterium",
                    "energy",
                    "dark-matter",
                ] {
                    for ground in ["void", "deck", "surface", "raised", "hover"] {
                        let ratio = contrast(
                            &tokens[&format!("--{text}")],
                            &tokens[&format!("--{ground}")],
                        );
                        assert!(
                            ratio >= least,
                            "{} {text} on {ground}: {ratio}",
                            theme.style
                        );
                    }
                }
                for button in ["sun", "sun-bright"] {
                    let ratio = contrast(&tokens["--on-sun"], &tokens[&format!("--{button}")]);
                    assert!(ratio >= least, "{} {button}: {ratio}", theme.style);
                }
                for ground in ["void", "surface", "raised"] {
                    let ratio = contrast(&tokens["--line-strong"], &tokens[&format!("--{ground}")]);
                    assert!(ratio >= 3.0, "{} border on {ground}: {ratio}", theme.style);
                }
            }
        }
    }

    /// The guides follow the device, light or dark (UIX-032).
    #[test]
    fn the_light_guides_can_be_read() {
        let light = include_str!("styles/tokens.css")
            .split("(prefers-color-scheme: light)")
            .nth(1)
            .and_then(|rest| rest.split("color-scheme: light;").nth(1))
            .and_then(|rest| rest.split('}').next())
            .unwrap();
        let tokens = read(light);
        for text in [
            "text", "muted", "sun", "ice", "good", "warn", "danger", "on-sun",
        ] {
            let grounds: &[&str] = match text {
                "on-sun" => &["sun", "sun-bright"],
                _ => &["void", "deck", "surface", "raised", "hover"],
            };
            for ground in grounds {
                let ratio = contrast(
                    &tokens[&format!("--{text}")],
                    &tokens[&format!("--{ground}")],
                );
                assert!(ratio >= 4.5, "{text} on {ground}: {ratio}");
            }
        }
        for ground in ["void", "surface", "raised"] {
            let ratio = contrast(&tokens["--line-strong"], &tokens[&format!("--{ground}")]);
            assert!(ratio >= 3.0, "border on {ground}: {ratio}");
        }
    }

    #[test]
    fn the_first_theme_is_the_look_of_the_site() {
        let site = include_str!("styles/tokens.css");
        for (name, value) in read(&THEMES[0].tokens()) {
            assert!(site.contains(&format!("{name}: {value};")), "{name}");
        }
    }

    const OWN: &str = ".game-skin.game-skin p{color:red;}\n";

    /// The site with a gateway that gives every player this CSS.
    async fn site(css: &'static str) -> (Router, tokio::task::JoinHandle<()>) {
        let gateway = Router::new().route(
            "/api/themes/current",
            get(move |headers: HeaderMap| async move {
                assert!(headers.contains_key("authorization"));
                Json(
                    json!({"success": true, "data": {"style": "ember", "highContrast": true,
                    "reduceMotion": true, "customCss": css}}),
                )
            }),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", listener.local_addr().unwrap());
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(gateway.into_make_service());
        let server = tokio::spawn(async move { server.await.unwrap() });
        (crate::build_router_with_state(state), server)
    }

    async fn open(site: &Router, path: &str, signed_in: bool) -> (StatusCode, HeaderMap, String) {
        let mut request = Request::get(path);
        if signed_in {
            request = request.header("Cookie", format!("universus_token={}", user_token()));
        }
        let response = site
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        let body = hyper::body::to_bytes(body).await.unwrap();
        (
            parts.status,
            parts.headers,
            String::from_utf8(body.to_vec()).unwrap(),
        )
    }

    #[tokio::test]
    async fn own_css_is_only_in_the_sheet_for_the_game() {
        let (site, server) = site(OWN).await;
        let (status, headers, page) = open(&site, "/look/page.css", true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[CACHE_CONTROL], "private, no-store");
        assert_eq!(headers[CONTENT_TYPE], "text/css; charset=utf-8");
        assert!(page.contains("--sun:#ffa36b") && page.contains("--void:#000000"));
        assert!(page.contains("animation-duration") && !page.contains(SKIN));
        let (_, _, game) = open(&site, "/look/game.css", true).await;
        assert_eq!(game, format!("{page}{OWN}{SHOW_OFF_BUTTON}"));
        // Nobody's look without a session, and no other names.
        assert_eq!(open(&site, "/look/game.css", false).await.2, "");
        let (status, _, _) = open(&site, "/look/7.css", true).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        server.abort();
    }

    /// UIX-012: where the player's CSS cannot reach it, and without a script.
    #[tokio::test]
    async fn own_css_can_be_turned_off_from_every_page_that_shows_it() {
        type Saved = Arc<std::sync::Mutex<Option<serde_json::Value>>>;
        let saved = Saved::default();
        let keep = saved.clone();
        let gateway = Router::new().route(
            "/api/themes/user/custom-css",
            get(|| async {
                Json(json!({"success": true, "data": {"customCss": OWN, "enabled": true}}))
            })
            .put(
                move |headers: HeaderMap, Json(body): Json<serde_json::Value>| async move {
                    assert!(headers.contains_key("authorization"));
                    *keep.lock().unwrap() = Some(body);
                    Json(json!({"success": true, "data": {}}))
                },
            ),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut state = test_state();
        state.api_gateway_url = format!("http://{}", listener.local_addr().unwrap());
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(gateway.into_make_service());
        let server = tokio::spawn(async move { server.await.unwrap() });
        let site = crate::build_router_with_state(state);

        let button = r#"action="/look/own/off""#;
        let (_, _, page) = open(&site, "/fleet", true).await;
        let (before, after) = page.split_once(button).unwrap();
        assert!(after.contains(r#"name="next" value="/fleet""#));
        // After the end of what the CSS can change, in the footer.
        assert!(before.rfind(r#"<footer class="site-footer""#) > before.find(SKIN));
        assert!(!open(&site, "/account/settings", true)
            .await
            .2
            .contains(button));

        let post = |origin: &'static str, body: &'static str| {
            let site = site.clone();
            async move {
                let request = Request::post(OWN_OFF)
                    .header("Host", "universus.test")
                    .header("Origin", origin)
                    .header("Cookie", format!("universus_token={}", user_token()))
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(body))
                    .unwrap();
                site.oneshot(request).await.unwrap()
            }
        };
        let refused = post("https://evil.example", "next=%2Ffleet").await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert!(saved.lock().unwrap().is_none());
        let done = post("http://universus.test", "next=%2Ffleet").await;
        assert_eq!(done.status(), StatusCode::SEE_OTHER);
        assert_eq!(done.headers()["location"], "/fleet");
        assert_eq!(
            saved.lock().unwrap().take(),
            Some(json!({"css": OWN, "enabled": false}))
        );
        let elsewhere = post("http://universus.test", "next=%2F%2Fevil.example").await;
        assert_eq!(elsewhere.headers()["location"], "/overview");
        server.abort();
    }

    #[tokio::test]
    async fn css_that_no_filter_has_seen_is_left_out() {
        for css in [
            "p{background:url(//evil.test)}",
            "@import 'x';",
            "p{color:\\72 ed}",
            "input[value]{color:red}",
        ] {
            let (site, server) = site(css).await;
            let (status, _, game) = open(&site, "/look/game.css", true).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(game, open(&site, "/look/page.css", true).await.2, "{css}");
            server.abort();
        }
    }

    #[tokio::test]
    async fn without_the_gateway_the_look_is_an_error_and_the_page_is_there() {
        let site = test_router();
        let (status, _, css) = open(&site, "/look/game.css", true).await;
        assert_eq!(
            (status, css.as_str()),
            (StatusCode::SERVICE_UNAVAILABLE, "")
        );
        assert_eq!(open(&site, "/overview", true).await.0, StatusCode::OK);
    }

    /// Every page is named here, so that a new one has to be thought about.
    #[tokio::test]
    async fn only_pages_of_the_game_show_own_css() {
        let site = test_router();
        for entry in crate::pages::routes() {
            let path = entry.path;
            let (_, _, html) = open(&site, path, true).await;
            let protected = path.starts_with("/account")
                || path.contains("shop")
                // A setting of the account, listed there.
                || path == "/vacation"
                || entry.access == crate::pages::AccessLevel::Public;
            assert_eq!(!html.contains("/look/game.css"), protected, "{path}");
            assert_eq!(!html.contains(r#"class="game-skin""#), protected, "{path}");
            if !protected {
                // The menu, notices and the title are outside.
                let (before, _) = html.split_once(r#"class="game-skin""#).unwrap();
                assert!(before.contains("id=\"notices\"") && before.contains("</h1>"));
                assert!(before.contains("id=\"account-menu\""));
            }
        }
    }
}
