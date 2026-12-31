//! The HTML document around every page, and small pieces shared by pages.

use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::i18n::{self, Locale};
use crate::static_files::url;

/// Escapes text for HTML contents and quoted attributes.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// A decorative icon from `static/icons.svg`.
pub(crate) fn icon(name: &str) -> String {
    let sprite = url("icons.svg");
    if let Some(src) = crate::objects::resource_url(name) {
        return format!(
            r##"<span class="icon i-{name} resource-picture" aria-hidden="true"><svg focusable="false"><use href="{sprite}#{name}"/></svg><img src="{src}" alt="" width="128" height="128" decoding="async" data-picture></span>"##
        );
    }
    format!(
        r##"<svg class="icon i-{name}" aria-hidden="true" focusable="false"><use href="{sprite}#{name}"/></svg>"##
    )
}

/// The brand: a planet's lit edge, and the name.
pub(crate) fn brand(href: &str) -> String {
    format!(
        r#"<a class="brand" href="{href}">{}<span>Universus</span></a>"#,
        icon("brand")
    )
}

/// The way back in the window of an installed app that has none of its own.
/// `install.js` shows it there.
pub(crate) fn back_button(locale: &Locale) -> String {
    format!(
        r#"<button type="button" class="tool back" data-back hidden aria-label="{}">{}</button>"#,
        escape(locale.text("shell.app.back")),
        icon("chevron")
    )
}

/// Offers to install the site as an app. `install.js` shows it where that works.
pub(crate) fn install_button(locale: &Locale) -> String {
    format!(
        r#"<button type="button" class="secondary" data-install>{}</button>"#,
        escape(locale.text("shell.app.install"))
    )
}

/// The same for the footer of a page without a menu of the player.
pub(crate) fn install_line(locale: &Locale) -> String {
    format!(
        r#"<p class="install" hidden>{}</p>"#,
        install_button(locale)
    )
}

pub(crate) struct Document<'a> {
    pub(crate) locale: &'static Locale,
    pub(crate) title: &'a str,
    /// More `<meta>` elements and style sheets.
    pub(crate) meta: &'a str,
    /// Attributes of `<body>`.
    pub(crate) attributes: &'a str,
    pub(crate) body: &'a str,
    /// `site.js`, `public.js` for pages without a session, the variant with the
    /// component gallery, or `offline.js`, which needs no texts.
    pub(crate) script: &'static str,
}

impl Document<'_> {
    pub(crate) fn render(&self) -> String {
        let tag = self.locale.tag;
        let game_css = match self.script {
            "public.js" | "offline.js" => String::new(),
            _ => format!(r#"<link rel="stylesheet" href="{}">"#, url("play.css")),
        };
        let texts = match self.script {
            "offline.js" => None,
            "public.js" => Some(format!("text-{tag}.public.js")),
            _ => Some(format!("text-{tag}.js")),
        };
        let texts = texts.map_or(String::new(), |name| {
            format!(
                "<script src=\"{}\" defer></script>
  ",
                url(&name)
            )
        });
        format!(
            r#"<!doctype html>
<html lang="{tag}" dir="ltr">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
  <meta name="theme-color" content="{theme}">
  <meta name="color-scheme" content="dark">
  <meta name="api-prefix" content="/game-api">
  <meta name="icons" content="{icons}">
  <meta name="picker-css" content="{picker}">
  <meta name="server-time" content="{now}">
  <meta name="hero-preload-limit" content="{hero_limit}">
  <title>{title} - Universus</title>
  <link rel="icon" type="image/webp" href="{favicon}">
  <link rel="preload" href="{font}" as="font" type="font/woff2" crossorigin>
  <link rel="stylesheet" href="{css}">{game_css}
  {meta}
  {texts}<script src="{script}" defer></script>
</head>
<body {attributes}>
{body}
</body>
</html>"#,
            theme = crate::styles::BACKGROUND,
            icons = url("icons.svg"),
            meta = self.meta,
            now = now().as_millis(),
            hero_limit = *HERO_PRELOAD_LIMIT,
            title = escape(self.title),
            favicon = url("world-0.webp"),
            font = url("inter.woff2"),
            css = url("site.css"),
            picker = url("picker.css"),
            script = url(self.script),
            attributes = self.attributes,
            body = self.body,
        )
    }
}

/// Number of immutable scene images the browser retains across in-page visits.
static HERO_PRELOAD_LIMIT: LazyLock<u8> =
    LazyLock::new(|| hero_limit(&std::env::var("HERO_PRELOAD_LIMIT").unwrap_or_default()));

fn hero_limit(setting: &str) -> u8 {
    setting.trim().parse::<u32>().unwrap_or(3).min(8) as u8
}

fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// Where players report what keeps them from using the site (A11-019). By mail,
/// so that it needs neither a session nor a form that may be the barrier.
const BARRIER_ADDRESS: &str = "ACCESSIBILITY_EMAIL";

static BARRIERS: LazyLock<Option<String>> = LazyLock::new(|| {
    let setting = std::env::var(BARRIER_ADDRESS).unwrap_or_default();
    let address = barrier_address(&setting);
    if address.is_none() {
        tracing::error!(
            "{BARRIER_ADDRESS} is no email address: no page can offer to report a barrier"
        );
    }
    address
});

fn barrier_address(setting: &str) -> Option<String> {
    let address = setting.trim();
    let (name, host) = address.split_once('@')?;
    let plain = |part: &str, more: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
    };
    (plain(name, ".-_+") && plain(host, ".-")).then(|| address.to_string())
}

/// Reads the setting, so that a missing one is told when the site starts.
pub(crate) fn check_settings() {
    LazyLock::force(&BARRIERS);
}

fn percent_encoded(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// A mail with the page in its subject and the questions that matter. Without
/// an address there is no link: one that leads nowhere would be worse.
fn barrier_link(locale: &'static Locale, path: &str, address: Option<&str>) -> String {
    let Some(address) = address else {
        return String::new();
    };
    // Without the query, which may hold a code.
    let page = path.split('?').next().unwrap_or_default();
    format!(
        r#"<a href="mailto:{address}?subject={subject}&amp;body={body}">{label}</a>"#,
        address = percent_encoded(address).replace("%40", "@"),
        subject = percent_encoded(&locale.format("shell.barrier.subject", &[("page", page)])),
        body = percent_encoded(locale.text("shell.barrier.body")),
        label = escape(locale.text("shell.barrier.report")),
    )
}

/// The choice of language: a button with the short name of the present one,
/// which opens the list. It is a plain form, so it works without scripts. A page
/// has it once.
pub(crate) fn language_menu(locale: &'static Locale, path: &str, developer: bool) -> String {
    let choices: String = i18n::offered(developer)
        .iter()
        .map(|choice| {
            let current = if choice.tag == locale.tag {
                r#" aria-current="true""#
            } else {
                ""
            };
            format!(
                r#"<li><button type="submit" name="lang" value="{tag}" lang="{tag}"{current}>{name}<small>{tag}</small>{check}</button></li>"#,
                tag = choice.tag,
                name = choice.name,
                check = icon("check"),
            )
        })
        .collect();
    let template = r#"<form method="post" action="/language" class="languages" aria-label="{{shell.language.label}}">
    <input type="hidden" name="next" value="@path">
    <details>
      <summary lang="@tag"><span>@tag</span><span class="sr-only">{{shell.language.label}}: @name</span>@open</summary>
      <div class="language-list"><p>@language-icon{{shell.language.label}}</p><ul>@choices</ul></div>
    </details>
  </form>"#;
    locale
        .render(template)
        .replace("@open", &icon("chevron"))
        .replace("@language-icon", &icon("language"))
        .replace("@tag", locale.tag)
        .replace("@name", locale.name)
        .replace("@choices", &choices)
        .replace("@path", &escape(path))
}

/// The footer line of the game, which has the choice of language in it.
pub(crate) fn footer(locale: &'static Locale, path: &str, developer: bool, more: &str) -> String {
    render_footer(locale, path, developer, more, "")
}

pub(crate) fn player_footer(
    locale: &'static Locale,
    path: &str,
    developer: bool,
    more: &str,
) -> String {
    let indicator=locale.render(r#"<button type="button" class="link-state" id="link-state" data-state="connecting"><span class="link-lamp" aria-hidden="true"><svg class="link-hourglass" viewBox="0 0 20 24" fill="none" focusable="false">
      <path d="M3 2h14M3 22h14M4.5 2v3c0 3.8 4 5 4 7s-4 3.2-4 7v3M15.5 2v3c0 3.8-4 5-4 7s4 3.2 4 7v3" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>
      <g fill="currentColor"><path class="sand-top" d="M6.5 5h7C13 7 11 8 10 10 9 8 7 7 6.5 5Z"/><path class="sand-base" d="M6.2 20Q7 17.8 10 16q3 1.8 3.8 4Z"/><circle class="sand-grain" cx="10" cy="13" r=".85"/></g>
    </svg></span><span data-label>{{shell.link.connecting}}</span></button>"#);
    render_footer(locale, path, developer, more, &indicator)
}

fn render_footer(
    locale: &'static Locale,
    path: &str,
    developer: bool,
    more: &str,
    indicator: &str,
) -> String {
    let template = r#"<footer class="site-footer">
  <nav class="footer-links" aria-label="{{shell.legal}}">
    <a href="/help">@help-icon<span>{{page.help}}</span></a><a href="/status">@status-icon<span>{{public.status.link}}</span></a>
    @languages
    <details class="footer-legal"><summary>@info<span>{{shell.legal}}</span></summary>
      <div class="footer-menu">
        <a href="/impressum">{{page.impressum}}</a>
        <a href="/returns">{{page.returns}}</a>
        <a href="/terms">{{shell.terms}}</a>
        <a href="/privacy-policy">{{shell.privacy}}</a>
        <button type="button" class="link-button" data-cookie-settings aria-haspopup="dialog">{{shell.cookies}}</button>
        <div data-footer-links data-complaints="{{shell.complaints}}"></div>
        @barrier@more
      </div>
    </details>
  </nav>
  <p class="copyright footer-copy">Universus &copy; 2026</p>
  <div class="footer-tools">@connection<p class="server-time"><span>{{shell.server_time}}</span> <time data-server-clock>@clock UTC</time></p></div>
</footer>"#;
    let minutes = now().as_secs() / 60;
    locale
        .render(template)
        .replace(
            "@clock",
            &format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60),
        )
        .replace("@barrier", &barrier_link(locale, path, BARRIERS.as_deref()))
        // Last, so that nothing in it is mistaken for a marker.
        .replace("@info", &icon("info"))
        .replace("@help-icon", &icon("help"))
        .replace("@status-icon", &icon("status"))
        .replace("@connection", indicator)
        .replace("@more", more)
        .replace("@languages", &language_menu(locale, path, developer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cannot_leave_an_element_or_attribute() {
        assert_eq!(
            escape(r#"<a href='x' title="y">&"#),
            "&lt;a href=&#39;x&#39; title=&quot;y&quot;&gt;&amp;"
        );
    }

    #[test]
    fn a_barrier_is_reported_by_mail_with_the_page_in_it() {
        let address = barrier_address(" help+a11y@universus.example ");
        assert_eq!(address.as_deref(), Some("help+a11y@universus.example"));
        for wrong in ["", "help", "@x", "a@", "a@b?bcc=c@d", "a b@c", "\"a\"@b"] {
            assert_eq!(barrier_address(wrong), None, "{wrong}");
        }
        for locale in i18n::all() {
            let link = barrier_link(locale, "/fleet?code=secret", address.as_deref());
            assert!(link.starts_with(r#"<a href="mailto:help%2Ba11y@universus.example?subject="#));
            assert!(link.contains("%2Ffleet") && !link.contains("secret"));
            let href = link.split('"').nth(1).unwrap();
            assert!(href.contains("&amp;body=") && !href.contains([' ', '{']));
            assert_eq!(barrier_link(locale, "/fleet", None), "");
        }
        assert_eq!(percent_encoded("a b\r\né&"), "a%20b%0D%0A%C3%A9%26");
    }

    #[test]
    fn hero_preload_is_optional_and_bounded() {
        for (input, expected) in [("", 3), ("invalid", 3), (" 0 ", 0), ("5", 5), ("999", 8)] {
            assert_eq!(hero_limit(input), expected);
        }
    }

    #[test]
    fn public_sheet_is_reused_and_game_styles_precede_custom_looks() {
        for script in ["public.js", "offline.js", "site.js"] {
            let html = Document {
                locale: i18n::default_locale(),
                title: "x",
                meta: r#"<link rel="stylesheet" href="/look/page.css">"#,
                attributes: "",
                body: "",
                script,
            }
            .render();
            let shared = html.find(url("site.css")).unwrap();
            let game = html.find(url("play.css"));
            assert_eq!(game.is_some(), script == "site.js");
            if let Some(game) = game {
                assert!(game > shared && game < html.find("/look/page.css").unwrap());
            }
        }
    }

    /// I18-007 and GEN-008.
    #[test]
    fn every_page_brings_the_time_of_the_server() {
        let html = footer(i18n::default_locale(), "/fleet", false, "");
        let (_, clock) = html.split_once("<time data-server-clock>").unwrap();
        assert!(clock.as_bytes()[2] == b':' && clock[5..].starts_with(" UTC</time>"));
        let page = Document {
            locale: i18n::default_locale(),
            title: "x",
            meta: "",
            attributes: "",
            body: "",
            script: "site.js",
        }
        .render();
        assert!(page.contains(&format!(
            r#"<meta name="picker-css" content="{}">"#,
            url("picker.css")
        )));
        let (_, told) = page.split_once(r#"name="server-time" content=""#).unwrap();
        let told: u128 = told.split('"').next().unwrap().parse().unwrap();
        assert!(now().as_millis() - told < 60_000);
    }

    #[test]
    fn the_address_in_the_footer_is_escaped() {
        let html = footer(i18n::default_locale(), "/x?\"><script>", false, "");
        assert!(!html.contains("<script>"));
        assert!(html.contains(r#"lang="pt-PT""#));
        assert!(html.contains(r#"value="en-US" lang="en-US" aria-current="true""#));
    }
}
