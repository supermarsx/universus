//! The language of a visitor, for the player site and the admin site.

/// Holds the language somebody chose, for both sites.
pub const LANGUAGE_COOKIE: &str = "universus_lang";

/// The offered language that a browser asks for with `Accept-Language`. A
/// language counts without its region, so `pt-BR` gets `pt-PT`.
pub fn browser_language(accept: &str, offered: &[&'static str]) -> Option<&'static str> {
    let mut wanted: Vec<(f32, &str)> = accept
        .split(',')
        .filter_map(|entry| {
            let (tag, parameters) = entry.split_once(';').unwrap_or((entry, ""));
            let quality = match parameters.trim().strip_prefix("q=") {
                Some(quality) => quality.trim().parse().ok()?,
                None => 1.0,
            };
            (quality > 0.0).then_some((quality, tag.trim()))
        })
        .collect();
    // Stable, so that equal wishes keep the browser's order.
    wanted.sort_by(|left, right| right.0.total_cmp(&left.0));
    let language = |tag: &str| tag.split('-').next().unwrap_or_default().to_lowercase();
    wanted.iter().find_map(|(_, tag)| {
        offered
            .iter()
            .find(|known| known.eq_ignore_ascii_case(tag))
            .or_else(|| {
                offered
                    .iter()
                    .find(|known| language(known) == language(tag))
            })
            .copied()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_gets_the_language_it_likes_best() {
        let offered = ["en-US", "pt-PT", "es-ES", "fr-FR"];
        for (accept, expected) in [
            ("", None),
            ("*", None),
            ("ja", None),
            ("ja, fr;q=0.4, es;q=0.9", Some("es-ES")),
            ("pt-BR", Some("pt-PT")),
            ("PT-pt", Some("pt-PT")),
            ("fr;q=0, es;q=broken, en-GB;q=0.1", Some("en-US")),
        ] {
            assert_eq!(browser_language(accept, &offered), expected, "{accept}");
        }
    }
}
