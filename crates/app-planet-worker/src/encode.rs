//! WebP files. Only pictures this program drew are encoded, and nothing is
//! ever decoded with this library.

use image::RgbaImage;
use std::ops::Range;
use webp::{Encoder, WebPConfig};

const QUALITY: f32 = 84.0;
/// The most careful of the encoder, 0 to 6.
const EFFORT: i32 = 6;

/// Lossy colour; the outline of a globe stays exact.
pub fn to_webp(image: &RgbaImage) -> Result<Vec<u8>, String> {
    encode(image, QUALITY, 100, EFFORT)
}

/// The same picture to the pixel with other bytes for its outline. That part is
/// packed without loss, so it can come from a less careful run.
pub(crate) fn to_webp_with_other_bytes(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut file = to_webp(image)?;
    let other = encode(image, QUALITY, 100, EFFORT - 1)?;
    let from = outline(&other).ok_or("a picture without an outline")?;
    let to = outline(&file).ok_or("a picture without an outline")?;
    if file[to.clone()] == other[from.clone()] {
        return Err("the outline was packed the same way".to_string());
    }
    file.splice(to, other[from].iter().copied());
    // The file begins with its own length, without the first eight bytes.
    let length = u32::try_from(file.len() - 8).map_err(|error| error.to_string())?;
    file[4..8].copy_from_slice(&length.to_le_bytes());
    Ok(file)
}

/// Where the part with the outline lies: name, length, content and the byte
/// that makes it even.
fn outline(file: &[u8]) -> Option<Range<usize>> {
    let mut at = 12;
    while let Some(head) = file.get(at..at + 8) {
        let length = u32::from_le_bytes(head[4..8].try_into().ok()?) as usize;
        let end = at + 8 + length + length % 2;
        if &head[..4] == b"ALPH" {
            return (end <= file.len()).then_some(at..end);
        }
        at = end;
    }
    None
}

/// For soft shapes without an outline.
pub(crate) fn to_small_webp(image: &RgbaImage) -> Result<Vec<u8>, String> {
    encode(image, 40.0, 30, EFFORT)
}

fn encode(
    image: &RgbaImage,
    quality: f32,
    alpha_quality: i32,
    effort: i32,
) -> Result<Vec<u8>, String> {
    let mut config = WebPConfig::new().map_err(|()| "no encoder settings")?;
    config.quality = quality;
    config.method = effort;
    config.use_sharp_yuv = 1;
    config.alpha_quality = alpha_quality;
    let (width, height) = image.dimensions();
    let opaque = image.pixels().all(|pixel| pixel[3] == 255);
    let encoded = if opaque {
        let colours = image
            .pixels()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect::<Vec<_>>();
        Encoder::from_rgb(&colours, width, height).encode_advanced(&config)
    } else {
        Encoder::from_rgba(image, width, height).encode_advanced(&config)
    };
    encoded
        .map(|bytes| bytes.to_vec())
        .map_err(|error| format!("WebP encoder: {error:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn other_bytes_change_not_one_pixel() {
        let globe = RgbaImage::from_fn(192, 192, |x, y| {
            let (dx, dy) = (x as f32 - 96.0, y as f32 - 96.0);
            let distance = (dx * dx + dy * dy).sqrt();
            // An edge of one pixel and soft air around it.
            let alpha = (81.0 - distance)
                .clamp(0.0, 1.0)
                .max((1.0 - (distance - 80.0) / 14.0).clamp(0.0, 1.0) * 0.6);
            Rgba([x as u8, y as u8, (x ^ y) as u8, (alpha * 255.0) as u8])
        });
        let usual = to_webp(&globe).unwrap();
        let other = to_webp_with_other_bytes(&globe).unwrap();
        assert_ne!(usual, other);
        let pixels = |file: &[u8]| image::load_from_memory(file).unwrap().to_rgba8();
        assert_eq!(pixels(&usual), pixels(&other));
    }
}
