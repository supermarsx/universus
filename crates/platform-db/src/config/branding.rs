//! Public player-site branding, separate from gameplay settings. Revalidate
//! old values on delivery, including the deployment's runtime script switch.
use crate::{Database, DbResult};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

pub fn branding_js_allowed() -> bool {
    std::env::var("UNIVERSUS_ALLOW_BRANDING_JS").as_deref() == Ok("true")
}

fn logo(raw: &str) -> bool {
    if raw.len() > 65_536 {
        return false;
    }
    if let Some(path) = raw.strip_prefix('/') {
        return path.len() <= 2048
            && path.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
            })
            && path.rsplit_once('.').is_some_and(|(_, ext)| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png" | "jpeg" | "jpg" | "gif" | "webp"
                )
            });
    }
    let Some((kind, encoded)) = raw
        .strip_prefix("data:image/")
        .and_then(|v| v.split_once(";base64,"))
    else {
        return false;
    };
    let Ok(data) = STANDARD.decode(encoded) else {
        return false;
    };
    match kind {
        "png" => data.starts_with(b"\x89PNG\r\n\x1a\n") && data.get(12..16) == Some(b"IHDR"),
        "jpeg" => data.starts_with(&[0xff, 0xd8, 0xff]),
        "gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        "webp" => data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Block {
    id: String,
    title: String,
    text: String,
    alt: String,
    image: String,
    action: String,
    link: String,
    page: String,
    position: String,
    locale: String,
    start: String,
    end: String,
    enabled: bool,
    universe: u32,
}

fn utc(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if !value.is_ascii() || !matches!(value.len(), 20 | 24) || !value.ends_with('Z') {
        return false;
    }
    let n = |start: usize, len: usize| value[start..start + len].parse::<u32>().unwrap_or(u32::MAX);
    let year = n(0, 4);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match n(5, 2) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    (1970..=9999).contains(&year)
        && (1..=days).contains(&n(8, 2))
        && n(11, 2) < 24
        && n(14, 2) < 60
        && n(17, 2) < 60
        && value.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            19 if value.len() == 24 => b == b'.',
            _ if i == value.len() - 1 => b == b'Z',
            _ => b.is_ascii_digit(),
        })
}
fn blocks(raw: &str) -> Result<Vec<Block>, String> {
    if raw.len() > 131072 {
        return Err("content exceeds 128 KiB".into());
    }
    let values: Vec<Block> = serde_json::from_str(raw).map_err(|_| "invalid content blocks")?;
    let mut ids = std::collections::HashSet::new();
    let slug = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    if values.len() > 50
        || values.iter().any(|b| {
            !slug(&b.id)
                || !ids.insert(b.id.as_str())
                || (b.page != "*" && !slug(&b.page))
                || !matches!(b.position.as_str(), "top" | "bottom" | "sidebar" | "banner")
                || !matches!(
                    b.locale.as_str(),
                    "" | "en-US" | "de-DE" | "es-ES" | "fr-FR" | "it-IT" | "pt-PT"
                )
                || (b.title.trim().is_empty() && b.text.trim().is_empty())
                || [
                    (&b.title, 120),
                    (&b.text, 4000),
                    (&b.alt, 160),
                    (&b.action, 60),
                ]
                .iter()
                .any(|(s, max)| {
                    s.chars().count() > *max
                        || s.chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                })
                || (!b.image.is_empty() && (b.alt.trim().is_empty() || !logo(&b.image)))
                || b.link.is_empty() != b.action.trim().is_empty()
                || (!b.link.is_empty()
                    && (!b.link.starts_with('/')
                        || b.link.starts_with("//")
                        || b.link.len() > 256
                        || !b
                            .link
                            .bytes()
                            .all(|v| v.is_ascii_alphanumeric() || b"/_-?&=.#".contains(&v))))
                || !utc(&b.start)
                || !utc(&b.end)
                || (!b.start.is_empty()
                    && !b.end.is_empty()
                    && b.start.trim_end_matches('Z') >= b.end.trim_end_matches('Z'))
        })
    {
        return Err("invalid content block, schedule or destination".into());
    }
    Ok(values)
}

pub(super) fn validate(key: &str, raw: &str) -> Result<String, String> {
    if key == "content.blocks" {
        blocks(raw)?;
        return Ok(raw.to_owned());
    }
    let source = matches!(key, "branding.css" | "branding.js");
    if raw
        .chars()
        .any(|c| c.is_control() && !(source && matches!(c, '\n' | '\r' | '\t')))
    {
        return Err("unsupported control character".into());
    }
    let value = raw.trim();
    if value.is_empty() {
        return Ok(String::new());
    }
    let valid = match key {
        "branding.name" => value.chars().count() <= 64 && !value.contains(['<', '>']),
        "branding.logo" => logo(value),
        "branding.accent" => {
            value.len() == 7
                && value.starts_with('#')
                && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
        }
        "branding.theme" => crate::FREE_THEMES.contains(&value),
        "branding.css" if raw.len() <= 16384 => {
            let compact: String = value
                .chars()
                .filter(|c| !c.is_whitespace())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            !value.contains(['<', '>', '@', '\\'])
                && ![
                    "/*",
                    "url(",
                    "image(",
                    "image-set(",
                    "src(",
                    "expression(",
                    "-moz-binding",
                    "behavior:",
                ]
                .iter()
                .any(|v| compact.contains(*v))
        }
        "branding.js" => {
            raw.len() <= 16384
                && branding_js_allowed()
                && !value.to_ascii_lowercase().contains("</script")
        }
        _ => false,
    };
    if valid {
        Ok(value.to_owned())
    } else {
        Err("invalid or disabled branding value".into())
    }
}

impl Database {
    pub async fn branding(&self) -> DbResult<Value> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let rows=client.query("SELECT parameter_key,current_value FROM config_parameters
            WHERE parameter_key IN ('branding.name','branding.logo','branding.accent','branding.theme','branding.css','branding.js','content.blocks','content.cache_seconds')
              AND retired_at IS NULL AND NOT is_secret",&[]).await.map_err(|e|e.to_string())?;
        let mut result = json!({"name":"","logo":"","accent":"","theme":"","css":"","js":""});
        for row in rows {
            let key: &str = row.get(0);
            if key == "content.blocks" {
                let mut live = blocks(row.get(1)).unwrap_or_default();
                live.retain(|b| b.enabled);
                result["blocks"] = json!(live);
            } else if key == "content.cache_seconds" {
                result["cache_seconds"] =
                    json!(row.get::<_, &str>(1).parse::<u64>().unwrap_or(20).min(900));
            }
            if let Some(field) = key.strip_prefix("branding.") {
                result[field] = Value::String(validate(key, row.get(1)).unwrap_or_default());
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_safe_content_is_published() {
        let mut block = json!({"id":"first","title":"Headline","text":"Text","image":"","alt":"","action":"Read","link":"/overview","page":"*","position":"top","locale":"","start":"2028-02-29T00:00:00.000Z","end":"","enabled":true,"universe":0});
        assert!(blocks(&json!([block]).to_string()).is_ok());
        for (key, value) in [
            ("link", "//elsewhere"),
            ("start", "2027-02-29T00:00:00Z"),
            ("position", "script"),
            ("image", "external"),
        ] {
            let before = block[key].clone();
            block[key] = json!(value);
            assert!(blocks(&json!([block]).to_string()).is_err());
            block[key] = before;
        }
    }
    #[test]
    fn only_local_raster_logos_and_resource_free_styles() {
        assert!(logo("/assets/test-1.png"));
        assert!(logo(
            "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="
        ));
        for bad in [
            "//tracker.invalid/logo.png",
            "/a/../secret.png",
            "/path%2fother.jpg",
            "data:image/svg+xml;base64,PHN2Zy8+",
            "data:image/png;base64,PHN2Zy8+",
            "/img.svg",
            "/a.png?query",
        ] {
            assert!(!logo(bad), "{bad}");
        }
        for bad in [
            r"body {background:u\72l(other)}",
            "body { background: URL(//a) }",
            "@import 'style'",
            "body{background:image-set('https://a' 1x)}",
            "</style>",
        ] {
            assert!(validate("branding.css", bad).is_err());
        }
        assert!(validate("branding.css", "body { color: #fed; }").is_ok());
        assert!(validate("branding.js", "").is_ok());
        assert!(validate("branding.js", &"a".repeat(16385)).is_err());
        assert_eq!(
            validate("branding.js", "void 0").is_ok(),
            branding_js_allowed()
        );
    }
}
