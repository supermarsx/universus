//! Site identity is confined to the document chrome. Never replace occurrences
//! inside player names, messages, embedded data or translated legal text.
use crate::layout::{brand, escape, icon};
use crate::look::site_palette;

fn valid_logo(value: &str) -> bool {
    if let Some(path) = value.strip_prefix('/') {
        return path.len() <= 2048
            && path.split('/').all(|segment| {
                !matches!(segment, "" | "." | "..")
                    && segment
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            })
            && path.rsplit_once('.').is_some_and(|(_, ext)| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png" | "webp" | "jpeg" | "jpg" | "gif"
                )
            });
    }
    // The configuration API additionally checks the decoded raster signature.
    value.len() <= 65_536
        && value
            .strip_prefix("data:image/")
            .and_then(|v| v.split_once(";base64,"))
            .is_some_and(|(kind, data)| {
                matches!(kind, "png" | "jpeg" | "gif" | "webp")
                    && !data.is_empty()
                    && data
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
            })
}

fn rgb(value: &str) -> Option<[u8; 3]> {
    let digits = value.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some([0, 2, 4].map(|i| u8::from_str_radix(&digits[i..i + 2], 16).expect("two hex digits")))
}

pub(crate) fn apply(mut html: String, name: &str, logo: &str, accent: &str, theme: &str) -> String {
    let name = name.trim();
    let name = if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control)
    {
        "Universus".to_owned()
    } else {
        escape(name)
    };
    if name != "Universus" {
        html = html
            .replacen(" - Universus</title>", &format!(" - {name}</title>"), 1)
            .replacen(
                r#"<meta name="apple-mobile-web-app-title" content="Universus">"#,
                &format!(r#"<meta name="apple-mobile-web-app-title" content="{name}">"#),
                1,
            )
            .replacen(
                "</head>",
                &format!(r#"<meta name="site-name" content="{name}"></head>"#),
                1,
            )
            .replacen(
                r#"<p class="copyright footer-copy">Universus &copy;"#,
                &format!(r#"<p class="copyright footer-copy">{name} &copy;"#),
                1,
            );
    }
    let custom_logo = valid_logo(logo);
    if custom_logo || name != "Universus" {
        let mark = if custom_logo {
            format!(
                r#"<img class="icon" src="{}" width="32" height="32" alt="">"#,
                escape(logo)
            )
        } else {
            icon("brand")
        };
        for href in ["/", "/overview"] {
            let original = brand(href);
            if let Some(at) = html.find(&original) {
                html.replace_range(at..at + original.len(), &format!(r#"<a class="brand" href="{href}" title="{name}">{mark}<span>{name}</span></a>"#));
                break;
            }
        }
    }
    if rgb(accent).is_some() {
        html = html.replacen(
            &format!(
                r#"<meta name="theme-color" content="{}">"#,
                crate::styles::BACKGROUND
            ),
            &format!(r#"<meta name="theme-color" content="{accent}">"#),
            1,
        );
    }
    if theme.ends_with("-light") && site_palette(theme).is_some() {
        html = html.replacen(
            r#"name="color-scheme" content="dark""#,
            r#"name="color-scheme" content="light""#,
            1,
        );
    }
    html
}

fn luminance(color: [u8; 3]) -> f64 {
    let [r, g, b] = color.map(|channel| {
        let v = f64::from(channel) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Preserve the chosen hue while bringing links and button labels to at
/// least 4.5:1 on the least contrasting background of this palette.
fn accent_tokens(color: [u8; 3], hover: &str) -> String {
    let bg = luminance(rgb(hover).expect("palette colour"));
    let (toward, ink) = if bg > 0.5 {
        (0, "#ffffff")
    } else {
        (255, "#000000")
    };
    let mix =
        |step: u32| color.map(|c| ((u32::from(c) * (100 - step) + toward * step) / 100) as u8);
    let step = (0..=100)
        .find(|&step| {
            let fg = luminance(mix(step));
            (bg.max(fg) + 0.05) / (bg.min(fg) + 0.05) >= 4.5
        })
        .unwrap_or(100);
    let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
    let sun = hex(mix(step));
    let bright = hex(mix(step + (100 - step) / 4));
    format!("--sun:{sun};--sun-bright:{bright};--on-sun:{ink};--limb:{sun}66;--glow:{sun}1f;")
}

pub(crate) fn css(accent: &str, theme: &str) -> String {
    let (mut tokens, hover) = site_palette(theme).unwrap_or_else(|| (String::new(), "#2b3453"));
    if let Some(color) = rgb(accent) {
        tokens.push_str(&accent_tokens(color, hover));
    }
    if tokens.is_empty() {
        String::new()
    } else {
        format!(":root{{{tokens}}}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shell_identity_changes_and_defaults_are_untouched() {
        for href in ["/", "/overview"] {
            let html = format!(
                r#"<head><title>Login - Universus</title></head>{}<p>Universus</p><p class="copyright footer-copy">Universus &copy; 2026</p>"#,
                brand(href)
            );
            assert_eq!(apply(html.clone(), "", "", "", ""), html);
            let custom = apply(html, r#"North "A" & B"#, "/img/brand.webp", "", "");
            assert!(custom.contains("Login - North &quot;A&quot; &amp; B</title>"));
            assert!(custom.contains("North &quot;A&quot; &amp; B &copy;"));
            assert!(custom.contains(r#"src="/img/brand.webp""#));
            assert!(custom.contains("<p>Universus</p>"));
            assert!(custom.contains(r#"name="site-name""#));
        }
    }

    #[test]
    fn neither_arbitrary_urls_nor_purchased_themes_reach_the_page() {
        for logo in [
            "//remote.test/img.png",
            "/x/../y.webp",
            "data:image/svg+xml;base64,YQ==",
            "/x.png?x=3",
            "/x.svg",
        ] {
            assert!(!valid_logo(logo));
        }
        assert!(valid_logo(
            "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="
        ));
        assert_eq!(css("#fff;display:none", "heroes-dark"), "");
        assert!(css("#bbffaa", "polar").contains("--sun:#bbffaa;"));
    }

    #[test]
    fn branded_link_and_button_colors_keep_text_legible() {
        for theme in [
            "command",
            "polar",
            "verdant",
            "ember",
            "command-light",
            "polar-light",
            "verdant-light",
            "ember-light",
        ] {
            let (_, hover) = site_palette(theme).unwrap();
            for color in [
                "#ffffff", "#000000", "#555555", "#0000ff", "#fc0011", "#00ef12",
            ] {
                let rules = accent_tokens(rgb(color).unwrap(), hover);
                let token = |key: &str| rules.split_once(key).unwrap().1.split(';').next().unwrap();
                for ink in ["--sun:", "--sun-bright:"] {
                    for ground in [hover, token("--on-sun:")] {
                        let fg = luminance(rgb(token(ink)).unwrap());
                        let bg = luminance(rgb(ground).unwrap());
                        assert!(
                            (bg.max(fg) + 0.05) / (bg.min(fg) + 0.05) >= 4.5,
                            "{theme} {rules}"
                        );
                    }
                }
            }
        }
    }
}
