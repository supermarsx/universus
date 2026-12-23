//! The HTML document around every page, and small pieces shared by pages.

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
    format!(
        r##"<svg class="icon" aria-hidden="true" focusable="false"><use href="{}#{name}"/></svg>"##,
        url("icons.svg")
    )
}

/// The brand: a planet's lit edge, and the name.
pub(crate) fn brand(href: &str) -> String {
    format!(
        r#"<a class="brand" href="{href}">{}<span>Universus</span></a>"#,
        icon("brand")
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
    /// `site.js`, or the variant with the component gallery.
    pub(crate) script: &'static str,
}

impl Document<'_> {
    pub(crate) fn render(&self) -> String {
        format!(
            r#"<!doctype html>
<html lang="{tag}" dir="ltr">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <meta name="theme-color" content="{theme}">
  <meta name="color-scheme" content="dark">
  <meta name="api-prefix" content="/game-api">
  <meta name="icons" content="{icons}">
  <title>{title} - Universus</title>
  <link rel="icon" type="image/webp" href="{favicon}">
  <link rel="preload" href="{font}" as="font" type="font/woff2" crossorigin>
  <link rel="stylesheet" href="{css}">
  {meta}
  <script src="{text}" defer></script>
  <script src="{script}" defer></script>
</head>
<body {attributes}>
{body}
</body>
</html>"#,
            tag = self.locale.tag,
            theme = crate::styles::BACKGROUND,
            icons = url("icons.svg"),
            meta = self.meta,
            title = escape(self.title),
            favicon = url("world-0.webp"),
            font = url("archivo.woff2"),
            css = url("site.css"),
            text = url(&format!("text-{}.js", self.locale.tag)),
            script = url(self.script),
            attributes = self.attributes,
            body = self.body,
        )
    }
}

/// The language switcher and the footer line. The switcher is a plain form, so
/// it works without scripts.
pub(crate) fn footer(locale: &'static Locale, path: &str, developer: bool) -> String {
    let choices: String = i18n::offered(developer)
        .iter()
        .map(|choice| {
            let current = if choice.tag == locale.tag {
                r#" aria-current="true""#
            } else {
                ""
            };
            format!(
                r#"<li><button type="submit" name="lang" value="{tag}" lang="{tag}"{current}>{name}</button></li>"#,
                tag = choice.tag,
                name = choice.name,
            )
        })
        .collect();
    let template = r#"<footer class="site-footer">
  <form method="post" action="/language" class="languages" aria-label="{{shell.language.label}}">
    <input type="hidden" name="next" value="@path">
    <ul>@choices</ul>
  </form>
  <p>Universus &copy; 2026</p>
</footer>"#;
    locale
        .render(template)
        .replace("@choices", &choices)
        .replace("@path", &escape(path))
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
    fn the_address_in_the_footer_is_escaped() {
        let html = footer(i18n::default_locale(), "/x?\"><script>", false);
        assert!(!html.contains("<script>"));
        assert!(html.contains(r#"lang="pt-PT""#));
        assert!(html.contains(r#"value="en-US" lang="en-US" aria-current="true""#));
    }
}
