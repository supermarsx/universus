use game_planet_visuals::{
    PlanetRenderer, PlanetVisualProfile, ProfileSeedInput, RenderOptions, RenderSize,
};
use image::RgbaImage;

const SEED: u64 = 0x5EED_1208_0CEA;
const OCEAN_ARCHETYPE: &str = "catalog.archetype.global-ocean";
fn global_ocean_renderer() -> PlanetRenderer {
    let mut profile = PlanetVisualProfile::from_seed_input(
        ProfileSeedInput::new(SEED)
            .with_archetype_key(OCEAN_ARCHETYPE)
            .with_modifier_budget(0)
            .without_rare_modifiers(),
    );
    profile.ocean_fraction = 1.0;
    PlanetRenderer::new(profile)
}

#[test]
fn global_ocean_square_and_portrait_banners_are_not_stretched_landscape_outputs() {
    let renderer = global_ocean_renderer();
    let landscape = renderer.render_banner_with_options(
        RenderSize {
            width: 180,
            height: 100,
        },
        RenderOptions::preview(),
    );
    let square = renderer.render_banner_with_options(
        RenderSize {
            width: 128,
            height: 128,
        },
        RenderOptions::preview(),
    );
    let portrait = renderer.render_banner_with_options(
        RenderSize {
            width: 100,
            height: 180,
        },
        RenderOptions::preview(),
    );

    let square_delta = mean_luma_delta_from_resampled_source(&square, &landscape);
    let portrait_delta = mean_luma_delta_from_resampled_source(&portrait, &landscape);

    assert!(
        square_delta > 6.0,
        "square global-ocean banner should be independently framed, not a stretched landscape render; mean delta={square_delta:.3}"
    );
    assert!(
        portrait_delta > 8.0,
        "portrait global-ocean banner should be independently framed, not a stretched landscape render; mean delta={portrait_delta:.3}"
    );
}

fn mean_luma_delta_from_resampled_source(target: &RgbaImage, source: &RgbaImage) -> f32 {
    let mut total = 0.0_f32;
    let mut samples = 0_usize;

    for y in 0..target.height() {
        for x in 0..target.width() {
            let sx =
                ((x as f32 + 0.5) * source.width() as f32 / target.width().max(1) as f32) - 0.5;
            let sy =
                ((y as f32 + 0.5) * source.height() as f32 / target.height().max(1) as f32) - 0.5;
            let target_luma = pixel_luma(target.get_pixel(x, y).0);
            let source_luma = bilinear_luma(source, sx, sy);
            total += (target_luma - source_luma).abs();
            samples += 1;
        }
    }

    total / samples.max(1) as f32
}

fn bilinear_luma(image: &RgbaImage, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, image.width().saturating_sub(1) as f32);
    let y = y.clamp(0.0, image.height().saturating_sub(1) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(image.width().saturating_sub(1));
    let y1 = (y0 + 1).min(image.height().saturating_sub(1));
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;

    let top = lerp(
        pixel_luma(image.get_pixel(x0, y0).0),
        pixel_luma(image.get_pixel(x1, y0).0),
        tx,
    );
    let bottom = lerp(
        pixel_luma(image.get_pixel(x0, y1).0),
        pixel_luma(image.get_pixel(x1, y1).0),
        tx,
    );

    lerp(top, bottom, ty)
}

fn pixel_luma(pixel: [u8; 4]) -> f32 {
    pixel[0] as f32 * 0.2126 + pixel[1] as f32 * 0.7152 + pixel[2] as f32 * 0.0722
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
