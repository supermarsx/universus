//! Render sizes, tile planning, progress events and quality options.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderExecutionMode {
    Serial,
    Automatic,
    MultiThreaded { threads: usize },
}

impl RenderExecutionMode {
    pub fn resolved_worker_threads(self) -> usize {
        match self {
            Self::Serial => 1,
            Self::Automatic => available_render_threads(),
            Self::MultiThreaded { threads } => threads.max(1),
        }
    }
}

pub fn available_render_threads() -> usize {
    thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderPhase {
    Planning,
    Planet,
    TerrainOverview,
    Downscale,
    Complete,
}

/// Layers of the surface view that show how a pixel came about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainDiagnosticAov {
    /// Distance of the ground, logarithmic; white is open sky.
    Distance,
    /// Share of the light that comes off water as a reflection.
    WaterMirror,
    /// Share of the pixel that is sky.
    OpenSky,
    /// Share of the pixel hidden by clouds.
    CloudCover,
}

impl TerrainDiagnosticAov {
    pub const ALL: [Self; 4] = [
        Self::Distance,
        Self::WaterMirror,
        Self::OpenSky,
        Self::CloudCover,
    ];

    pub const fn filename_suffix(self) -> &'static str {
        match self {
            Self::Distance => "distance",
            Self::WaterMirror => "water-mirror",
            Self::OpenSky => "open-sky",
            Self::CloudCover => "cloud-cover",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderTile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl RenderTile {
    pub const fn pixel_count(self) -> u64 {
        self.width as u64 * self.height as u64
    }

    pub const fn x_end(self) -> u32 {
        self.x + self.width
    }

    pub const fn y_end(self) -> u32 {
        self.y + self.height
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TilePlan {
    pub size: RenderSize,
    pub tile_width: u32,
    pub tile_height: u32,
    pub tiles: Vec<RenderTile>,
    pub execution_mode: RenderExecutionMode,
    pub worker_threads: usize,
}

impl TilePlan {
    pub fn for_size(size: RenderSize, execution_mode: RenderExecutionMode) -> Self {
        Self::with_tile_size(size, 128, 128, execution_mode)
    }

    pub fn with_tile_size(
        size: RenderSize,
        tile_width: u32,
        tile_height: u32,
        execution_mode: RenderExecutionMode,
    ) -> Self {
        let tile_width = tile_width.max(1);
        let tile_height = tile_height.max(1);
        let mut tiles = Vec::new();

        let mut y = 0;
        while y < size.height {
            let height = tile_height.min(size.height - y);
            let mut x = 0;
            while x < size.width {
                let width = tile_width.min(size.width - x);
                tiles.push(RenderTile {
                    x,
                    y,
                    width,
                    height,
                });
                x += tile_width;
            }
            y += tile_height;
        }

        let worker_threads =
            if matches!(execution_mode, RenderExecutionMode::Serial) || tiles.len() < 2 {
                1
            } else {
                execution_mode
                    .resolved_worker_threads()
                    .min(tiles.len())
                    .max(1)
            };

        Self {
            size,
            tile_width,
            tile_height,
            tiles,
            execution_mode,
            worker_threads,
        }
    }

    pub fn total_tiles(&self) -> usize {
        self.tiles.len()
    }

    pub fn total_pixels(&self) -> u64 {
        self.tiles.iter().map(|tile| tile.pixel_count()).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderProgress {
    pub phase: RenderPhase,
    pub completed_tiles: u32,
    pub total_tiles: u32,
    pub completed_pixels: u64,
    pub total_pixels: u64,
}

impl RenderProgress {
    pub fn fraction(self) -> f32 {
        if self.total_pixels == 0 {
            1.0
        } else {
            self.completed_pixels as f32 / self.total_pixels as f32
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderProgressEvent {
    pub progress: RenderProgress,
    pub tile: Option<RenderTile>,
    pub execution_mode: RenderExecutionMode,
    pub worker_threads: usize,
}

/// Maximum native long edge for renderer output. This matches UHD 8K width.
pub const MAX_NATIVE_RENDER_LONG_EDGE: u32 = 7_680;
/// Maximum native short edge for renderer output. This matches UHD 8K height.
pub const MAX_NATIVE_RENDER_SHORT_EDGE: u32 = 4_320;
/// Maximum native pixel budget for a single renderer output.
pub const MAX_NATIVE_RENDER_PIXELS: u64 =
    MAX_NATIVE_RENDER_LONG_EDGE as u64 * MAX_NATIVE_RENDER_SHORT_EDGE as u64;
/// Alias for landscape UHD 8K native width.
pub const MAX_NATIVE_RENDER_WIDTH: u32 = MAX_NATIVE_RENDER_LONG_EDGE;
/// Alias for landscape UHD 8K native height.
pub const MAX_NATIVE_RENDER_HEIGHT: u32 = MAX_NATIVE_RENDER_SHORT_EDGE;
/// Maximum supported native landscape render size.
pub const MAX_NATIVE_RENDER_SIZE: RenderSize = RenderSize {
    width: MAX_NATIVE_RENDER_WIDTH,
    height: MAX_NATIVE_RENDER_HEIGHT,
};

/// Native 16:9 render preset for 480p output.
pub const RENDER_SIZE_480P: RenderSize = RenderSize {
    width: 854,
    height: 480,
};
/// Native 16:9 render preset for 720p output.
pub const RENDER_SIZE_720P: RenderSize = RenderSize {
    width: 1_280,
    height: 720,
};
/// Native 16:9 render preset for 1080p output.
pub const RENDER_SIZE_1080P: RenderSize = RenderSize {
    width: 1_920,
    height: 1_080,
};
/// Native 16:9 render preset for 4K UHD output.
pub const RENDER_SIZE_4K: RenderSize = RenderSize {
    width: 3_840,
    height: 2_160,
};
/// Native 16:9 render preset for 8K UHD output.
pub const RENDER_SIZE_8K: RenderSize = MAX_NATIVE_RENDER_SIZE;

/// Native square render preset for 512px output.
pub const RENDER_SIZE_SQUARE_512: RenderSize = RenderSize {
    width: 512,
    height: 512,
};
/// Native square render preset for 1024px output.
pub const RENDER_SIZE_SQUARE_1024: RenderSize = RenderSize {
    width: 1_024,
    height: 1_024,
};
/// Native square render preset for 2048px output.
pub const RENDER_SIZE_SQUARE_2048: RenderSize = RenderSize {
    width: 2_048,
    height: 2_048,
};
/// Native square render preset for 4096px output.
pub const RENDER_SIZE_SQUARE_4096: RenderSize = RenderSize {
    width: 4_096,
    height: 4_096,
};

/// Native 9:16 portrait render preset for 720p output.
pub const RENDER_SIZE_PORTRAIT_720P: RenderSize = RenderSize {
    width: 720,
    height: 1_280,
};
/// Native 9:16 portrait render preset for 1080p output.
pub const RENDER_SIZE_PORTRAIT_1080P: RenderSize = RenderSize {
    width: 1_080,
    height: 1_920,
};
/// Native 9:16 portrait render preset for 4K UHD output.
pub const RENDER_SIZE_PORTRAIT_4K: RenderSize = RenderSize {
    width: 2_160,
    height: 3_840,
};

/// Named native render size presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderSizePreset {
    P480,
    P720,
    P1080,
    Uhd4K,
    Uhd8K,
    Square512,
    Square1024,
    Square2048,
    Square4096,
    Portrait720P,
    Portrait1080P,
    Portrait4K,
}

impl RenderSizePreset {
    pub const fn size(self) -> RenderSize {
        match self {
            Self::P480 => RENDER_SIZE_480P,
            Self::P720 => RENDER_SIZE_720P,
            Self::P1080 => RENDER_SIZE_1080P,
            Self::Uhd4K => RENDER_SIZE_4K,
            Self::Uhd8K => RENDER_SIZE_8K,
            Self::Square512 => RENDER_SIZE_SQUARE_512,
            Self::Square1024 => RENDER_SIZE_SQUARE_1024,
            Self::Square2048 => RENDER_SIZE_SQUARE_2048,
            Self::Square4096 => RENDER_SIZE_SQUARE_4096,
            Self::Portrait720P => RENDER_SIZE_PORTRAIT_720P,
            Self::Portrait1080P => RENDER_SIZE_PORTRAIT_1080P,
            Self::Portrait4K => RENDER_SIZE_PORTRAIT_4K,
        }
    }
}

/// Validation failures for native render output dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderSizeValidationError {
    Empty { width: u32, height: u32 },
    LongEdgeTooLarge { value: u32, maximum: u32 },
    ShortEdgeTooLarge { value: u32, maximum: u32 },
    PixelCountTooLarge { value: u64, maximum: u64 },
}

impl RenderSize {
    pub const fn pixel_count(self) -> u64 {
        self.width as u64 * self.height as u64
    }

    pub fn validate_native(self) -> Result<(), RenderSizeValidationError> {
        validate_render_size(self)
    }

    pub(crate) fn scaled_by(self, scale: u32) -> Option<Self> {
        Some(Self {
            width: self.width.checked_mul(scale)?,
            height: self.height.checked_mul(scale)?,
        })
    }
}

/// Validate a native output size against the renderer's 8K policy.
pub fn validate_render_size(size: RenderSize) -> Result<(), RenderSizeValidationError> {
    if size.width == 0 || size.height == 0 {
        return Err(RenderSizeValidationError::Empty {
            width: size.width,
            height: size.height,
        });
    }

    let long_edge = size.width.max(size.height);
    if long_edge > MAX_NATIVE_RENDER_LONG_EDGE {
        return Err(RenderSizeValidationError::LongEdgeTooLarge {
            value: long_edge,
            maximum: MAX_NATIVE_RENDER_LONG_EDGE,
        });
    }

    let short_edge = size.width.min(size.height);
    if short_edge > MAX_NATIVE_RENDER_SHORT_EDGE {
        return Err(RenderSizeValidationError::ShortEdgeTooLarge {
            value: short_edge,
            maximum: MAX_NATIVE_RENDER_SHORT_EDGE,
        });
    }

    let pixels = size.pixel_count();
    if pixels > MAX_NATIVE_RENDER_PIXELS {
        return Err(RenderSizeValidationError::PixelCountTooLarge {
            value: pixels,
            maximum: MAX_NATIVE_RENDER_PIXELS,
        });
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOptions {
    pub supersample: u32,
    pub atmosphere_samples: u32,
    pub shadow_samples: u32,
}

impl RenderOptions {
    pub const fn preview() -> Self {
        Self {
            supersample: 1,
            atmosphere_samples: 4,
            shadow_samples: 1,
        }
    }

    pub const fn standard() -> Self {
        Self {
            supersample: 1,
            atmosphere_samples: 8,
            shadow_samples: 2,
        }
    }

    pub const fn ultra() -> Self {
        Self {
            supersample: 2,
            atmosphere_samples: 16,
            shadow_samples: 4,
        }
    }

    pub fn native_supersample_for_size(self, size: RenderSize) -> u32 {
        let requested = self.supersample.clamp(1, 4);
        requested.min(max_native_supersample_for_size(size)).max(1)
    }

    pub fn icon_supersample_for_size(self, size: RenderSize) -> u32 {
        icon_supersample_for_size(self, size)
    }
}

pub(crate) fn max_native_supersample_for_size(size: RenderSize) -> u32 {
    let mut maximum = 1;
    for scale in 2..=4 {
        let Some(scaled) = size.scaled_by(scale) else {
            break;
        };
        if validate_render_size(scaled).is_err() {
            break;
        }
        maximum = scale;
    }
    maximum
}

pub(crate) fn icon_supersample_for_size(options: RenderOptions, size: RenderSize) -> u32 {
    let quality_floor = if options.atmosphere_samples >= 16 || options.shadow_samples >= 4 {
        4
    } else {
        3
    };
    options
        .supersample
        .clamp(1, 4)
        .max(quality_floor)
        .min(max_native_supersample_for_size(size))
        .max(1)
}
