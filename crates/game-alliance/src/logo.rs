//! Checks of an uploaded logo.
//!
//! The file is walked piece by piece and written again with only what is needed
//! to show one still picture. Comments, camera data and anything hidden behind
//! the end are dropped, and so is every file that is not what it claims to be.

use std::fmt;

pub const LOGO_MAX_BYTES: usize = 256 * 1024;
pub const LOGO_MAX_SIDE: u32 = 1_024;

/// Logos that come with the game. The page draws them.
pub const LOGO_PRESETS: [&str; 12] = [
    "star", "comet", "planet", "rings", "shield", "sword", "crown", "phoenix", "wolf", "anchor",
    "compass", "galaxy",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogoFormat {
    Png,
    WebP,
}

impl LogoFormat {
    pub fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::WebP => "image/webp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogoError {
    TooLarge,
    UnknownFormat,
    Damaged,
    Animated,
    Dimensions,
}

impl fmt::Display for LogoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooLarge => "The logo must not exceed 256 KB",
            Self::UnknownFormat => "The logo must be a PNG or WebP picture",
            Self::Damaged => "The logo file is damaged",
            Self::Animated => "The logo must not be animated",
            Self::Dimensions => "The logo must be at most 1024 by 1024 pixels",
        })
    }
}

impl std::error::Error for LogoError {}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Returns the format and the cleaned file.
pub fn check_logo(bytes: &[u8]) -> Result<(LogoFormat, Vec<u8>), LogoError> {
    if bytes.len() > LOGO_MAX_BYTES {
        return Err(LogoError::TooLarge);
    }
    if bytes.starts_with(PNG_SIGNATURE) {
        return clean_png(bytes).map(|clean| (LogoFormat::Png, clean));
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return clean_webp(bytes).map(|clean| (LogoFormat::WebP, clean));
    }
    Err(LogoError::UnknownFormat)
}

fn check_size(width: u32, height: u32) -> Result<(), LogoError> {
    if (1..=LOGO_MAX_SIDE).contains(&width) && (1..=LOGO_MAX_SIDE).contains(&height) {
        Ok(())
    } else {
        Err(LogoError::Dimensions)
    }
}

fn clean_png(bytes: &[u8]) -> Result<Vec<u8>, LogoError> {
    let mut clean = PNG_SIGNATURE.to_vec();
    let mut at = PNG_SIGNATURE.len();
    let (mut has_header, mut has_data) = (false, false);
    loop {
        let length = u32::from_be_bytes(array(bytes, at)?) as usize;
        let kind: [u8; 4] = array(bytes, at + 4)?;
        let end = at
            .checked_add(12)
            .and_then(|start| start.checked_add(length))
            .filter(|end| *end <= bytes.len())
            .ok_or(LogoError::Damaged)?;
        let content = &bytes[at + 8..end - 4];
        if crc32(&bytes[at + 4..end - 4]) != u32::from_be_bytes(array(bytes, end - 4)?) {
            return Err(LogoError::Damaged);
        }
        if has_header == (kind == *b"IHDR") {
            return Err(LogoError::Damaged);
        }
        match &kind {
            b"IHDR" => {
                if length != 13 {
                    return Err(LogoError::Damaged);
                }
                check_size(
                    u32::from_be_bytes(array(content, 0)?),
                    u32::from_be_bytes(array(content, 4)?),
                )?;
                has_header = true;
            }
            b"IDAT" => has_data = true,
            b"PLTE" | b"tRNS" | b"IEND" => {}
            b"acTL" | b"fcTL" | b"fdAT" => return Err(LogoError::Animated),
            // A capital first letter marks a piece that a reader must know.
            _ if kind[0].is_ascii_uppercase() => return Err(LogoError::Damaged),
            _ => {
                at = end;
                continue;
            }
        }
        clean.extend_from_slice(&bytes[at..end]);
        if kind == *b"IEND" {
            return if has_data {
                Ok(clean)
            } else {
                Err(LogoError::Damaged)
            };
        }
        at = end;
    }
}

fn clean_webp(bytes: &[u8]) -> Result<Vec<u8>, LogoError> {
    let length = u32::from_le_bytes(array(bytes, 4)?) as usize;
    let end = length
        .checked_add(8)
        .filter(|end| *end <= bytes.len())
        .ok_or(LogoError::Damaged)?;
    let bytes = &bytes[..end];
    let mut pieces = Vec::new();
    let mut at = 12;
    let mut pictures = 0;
    while at < end {
        let kind: [u8; 4] = array(bytes, at)?;
        let size = u32::from_le_bytes(array(bytes, at + 4)?) as usize;
        let content_end = (at + 8)
            .checked_add(size)
            .filter(|content_end| *content_end <= end)
            .ok_or(LogoError::Damaged)?;
        let content = &bytes[at + 8..content_end];
        let mut kept = content.to_vec();
        let keep = match &kind {
            b"VP8 " => {
                // A key frame: three bytes, a start code, then both sizes.
                if content.first().is_none_or(|first| first & 1 != 0)
                    || content.get(3..6) != Some(&[0x9d, 0x01, 0x2a])
                {
                    return Err(LogoError::Damaged);
                }
                let side = |offset| {
                    array(content, offset)
                        .map(|pair: [u8; 2]| u32::from(u16::from_le_bytes(pair) & 0x3fff))
                };
                check_size(side(6)?, side(8)?)?;
                pictures += 1;
                true
            }
            b"VP8L" => {
                if content.first() != Some(&0x2f) {
                    return Err(LogoError::Damaged);
                }
                let bits = u32::from_le_bytes(array(content, 1)?);
                check_size((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1)?;
                pictures += 1;
                true
            }
            b"VP8X" => {
                if size != 10 || at != 12 {
                    return Err(LogoError::Damaged);
                }
                if content[0] & 0x02 != 0 {
                    return Err(LogoError::Animated);
                }
                let side = |offset: usize| {
                    1 + u32::from_le_bytes([
                        content[offset],
                        content[offset + 1],
                        content[offset + 2],
                        0,
                    ])
                };
                check_size(side(4), side(7))?;
                // Only transparency stays announced: the rest is dropped.
                kept[0] &= 0x10;
                true
            }
            b"ALPH" => true,
            b"ANIM" | b"ANMF" => return Err(LogoError::Animated),
            _ => false,
        };
        if keep {
            pieces.extend_from_slice(&kind);
            pieces.extend_from_slice(&(size as u32).to_le_bytes());
            pieces.extend_from_slice(&kept);
            if size % 2 == 1 {
                pieces.push(0);
            }
        }
        at = content_end + size % 2;
    }
    if pictures != 1 {
        return Err(LogoError::Damaged);
    }
    let mut clean = b"RIFF".to_vec();
    clean.extend_from_slice(&(pieces.len() as u32 + 4).to_le_bytes());
    clean.extend_from_slice(b"WEBP");
    clean.extend_from_slice(&pieces);
    Ok(clean)
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], LogoError> {
    at.checked_add(N)
        .and_then(|end| bytes.get(at..end))
        .and_then(|slice| slice.try_into().ok())
        .ok_or(LogoError::Damaged)
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |mut crc, byte| {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_piece(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut checked = kind.to_vec();
        checked.extend_from_slice(content);
        let mut piece = (content.len() as u32).to_be_bytes().to_vec();
        piece.extend_from_slice(&checked);
        piece.extend_from_slice(&crc32(&checked).to_be_bytes());
        piece
    }

    fn png(width: u32, height: u32, extra: &[u8]) -> Vec<u8> {
        let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        [
            PNG_SIGNATURE.to_vec(),
            png_piece(b"IHDR", &header),
            extra.to_vec(),
            png_piece(b"IDAT", &[1, 2, 3]),
            png_piece(b"IEND", &[]),
        ]
        .concat()
    }

    fn webp(pieces: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        for (kind, content) in pieces {
            body.extend_from_slice(*kind);
            body.extend_from_slice(&(content.len() as u32).to_le_bytes());
            body.extend_from_slice(content);
            if content.len() % 2 == 1 {
                body.push(0);
            }
        }
        [
            b"RIFF".to_vec(),
            (body.len() as u32).to_le_bytes().to_vec(),
            body,
        ]
        .concat()
    }

    fn lossless(width: u32, height: u32) -> Vec<u8> {
        let mut content = vec![0x2f];
        content.extend_from_slice(&((width - 1) | (height - 1) << 14).to_le_bytes());
        content
    }

    #[test]
    fn crc_matches_the_reference_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn png_is_kept_and_everything_else_in_it_is_dropped() {
        let plain = png(64, 64, &[]);
        assert_eq!(check_logo(&plain), Ok((LogoFormat::Png, plain.clone())));
        let mut dressed = png(64, 64, &png_piece(b"tEXt", b"Author\0Somebody"));
        dressed.extend_from_slice(b"<script>alert(1)</script>");
        assert_eq!(check_logo(&dressed), Ok((LogoFormat::Png, plain)));
    }

    #[test]
    fn bad_png_is_refused() {
        assert_eq!(check_logo(&png(1_025, 10, &[])), Err(LogoError::Dimensions));
        assert_eq!(check_logo(&png(0, 10, &[])), Err(LogoError::Dimensions));
        let animated = png(9, 9, &png_piece(b"acTL", &[0; 8]));
        assert_eq!(check_logo(&animated), Err(LogoError::Animated));
        let good = png(9, 9, &[]);
        for length in PNG_SIGNATURE.len()..good.len() {
            assert_eq!(check_logo(&good[..length]), Err(LogoError::Damaged));
        }
        let mut flipped = good;
        flipped[20] ^= 1;
        assert_eq!(check_logo(&flipped), Err(LogoError::Damaged));
    }

    #[test]
    fn webp_loses_its_metadata_and_animations_are_refused() {
        let mut extended = vec![0x10 | 0x08 | 0x04, 0, 0, 0];
        extended.extend_from_slice(&[63, 0, 0, 63, 0, 0]);
        let dressed = webp(&[
            (b"VP8X", extended.clone()),
            (b"VP8L", lossless(64, 64)),
            (b"EXIF", b"somewhere".to_vec()),
        ]);
        extended[0] = 0x10;
        let plain = webp(&[(b"VP8X", extended.clone()), (b"VP8L", lossless(64, 64))]);
        assert_eq!(check_logo(&dressed), Ok((LogoFormat::WebP, plain)));

        extended[0] = 0x02;
        let animated = webp(&[(b"VP8X", extended)]);
        assert_eq!(check_logo(&animated), Err(LogoError::Animated));
        let wide = webp(&[(b"VP8L", lossless(2_000, 4))]);
        assert_eq!(check_logo(&wide), Err(LogoError::Dimensions));
        let good = webp(&[(b"VP8L", lossless(4, 4))]);
        for length in 12..good.len() {
            assert_eq!(check_logo(&good[..length]), Err(LogoError::Damaged));
        }
        assert_eq!(check_logo(&webp(&[])), Err(LogoError::Damaged));
    }

    #[test]
    fn other_files_are_refused() {
        for bytes in [
            &b""[..],
            b"<svg onload=alert(1)>",
            b"GIF89a",
            b"\xff\xd8\xff",
        ] {
            assert_eq!(check_logo(bytes), Err(LogoError::UnknownFormat));
        }
        assert_eq!(
            check_logo(&vec![0; LOGO_MAX_BYTES + 1]),
            Err(LogoError::TooLarge)
        );
    }
}
