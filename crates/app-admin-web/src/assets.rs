//! Style sheet, scripts, icons, font and pictures. They are served under the
//! secret address, so nothing tells an own port or a shared one apart from a
//! site without them. Like everything here they are never kept by a browser.

use std::borrow::Cow;
use std::sync::LazyLock;

use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::{client, locale, styles};

macro_rules! shared {
    ($path:literal) => {
        Cow::Borrowed(&include_bytes!(concat!("../../app-web-frontend/static/", $path))[..])
    };
}

type File = (Cow<'static, str>, Cow<'static, [u8]>);

static FILES: LazyLock<Vec<File>> = LazyLock::new(|| {
    let mut files: Vec<File> = [
        ("site.css", styles::style_sheet().into_bytes().into()),
        ("site.js", client::script().into_bytes().into()),
        ("icons.svg", shared!("icons.svg")),
        ("archivo.woff2", shared!("fonts/archivo.woff2")),
        ("horizon.webp", shared!("art/horizon.webp")),
        ("horizon-small.webp", shared!("art/horizon-small.webp")),
        ("world-0.webp", shared!("art/world-0.webp")),
    ]
    .map(|(name, bytes): (&str, _)| (name.into(), bytes))
    .into();
    files.extend(locale::all().iter().map(|locale| {
        let script = locale.script().into_bytes();
        (locale.script_name().into(), script.into())
    }));
    files
});

pub(crate) fn serve(name: &str) -> Response {
    let Some((name, bytes)) = FILES.iter().find(|(known, _)| *known == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = match name.rsplit_once('.').map(|(_, extension)| extension) {
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => "image/webp",
    };
    ([(CONTENT_TYPE, kind)], bytes.clone()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_the_style_sheet_names_exists() {
        for part in styles::style_sheet().split("url(").skip(1) {
            let name = part.split(')').next().unwrap();
            assert_eq!(serve(name).status(), StatusCode::OK, "{name}");
        }
        assert_eq!(serve("../Cargo.toml").status(), StatusCode::NOT_FOUND);
    }
}
