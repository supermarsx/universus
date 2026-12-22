//! Planet physics samples and summaries.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicsVector2 {
    pub x: f32,
    pub y: f32,
}

impl PhysicsVector2 {
    pub const ZERO: Self = Self::new(0.0, 0.0);

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub(crate) fn normalize_or_zero(self) -> Self {
        let len = self.length();
        if len <= f32::EPSILON {
            Self::ZERO
        } else {
            Self::new(self.x / len, self.y / len)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanetPhysicsSample {
    pub ocean_current_mps: PhysicsVector2,
    pub cloud_flow_mps: PhysicsVector2,
    pub current_speed_mps: f32,
    pub current_shear: f32,
    pub water_density_kg_m3: f32,
    pub atmosphere_density_kg_m3: f32,
    pub surface_pressure_bar: f32,
    pub humidity: f32,
    pub cloud_lift: f32,
    pub coriolis: f32,
    pub magnetic_field_microtesla: f32,
    pub aurora_power: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanetPhysicsSummary {
    pub snapshot_time_days: f32,
    pub rotation_period_hours: f32,
    pub angular_velocity_rad_s: f32,
    pub surface_gravity_m_s2: f32,
    pub water_density_kg_m3: f32,
    pub atmosphere_density_kg_m3: f32,
    pub surface_pressure_bar: f32,
    pub current_velocity_scale_mps: f32,
    pub cloud_velocity_scale_mps: f32,
    pub magnetic_field_microtesla: f32,
    pub magnetosphere_strength: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanetPhysicsModel {
    pub seed: u64,
    pub snapshot_time_days: f32,
    pub radius_m: f32,
    pub radius_earth: f32,
    pub density_earth: f32,
    pub surface_gravity_m_s2: f32,
    pub rotation_period_hours: f32,
    pub angular_velocity_rad_s: f32,
    pub ocean_fraction: f32,
    pub water_density_kg_m3: f32,
    pub atmosphere_density_kg_m3: f32,
    pub surface_pressure_bar: f32,
    pub current_velocity_scale_mps: f32,
    pub cloud_velocity_scale_mps: f32,
    pub thermal_contrast: f32,
    pub coriolis_strength: f32,
    pub tidal_mix: f32,
    pub magnetic_field_microtesla: f32,
    pub magnetosphere_strength: f32,
}

impl PlanetPhysicsModel {
    pub fn from_profile(profile: &PlanetVisualProfile) -> Self {
        let radius_earth = if profile.radius_earth > 0.0 {
            profile.radius_earth
        } else {
            profile.radius_km.max(1) as f32 / 6_371.0
        };
        let density_earth = if profile.density_earth > 0.0 {
            profile.density_earth
        } else {
            clamp(
                0.62 + profile.gravity_g * 0.38 / radius_earth.max(0.20),
                0.35,
                2.2,
            )
        };
        let gravity_g = if profile.gravity_g > 0.0 {
            profile.gravity_g
        } else {
            clamp(density_earth * radius_earth, 0.03, 4.5)
        };
        let spin_jitter = hash2(311, 907, profile.seed);
        let ocean_world = is_ocean_world_profile(profile);
        let gas_giant = is_banded_gas_giant_profile(profile);
        let hot_world = smoothstep(22.0, 180.0, profile.temperature_c as f32);
        let icy_world =
            smoothstep(5.0, -80.0, profile.temperature_c as f32) + profile.ice_fraction * 0.35;
        let rotation_period_hours = if gas_giant {
            clamp(
                8.0 + spin_jitter * 11.0 + radius_earth.sqrt() * 0.9,
                7.0,
                22.0,
            )
        } else {
            clamp(
                12.0 + spin_jitter * 34.0 + radius_earth.max(0.5) * 2.2 - gravity_g * 2.0,
                7.5,
                96.0,
            )
        };
        let angular_velocity_rad_s = PI * 2.0 / (rotation_period_hours * 3_600.0);
        let salinity = clamp01(
            0.48 + profile.ocean_fraction * 0.22
                + profile.volcanic_activity * 0.13
                + hot_world * 0.12
                - profile.ice_fraction * 0.10,
        );
        let water_density_kg_m3 = clamp(
            990.0 + salinity * 48.0 + icy_world * 18.0 - hot_world * 22.0 + gravity_g * 8.0,
            930.0,
            1_180.0,
        );
        let atmosphere_density_kg_m3 = clamp(
            1.225
                * profile.atmosphere_density.max(0.02)
                * (0.62 + gravity_g * 0.34)
                * (1.0 - hot_world * 0.20 + icy_world * 0.10),
            0.004,
            8.5,
        );
        let surface_pressure_bar = clamp(
            profile.atmosphere_density * (0.58 + gravity_g * 0.42) + hot_world * 0.20,
            0.002,
            16.0,
        );
        let current_velocity_scale_mps = clamp(
            0.18 + profile.ocean_fraction * 1.25
                + profile.atmosphere_density * 0.42
                + (24.0 / rotation_period_hours).sqrt() * 0.62
                + profile.volcanic_activity * 0.18
                - profile.ice_fraction * 0.38,
            0.03,
            if ocean_world { 4.4 } else { 2.8 },
        );
        let cloud_velocity_scale_mps = clamp(
            6.0 + profile.atmosphere_density * 28.0
                + hot_world * 16.0
                + (24.0 / rotation_period_hours) * 10.0
                + profile.cloud_density * 12.0,
            0.5,
            96.0,
        );
        let thermal_contrast = clamp01(
            (profile.temperature_c as f32).abs() / 160.0
                + profile.atmosphere_density * 0.18
                + profile.ice_fraction * 0.22
                + hot_world * 0.20,
        );
        let coriolis_strength = clamp(
            (24.0 / rotation_period_hours)
                * (0.72 + gravity_g.sqrt() * 0.28)
                * (0.70 + profile.atmosphere_density * 0.18),
            0.06,
            4.8,
        );
        let tidal_mix = clamp01(
            0.16 + profile.ocean_fraction * 0.32
                + profile.ringed as u8 as f32 * 0.18
                + profile.volcanic_activity * 0.14
                + hash2(719, 191, profile.seed) * 0.18,
        );
        let iron_core = if profile_key_contains_any(profile, &["iron", "metal", "mercury"]) {
            0.28
        } else {
            0.0
        };
        let dynamo = clamp01(
            density_earth * 0.34
                + gravity_g * 0.22
                + (24.0 / rotation_period_hours) * 0.26
                + profile.volcanic_activity * 0.10
                + iron_core
                - hot_world * 0.12,
        );
        let magnetic_field_microtesla = clamp(
            4.0 + dynamo * 72.0 + hash2(431, 617, profile.seed) * 8.0,
            1.0,
            120.0,
        );
        let magnetosphere_strength = clamp01(magnetic_field_microtesla / 70.0 + dynamo * 0.18);

        Self {
            seed: profile.seed,
            snapshot_time_days: sanitize_snapshot_time_days(profile.snapshot_time_days),
            radius_m: profile.radius_km.max(1) as f32 * 1_000.0,
            radius_earth,
            density_earth,
            surface_gravity_m_s2: gravity_g * 9.80665,
            rotation_period_hours,
            angular_velocity_rad_s,
            ocean_fraction: profile.ocean_fraction.clamp(0.0, 1.0),
            water_density_kg_m3,
            atmosphere_density_kg_m3,
            surface_pressure_bar,
            current_velocity_scale_mps,
            cloud_velocity_scale_mps,
            thermal_contrast,
            coriolis_strength,
            tidal_mix,
            magnetic_field_microtesla,
            magnetosphere_strength,
        }
    }

    pub fn sample(&self, u: f32, v: f32) -> PlanetPhysicsSample {
        let u = u.rem_euclid(1.0);
        let v = clamp01(v);
        let lat_signed = (v - 0.5) * 2.0;
        let lat = lat_signed.abs();
        let lat_rad = lat_signed * PI * 0.5;
        let coriolis = lat_rad.sin() * self.coriolis_strength;
        let time_days = self.snapshot_time_days;
        let cloud_phase = time_days * (0.0025 + self.cloud_velocity_scale_mps * 0.000_018)
            + self.angular_velocity_rad_s * time_days * 16_500.0;
        let ocean_phase = time_days * (0.0012 + self.current_velocity_scale_mps * 0.000_22);
        let seasonal_phase = (time_days / 365.2422) * PI * 2.0;
        let magnetic_phase = time_days * 0.000_014;
        let atmosphere_u =
            u + cloud_phase + lat_rad.cos() * time_days * 0.000_19 + self.thermal_contrast * 0.013;
        let atmosphere_v = clamp01(v + seasonal_phase.sin() * 0.018 * (1.0 - lat * 0.55));
        let ocean_u = u + ocean_phase + coriolis.signum() * lat * time_days * 0.000_11;
        let ocean_v =
            clamp01(v + (seasonal_phase + lat_rad).sin() * 0.006 + self.tidal_mix * 0.003);
        let pressure = self.pressure_field(atmosphere_u, atmosphere_v);
        let pressure_e = self.pressure_field(atmosphere_u + 0.004, atmosphere_v);
        let pressure_w = self.pressure_field(atmosphere_u - 0.004, atmosphere_v);
        let pressure_n = self.pressure_field(atmosphere_u, atmosphere_v - 0.004);
        let pressure_s = self.pressure_field(atmosphere_u, atmosphere_v + 0.004);
        let dpdu = pressure_e - pressure_w;
        let dpdv = pressure_s - pressure_n;
        let thermal = self.thermal_field(atmosphere_u + seasonal_phase.cos() * 0.018, atmosphere_v);
        let salinity = self.salinity_field(ocean_u, ocean_v);
        let stream = self.stream_field(ocean_u, ocean_v);
        let stream_e = self.stream_field(ocean_u + 0.006, ocean_v);
        let stream_n = self.stream_field(ocean_u, ocean_v - 0.006);
        let shear = clamp01((stream - stream_e).abs() * 2.6 + (stream - stream_n).abs() * 2.2);
        let gyre = PhysicsVector2::new(-dpdv * coriolis.signum(), dpdu * coriolis.signum());
        let trade = PhysicsVector2::new(
            (lat_rad * 2.0).cos() * 0.34 + (stream - 0.5) * 0.30,
            -lat_signed * 0.16 + (thermal - 0.5) * 0.24,
        );
        let eddy = PhysicsVector2::new(
            (stream - 0.5) * 0.74 + (pressure - 0.5) * 0.18,
            (thermal - 0.5) * 0.44 - dpdu * 0.9,
        );
        let current_dir = PhysicsVector2::new(
            gyre.x * 1.8 + trade.x + eddy.x,
            gyre.y * 1.8 + trade.y + eddy.y,
        )
        .normalize_or_zero();
        let current_speed_mps = clamp(
            self.current_velocity_scale_mps
                * (0.28 + shear * 0.52 + stream * 0.18 + self.tidal_mix * 0.20)
                * (1.0 - smoothstep(0.78, 1.0, lat) * 0.34),
            0.0,
            self.current_velocity_scale_mps * 1.45,
        );
        let ocean_current_mps = PhysicsVector2::new(
            current_dir.x * current_speed_mps,
            current_dir.y * current_speed_mps,
        );
        let jet = (lat_rad * 4.0 + pressure * 1.8).sin() * 0.5 + 0.5;
        let cloud_dir = PhysicsVector2::new(
            trade.x * 0.7 + dpdv * 1.2 + (jet - 0.5) * 0.9,
            trade.y * 0.5 - dpdu * 1.2 + (thermal - 0.5) * 0.5,
        )
        .normalize_or_zero();
        let cloud_speed =
            self.cloud_velocity_scale_mps * (0.24 + jet * 0.36 + pressure * 0.16 + shear * 0.16);
        let cloud_flow_mps =
            PhysicsVector2::new(cloud_dir.x * cloud_speed, cloud_dir.y * cloud_speed);
        let water_density_kg_m3 = clamp(
            self.water_density_kg_m3
                + (salinity - 0.5) * 38.0
                + (0.5 - thermal) * 22.0
                + self.surface_gravity_m_s2 * 0.35
                + pressure * 8.0,
            920.0,
            1_220.0,
        );
        let humidity = clamp01(
            self.ocean_fraction * 0.38
                + pressure * 0.20
                + thermal * 0.18
                + self.atmosphere_density_kg_m3 / 8.5 * 0.22
                - lat * 0.12,
        );
        let convergence = clamp01(
            shear * 0.46 + (pressure - 0.5).abs() * 0.22 + dpdu.abs() * 1.8 + dpdv.abs() * 1.8,
        );
        let cloud_lift = clamp01(
            humidity * (0.22 + convergence * 0.52 + thermal * 0.20 + self.tidal_mix * 0.08),
        );
        let atmosphere_density_kg_m3 = clamp(
            self.atmosphere_density_kg_m3 * (0.78 + pressure * 0.36 - lat * 0.08),
            0.001,
            10.0,
        );
        let surface_pressure_bar = clamp(
            self.surface_pressure_bar * (0.80 + pressure * 0.34 + atmosphere_density_kg_m3 * 0.018),
            0.001,
            20.0,
        );
        let anomaly = self.magnetic_anomaly_field(
            u + magnetic_phase + seasonal_phase.cos() * 0.004,
            v + seasonal_phase.sin() * 0.002,
        );
        let magnetic_field_microtesla = clamp(
            self.magnetic_field_microtesla * (0.58 + lat * 0.80 + anomaly * 0.28),
            0.5,
            160.0,
        );
        let aurora_power = clamp01(
            smoothstep(0.54, 0.97, lat)
                * smoothstep(10.0, 85.0, magnetic_field_microtesla)
                * self.magnetosphere_strength
                * (0.52
                    + self.solar_wind_field(
                        atmosphere_u + time_days * 0.009,
                        atmosphere_v + seasonal_phase.cos() * 0.006,
                    ) * 0.48)
                * clamp01(atmosphere_density_kg_m3 / 2.2),
        );

        PlanetPhysicsSample {
            ocean_current_mps,
            cloud_flow_mps,
            current_speed_mps,
            current_shear: shear,
            water_density_kg_m3,
            atmosphere_density_kg_m3,
            surface_pressure_bar,
            humidity,
            cloud_lift,
            coriolis,
            magnetic_field_microtesla,
            aurora_power,
        }
    }

    pub fn summary(self) -> PlanetPhysicsSummary {
        PlanetPhysicsSummary {
            snapshot_time_days: self.snapshot_time_days,
            rotation_period_hours: self.rotation_period_hours,
            angular_velocity_rad_s: self.angular_velocity_rad_s,
            surface_gravity_m_s2: self.surface_gravity_m_s2,
            water_density_kg_m3: self.water_density_kg_m3,
            atmosphere_density_kg_m3: self.atmosphere_density_kg_m3,
            surface_pressure_bar: self.surface_pressure_bar,
            current_velocity_scale_mps: self.current_velocity_scale_mps,
            cloud_velocity_scale_mps: self.cloud_velocity_scale_mps,
            magnetic_field_microtesla: self.magnetic_field_microtesla,
            magnetosphere_strength: self.magnetosphere_strength,
        }
    }

    pub fn at_time_days(mut self, days: f32) -> Self {
        self.snapshot_time_days = sanitize_snapshot_time_days(days);
        self
    }

    pub fn sample_at_time_days(&self, u: f32, v: f32, days: f32) -> PlanetPhysicsSample {
        self.at_time_days(days).sample(u, v)
    }

    pub(crate) fn pressure_field(self, u: f32, v: f32) -> f32 {
        fbm_tiled(
            u * 0.72 + self.thermal_contrast * 0.08,
            v * 0.58 - self.tidal_mix * 0.06,
            601,
            5,
            self.seed + 41_101,
            0.58,
        )
    }

    pub(crate) fn thermal_field(self, u: f32, v: f32) -> f32 {
        let lat = ((v - 0.5) * 2.0).abs();
        let insolation = 1.0 - smoothstep(0.18, 1.0, lat) * 0.72;
        let cells = fbm_tiled(
            u * 1.05 + insolation * 0.08,
            v * 0.84 - self.thermal_contrast * 0.05,
            607,
            4,
            self.seed + 41_207,
            0.54,
        );
        clamp01(insolation * 0.62 + cells * 0.30 + self.thermal_contrast * 0.08)
    }

    pub(crate) fn salinity_field(self, u: f32, v: f32) -> f32 {
        fbm_tiled(
            u * 1.6 + self.tidal_mix * 0.11,
            v * 1.2 - self.ocean_fraction * 0.07,
            613,
            4,
            self.seed + 41_313,
            0.52,
        )
    }

    pub(crate) fn stream_field(self, u: f32, v: f32) -> f32 {
        fbm_tiled(
            u * 2.3 + self.coriolis_strength * 0.04,
            v * 1.7 - self.thermal_contrast * 0.05,
            619,
            4,
            self.seed + 41_419,
            0.50,
        )
    }

    pub(crate) fn magnetic_anomaly_field(self, u: f32, v: f32) -> f32 {
        fbm_tiled(
            u * 1.9 + self.density_earth * 0.04,
            v * 1.3 - self.radius_earth * 0.03,
            631,
            4,
            self.seed + 41_521,
            0.52,
        )
    }

    pub(crate) fn solar_wind_field(self, u: f32, v: f32) -> f32 {
        fbm_tiled(
            u * 0.90 + self.angular_velocity_rad_s * 180_000.0,
            v * 0.64 + self.magnetosphere_strength * 0.08,
            641,
            3,
            self.seed + 41_617,
            0.55,
        )
    }
}

fn is_ocean_world_profile(profile: &PlanetVisualProfile) -> bool {
    profile.ocean_fraction >= 0.88
        || key_is_any(
            profile.archetype_key.as_str(),
            &[
                "catalog.archetype.global-ocean",
                "catalog.archetype.ocean",
                "catalog.archetype.water-steam-hycean",
            ],
        )
        || profile.class_key == "ocean-world"
        || profile.render_model == "render.ocean-cloud-glint-atmosphere"
}

fn is_banded_gas_giant_profile(profile: &PlanetVisualProfile) -> bool {
    key_is_any(
        profile.archetype_key.as_str(),
        &[
            "catalog.archetype.banded-gas-giant",
            "catalog.archetype.gas-giant",
            "catalog.archetype.storm-gas-giant",
            "catalog.archetype.sulfur-gas-world",
            "catalog.archetype.hot-jupiter",
            "catalog.archetype.cold-jupiter",
            "catalog.archetype.saturn-like",
            "catalog.archetype.helium-giant",
            "catalog.archetype.puffy-giant",
            "catalog.archetype.ice-giant",
            "catalog.archetype.blue-ice-giant",
            "catalog.archetype.methane-ice-giant",
            "catalog.archetype.uranus-like-ice-giant",
            "catalog.archetype.neptune-like-storm-giant",
            "catalog.archetype.mini-neptune",
            "catalog.archetype.sub-neptune",
            "catalog.archetype.sub-neptune-haze",
            "catalog.archetype.gas-dwarf",
            "catalog.archetype.hot-neptune",
            "catalog.archetype.rogue-gas-giant",
            "catalog.archetype.diamond-rain-gas-giant",
        ],
    ) || key_is_any(
        profile.class_key.as_str(),
        &[
            "gas-giant",
            "hot-jupiter",
            "cold-jupiter",
            "saturn-like",
            "helium-giant",
            "puffy-giant",
            "ice-giant",
            "mini-neptune",
            "sub-neptune",
            "gas-dwarf",
        ],
    ) || profile.render_model == "render.gas-bands-storms-rings"
        || profile.render_model == "render.ice-giant-cloud-gradient"
        || profile_key_contains_any(
            profile,
            &[
                "gas-giant",
                "storm-gas",
                "sulfur-gas",
                "ice-giant",
                "mini-neptune",
                "sub-neptune",
                "gas-dwarf",
                "hot-neptune",
                "rogue-gas",
                "diamond-rain-gas",
            ],
        )
}

fn profile_key_contains_any(profile: &PlanetVisualProfile, fragments: &[&str]) -> bool {
    fragments
        .iter()
        .any(|fragment| profile_key_contains(profile, fragment))
}

fn key_is_any(value: &str, keys: &[&str]) -> bool {
    keys.contains(&value)
}

fn profile_key_contains(profile: &PlanetVisualProfile, fragment: &str) -> bool {
    profile.archetype_key.contains(fragment)
        || profile.class_key.contains(fragment)
        || profile.planet_class.contains(fragment)
        || profile.palette.contains(fragment)
        || profile.render_model.contains(fragment)
        || profile
            .modifier_keys
            .iter()
            .any(|modifier| modifier.contains(fragment))
}
