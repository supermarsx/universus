//! The public renderer: one method for each image it can produce.

use super::*;

#[derive(Debug, Clone)]
pub struct PlanetRenderer {
    pub profile: PlanetVisualProfile,
}

impl PlanetRenderer {
    pub fn new(profile: PlanetVisualProfile) -> Self {
        Self { profile }
    }

    pub fn render_icon(&self, size: u32) -> RgbaImage {
        self.render_icon_with_options(size, RenderOptions::standard())
    }

    pub fn render_icon_with_options(&self, size: u32, options: RenderOptions) -> RgbaImage {
        self.render_icon_with_progress(size, options, RenderExecutionMode::Automatic, noop_progress)
    }

    pub fn render_icon_with_progress<F>(
        &self,
        size: u32,
        options: RenderOptions,
        execution_mode: RenderExecutionMode,
        mut progress: F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        self.render_icon_lighting_with_progress(size, options, execution_mode, false, &mut progress)
    }

    pub fn render_night_icon_with_options(&self, size: u32, options: RenderOptions) -> RgbaImage {
        self.render_night_icon_with_progress(
            size,
            options,
            RenderExecutionMode::Automatic,
            noop_progress,
        )
    }

    pub fn render_night_icon_with_progress<F>(
        &self,
        size: u32,
        options: RenderOptions,
        execution_mode: RenderExecutionMode,
        mut progress: F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        self.render_icon_lighting_with_progress(size, options, execution_mode, true, &mut progress)
    }

    pub(crate) fn render_icon_lighting_with_progress<F>(
        &self,
        size: u32,
        options: RenderOptions,
        execution_mode: RenderExecutionMode,
        night: bool,
        progress: &mut F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        let phase = if night {
            GlobePhase::Night
        } else {
            GlobePhase::Day
        };
        let scale = globe_supersample(size, options);
        let samples = RenderSize {
            width: size * scale,
            height: size * scale,
        };
        let plan = TilePlan::for_size(samples, execution_mode);
        emit_plan_progress(progress, &plan);
        emit_phase_start(progress, &plan, RenderPhase::Planet);
        let image = render_globe(&self.profile, size, options, phase, execution_mode);
        emit_phase_complete(progress, &plan, RenderPhase::Planet);
        emit_phase_complete(progress, &plan, RenderPhase::Downscale);
        emit_phase_complete(progress, &plan, RenderPhase::Complete);
        image
    }

    pub fn render_banner(&self, size: RenderSize) -> RgbaImage {
        self.render_banner_with_options(size, RenderOptions::standard())
    }

    pub fn render_banner_with_options(
        &self,
        size: RenderSize,
        options: RenderOptions,
    ) -> RgbaImage {
        self.render_banner_with_progress(
            size,
            options,
            RenderExecutionMode::Automatic,
            noop_progress,
        )
    }

    pub fn render_banner_with_progress<F>(
        &self,
        size: RenderSize,
        options: RenderOptions,
        execution_mode: RenderExecutionMode,
        progress: F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        self.render_terrain_overview_with_progress(size, options, execution_mode, progress)
    }

    pub fn render_night_banner_with_progress<F>(
        &self,
        size: RenderSize,
        options: RenderOptions,
        execution_mode: RenderExecutionMode,
        progress: F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        self.render_night_terrain_overview_with_progress(size, options, execution_mode, progress)
    }

    pub fn render_orbital_banner_with_options(
        &self,
        size: RenderSize,
        options: RenderOptions,
    ) -> RgbaImage {
        self.render_orbital_banner_with_progress(
            size,
            options,
            RenderExecutionMode::Automatic,
            noop_progress,
        )
    }

    pub fn render_orbital_banner_with_progress<F>(
        &self,
        size: RenderSize,
        _options: RenderOptions,
        execution_mode: RenderExecutionMode,
        mut progress: F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        let plan = TilePlan::for_size(size, execution_mode);
        emit_plan_progress(&mut progress, &plan);
        emit_phase_start(&mut progress, &plan, RenderPhase::Planet);
        let image = render_orbital_view(&self.profile, size, 0, execution_mode);
        emit_phase_complete(&mut progress, &plan, RenderPhase::Planet);
        emit_phase_complete(&mut progress, &plan, RenderPhase::Complete);
        image
    }

    pub fn render_terrain_overview_with_options(
        &self,
        size: RenderSize,
        options: RenderOptions,
    ) -> RgbaImage {
        self.render_terrain_overview_with_progress(
            size,
            options,
            RenderExecutionMode::Automatic,
            noop_progress,
        )
    }

    /// One intermediate layer of the surface view, as grey levels.
    pub fn render_terrain_diagnostic_aov(
        &self,
        size: RenderSize,
        aov: TerrainDiagnosticAov,
        night_view: bool,
    ) -> RgbaImage {
        let scene = SurfaceScene {
            night: night_view,
            development: 0,
        };
        render_surface_layer(
            &self.profile,
            size,
            scene,
            aov,
            RenderExecutionMode::Automatic,
        )
    }

    pub fn render_terrain_overview_with_progress<F>(
        &self,
        size: RenderSize,
        options: RenderOptions,
        execution_mode: RenderExecutionMode,
        mut progress: F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        self.render_terrain_overview_lighting_with_progress(
            size,
            options,
            execution_mode,
            false,
            &mut progress,
        )
    }

    pub fn render_night_terrain_overview_with_options(
        &self,
        size: RenderSize,
        options: RenderOptions,
    ) -> RgbaImage {
        self.render_night_terrain_overview_with_progress(
            size,
            options,
            RenderExecutionMode::Automatic,
            noop_progress,
        )
    }

    pub fn render_night_terrain_overview_with_progress<F>(
        &self,
        size: RenderSize,
        options: RenderOptions,
        execution_mode: RenderExecutionMode,
        mut progress: F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        self.render_terrain_overview_lighting_with_progress(
            size,
            options,
            execution_mode,
            true,
            &mut progress,
        )
    }

    pub(crate) fn render_terrain_overview_lighting_with_progress<F>(
        &self,
        size: RenderSize,
        _options: RenderOptions,
        execution_mode: RenderExecutionMode,
        night: bool,
        progress: &mut F,
    ) -> RgbaImage
    where
        F: FnMut(RenderProgressEvent),
    {
        let plan = TilePlan::for_size(size, execution_mode);
        emit_plan_progress(progress, &plan);
        emit_phase_start(progress, &plan, RenderPhase::TerrainOverview);
        let scene = SurfaceScene {
            night,
            development: 0,
        };
        let image = render_surface_view(&self.profile, size, scene, execution_mode);
        emit_phase_complete(progress, &plan, RenderPhase::TerrainOverview);
        emit_phase_complete(progress, &plan, RenderPhase::Complete);
        image
    }

    pub fn physics_model(&self) -> PlanetPhysicsModel {
        PlanetPhysicsModel::from_profile(&self.profile)
    }

    pub fn sample_physics(&self, u: f32, v: f32) -> PlanetPhysicsSample {
        self.physics_model().sample(u, v)
    }

    pub fn evolution_model(&self) -> evolution::PlanetEvolutionModel {
        evolution::PlanetEvolutionModel::from_profile(self.profile.clone())
    }

    pub fn climate_snapshot(&self) -> evolution::PlanetClimateSnapshot {
        self.evolution_model()
            .snapshot_at(evolution::EvolutionTime::from_days(
                self.profile.snapshot_time_days as f64,
            ))
    }

    pub fn sample_climate(&self, u: f32, v: f32) -> evolution::PlanetClimateSample {
        self.climate_snapshot().sample(u, v)
    }

    pub fn geology_model(&self) -> geology::GeologyModel {
        geology::GeologyModel::from_profile(&self.profile)
    }

    pub fn sample_geology(&self, u: f32, v: f32) -> geology::GeologySample {
        self.geology_model().sample(u, v)
    }
}
