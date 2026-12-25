#![forbid(unsafe_code)]

use image::RgbaImage;
use serde::{ser::SerializeStruct, Deserialize, Serialize, Serializer};
use std::{f32::consts::PI, thread};

pub mod backend;
pub mod catalog;
pub mod evolution;
pub mod geology;
pub mod gpu;
pub mod modifiers;
pub mod profile;

mod globe;
mod kind;
mod math;
mod noise;
mod options;
mod outputs;
mod physics;
mod pictures;
mod scenery;
mod tiles;
mod vista;

pub use kind::WorldKind;
use math::*;
use noise::*;
pub use options::*;
pub use outputs::*;
pub use physics::*;
pub use pictures::{
    known_archetype, known_body, moon_archetype, PictureKind, PictureSpec, MOON_ARCHETYPES,
};
pub use scenery::{DayCycle, Scenery};
use tiles::*;

pub use globe::{
    globe_supersample, render_globe, GlobeFamily, GlobePhase, GlobeScene, GLOBE_RENDERER_VERSION,
    MAX_DEVELOPMENT,
};

pub use vista::{
    orbital_disc, render_cloud_strip, render_orbital_view, render_surface_layer,
    render_surface_view, surface_sun_is_right, OrbitScene, OrbitalDisc, SurfaceScene,
};

pub use backend::{
    BackendCapabilities, ConfiguredRenderBackend, CpuBackend, RenderBackend,
    RenderBackendConfiguration, RenderBackendConfigurationReport, RenderBackendPreference,
    RenderOutputKind, RenderQuality, RenderRequest,
};
pub use gpu::{
    CudaBackend, GpuBackend, GpuBackendEnvironment, GpuBackendFamily, GpuBackendKind,
    GpuBackendReadiness, GpuBackendReport, GpuBackendStatus, GpuRenderError, RocmBackend,
    WgpuBackend,
};
pub use profile::{
    generate_planet_profile, known_planet_archetype_keys, GeneratedPlanetProfile, ProfileSeedInput,
};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanetVisualProfile {
    pub seed: u64,
    #[serde(default)]
    pub snapshot_time_days: f32,
    pub algorithm: String,
    #[serde(default)]
    pub catalog_version: String,
    #[serde(default)]
    pub archetype_key: String,
    #[serde(default)]
    pub class_key: String,
    #[serde(default)]
    pub size_class: String,
    #[serde(default)]
    pub size_key: String,
    #[serde(default)]
    pub scale_band: String,
    #[serde(default)]
    pub scale_key: String,
    #[serde(default)]
    pub radius_scale: f32,
    pub planet_class: String,
    pub radius_km: i32,
    #[serde(default)]
    pub radius_earth: f32,
    #[serde(default)]
    pub density_earth: f32,
    #[serde(default)]
    pub gravity_g: f32,
    pub temperature_c: i32,
    pub ocean_fraction: f32,
    pub ice_fraction: f32,
    pub cloud_density: f32,
    pub atmosphere_density: f32,
    pub volcanic_activity: f32,
    pub ringed: bool,
    #[serde(default)]
    pub modifier_keys: Vec<String>,
    pub palette: String,
    pub render_model: String,
}

impl PlanetVisualProfile {
    pub fn from_seed(seed: u64) -> Self {
        GeneratedPlanetProfile::from_seed(seed).into()
    }

    pub fn from_seed_input(input: impl Into<ProfileSeedInput>) -> Self {
        generate_planet_profile(input).into()
    }

    pub fn size_class(&self) -> &str {
        if self.size_class.is_empty() {
            planet_size_class_for_radius_km(self.radius_km)
        } else {
            self.size_class.as_str()
        }
    }

    pub fn scale_key(&self) -> &str {
        if self.scale_key.is_empty() {
            planet_scale_key_for_radius_km(self.radius_km)
        } else {
            self.scale_key.as_str()
        }
    }

    pub fn scale_band(&self) -> &str {
        if self.scale_band.is_empty() {
            self.scale_key()
        } else {
            self.scale_band.as_str()
        }
    }

    pub fn radius_scale(&self) -> f32 {
        if self.radius_scale > 0.0 {
            self.radius_scale
        } else {
            1.0
        }
    }

    pub fn with_snapshot_time_days(mut self, days: f32) -> Self {
        self.snapshot_time_days = sanitize_snapshot_time_days(days);
        self
    }

    pub fn set_snapshot_time_days(&mut self, days: f32) {
        self.snapshot_time_days = sanitize_snapshot_time_days(days);
    }
}

fn sanitize_snapshot_time_days(days: f32) -> f32 {
    if days.is_finite() {
        days.clamp(-10_000_000.0, 10_000_000.0)
    } else {
        0.0
    }
}

impl From<GeneratedPlanetProfile> for PlanetVisualProfile {
    fn from(generated: GeneratedPlanetProfile) -> Self {
        let planet_class = generated.legacy_planet_class_label();
        let size_key = generated.size_key.clone();
        let scale_key = generated.scale_key.clone();
        let modifier_keys = generated
            .modifiers
            .iter()
            .map(|modifier| modifier.key.clone())
            .collect();
        Self {
            seed: generated.seed,
            snapshot_time_days: 0.0,
            algorithm: generated.algorithm,
            catalog_version: generated.catalog_version,
            archetype_key: generated.archetype_key,
            class_key: generated.class_key,
            size_class: size_key.clone(),
            size_key,
            scale_band: scale_key.clone(),
            scale_key,
            radius_scale: generated.radius_scale,
            planet_class,
            radius_km: generated.radius_km,
            radius_earth: generated.radius_earth,
            density_earth: generated.density_earth,
            gravity_g: generated.gravity_g,
            temperature_c: generated.temperature_c,
            ocean_fraction: generated.hydrosphere.ocean_fraction,
            ice_fraction: generated.hydrosphere.ice_fraction,
            cloud_density: generated.atmosphere.cloud_density,
            atmosphere_density: generated.atmosphere.density,
            volcanic_activity: generated.surface.volcanic_activity,
            ringed: generated.rings.present,
            modifier_keys,
            palette: generated.palette_key,
            render_model: generated.render_model_key,
        }
    }
}

impl Serialize for PlanetVisualProfile {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("PlanetVisualProfile", 26)?;
        state.serialize_field("seed", &self.seed)?;
        state.serialize_field("snapshotTimeDays", &self.snapshot_time_days)?;
        state.serialize_field("algorithm", &self.algorithm)?;
        state.serialize_field("catalogVersion", &self.catalog_version)?;
        state.serialize_field("archetypeKey", &self.archetype_key)?;
        state.serialize_field("classKey", &self.class_key)?;
        state.serialize_field("planetClass", &self.planet_class)?;
        state.serialize_field("radiusKm", &self.radius_km)?;
        state.serialize_field("radiusEarth", &self.radius_earth)?;
        state.serialize_field("densityEarth", &self.density_earth)?;
        state.serialize_field("gravityG", &self.gravity_g)?;
        state.serialize_field("sizeClass", self.size_class())?;
        state.serialize_field("sizeKey", &self.size_key)?;
        state.serialize_field("scaleBand", self.scale_band())?;
        state.serialize_field("scaleKey", self.scale_key())?;
        state.serialize_field("radiusScale", &self.radius_scale())?;
        state.serialize_field("temperatureC", &self.temperature_c)?;
        state.serialize_field("oceanFraction", &self.ocean_fraction)?;
        state.serialize_field("iceFraction", &self.ice_fraction)?;
        state.serialize_field("cloudDensity", &self.cloud_density)?;
        state.serialize_field("atmosphereDensity", &self.atmosphere_density)?;
        state.serialize_field("volcanicActivity", &self.volcanic_activity)?;
        state.serialize_field("ringed", &self.ringed)?;
        state.serialize_field("modifierKeys", &self.modifier_keys)?;
        state.serialize_field("palette", &self.palette)?;
        state.serialize_field("renderModel", &self.render_model)?;
        state.end()
    }
}

pub const fn planet_size_class_for_radius_km(radius_km: i32) -> &'static str {
    if radius_km < 4_500 {
        "small"
    } else if radius_km < 13_000 {
        "medium"
    } else {
        "large"
    }
}

pub const fn planet_scale_key_for_radius_km(radius_km: i32) -> &'static str {
    if radius_km < 500 {
        "tiny"
    } else if radius_km < 1_500 {
        "dwarf"
    } else if radius_km < 4_500 {
        "small"
    } else if radius_km < 7_500 {
        "medium"
    } else if radius_km < 10_000 {
        "large"
    } else if radius_km < 13_000 {
        "super-earth"
    } else if radius_km < 24_000 {
        "sub-neptune"
    } else if radius_km < 35_000 {
        "gas-dwarf"
    } else if radius_km < 100_000 {
        "giant"
    } else {
        "super-jovian"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_deterministic() {
        let a = PlanetVisualProfile::from_seed(42);
        let b = PlanetVisualProfile::from_seed(42);
        let c = PlanetVisualProfile::from_seed(43);
        assert_eq!(a, b);
        assert_ne!(a.radius_km, c.radius_km);
    }

    #[test]
    fn icon_render_is_nonblank() {
        let profile = PlanetVisualProfile::from_seed(0x5EED_1208_0001);
        let renderer = PlanetRenderer::new(profile.clone());
        let icon = renderer.render_icon(96);
        let nontransparent = icon.pixels().filter(|p| p[3] > 0).count();
        let bright = icon
            .pixels()
            .filter(|p| p[0] as u16 + p[1] as u16 + p[2] as u16 > 80)
            .count();
        assert!(nontransparent > 2_000);
        assert!(bright > 1_000);
    }

    #[test]
    fn night_icon_and_overview_are_distinct_outputs() {
        let profile = PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(0x5EED_1208_00A1)
                .with_archetype_key("catalog.archetype.temperate-continents"),
        );
        let renderer = PlanetRenderer::new(profile.clone());

        let day_icon = renderer.render_icon_with_options(96, RenderOptions::preview());
        let night_icon = renderer.render_night_icon_with_options(96, RenderOptions::preview());
        let overview_size = RenderSize {
            width: 160,
            height: 90,
        };
        let day_overview =
            renderer.render_terrain_overview_with_options(overview_size, RenderOptions::preview());
        let night_overview = renderer
            .render_night_terrain_overview_with_options(overview_size, RenderOptions::preview());

        assert_eq!((night_icon.width(), night_icon.height()), (96, 96));
        assert_eq!(
            (night_overview.width(), night_overview.height()),
            (overview_size.width, overview_size.height)
        );
        assert!(night_icon.pixels().filter(|p| p[3] > 0).count() > 2_000);
        assert!(night_overview.pixels().all(|p| p[3] == 255));
        assert!(average_rgb_delta(&day_icon, &night_icon) > 10.0);
        assert!(average_rgb_delta(&day_overview, &night_overview) > 10.0);
    }

    #[test]
    fn native_render_presets_validate() {
        let presets = [
            RenderSizePreset::P480,
            RenderSizePreset::P720,
            RenderSizePreset::P1080,
            RenderSizePreset::Uhd4K,
            RenderSizePreset::Uhd8K,
            RenderSizePreset::Square512,
            RenderSizePreset::Square1024,
            RenderSizePreset::Square2048,
            RenderSizePreset::Square4096,
            RenderSizePreset::Portrait720P,
            RenderSizePreset::Portrait1080P,
            RenderSizePreset::Portrait4K,
        ];

        for preset in presets {
            assert!(
                preset.size().validate_native().is_ok(),
                "{preset:?} should be a supported native output size"
            );
        }
    }

    #[test]
    fn tile_plan_covers_requested_size() {
        let size = RenderSize {
            width: 300,
            height: 260,
        };
        let plan = TilePlan::with_tile_size(
            size,
            128,
            96,
            RenderExecutionMode::MultiThreaded { threads: 32 },
        );

        assert_eq!(plan.total_pixels(), size.pixel_count());
        assert_eq!(plan.worker_threads, plan.tiles.len());
        for tile in &plan.tiles {
            assert!(tile.x_end() <= size.width);
            assert!(tile.y_end() <= size.height);
            assert!(tile.width > 0);
            assert!(tile.height > 0);
        }
    }

    #[test]
    fn terrain_overview_progress_completes() {
        let profile = PlanetVisualProfile::from_seed(0x5EED_1208_0003);
        let renderer = PlanetRenderer::new(profile.clone());
        let size = RenderSize {
            width: 192,
            height: 160,
        };
        let mut events = Vec::new();

        let image = renderer.render_terrain_overview_with_progress(
            size,
            RenderOptions::preview(),
            RenderExecutionMode::MultiThreaded { threads: 2 },
            |event| events.push(event),
        );

        assert_eq!((image.width(), image.height()), (size.width, size.height));
        assert!(events.iter().any(|event| {
            event.progress.phase == RenderPhase::TerrainOverview && event.worker_threads == 2
        }));
        let last = events.last().expect("progress should emit completion");
        assert_eq!(last.progress.phase, RenderPhase::Complete);
        assert_eq!(last.progress.completed_pixels, size.pixel_count());
    }

    #[test]
    fn physics_model_samples_are_bounded_and_deterministic() {
        let profile = PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(0x5EED_1208_00D1)
                .with_archetype_key("catalog.archetype.global-ocean"),
        );
        let model = PlanetPhysicsModel::from_profile(&profile);
        let a = model.sample(0.23, 0.57);
        let b = model.sample(0.23, 0.57);
        let polar = model.sample(0.23, 0.08);

        assert_eq!(a, b);
        assert!(model.rotation_period_hours.is_finite());
        assert!(model.rotation_period_hours >= 7.0);
        assert!(a.current_speed_mps >= 0.0);
        assert!(a.current_speed_mps <= model.current_velocity_scale_mps * 1.45 + f32::EPSILON);
        assert!((920.0..=1_220.0).contains(&a.water_density_kg_m3));
        assert!((0.001..=20.0).contains(&a.surface_pressure_bar));
        assert!((0.0..=1.0).contains(&a.current_shear));
        assert!((0.0..=1.0).contains(&a.cloud_lift));
        assert!(a.ocean_current_mps.length().is_finite());
        assert!(a.cloud_flow_mps.length().is_finite());
        assert!(
            polar.magnetic_field_microtesla >= a.magnetic_field_microtesla * 0.65,
            "dipole field should stay physically plausible toward polar regions"
        );
    }

    fn average_rgb_delta(a: &RgbaImage, b: &RgbaImage) -> f32 {
        assert_eq!((a.width(), a.height()), (b.width(), b.height()));
        let total: u64 = a
            .pixels()
            .zip(b.pixels())
            .map(|(left, right)| {
                (left[0] as i32 - right[0] as i32).unsigned_abs() as u64
                    + (left[1] as i32 - right[1] as i32).unsigned_abs() as u64
                    + (left[2] as i32 - right[2] as i32).unsigned_abs() as u64
            })
            .sum();
        total as f32 / (a.width() * a.height()) as f32 / 3.0
    }

    #[test]
    fn native_policy_guards_8k_supersampling() {
        let ultra = RenderOptions::ultra();

        assert_eq!(ultra.native_supersample_for_size(RENDER_SIZE_1080P), 2);
        assert_eq!(ultra.native_supersample_for_size(RENDER_SIZE_4K), 2);
        assert_eq!(ultra.native_supersample_for_size(RENDER_SIZE_8K), 1);
        assert_eq!(
            ultra.native_supersample_for_size(RENDER_SIZE_SQUARE_4096),
            1
        );
    }

    #[test]
    fn native_policy_rejects_oversized_outputs() {
        assert_eq!(
            validate_render_size(RenderSize {
                width: 0,
                height: 1
            }),
            Err(RenderSizeValidationError::Empty {
                width: 0,
                height: 1
            })
        );
        assert_eq!(
            validate_render_size(RenderSize {
                width: 7_681,
                height: 4_320
            }),
            Err(RenderSizeValidationError::LongEdgeTooLarge {
                value: 7_681,
                maximum: MAX_NATIVE_RENDER_LONG_EDGE
            })
        );
    }
}
