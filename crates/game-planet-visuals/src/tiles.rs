//! Progress reports for callers that show how far a render has come.

use super::*;

pub(crate) fn noop_progress(_: RenderProgressEvent) {}

pub(crate) fn emit_plan_progress<F>(progress: &mut F, plan: &TilePlan)
where
    F: FnMut(RenderProgressEvent),
{
    emit_progress(progress, plan, RenderPhase::Planning, 0, 0, None);
    emit_progress(
        progress,
        plan,
        RenderPhase::Planning,
        plan.total_tiles(),
        plan.total_pixels(),
        None,
    );
}

pub(crate) fn emit_phase_start<F>(progress: &mut F, plan: &TilePlan, phase: RenderPhase)
where
    F: FnMut(RenderProgressEvent),
{
    emit_progress(progress, plan, phase, 0, 0, None);
}

pub(crate) fn emit_phase_complete<F>(progress: &mut F, plan: &TilePlan, phase: RenderPhase)
where
    F: FnMut(RenderProgressEvent),
{
    emit_progress(
        progress,
        plan,
        phase,
        plan.total_tiles(),
        plan.total_pixels(),
        None,
    );
}

pub(crate) fn emit_progress<F>(
    progress: &mut F,
    plan: &TilePlan,
    phase: RenderPhase,
    completed_tiles: usize,
    completed_pixels: u64,
    tile: Option<RenderTile>,
) where
    F: FnMut(RenderProgressEvent),
{
    progress(RenderProgressEvent {
        progress: RenderProgress {
            phase,
            completed_tiles: completed_tiles.min(u32::MAX as usize) as u32,
            total_tiles: plan.total_tiles().min(u32::MAX as usize) as u32,
            completed_pixels,
            total_pixels: plan.total_pixels(),
        },
        tile,
        execution_mode: plan.execution_mode,
        worker_threads: plan.worker_threads,
    });
}
