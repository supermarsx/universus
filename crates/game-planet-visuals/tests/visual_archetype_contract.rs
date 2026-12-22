use game_planet_visuals::{
    PlanetRenderer, PlanetVisualProfile, ProfileSeedInput, RenderOptions, RenderSize,
};
use image::RgbaImage;
use std::collections::HashSet;

const SEED: u64 = 0x5EED_1208_AA01;
const OCEAN_ARCHETYPE: &str = "catalog.archetype.global-ocean";
const DESERT_ARCHETYPE: &str = "catalog.archetype.red-dune-desert";
const GAS_GIANT_ARCHETYPE: &str = "catalog.archetype.banded-gas-giant";
const HOT_JUPITER_ARCHETYPE: &str = "catalog.archetype.hot-jupiter";
const COLD_JUPITER_ARCHETYPE: &str = "catalog.archetype.cold-jupiter";
const SATURN_LIKE_ARCHETYPE: &str = "catalog.archetype.saturn-like";
const PUFFY_GIANT_ARCHETYPE: &str = "catalog.archetype.puffy-giant";
const TERRESTRIAL_ARCHETYPE: &str = "catalog.archetype.temperate-continents";
const SULFUR_IO_ARCHETYPE: &str = "catalog.archetype.sulfur-io-like";
const ACID_CLOUD_ARCHETYPE: &str = "catalog.archetype.acid-cloud";
const CARBON_ARCHETYPE: &str = "catalog.archetype.carbon";
const CRYOGENIC_ICE_ARCHETYPE: &str = "catalog.archetype.cryogenic-ice";
#[derive(Debug, Clone, Copy)]
struct DirectionalTextureStats {
    samples: u32,
    distinct_rgb: usize,
    horizontal_delta: f32,
    vertical_delta: f32,
    diagonal_down_delta: f32,
    diagonal_up_delta: f32,
}

#[derive(Debug, Clone, Copy)]
struct ImageVariationStats {
    visible_pixels: u32,
    distinct_rgba: usize,
    luma_range: f32,
    row_luma_range: f32,
    column_luma_range: f32,
    mean_adjacent_luma_delta: f32,
}

#[derive(Debug, Clone, Copy)]
struct HorizonContrastStats {
    horizon_row: u32,
    horizon_edge_delta: f32,
    /// Mean difference per colour channel, as equally bright bands can still
    /// be as different as blue sky and green hills.
    horizon_band_delta: f32,
    sky_foreground_delta: f32,
    /// Haze changes the colour of far ground, not only its brightness.
    ground_depth_delta: f32,
    foreground_luma_range: f32,
    foreground_local_delta: f32,
    foreground_medium_delta: f32,
    foreground_distinct_rgb: usize,
}

fn forced_profile(archetype_key: &str) -> PlanetVisualProfile {
    let profile = PlanetVisualProfile::from_seed_input(
        ProfileSeedInput::new(SEED)
            .with_archetype_key(archetype_key)
            .with_modifier_budget(0)
            .without_rare_modifiers(),
    );

    assert_eq!(
        profile.archetype_key, archetype_key,
        "forced profile should preserve the requested archetype key"
    );
    profile
}

fn forced_renderer(archetype_key: &str) -> PlanetRenderer {
    PlanetRenderer::new(forced_profile(archetype_key))
}

#[test]
fn ocean_archetype_is_visibly_oceanic_not_sand_land() {
    let ocean_profile = forced_profile(OCEAN_ARCHETYPE);
    let desert_profile = forced_profile(DESERT_ARCHETYPE);

    assert!(
        ocean_profile.ocean_fraction >= 0.70,
        "ocean archetype should generate high ocean coverage; got {}",
        ocean_profile.ocean_fraction
    );
    assert!(
        desert_profile.ocean_fraction <= 0.12,
        "desert control archetype should remain low water; got {}",
        desert_profile.ocean_fraction
    );

    let ocean_renderer = PlanetRenderer::new(ocean_profile);
    let desert_renderer = PlanetRenderer::new(desert_profile);
    let ocean_icon = ocean_renderer.render_icon(128);
    let desert_icon = desert_renderer.render_icon(128);
    let ocean_icon_water = aquatic_ratio(&ocean_icon);
    let desert_icon_water = aquatic_ratio(&desert_icon);

    assert!(
        ocean_icon_water > 0.20,
        "ocean icon should retain visible water color after lighting/atmosphere; got {ocean_icon_water:.3}"
    );
    assert!(
        ocean_icon_water > desert_icon_water + 0.12,
        "ocean icon should not collapse to the sand/land control; ocean={ocean_icon_water:.3}, desert={desert_icon_water:.3}"
    );
}

#[test]
fn ocean_archetype_texture_is_multifrequency_not_diagonal_stripes() {
    let renderer = forced_renderer(OCEAN_ARCHETYPE);
    let icon = renderer.render_icon(128);

    let icon = directional_texture_stats(&icon, |pixel| pixel[3] > 16 && is_aquatic_pixel(pixel));

    assert!(
        icon.samples > 700,
        "ocean icon should retain enough visible water samples after lighting and atmosphere; got {icon:?}"
    );
    assert!(
        icon.distinct_rgb >= 36,
        "ocean icon should retain varied water colors after lighting and atmosphere; got {icon:?}"
    );
    assert!(
        icon.horizontal_delta > 0.45 && icon.vertical_delta > 0.45,
        "ocean icon water texture should survive planet shading in both screen axes; got {icon:?}"
    );
    let icon_axis_floor = icon.horizontal_delta.min(icon.vertical_delta).max(0.001);
    assert!(
        icon.diagonal_down_delta > icon_axis_floor * 0.40
            && icon.diagonal_up_delta > icon_axis_floor * 0.40,
        "ocean icon water texture should not read as a single diagonal stripe overlay; got {icon:?}"
    );
}

/// Mean colour step over three pixels in each of eight directions, inside the
/// lit part of the disc.
fn steps_by_direction(icon: &RgbaImage) -> [f32; 8] {
    const DIRECTIONS: [(i32, i32); 8] = [
        (4, 0),
        (4, 2),
        (3, 3),
        (2, 4),
        (0, 4),
        (-2, 4),
        (-3, 3),
        (-4, 2),
    ];
    let middle = icon.width() as i32 / 2;
    let reach = middle * 55 / 100;
    DIRECTIONS.map(|(dx, dy)| {
        let (mut total, mut count) = (0.0, 0.0);
        for y in -reach..=reach {
            for x in -reach..=reach {
                if x * x + y * y > reach * reach {
                    continue;
                }
                let at = |x: i32, y: i32| icon.get_pixel((middle + x) as u32, (middle + y) as u32);
                let (a, b) = (at(x, y), at(x + dx, y + dy));
                total += (0..3).map(|c| f32::from(a[c].abs_diff(b[c]))).sum::<f32>();
                count += 1.0;
            }
        }
        total / count / ((dx * dx + dy * dy) as f32).sqrt()
    })
}

#[test]
fn giants_are_banded_along_one_direction() {
    let mut banded = 0;
    for seed in 0..12 {
        let profile = PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(SEED + seed).with_archetype_key(GAS_GIANT_ARCHETYPE),
        );
        let profile = PlanetVisualProfile {
            ringed: false,
            ..profile
        };
        let steps = steps_by_direction(&PlanetRenderer::new(profile).render_icon(192));
        let across = steps.iter().fold(0.0_f32, |a, b| a.max(*b));
        let along = steps.iter().fold(f32::MAX, |a, b| a.min(*b));
        banded += u32::from(across > along * 1.25);
    }
    assert!(banded >= 10, "only {banded} of 12 giants show clear bands");
}

#[test]
fn kinds_of_worlds_differ_in_colour() {
    let look = |key: &str| {
        let icon = forced_renderer(key).render_icon(96);
        let mut colour = [0.0_f32; 3];
        let (mut warm, mut dark, mut cold, mut count) = (0.0, 0.0, 0.0, 0.0_f32);
        for pixel in icon.pixels().filter(|pixel| pixel[3] > 200) {
            for channel in 0..3 {
                colour[channel] += f32::from(pixel[channel]);
            }
            warm += f32::from(u8::from(is_warm_yellow_material(pixel.0)));
            dark += f32::from(u8::from(luma(pixel.0) < 55.0));
            cold += f32::from(u8::from(is_cold_ice_material(pixel.0)));
            count += 1.0;
        }
        (
            colour.map(|sum| sum / count),
            warm / count,
            dark / count,
            cold / count,
        )
    };
    let keys = [
        SULFUR_IO_ARCHETYPE,
        ACID_CLOUD_ARCHETYPE,
        CARBON_ARCHETYPE,
        CRYOGENIC_ICE_ARCHETYPE,
        HOT_JUPITER_ARCHETYPE,
        COLD_JUPITER_ARCHETYPE,
        SATURN_LIKE_ARCHETYPE,
        PUFFY_GIANT_ARCHETYPE,
    ];
    let looks = keys.map(look);
    for (i, a) in looks.iter().enumerate() {
        for (j, b) in looks.iter().enumerate().skip(i + 1) {
            let apart: f32 = (0..3).map(|c| (a.0[c] - b.0[c]).abs()).sum();
            assert!(
                apart > 8.0,
                "{} and {} look alike: {a:?} and {b:?}",
                keys[i],
                keys[j]
            );
        }
    }
    let [sulfur, _, carbon, ice, ..] = looks;
    assert!(
        sulfur.1 > carbon.1 + 0.08 && sulfur.1 > ice.1 + 0.08,
        "sulfur worlds are yellow: {sulfur:?}, {carbon:?}, {ice:?}"
    );
    assert!(
        carbon.2 > sulfur.2 + 0.10 && carbon.2 > ice.2 + 0.10,
        "carbon worlds are dark: {carbon:?}, {sulfur:?}, {ice:?}"
    );
    assert!(
        ice.3 > carbon.3 + 0.12 && ice.3 > sulfur.3 + 0.12,
        "ice worlds are pale and cold: {ice:?}, {carbon:?}, {sulfur:?}"
    );
}

#[test]
fn atmospheric_and_backdrop_renders_are_dimension_correct_nonblank_and_varied() {
    let renderer = forced_renderer(TERRESTRIAL_ARCHETYPE);
    let terrain_size = RenderSize {
        width: 192,
        height: 128,
    };
    let portrait_size = RenderSize {
        width: 112,
        height: 176,
    };
    let orbital_size = RenderSize {
        width: 224,
        height: 126,
    };

    let cases = vec![
        (
            "terrain overview atmosphere",
            renderer.render_terrain_overview_with_options(terrain_size, RenderOptions::preview()),
            terrain_size,
            96,
        ),
        (
            "portrait terrain banner atmosphere",
            renderer.render_banner(portrait_size),
            portrait_size,
            96,
        ),
        (
            "orbital backdrop",
            renderer.render_orbital_banner_with_options(orbital_size, RenderOptions::preview()),
            orbital_size,
            120,
        ),
    ];

    for (label, image, size, min_distinct) in cases {
        assert_eq!(
            image.dimensions(),
            (size.width, size.height),
            "{label} should preserve requested dimensions"
        );
        let stats = image_variation_stats(&image);
        assert!(
            stats.visible_pixels > size.width * size.height * 95 / 100,
            "{label} should render an opaque atmospheric/backdrop frame; got {stats:?}"
        );
        assert!(
            stats.distinct_rgba >= min_distinct,
            "{label} should contain varied atmospheric/backdrop pixels; got {stats:?}"
        );
        assert!(
            stats.luma_range > 28.0,
            "{label} should not be blank or tonally flat; got {stats:?}"
        );
        assert!(
            stats.row_luma_range > 12.0 && stats.column_luma_range > 4.0,
            "{label} should vary across both image dimensions; got {stats:?}"
        );
        assert!(
            stats.mean_adjacent_luma_delta > 0.45,
            "{label} should contain local texture/feature variation, not only a smooth fill; got {stats:?}"
        );
    }
}

#[test]
fn terrain_banner_horizon_and_foreground_have_measurable_occlusion_contrast() {
    let renderer = forced_renderer(TERRESTRIAL_ARCHETYPE);
    let size = RenderSize {
        width: 224,
        height: 128,
    };
    let banner = renderer.render_terrain_overview_with_options(size, RenderOptions::preview());
    let stats = horizon_contrast_stats(&banner);

    assert!(
        stats.horizon_row >= size.height * 38 / 100 && stats.horizon_row <= size.height * 70 / 100,
        "terrain horizon should remain in the expected public banner band; got {stats:?}"
    );
    assert!(
        stats.horizon_edge_delta > 4.5,
        "terrain banner should have measurable tonal separation at the sky/terrain horizon; got {stats:?}"
    );
    assert!(
        stats.horizon_band_delta > 8.0,
        "terrain banner should separate the sky band from the terrain band without relying on a golden image; got {stats:?}"
    );
    assert!(
        stats.ground_depth_delta > 5.0,
        "terrain banner should expose horizon/foreground atmospheric and occlusion contrast; got {stats:?}"
    );
    assert!(
        stats.sky_foreground_delta > 16.0,
        "terrain banner foreground depth should separate from the sky field; got {stats:?}"
    );
    assert!(
        stats.foreground_luma_range > 34.0,
        "terrain foreground should retain local tonal contrast across ridges and basins; got {stats:?}"
    );
    assert!(
        stats.foreground_local_delta > 2.0,
        "terrain foreground should contain measurable terrain shadow/relief contrast; got {stats:?}"
    );
    assert!(
        stats.foreground_medium_delta > stats.foreground_local_delta * 1.12,
        "terrain foreground should retain coherent detail beyond one-pixel noise, not smear into a smooth gradient; got {stats:?}"
    );
    assert!(
        stats.foreground_distinct_rgb > 128,
        "terrain foreground should contain varied public pixels rather than a smeared fill; got {stats:?}"
    );
}

#[test]
fn vertical_banner_keeps_requested_dimensions_and_is_not_a_stretched_landscape_clone() {
    let renderer = forced_renderer(TERRESTRIAL_ARCHETYPE);
    let portrait_size = RenderSize {
        width: 96,
        height: 160,
    };
    let landscape_size = RenderSize {
        width: 160,
        height: 96,
    };

    let portrait = renderer.render_banner(portrait_size);
    let landscape = renderer.render_banner(landscape_size);

    assert_eq!(
        portrait.dimensions(),
        (portrait_size.width, portrait_size.height),
        "vertical banner should preserve requested portrait dimensions"
    );
    assert_eq!(
        landscape.dimensions(),
        (landscape_size.width, landscape_size.height),
        "landscape control should preserve requested landscape dimensions"
    );

    let stretched_landscape = resize_nearest(&landscape, portrait_size);
    let clone_delta = mean_abs_rgb_delta(&portrait, &stretched_landscape);
    assert!(
        clone_delta > 8.0,
        "vertical banner should be aspect-aware, not a stretched landscape render; mean RGB delta from stretched landscape clone was {clone_delta:.2}"
    );
}

fn is_warm_yellow_material([r, g, b, a]: [u8; 4]) -> bool {
    a > 16
        && r >= 72
        && g >= 56
        && r.saturating_sub(b) >= 22
        && g.saturating_sub(b) >= 12
        && (r as i16 - g as i16).abs() <= 90
}

fn is_cold_ice_material(pixel: [u8; 4]) -> bool {
    if pixel[3] <= 16 {
        return false;
    }
    let [r, g, b, _] = pixel;
    let pixel_luma = luma(pixel);
    (pixel_luma > 92.0 && b.saturating_add(10) >= r && g.saturating_add(8) >= r)
        || (pixel_luma > 150.0 && b >= r.saturating_sub(8) && g >= r.saturating_sub(8))
}

fn mean_rgb_signature_delta(left: [f32; 3], right: [f32; 3]) -> f32 {
    ((left[0] - right[0]).abs() + (left[1] - right[1]).abs() + (left[2] - right[2]).abs()) / 3.0
}

fn aquatic_ratio(image: &RgbaImage) -> f32 {
    let mut visible = 0_u32;
    let mut aquatic = 0_u32;

    for pixel in image.pixels() {
        if pixel[3] <= 16 {
            continue;
        }
        visible += 1;
        if is_aquatic_pixel(pixel.0) {
            aquatic += 1;
        }
    }

    if visible == 0 {
        0.0
    } else {
        aquatic as f32 / visible as f32
    }
}

fn is_aquatic_pixel([r, g, b, _]: [u8; 4]) -> bool {
    let max_channel = r.max(g).max(b);
    let min_channel = r.min(g).min(b);
    b >= 48
        && b.saturating_sub(r) >= 24
        && g.saturating_sub(r) >= 8
        && b.saturating_add(18) >= g
        && max_channel.saturating_sub(min_channel) >= 24
}

fn directional_texture_stats<F>(image: &RgbaImage, include: F) -> DirectionalTextureStats
where
    F: Fn([u8; 4]) -> bool + Copy,
{
    let samples = image
        .pixels()
        .filter(|pixel| include(pixel.0))
        .count()
        .min(u32::MAX as usize) as u32;
    let distinct_rgb = image
        .pixels()
        .filter(|pixel| include(pixel.0))
        .map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect::<HashSet<_>>()
        .len();

    DirectionalTextureStats {
        samples,
        distinct_rgb,
        horizontal_delta: mean_rgb_delta_for_offset(image, 1, 0, include),
        vertical_delta: mean_rgb_delta_for_offset(image, 0, 1, include),
        diagonal_down_delta: mean_rgb_delta_for_offset(image, 1, 1, include),
        diagonal_up_delta: mean_rgb_delta_for_offset(image, 1, -1, include),
    }
}

fn mean_rgb_delta_for_offset<F>(image: &RgbaImage, dx: i32, dy: i32, include: F) -> f32
where
    F: Fn([u8; 4]) -> bool + Copy,
{
    let mut total = 0.0;
    let mut pairs = 0_u32;
    let width = image.width() as i32;
    let height = image.height() as i32;

    for y in 0..height {
        for x in 0..width {
            let nx = x + dx;
            let ny = y + dy;
            if nx < 0 || ny < 0 || nx >= width || ny >= height {
                continue;
            }

            let pixel = image.get_pixel(x as u32, y as u32).0;
            let neighbor = image.get_pixel(nx as u32, ny as u32).0;
            if include(pixel) && include(neighbor) {
                total += rgb_delta(pixel, neighbor);
                pairs += 1;
            }
        }
    }

    total / pairs.max(1) as f32
}

fn image_variation_stats(image: &RgbaImage) -> ImageVariationStats {
    let mut visible_pixels = 0_u32;
    let mut min_luma = f32::MAX;
    let mut max_luma = f32::MIN;
    let mut distinct_rgba = HashSet::new();
    let mut row_luma = vec![0.0; image.height() as usize];
    let mut row_counts = vec![0_u32; image.height() as usize];
    let mut column_luma = vec![0.0; image.width() as usize];
    let mut column_counts = vec![0_u32; image.width() as usize];
    let mut adjacent_total = 0.0;
    let mut adjacent_edges = 0_u32;

    for y in 0..image.height() {
        for x in 0..image.width() {
            let pixel = image.get_pixel(x, y).0;
            if pixel[3] <= 16 {
                continue;
            }

            let pixel_luma = luma(pixel);
            visible_pixels += 1;
            min_luma = min_luma.min(pixel_luma);
            max_luma = max_luma.max(pixel_luma);
            distinct_rgba.insert(pixel);
            row_luma[y as usize] += pixel_luma;
            row_counts[y as usize] += 1;
            column_luma[x as usize] += pixel_luma;
            column_counts[x as usize] += 1;

            if x + 1 < image.width() {
                let neighbor = image.get_pixel(x + 1, y).0;
                if neighbor[3] > 16 {
                    adjacent_total += (pixel_luma - luma(neighbor)).abs();
                    adjacent_edges += 1;
                }
            }
            if y + 1 < image.height() {
                let neighbor = image.get_pixel(x, y + 1).0;
                if neighbor[3] > 16 {
                    adjacent_total += (pixel_luma - luma(neighbor)).abs();
                    adjacent_edges += 1;
                }
            }
        }
    }

    let row_luma_range = mean_range(&row_luma, &row_counts);
    let column_luma_range = mean_range(&column_luma, &column_counts);

    ImageVariationStats {
        visible_pixels,
        distinct_rgba: distinct_rgba.len(),
        luma_range: if visible_pixels == 0 {
            0.0
        } else {
            max_luma - min_luma
        },
        row_luma_range,
        column_luma_range,
        mean_adjacent_luma_delta: adjacent_total / adjacent_edges.max(1) as f32,
    }
}

fn horizon_contrast_stats(image: &RgbaImage) -> HorizonContrastStats {
    let rows = row_luma_means(image);
    let start = image.height() as usize * 38 / 100;
    let end = (image.height() as usize * 70 / 100).max(start + 1);
    let mut horizon_row = start.max(1);
    let mut horizon_edge_delta = 0.0;

    for row in start.max(1)..end.min(rows.len()) {
        let delta = (rows[row] - rows[row - 1]).abs();
        if delta > horizon_edge_delta {
            horizon_edge_delta = delta;
            horizon_row = row;
        }
    }

    let sky_rgb = mean_rgb_rows(
        image,
        horizon_row.saturating_sub(16),
        horizon_row.saturating_sub(4),
    );
    let ground_rgb = mean_rgb_rows(image, horizon_row + 2, horizon_row + 12);
    let foreground_start = image.height() as usize * 70 / 100;
    let foreground_end = image.height() as usize * 96 / 100;
    let foreground_rgb = mean_rgb_rows(image, foreground_start, foreground_end);
    let foreground_luma_range = luma_range_in_rows(image, foreground_start, foreground_end);
    let foreground_local_delta =
        mean_luma_delta_for_offset_in_rows(image, foreground_start, foreground_end, 1, 0).max(
            mean_luma_delta_for_offset_in_rows(image, foreground_start, foreground_end, 0, 1),
        );
    let foreground_medium_delta =
        (mean_luma_delta_for_offset_in_rows(image, foreground_start, foreground_end, 5, 0)
            + mean_luma_delta_for_offset_in_rows(image, foreground_start, foreground_end, 0, 5))
            * 0.5;
    let foreground_distinct_rgb = distinct_rgb_in_rows(image, foreground_start, foreground_end);

    HorizonContrastStats {
        horizon_row: horizon_row.min(u32::MAX as usize) as u32,
        horizon_edge_delta,
        horizon_band_delta: mean_rgb_signature_delta(sky_rgb, ground_rgb),
        ground_depth_delta: mean_rgb_signature_delta(ground_rgb, foreground_rgb),
        sky_foreground_delta: mean_rgb_signature_delta(sky_rgb, foreground_rgb),
        foreground_luma_range,
        foreground_local_delta,
        foreground_medium_delta,
        foreground_distinct_rgb,
    }
}

fn row_luma_means(image: &RgbaImage) -> Vec<f32> {
    (0..image.height())
        .map(|y| mean_luma_rows(image, y as usize, y as usize + 1))
        .collect()
}

fn mean_rgb_rows(image: &RgbaImage, start: usize, end: usize) -> [f32; 3] {
    let mut sum = [0.0; 3];
    let mut count = 0.0_f32;
    for y in start..end.min(image.height() as usize) {
        for x in 0..image.width() {
            let pixel = image.get_pixel(x, y as u32);
            for channel in 0..3 {
                sum[channel] += f32::from(pixel[channel]);
            }
            count += 1.0;
        }
    }
    sum.map(|value| value / count.max(1.0))
}

fn mean_luma_rows(image: &RgbaImage, start: usize, end: usize) -> f32 {
    let start = start.min(image.height() as usize);
    if start >= image.height() as usize {
        return 0.0;
    }
    let end = end.min(image.height() as usize).max(start + 1);
    let mut total = 0.0;
    let mut pixels = 0_u32;

    for y in start..end {
        for x in 0..image.width() {
            let pixel = image.get_pixel(x, y as u32).0;
            if pixel[3] > 16 {
                total += luma(pixel);
                pixels += 1;
            }
        }
    }

    total / pixels.max(1) as f32
}

fn mean_luma_delta_for_offset_in_rows(
    image: &RgbaImage,
    start: usize,
    end: usize,
    dx: i32,
    dy: i32,
) -> f32 {
    let start = start.min(image.height() as usize);
    let end = end.min(image.height() as usize);
    let mut total = 0.0;
    let mut edges = 0_u32;
    let width = image.width() as i32;

    for y in start..end {
        for x in 0..image.width() {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < start as i32 || nx >= width || ny >= end as i32 {
                continue;
            }

            let pixel = image.get_pixel(x, y as u32).0;
            if pixel[3] <= 16 {
                continue;
            }
            let pixel_luma = luma(pixel);
            let neighbor = image.get_pixel(nx as u32, ny as u32).0;
            if neighbor[3] > 16 {
                total += (pixel_luma - luma(neighbor)).abs();
                edges += 1;
            }
        }
    }

    total / edges.max(1) as f32
}

fn luma_range_in_rows(image: &RgbaImage, start: usize, end: usize) -> f32 {
    let start = start.min(image.height() as usize);
    let end = end.min(image.height() as usize);
    let mut min_luma = f32::MAX;
    let mut max_luma = f32::MIN;
    let mut populated = false;

    for y in start..end {
        for x in 0..image.width() {
            let pixel = image.get_pixel(x, y as u32).0;
            if pixel[3] <= 16 {
                continue;
            }
            let pixel_luma = luma(pixel);
            min_luma = min_luma.min(pixel_luma);
            max_luma = max_luma.max(pixel_luma);
            populated = true;
        }
    }

    if populated {
        max_luma - min_luma
    } else {
        0.0
    }
}

fn distinct_rgb_in_rows(image: &RgbaImage, start: usize, end: usize) -> usize {
    let start = start.min(image.height() as usize);
    let end = end.min(image.height() as usize);
    let mut distinct = HashSet::new();

    for y in start..end {
        for x in 0..image.width() {
            let pixel = image.get_pixel(x, y as u32).0;
            if pixel[3] > 16 {
                distinct.insert([pixel[0], pixel[1], pixel[2]]);
            }
        }
    }

    distinct.len()
}

fn mean_range(totals: &[f32], counts: &[u32]) -> f32 {
    let mut min = f32::MAX;
    let mut max = f32::MIN;
    let mut populated = false;

    for (total, count) in totals.iter().zip(counts) {
        if *count == 0 {
            continue;
        }
        populated = true;
        let mean = *total / *count as f32;
        min = min.min(mean);
        max = max.max(mean);
    }

    if populated {
        max - min
    } else {
        0.0
    }
}

fn resize_nearest(source: &RgbaImage, size: RenderSize) -> RgbaImage {
    let mut resized = RgbaImage::new(size.width, size.height);
    for y in 0..size.height {
        for x in 0..size.width {
            let source_x = x * source.width() / size.width.max(1);
            let source_y = y * source.height() / size.height.max(1);
            resized.put_pixel(x, y, *source.get_pixel(source_x, source_y));
        }
    }
    resized
}

fn mean_abs_rgb_delta(a: &RgbaImage, b: &RgbaImage) -> f32 {
    assert_eq!(a.dimensions(), b.dimensions());
    let total: u64 = a
        .pixels()
        .zip(b.pixels())
        .map(|(left, right)| {
            (0..3)
                .map(|channel| left[channel].abs_diff(right[channel]) as u64)
                .sum::<u64>()
        })
        .sum();

    total as f32 / (a.width() * a.height() * 3).max(1) as f32
}

fn rgb_delta(a: [u8; 4], b: [u8; 4]) -> f32 {
    (a[0].abs_diff(b[0]) as f32 + a[1].abs_diff(b[1]) as f32 + a[2].abs_diff(b[2]) as f32) / 3.0
}

fn luma([r, g, b, _]: [u8; 4]) -> f32 {
    r as f32 * 0.2126 + g as f32 * 0.7152 + b as f32 * 0.0722
}
