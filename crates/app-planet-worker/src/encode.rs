//! WebP files. Only pictures this program drew are encoded, and nothing is
//! ever decoded with this library.

use image::RgbaImage;
use webp::{Encoder, WebPConfig};

const QUALITY: f32 = 84.0;

/// Lossy colour; the outline of a globe stays exact.
pub fn to_webp(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut config = WebPConfig::new().map_err(|()| "no encoder settings")?;
    config.quality = QUALITY;
    config.method = 6;
    config.use_sharp_yuv = 1;
    config.alpha_quality = 100;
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
