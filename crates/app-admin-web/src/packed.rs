//! Embedded files, packed once with gzip for browsers that take it. Only files
//! that are the same for everybody: packing an answer with a secret and a text
//! of somebody else's in it would tell the secret by its length.

use std::borrow::Cow;
use std::io::Write;

use axum::body::Bytes;
use axum::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use flate2::write::GzEncoder;
use flate2::Compression;

pub struct PackedFile {
    kind: &'static str,
    plain: Bytes,
    /// Nothing for pictures and fonts, which are packed already.
    gzip: Option<Bytes>,
}

impl PackedFile {
    /// `extension` decides the content type; an unknown one is a mistake.
    pub fn new(extension: &str, plain: Cow<'static, [u8]>) -> Self {
        let (kind, text) = match extension {
            "css" => ("text/css; charset=utf-8", true),
            "js" => ("text/javascript; charset=utf-8", true),
            "svg" => ("image/svg+xml", true),
            "png" => ("image/png", false),
            "webp" => ("image/webp", false),
            "woff2" => ("font/woff2", false),
            other => panic!("no content type for .{other}"),
        };
        let gzip = text.then(|| {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder
                .write_all(&plain)
                .and_then(|()| encoder.finish())
                .expect("writing to memory")
        });
        // Responses share immutable backing storage even for assembled scripts.
        let plain = match plain {
            Cow::Borrowed(bytes) => Bytes::from_static(bytes),
            Cow::Owned(bytes) => Bytes::from(bytes),
        };
        Self {
            kind,
            plain,
            gzip: gzip.map(Bytes::from),
        }
    }

    pub fn answer(&self, asked: &HeaderMap) -> Response {
        let Some(gzip) = &self.gzip else {
            return ([(CONTENT_TYPE, self.kind)], self.plain.clone()).into_response();
        };
        let mut answer = if takes_gzip(asked) {
            ([(CONTENT_ENCODING, "gzip")], gzip.clone()).into_response()
        } else {
            self.plain.clone().into_response()
        };
        let headers = answer.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(self.kind));
        headers.insert(VARY, HeaderValue::from_static("accept-encoding"));
        answer
    }
}

/// Whether the browser takes answers packed with gzip.
pub fn takes_gzip(asked: &HeaderMap) -> bool {
    asked
        .get_all(ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|coding| {
            let mut parts = coding.split(';').map(str::trim);
            let named = parts
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("gzip"));
            let refused = parts
                .filter_map(|part| part.strip_prefix("q="))
                .any(|weight| weight.parse::<f32>().is_ok_and(|weight| weight <= 0.0));
            named && !refused
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    async fn ask(file: &PackedFile, coding: &str) -> (Response<()>, Vec<u8>) {
        let mut asked = HeaderMap::new();
        asked.insert(ACCEPT_ENCODING, coding.parse().unwrap());
        let (parts, body) = file.answer(&asked).into_parts();
        let bytes = axum::body::HttpBody::collect(body).await.unwrap();
        (Response::from_parts(parts, ()), bytes.to_bytes().to_vec())
    }

    #[tokio::test]
    async fn texts_are_packed_for_who_takes_it() {
        let text = "a page ".repeat(200).into_bytes();
        let file = PackedFile::new("js", text.clone().into());
        for coding in ["gzip, br", "br;q=1.0, GZIP;q=0.5"] {
            let (head, bytes) = ask(&file, coding).await;
            assert_eq!(head.headers()[CONTENT_ENCODING], "gzip");
            assert_eq!(head.headers()[VARY], "accept-encoding");
            assert!(bytes.len() < text.len() / 4);
            let mut plain = Vec::new();
            flate2::read::GzDecoder::new(&bytes[..])
                .read_to_end(&mut plain)
                .unwrap();
            assert_eq!(plain, text);
        }
        for coding in ["br", "identity", "gzip;q=0"] {
            let (head, bytes) = ask(&file, coding).await;
            assert!(!head.headers().contains_key(CONTENT_ENCODING), "{coding}");
            assert_eq!(head.headers()[VARY], "accept-encoding");
            assert_eq!(bytes, text);
        }
    }

    #[tokio::test]
    async fn pictures_stay_as_they_are() {
        let file = PackedFile::new("webp", vec![1, 2, 3].into());
        let (head, bytes) = ask(&file, "gzip").await;
        assert!(!head.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(head.headers()[CONTENT_TYPE], "image/webp");
        assert_eq!(bytes, [1, 2, 3]);
    }
}
