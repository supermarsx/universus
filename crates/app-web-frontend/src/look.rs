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
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER};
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

const fn palette(style: &'static str, colors: [&'static str; 13]) -> Theme {
    let [void, deck, surface, raised, hover, line, strong, text, muted, sun, bright, on_sun, ice] =
        colors;
    Theme {
        style,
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
    }
}

const THEMES: [Theme; 30] = [
    // Tonal adaptations of Sanzo Wada's combinations 309, 302, 328 and 332.
    // The light variant uses ink on paper. Keep Command in sync with tokens.css.
    palette(
        "command",
        [
            "#0b0e1c", "#101529", "#161c34", "#202844", "#2b3453", "#364363", "#7888af", "#f7f1e7",
            "#b1bcd5", "#f3a257", "#ffc793", "#25170c", "#9dcfe7",
        ],
    ),
    palette(
        "command-light",
        [
            "#f7f5f0", "#fffdf9", "#fffefa", "#ececf1", "#e2e4ed", "#c5c9d6", "#757993", "#1d2340",
            "#454969", "#85400f", "#6e3109", "#fff8ed", "#064f6e",
        ],
    ),
    palette(
        "polar",
        [
            "#051518", "#091c21", "#0e242b", "#153036", "#1a3b43", "#224752", "#60929d", "#e9f7f5",
            "#a4c9cf", "#bce4e5", "#e0faf5", "#09252b", "#fdbf68",
        ],
    ),
    palette(
        "polar-light",
        [
            "#f0f9f8", "#f9fdfc", "#fffffb", "#e2f0f0", "#d5e9e9", "#b4d5d9", "#608083", "#092e38",
            "#344e55", "#005465", "#003d51", "#f5ffff", "#76421a",
        ],
    ),
    palette(
        "ember",
        [
            "#170e0a", "#20140e", "#2a1b13", "#35251b", "#422e22", "#533726", "#a07c62", "#f9eede",
            "#d2b6a1", "#f68c50", "#ffc392", "#311409", "#85d3c9",
        ],
    ),
    palette(
        "ember-light",
        [
            "#fff6e9", "#fffcf6", "#fffdf9", "#f6e9da", "#eedfcc", "#dcc4af", "#906b54", "#382016",
            "#60402d", "#882e18", "#652011", "#fffaf4", "#004f4b",
        ],
    ),
    palette(
        "verdant",
        [
            "#091410", "#0d1d19", "#13271f", "#1c3328", "#254031", "#2f493c", "#72917b", "#f1f4dd",
            "#b2c7af", "#f58e84", "#ffb8a4", "#2e100f", "#9adbc9",
        ],
    ),
    palette(
        "verdant-light",
        [
            "#f5f8ee", "#fafbf3", "#fffff8", "#e9f0e2", "#dce8d9", "#c1d1b9", "#637e6b", "#182e24",
            "#3c513c", "#004f46", "#003830", "#f4fff1", "#952035",
        ],
    ),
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
    palette(
        "matrix-complete-light",
        [
            "#f7f5ff", "#fffdff", "#fffeff", "#efeaf9", "#e7e1f3", "#cbc1df", "#70618c", "#211638",
            "#514164", "#58308c", "#39215d", "#ffffff", "#00586d",
        ],
    ),
    palette(
        "architect-theme-light",
        [
            "#f5f8fb", "#fcfdff", "#fffefa", "#e9eff4", "#dee8f1", "#bccbdc", "#56718c", "#112739",
            "#394d60", "#77490a", "#583600", "#fff8ed", "#09557b",
        ],
    ),
    palette(
        "spring-dark",
        [
            "#07130f", "#0a1a14", "#102219", "#172d22", "#1e372c", "#2a4a39", "#729987", "#f2fff6",
            "#b0ceba", "#9ef2b4", "#d3ffe4", "#06200d", "#ffb8d5",
        ],
    ),
    palette(
        "spring-light",
        [
            "#f2fcf5", "#ffffff", "#f9fffa", "#e3f5e9", "#d5eddc", "#b3d5bf", "#507e60", "#0c271a",
            "#304d3c", "#125434", "#073d20", "#ffffff", "#80204d",
        ],
    ),
    palette(
        "summer-dark",
        [
            "#04111b", "#051926", "#0a2132", "#102b3c", "#18354a", "#27445d", "#799ab5", "#fff8ed",
            "#b8cbda", "#ffc18a", "#ffddae", "#271500", "#82e8ff",
        ],
    ),
    palette(
        "summer-light",
        [
            "#fff9ee", "#ffffff", "#f5fcff", "#edeef2", "#e2ebf3", "#bcd7de", "#4b737e", "#152837",
            "#304654", "#813100", "#652100", "#ffffff", "#004f6a",
        ],
    ),
    palette(
        "autumn-dark",
        [
            "#170c08", "#1e1009", "#27170f", "#322016", "#422b1f", "#533327", "#a48a76", "#fff3e1",
            "#dac1a8", "#ffb784", "#ffdfa3", "#2b0d01", "#f1d399",
        ],
    ),
    palette(
        "autumn-light",
        [
            "#fff6e8", "#fffdfa", "#fffaf1", "#f8eadb", "#f4e1ce", "#dabfa5", "#936447", "#341708",
            "#5d3721", "#792508", "#591100", "#ffffff", "#604009",
        ],
    ),
    palette(
        "winter-dark",
        [
            "#061121", "#09182b", "#101e36", "#162a42", "#1c354e", "#294863", "#779abf", "#f4faff",
            "#b9cde6", "#ade3ff", "#e4f7ff", "#081832", "#c1c6ff",
        ],
    ),
    palette(
        "winter-light",
        [
            "#f2f8ff", "#ffffff", "#f7fbff", "#e8f2ff", "#dce9ff", "#c0d4ed", "#4d7296", "#0b2241",
            "#31496b", "#004576", "#002e54", "#ffffff", "#343889",
        ],
    ),
    palette(
        "oled-dark",
        [
            "#000000", "#000000", "#000000", "#101010", "#1b1b1b", "#343434", "#838383", "#ffffff",
            "#bcbcbc", "#ffffff", "#e6e6e6", "#000000", "#dadada",
        ],
    ),
    palette(
        "oled-light",
        [
            "#ffffff", "#ffffff", "#ffffff", "#f3f3f3", "#e5e5e5", "#c8c8c8", "#666666", "#000000",
            "#393939", "#111111", "#000000", "#ffffff", "#303030",
        ],
    ),
    palette(
        "terminal-dark",
        [
            "#010704", "#020e07", "#051a0b", "#0b2412", "#103017", "#1e4827", "#549b62", "#dcffe4",
            "#9adbaa", "#63ff88", "#baffcb", "#031d09", "#9bfdd6",
        ],
    ),
    palette(
        "terminal-light",
        [
            "#f0fff2", "#f9fff9", "#f4fff6", "#ddf6e3", "#ceebd6", "#add5b6", "#417856", "#001b0b",
            "#22492f", "#00481b", "#003309", "#ffffff", "#004840",
        ],
    ),
    palette(
        "underground-dark",
        [
            "#100e11", "#19151a", "#20191f", "#2b2229", "#372d35", "#493943", "#a4889c", "#fdf3ee",
            "#d3bbc7", "#ff9ac3", "#ffcce3", "#270b1a", "#b9dfd0",
        ],
    ),
    palette(
        "underground-light",
        [
            "#fff3f7", "#ffffff", "#fffafa", "#f5e8ed", "#f1dee6", "#e2baca", "#90586f", "#21161b",
            "#523942", "#880035", "#660025", "#ffffff", "#174942",
        ],
    ),
    palette(
        "heroes-dark",
        [
            "#06091b", "#090f27", "#101a36", "#192447", "#212e52", "#313f69", "#8694bb", "#fff6ed",
            "#b7c9ed", "#ffa398", "#ffd0c7", "#290208", "#a2d4ff",
        ],
    ),
    palette(
        "heroes-light",
        [
            "#fff9ef", "#ffffff", "#f7f9ff", "#e9efff", "#dce8ff", "#adc3ee", "#4863a0", "#0b1434",
            "#303f61", "#8f0719", "#630413", "#ffffff", "#0d348c",
        ],
    ),
    palette(
        "pop-dark",
        [
            "#120923", "#190e32", "#221538", "#2f1e46", "#392754", "#4b3470", "#9b82c1", "#fff9e7",
            "#d8bdef", "#ffe243", "#fff8a0", "#21142d", "#ffabe7",
        ],
    ),
    palette(
        "pop-light",
        [
            "#fffbe1", "#ffffff", "#fffef2", "#fff3b9", "#fde788", "#e9bb2f", "#6b5590", "#1d092f",
            "#48234c", "#8c0046", "#520026", "#ffffff", "#10267a",
        ],
    ),
];

/// For people who need more contrast: black, white and no shades between.
const HIGH_CONTRAST: &str = "color-scheme:dark;--sun:#ffffff;--sun-bright:#ffffff;--on-sun:#000000;--metal:#e4e4ee;--crystal:#a7dbff;--deuterium:#abfada;--energy:#ffdf91;--dark-matter:#e6cafa;--void:#000000;--deck:#000000;--surface:#000000;--raised:#14141a;\
--hover:#22222c;--line:#8f8f9c;--line-strong:#ffffff;--text:#ffffff;--muted:#dedee6;--ice:#cfd8ff;\
--edge:#ffffff80;--tint:#ffffff1a;--lit:none;--button-finish:none;--danger:#ffb3ab;--warn:#ffdc8a;--good:#a8f0c6;";

/// No space behind the pages, and no picture fetched for it (UIX-028): Chrome
/// fetches the picture of a layer without contents, too.
const NO_SPACE: &str = "html:root{--sky:none}\n\
html:root:has(>body.app)::before,html body.app::before,html body.app::after\
{content:none;mask-image:none}\n";
/// Shorter, with its picture (UIX-026).
const SMALL_HEADER: &str = "--head-height:7rem;--head-pad:.75rem 1.25rem;\
--head-words:52%;--head-columns:auto minmax(0,1fr);--head-facts:1/2/3/3;";
/// The title and the figures alone.
const NO_HEADER: &str = "--head-height:0rem;--head-picture:none;--head-ground:none;\
--head-edge:0;--head-pad:0rem;";
/// Only for a space left to the device. A player who has chosen it sees it
/// whatever the device asks for (UIX-028).
const LESS_TRANSPARENCY: &str = "@media (prefers-reduced-transparency:reduce)";

impl Theme {
    fn find(style: &str) -> Option<&'static Self> {
        THEMES.iter().find(|theme| theme.style == style)
    }

    fn light(&self) -> bool {
        self.style.ends_with("-light")
    }

    fn finish(&self) -> &'static str {
        match self.style.split('-').next().unwrap_or("") {
            "spring" => "--radius:14px;--sky:radial-gradient(ellipse at 87% 12%,var(--glow),transparent 40%),radial-gradient(ellipse at 16% 90%,var(--tint),transparent 40%);",
            "summer" => "--radius:10px;--sky:linear-gradient(166deg,var(--glow),transparent 45%,var(--tint));",
            "autumn" => "--radius:6px;--sky:radial-gradient(ellipse at bottom left,var(--glow),transparent 65%);",
            "winter" => "--radius:5px;--sky:repeating-linear-gradient(120deg,var(--tint) 0 1px,transparent 1px 5rem);",
            "oled" => "--lit:none;--glow:transparent;--radius:8px;",
            "terminal" => "--radius:0px;--wide:100%;--sky:repeating-linear-gradient(0deg,var(--tint) 0 1px,transparent 1px 4px),repeating-linear-gradient(90deg,transparent 0 3rem,var(--tint) 3rem calc(3rem + 1px));",
            "underground" => "--radius:2px;--sky:repeating-linear-gradient(118deg,var(--tint) 0 2px,transparent 2px 3rem);",
            "heroes" => "--radius:3px;--wide:120%;--sky:linear-gradient(135deg,var(--glow),transparent 40%,var(--tint));",
            "pop" => "--radius:12px;--wide:122%;--edge:var(--line-strong);--sky:radial-gradient(circle,var(--tint) 1.5px,transparent 1.7px) 0 0/9px 9px;",
            _ => "",
        }
    }

    fn tokens(&self) -> String {
        let scheme = if self.light() {
            "color-scheme:light;--shade:#10122555;--good:#005430;--warn:#654000;--danger:#8e1622;--metal:#36364c;--crystal:#064575;--deuterium:#005145;--energy:#633c00;--dark-matter:#552078;--good-tint:#00634015;--warn-tint:#93540018;--danger-tint:#ad112419;"
        } else {
            // A light site palette can sit below a dark personal choice.
            "color-scheme:dark;--shade:#050509cc;--good:#8ad6ac;--warn:#f1c768;--danger:#ff978c;--metal:#c9c4cf;--crystal:#97cdf2;--deuterium:#82d8bf;--energy:#ffdf97;--dark-matter:#cba9f2;--good-tint:#8ad6ac1c;--warn-tint:#f1c7681c;--danger-tint:#ff978c1c;"
        };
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
             --tint:{ice}14;--edge:{ice}2e;--more:{ice}38;{scheme}"
        )
    }
}

/// Only the eight freely available palettes may be site defaults.
pub(crate) fn site_palette(style: &str) -> Option<(String, &'static str)> {
    THEMES[..8]
        .iter()
        .find(|t| t.style == style)
        .map(|t| (t.tokens(), t.hover))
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
    #[serde(default)]
    theme_mode: String,
    #[serde(default)]
    theme_inherited: bool,
    high_contrast: bool,
    /// Empty from a gateway of the version before, while a new one is rolled out.
    #[serde(default)]
    motion: String,
    #[serde(default)]
    motion_asked: bool,
    /// What such a gateway knows of it instead.
    #[serde(default)]
    reduce_motion: bool,
    #[serde(default)]
    page_header: String,
    #[serde(default)]
    backdrop: String,
    custom_css: String,
}

impl Look {
    /// Only derive variants from the gateway-authorized palette. No browser
    /// value can select a family, and no gateway string is copied into CSS.
    fn theme_rules(&self) -> String {
        if self.theme_inherited && !self.high_contrast {
            return String::new();
        }
        let Some(selected) = Theme::find(&self.style) else {
            return String::new();
        };
        let family = selected
            .style
            .strip_suffix("-dark")
            .or_else(|| selected.style.strip_suffix("-light"))
            .unwrap_or(selected.style);
        let dark = Theme::find(family)
            .or_else(|| Theme::find(&format!("{family}-dark")))
            .unwrap_or(selected);
        let light = Theme::find(&format!("{family}-light")).unwrap_or(selected);
        if self.high_contrast {
            return format!("html:root{{{}}}\n", dark.tokens());
        }
        let root = |theme: &Theme| {
            let strength = if theme.light() {
                "--space-strength:.32;"
            } else if theme.style == "terminal-dark" {
                "--space-strength:.75;"
            } else {
                ""
            };
            format!("{}{}{strength}", theme.tokens(), theme.finish())
        };
        let mode = match self.theme_mode.as_str() {
            "dark" | "light" | "auto" | "planet" | "local" => self.theme_mode.as_str(),
            _ if selected.light() => "light",
            _ => "dark",
        };
        let base = root(if mode == "light" { light } else { dark });
        let mut rules = format!("html:root{{--theme-mode:{mode};{base}}}\n");
        match mode {
            "auto" => {
                let _ = writeln!(
                    rules,
                    "@media (prefers-color-scheme:light){{html:root{{{}}}}}",
                    root(light)
                );
            }
            "local" | "planet" => {
                let _ = writeln!(
                    rules,
                    "html:root:where([data-theme-clock=light]){{{}}}",
                    root(light)
                );
            }
            _ => {}
        }
        rules
    }

    /// `saves_data`: the browser asks for little to be sent.
    fn css(&self, with_own: bool, saves_data: bool) -> String {
        let mut css = self.theme_rules();
        // More weight than `:root` in the site's own sheet.
        let mut root = |tokens: &str| {
            let _ = writeln!(css, "html:root{{{tokens}}}");
        };
        if self.high_contrast {
            root(HIGH_CONTRAST);
        }
        match self.page_header.as_str() {
            _ if self.high_contrast || saves_data => root(NO_HEADER),
            "small" => root(SMALL_HEADER),
            "off" => root(NO_HEADER),
            _ => {}
        }
        // Only `motion_setting.js` reads it, which joins it with what the device
        // asks for. Its being there also says that this is a player's account.
        root(match self.motion.as_str() {
            "always" => "--motion:always;",
            "reduced" => "--motion:reduced;",
            "" if self.reduce_motion => "--motion:reduced;",
            "auto" if !self.motion_asked => "--motion:auto;--motion-ask:1;",
            _ => "--motion:auto;",
        });
        if self.backdrop == "weak" {
            root("--space:.5;");
        }
        // Left to the device, or a word this version does not know.
        let is_left = !matches!(self.backdrop.as_str(), "normal" | "weak" | "off");
        if self.style.starts_with("oled-")
            || self.backdrop == "off"
            || self.high_contrast
            || is_left && saves_data
        {
            css.push_str(NO_SPACE);
        } else if is_left {
            let _ = writeln!(css, "{LESS_TRANSPARENCY}{{{NO_SPACE}}}");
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
        .await;
    // A player's limit is not a gateway outage. Preserve the same wait as
    // the session check, with no gateway error body in the style sheet.
    if let Ok(response) = &look {
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let wait = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(5);
            let mut sheet = answer(StatusCode::TOO_MANY_REQUESTS, String::new());
            sheet.headers_mut().insert(RETRY_AFTER, wait.into());
            return sheet;
        }
    }
    let look = match look.and_then(reqwest::Response::error_for_status) {
        Ok(look) => look.json::<Answer>().await,
        Err(error) => Err(error),
    };
    let saves_data = headers
        .get("save-data")
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"on"));
    match look {
        Ok(look) => answer(StatusCode::OK, look.data.css(with_own, saves_data)),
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

    fn mix(over: &str, under: &str, share: f64) -> String {
        let part = |colour: &str, at: usize| {
            f64::from(u8::from_str_radix(&colour[at..at + 2], 16).unwrap())
        };
        [1, 3, 5].iter().fold("#".to_string(), |mixed, at| {
            let value = part(over, *at) * share + part(under, *at) * (1.0 - share);
            format!("{mixed}{:02x}", value.round() as u8)
        })
    }

    /// UIX-028: text that stands on the page itself, where the clouds are
    /// brightest, in every theme. The stars are points and are left out.
    #[test]
    fn text_can_be_read_on_the_clouds_of_every_theme() {
        // Git may give the file the line ends of Windows.
        let css = include_str!("styles/space.css").replace('\r', "");
        let share_after = |start: &str| -> f64 {
            let rest = css.split(start).nth(1).unwrap();
            let number: String = rest
                .chars()
                .take_while(|sign| sign.is_ascii_digit() || *sign == '.')
                .collect();
            number.parse().unwrap()
        };
        assert!(css.contains("/* Clouds */"), "the first opacity is theirs");
        // `looks.mjs` checks that no point of the pictures is brighter than
        // this, and that all text on space has the dark ground.
        const BRIGHTEST: f64 = 0.8;
        let clouds = share_after("/* Clouds */\n    opacity: calc(") * BRIGHTEST;
        let band = share_after("/* A distant band */\n    opacity: calc(") * BRIGHTEST;
        let dark = share_after("--ground: color-mix(in srgb, var(--void) ") / 100.0;
        let sky = share_after("color-mix(in srgb, var(--line) ") / 100.0;
        let site = read(
            include_str!("styles/tokens.css")
                .split(":root {")
                .nth(1)
                .unwrap()
                .split("/* Type")
                .next()
                .unwrap(),
        );
        for theme in &THEMES {
            let mut tokens = site.clone();
            tokens.extend(read(&theme.tokens()));
            let ground = mix(theme.line, theme.void, sky);
            let colours = [theme.ice, theme.strong, theme.sun];
            for (far, near) in colours
                .iter()
                .flat_map(|far| colours.map(|near| (*far, near)))
            {
                let strength = if theme.style.starts_with("oled-") {
                    0.0
                } else if theme.light() {
                    0.32
                } else if theme.style == "terminal-dark" {
                    0.75
                } else {
                    1.0
                };
                let space = mix(near, &mix(far, &ground, band * strength), clouds * strength);
                // The map of the galaxy has the colour of the deck there.
                for dark_colour in [theme.void, theme.deck] {
                    let ground = mix(dark_colour, &space, dark);
                    for text in ["text", "muted", "sun", "ice", "good", "warn", "danger"] {
                        let ratio = contrast(&tokens[&format!("--{text}")], &ground);
                        assert!(ratio >= 4.5, "{} {text} on {near}: {ratio}", theme.style);
                    }
                }
                // Headings are large and may stand on space itself.
                let ratio = contrast(theme.text, &space);
                assert!(ratio >= 3.0, "{} heading on {near}: {ratio}", theme.style);
            }
        }
    }

    /// UIX-024: even on a picture that is all white, in every theme. The words
    /// end where the dark ground still has this share. With less transparency
    /// the ground is solid as far as the words go.
    #[test]
    fn words_can_be_read_on_every_picture_of_a_header() {
        let css = include_str!("styles/page_head.css");
        for part in [
            "max-width: var(--head-dark)",
            "var(--void) 82%, transparent) var(--head-dark)",
            "--shade: var(--void) calc(var(--head-dark) + 2%), transparent",
        ] {
            assert!(css.contains(part), "{part}");
        }
        for theme in &THEMES {
            let ground = mix(
                theme.void,
                if theme.light() { "#000000" } else { "#ffffff" },
                0.82,
            );
            for text in [theme.text, theme.muted, theme.sun, theme.ice] {
                let ratio = contrast(text, &ground);
                assert!(ratio >= 4.5, "{} {text}: {ratio}", theme.style);
            }
        }
    }

    /// UIX-026 to UIX-028 and what the scripts read.
    #[test]
    fn the_choices_of_a_player_are_in_the_sheet() {
        let look = |header: &str, motion: &str, backdrop: &str, asked: bool, high: bool| Look {
            style: "polar".into(),
            theme_mode: String::new(),
            theme_inherited: false,
            high_contrast: high,
            motion: motion.into(),
            motion_asked: asked,
            reduce_motion: false,
            page_header: header.into(),
            backdrop: backdrop.into(),
            custom_css: String::new(),
        };
        let css = |header: &str, motion: &str, backdrop: &str, high: bool| {
            look(header, motion, backdrop, true, high).css(false, false)
        };
        let plain = css("large", "auto", "normal", false);
        for word in ["--head", "--space", "--sky", "animation"] {
            assert!(!plain.contains(word), "{word}");
        }
        // Left to the device: plain where it asks for less transparency, and only there.
        // The picture of the header is not see-through and stays.
        let left = css("large", "auto", "auto", false);
        assert_eq!(
            left.strip_prefix(&plain).unwrap(),
            format!("{LESS_TRANSPARENCY}{{{NO_SPACE}}}\n")
        );
        // A browser that saves data gets no picture, and no space unless it was chosen.
        for (space, has_none) in [("auto", true), ("normal", false), ("weak", false)] {
            let sheet = look("large", "auto", space, true, false).css(false, true);
            assert!(sheet.contains(NO_HEADER), "{space}");
            assert_eq!(sheet.contains(NO_SPACE), has_none, "{space}");
        }
        assert_eq!(left, css("", "", "", false));
        // What a player has chosen holds whatever the device asks for.
        for header in ["large", "small"] {
            for space in ["normal", "weak"] {
                let chosen = css(header, "auto", space, false);
                assert!(!chosen.contains(LESS_TRANSPARENCY), "{header} {space}");
                // It is no wish for movement.
                assert!(chosen.contains("--motion:auto;"), "{header} {space}");
            }
        }
        // High contrast has no picture, either.
        assert!(css("large", "auto", "normal", true).contains(NO_HEADER));
        assert!(css("small", "auto", "weak", false).contains("--space:.5;"));
        assert!(css("off", "auto", "normal", false).contains("--head-picture:none"));
        // High contrast has a plain ground whatever else was chosen.
        for sheet in [
            css("large", "always", "normal", true),
            css("large", "always", "off", false),
        ] {
            assert!(sheet.contains(NO_SPACE));
        }
        // One word for everything that moves (UIX-027), and whether to ask.
        let asks = |motion: &str, asked: bool| {
            let sheet = look("large", motion, "normal", asked, false).css(false, false);
            (sheet.contains("--motion-ask"), sheet)
        };
        for chosen in ["always", "reduced"] {
            let (asks, sheet) = asks(chosen, false);
            assert!(!asks && sheet.contains(&format!("--motion:{chosen};")));
        }
        assert!(asks("auto", false).0 && !asks("auto", true).0);
        // A gateway of the version before cannot keep an answer.
        assert!(!asks("", false).0);
        let mut before = look("large", "", "normal", false, false);
        before.reduce_motion = true;
        assert!(before.css(false, false).contains("--motion:reduced;"));
        // Nothing but the known words reaches a page.
        assert_eq!(left, css("}x{", "}x{", "}x{", false));
    }

    #[test]
    fn inherited_palette_keeps_accessibility_overrides() {
        let mut look = serde_json::from_value::<Look>(json!({
            "style":"polar", "themeInherited":true, "highContrast":false, "customCss":"", "motion":"reduced"
        })).unwrap();
        let inherited = look.css(false, false);
        assert!(inherited.contains("--motion:reduced;") && !inherited.contains("--sun:"));
        look.high_contrast = true;
        assert!(look.css(false, false).contains(HIGH_CONTRAST));
    }

    #[test]
    fn theme_modes_stay_within_the_authorized_family() {
        let render = |style: &str, mode: &str, high: bool| {
            serde_json::from_value::<Look>(json!({
                "style": style, "themeMode": mode, "highContrast": high, "customCss": ""
            }))
            .unwrap()
            .css(false, false)
        };
        for dark in THEMES.iter().filter(|theme| !theme.light()) {
            let family = dark.style.strip_suffix("-dark").unwrap_or(dark.style);
            let light = Theme::find(&format!("{family}-light")).unwrap();
            for style in [dark.style, light.style] {
                let fixed = render(style, "light", false);
                assert!(fixed.contains(&light.tokens()) && !fixed.contains(&dark.tokens()));
                let fixed = render(style, "dark", false);
                assert!(fixed.contains(&dark.tokens()) && !fixed.contains(&light.tokens()));
                for mode in ["auto", "local", "planet"] {
                    let css = render(style, mode, false);
                    assert!(css.contains(&format!("--theme-mode:{mode};")));
                    assert!(css.contains(&dark.tokens()) && css.contains(&light.tokens()));
                    assert_eq!(css.matches("--void:").count(), 2);
                    assert_eq!(css.contains("prefers-color-scheme:light"), mode == "auto");
                    assert_eq!(css.contains("data-theme-clock"), mode != "auto");
                    let high = render(style, mode, true);
                    assert!(high.contains(HIGH_CONTRAST) && !high.contains("color-scheme:light"));
                }
            }
            assert_eq!(
                render(light.style, "", false),
                render(light.style, "light", false)
            );
        }
        assert_eq!(
            render("command", "}body{", false),
            render("command", "dark", false)
        );
        assert!(!render("made-up-light", "auto", false).contains("--void:"));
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
        site_with_gateway(gateway).await
    }

    async fn site_with_gateway(gateway: Router) -> (Router, tokio::task::JoinHandle<()>) {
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
        assert!(page.contains("--sun:#f68c50") && page.contains("--void:#000000"));
        assert!(page.contains("--motion:reduced;") && !page.contains(SKIN));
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
    async fn a_theme_request_at_the_limit_keeps_the_wait_and_never_serves_the_error_as_css() {
        let gateway = Router::new().route(
            "/api/themes/current",
            get(|| async {
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", "18")],
                    "error",
                )
            }),
        );
        let (site, server) = site_with_gateway(gateway).await;
        for path in ["/look/game.css", "/look/page.css"] {
            let (status, headers, css) = open(&site, path, true).await;
            assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(headers["retry-after"], "18");
            assert_eq!(headers[CONTENT_TYPE], "text/css; charset=utf-8");
            assert_eq!(headers[CACHE_CONTROL], "private, no-store");
            assert!(css.is_empty());
        }
        server.abort();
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
                || matches!(path, "/vacation" | "/support" | "/funding")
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
