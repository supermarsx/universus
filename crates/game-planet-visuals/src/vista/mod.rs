//! The view from the ground, or from above the clouds of a giant.
//!
//! The camera looks level along `z`, so every image column is one vertical
//! slice of the world. That makes a detailed view affordable:
//!
//! 1. *Survey*: a few places are tried in outline, the best composed one wins.
//! 2. *Heights*: per column, ground heights at steps that grow with distance.
//! 3. *Light*: each column is walked from near to far to find what every pixel
//!    sees; those points are shaded from full-detail ground.
//! 4. *Water*: reflections are traced through the same heights.
//! 5. *Develop*: exposure, glare, tone curve and dithering.
//!
//! Colours, air and rings come from the planet's globe, so both pictures show
//! the same world. As with the globe, threads never change a pixel.

mod deck;
mod drift;
mod land;
mod orbit;
mod paint;
mod platforms;
mod scenes;
mod sky;
mod town;

use crate::globe::atmosphere::mul3;
use crate::globe::det::Det;
use crate::globe::noise::{exp_fast, Lod};
use crate::globe::rings::Rings;
use crate::globe::{
    parallel_rows, resolve, tone_map, GlobeFamily, GlobePhase, Rolls, MAX_DEVELOPMENT,
};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::{PlanetVisualProfile, RenderExecutionMode, RenderSize, TerrainDiagnosticAov};
pub use drift::render_cloud_strip;
use image::RgbaImage;
use land::{Ground, Town};
pub use orbit::{orbital_disc, render_orbital_view, OrbitScene, OrbitalDisc};
use paint::Paint;
use scenes::Scene;
use sky::{Air, RingArch, Sky};
use std::f32::consts::TAU;
use town::{Block, Blocks};

/// What a surface view shows besides the landscape itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SurfaceScene {
    pub night: bool,
    /// How far the player has built up the planet, 0 to [`MAX_DEVELOPMENT`].
    /// An outpost grows into a city, on floating platforms on giants.
    pub development: u8,
}

/// Growth of distance from one height sample to the next.
const STEP: f32 = 0.0015;
/// Up to this distance single edges show and are followed exactly.
const SHARP: f32 = 4.0;
const FARTHEST: f32 = 95.0;
const PLANET_RADIUS: f32 = 6000.0;
/// Rows and sub-columns tested per pixel for smooth outlines.
const FINE_ROWS: usize = 4;
const FINE_COLUMNS: [f32; 2] = [-0.25, 0.25];

/// Draws the landscape of a planet. The image is opaque.
///
/// The sky holds no moon and no parent planet: the page lays the picture of
/// the one that exists over it.
pub fn render_surface_view(
    profile: &PlanetVisualProfile,
    size: RenderSize,
    scene: SurfaceScene,
    execution_mode: RenderExecutionMode,
) -> RgbaImage {
    if size.width == 0 || size.height == 0 {
        return RgbaImage::new(size.width, size.height);
    }
    let threads = execution_mode.resolved_worker_threads();
    Vista::new(profile, size, scene, threads).render()
}

/// Draws one intermediate layer of the landscape, for finding faults.
pub fn render_surface_layer(
    profile: &PlanetVisualProfile,
    size: RenderSize,
    scene: SurfaceScene,
    layer: TerrainDiagnosticAov,
    execution_mode: RenderExecutionMode,
) -> RgbaImage {
    if size.width == 0 || size.height == 0 {
        return RgbaImage::new(size.width, size.height);
    }
    let threads = execution_mode.resolved_worker_threads();
    let vista = Vista::new(profile, size, scene, threads);
    let cells = vista.light(&vista.heights());
    RgbaImage::from_fn(size.width, size.height, |x, y| {
        let cell = &cells[x as usize * vista.camera.height + y as usize];
        let share = match layer {
            TerrainDiagnosticAov::Distance if cell.z.is_finite() => {
                ln_fast(cell.z / vista.camera.nearest) / ln_fast(FARTHEST / vista.camera.nearest)
            }
            TerrainDiagnosticAov::Distance => 1.0,
            TerrainDiagnosticAov::WaterMirror => cell.mirror.y,
            TerrainDiagnosticAov::OpenSky => cell.open,
            TerrainDiagnosticAov::CloudCover => cell.cover * cell.open,
        };
        let grey = (clamp01(share) * 255.0 + 0.5) as u8;
        image::Rgba([grey, grey, grey, 255])
    })
}

#[derive(Debug, Clone, Copy)]
struct Camera {
    width: usize,
    height: usize,
    /// Slope covered by one pixel.
    pixel: f32,
    /// Image row of the horizon.
    horizon: f32,
    /// Height over the zero level, in km.
    eye: f32,
    nearest: f32,
}

impl Camera {
    fn new(size: RenderSize, deck: bool) -> Self {
        let aspect = size.width as f32 / size.height as f32;
        // Wide pictures get a wide view; tall ones look up and down instead.
        let half = (0.34 * (2.667 / aspect).pow_det(0.62)).clamp(0.20, 0.95);
        let from_top = if aspect < 1.0 { 0.52 } else { 0.47 } - if deck { 0.05 } else { 0.0 };
        Self {
            width: size.width as usize,
            height: size.height as usize,
            pixel: 2.0 * half / size.height as f32,
            horizon: size.height as f32 * from_top,
            eye: 0.0,
            nearest: 0.05,
        }
    }

    fn across(&self, column: f32) -> f32 {
        (column + 0.5 - self.width as f32 * 0.5) * self.pixel
    }

    fn slope(&self, row: f32) -> f32 {
        (self.horizon - row - 0.5) * self.pixel
    }

    fn direction(&self, column: f32, row: f32) -> Vec3 {
        Vec3::new(self.across(column), self.slope(row), 1.0).normalize()
    }

    fn bottom(&self) -> f32 {
        self.slope(self.height as f32)
    }
}

struct Vista {
    camera: Camera,
    scene: Scene,
    sky: Sky,
    blocks: Blocks,
    platforms: Vec<Block>,
    rows: usize,
    seed: u32,
    lamps: f32,
    threads: usize,
}

/// Ground heights in image columns, all rows of a column side by side.
struct Heights {
    rows: usize,
    columns: usize,
    data: Vec<f32>,
    camera: Camera,
}

impl Heights {
    fn row_of(&self, z: f32) -> f32 {
        ln_fast(z / self.camera.nearest) / STEP
    }

    fn at(&self, column: f32, row: f32) -> f32 {
        let column = column.clamp(0.0, (self.columns - 2) as f32);
        let row = row.clamp(0.0, (self.rows - 2) as f32);
        let (c, r) = (column as usize, row as usize);
        let (tc, tr) = (column - c as f32, row - r as f32);
        let i = c * self.rows + r;
        let j = i + self.rows;
        let left = self.data[i] + (self.data[i + 1] - self.data[i]) * tr;
        let right = self.data[j] + (self.data[j + 1] - self.data[j]) * tr;
        left + (right - left) * tc
    }

    /// Height at a place in the world.
    fn over(&self, x: f32, z: f32) -> f32 {
        let column = x / (z * self.camera.pixel) + self.camera.width as f32 * 0.5 - 0.5;
        self.at(column, self.row_of(z))
    }
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    light: Vec3,
    /// Distance of the nearest ground, or infinity for open sky.
    z: f32,
    mirror: Vec3,
    /// Tilt of the water surface.
    tilt: (f32, f32),
    /// Clear sky and clouds, weighted by the open share of the pixel.
    behind: Vec3,
    cloud: Vec3,
    cover: f32,
    open: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Face {
    Front,
    Side,
    Roof,
}

/// What a line of sight meets first: a depth in height rows, and the block
/// if it is one.
#[derive(Debug, Clone, Copy)]
struct Hit {
    row: f32,
    block: Option<(Block, Face)>,
}

const OPEN: Hit = Hit {
    row: f32::INFINITY,
    block: None,
};

impl Hit {
    /// Hits with equal order lie on the same kind of surface.
    fn order(&self) -> f32 {
        match &self.block {
            None => 0.0,
            Some((block, face)) => {
                1.0 + block.front * 64.0 + block.left + block.top + *face as u8 as f32 * 0.31
            }
        }
    }
}

const EMPTY: Cell = Cell {
    light: Vec3::ZERO,
    z: f32::INFINITY,
    mirror: Vec3::ZERO,
    tilt: (0.0, 0.0),
    behind: Vec3::ZERO,
    cloud: Vec3::ZERO,
    cover: 0.0,
    open: 0.0,
};

impl Vista {
    fn new(
        profile: &PlanetVisualProfile,
        size: RenderSize,
        wanted: SurfaceScene,
        threads: usize,
    ) -> Self {
        let family = GlobeFamily::of(profile);
        let spec = family.spec(profile, GlobePhase::Day.sun());
        let mut scene = scenes::of(profile, &spec);
        let mut camera = Camera::new(size, scene.shape.deck);
        compose(profile, &mut scene, &mut camera);
        scene.build_up(wanted.development.min(MAX_DEVELOPMENT));
        camera.nearest = (scene.eye / -camera.bottom() * 0.45).max(0.012);

        let mut air = Air::of(&spec.air, scene.cover.haze).with_hue(scene.cover.hue);
        if scene.shape.deck {
            let haze = spec.air.mie;
            let strongest = haze.x.max(haze.y).max(haze.z).max(1e-6);
            air = air.above_the_clouds(haze * (1.0 / strongest));
        }
        let (side_s, side_c) = scene.sun_side.to_radians().sin_cos_det();
        // At night the faint light of the whole sky, from high above: from low
        // down it would light the clouds like a moon that nobody has.
        let lift = if wanted.night { 58.0 } else { scene.sun_lift };
        let (lift_s, lift_c) = lift.to_radians().sin_cos_det();
        let sun = Vec3::new(side_s * lift_c, lift_s, side_c * lift_c);
        let strength = if wanted.night { 0.030 } else { 1.0 };
        let seed = scene.shape.seed;
        let arch = profile.ringed.then(|| {
            let mut rolls = Rolls::new(profile.seed, 0xA2C4);
            let tilt = rolls.range(0.20, 0.34);
            let (s, c) = rolls.range(-0.75, 0.75).sin_cos_det();
            let flat = (1.0 - tilt * tilt).sqrt();
            RingArch {
                rings: Rings::new(profile),
                axis: Vec3::new(s * flat, tilt, -c * flat),
                light: strength,
            }
        });
        let sky = Sky::new(air, sun, strength, scene.weather, arch, seed, threads);
        let blocks = Blocks::new(
            &scene.shape,
            camera.width as f32 * 0.5 * camera.pixel,
            threads,
        );
        let rows = (ln_fast(FARTHEST / camera.nearest) / STEP) as usize + 2;
        Self {
            camera,
            sky,
            blocks,
            platforms: if scene.shape.deck {
                platforms::build(camera.eye, seed, wanted.development)
            } else {
                Vec::new()
            },
            scene,
            rows,
            seed,
            lamps: if wanted.night { 0.14 } else { 0.05 },
            threads,
        }
    }

    fn render(&self) -> RgbaImage {
        let Camera { width, height, .. } = self.camera;
        let heights = self.heights();
        let cells = self.light(&heights);
        let mut mirrored = vec![Vec3::ZERO; width * height];
        parallel_rows(&mut mirrored, height, self.threads, |column, line| {
            for (row, slot) in line.iter_mut().enumerate() {
                let cell = &cells[column * height + row];
                *slot = cell.light + open_sky(&cells, (width, height), column, row);
                if cell.mirror.y > 0.0 {
                    *slot += mul3(self.mirrored(&heights, &cells, column, row), cell.mirror);
                }
            }
        });
        drop(cells);
        self.develop(mirrored)
    }

    /// What every pixel sees. Columns are the unit of work, so the picture is
    /// built on its side.
    fn light(&self, heights: &Heights) -> Vec<Cell> {
        let Camera { width, height, .. } = self.camera;
        let mut cells = vec![EMPTY; width * height];
        parallel_rows(&mut cells, height, self.threads, |column, line| {
            self.light_column(heights, column, line, None);
        });
        if self.scene.shape.deck {
            return cells;
        }
        // Edges, thin shadows and rough slopes hold more than one tone per
        // pixel. Where neighbours differ, the pixel is lit again at more points.
        let mut busy = vec![0_u8; width * height];
        parallel_rows(&mut busy, height, self.threads, |column, line| {
            for (row, slot) in line.iter_mut().enumerate() {
                let index = column * height + row;
                let own = &cells[index];
                if own.open >= 1.0 || own.mirror.y > 0.01 {
                    continue;
                }
                let tone = |c: &Cell| {
                    let light = c.light + c.behind * c.open;
                    light.x * 0.2126 + light.y * 0.7152 + light.z * 0.0722
                };
                let here = tone(own);
                let mut most = 0.0_f32;
                let mut compare = |other: usize| {
                    let there = tone(&cells[other]);
                    most = most.max(((here - there).abs() - 0.002) / (here + there + 1e-6));
                };
                if row > 0 {
                    compare(index - 1);
                }
                if row + 1 < height {
                    compare(index + 1);
                }
                if column > 0 {
                    compare(index - height);
                }
                if column + 1 < width {
                    compare(index + height);
                }
                *slot = u8::from(most > 0.13) + u8::from(most > 0.35);
            }
        });
        parallel_rows(&mut cells, height, self.threads, |column, line| {
            let busy = &busy[column * height..(column + 1) * height];
            if busy.iter().any(|&level| level > 0) {
                self.light_column(heights, column, line, Some(busy));
            }
        });
        cells
    }

    fn lod(&self, z: f32) -> Lod {
        Lod {
            max_frequency: 0.42 / (z * self.camera.pixel),
        }
    }

    fn heights(&self) -> Heights {
        let camera = self.camera;
        let columns = camera.width + 1;
        let distances: Vec<f32> = (0..self.rows)
            .map(|row| camera.nearest * (row as f32 * STEP).exp_det())
            .collect();
        let level = self.scene.shape.water.unwrap_or(-99.0);
        let height = |across: f32, z: f32| {
            let shape = &self.scene.shape;
            shape.at(across * z, z, self.table_lod(z)).h.max(level) - fall(z)
        };
        // Every second row first. The rows between are worked out only where
        // the ground bends, there or a few columns aside; the rest is even.
        let mut data = vec![0.0_f32; columns * self.rows];
        parallel_rows(&mut data, self.rows, self.threads, |column, line| {
            let across = camera.across(column as f32);
            for (row, &z) in distances.iter().enumerate().step_by(2) {
                line[row] = height(across, z);
            }
        });
        let mut bends = vec![0_u8; columns * self.rows];
        parallel_rows(&mut bends, self.rows, self.threads, |column, line| {
            let known = &data[column * self.rows..(column + 1) * self.rows];
            for row in (2..self.rows.saturating_sub(2)).step_by(2) {
                let bend = known[row - 2] + known[row + 2] - 2.0 * known[row];
                if bend.abs() > 1.5 * distances[row] * camera.pixel {
                    line[row - 1] = 1;
                    line[row + 1] = 1;
                }
            }
        });
        parallel_rows(&mut data, self.rows, self.threads, |column, line| {
            let across = camera.across(column as f32);
            let aside = column.saturating_sub(2)..(column + 3).min(columns);
            for row in (1..self.rows).step_by(2) {
                let bent = distances[row] < SHARP * 2.0
                    && aside.clone().any(|c| bends[c * self.rows + row] > 0);
                line[row] = if bent || row + 1 == self.rows {
                    height(across, distances[row])
                } else {
                    (line[row - 1] + line[row + 1]) * 0.5
                };
            }
        });
        Heights {
            rows: self.rows,
            columns,
            data,
            camera,
        }
    }

    /// Finds what each pixel of a column sees and lights it. With `again`,
    /// only the marked pixels are lit, at two points each or at four.
    fn light_column(
        &self,
        heights: &Heights,
        column: usize,
        line: &mut [Cell],
        again: Option<&[u8]>,
    ) {
        let camera = &self.camera;
        if self.scene.shape.deck {
            for (row, cell) in line.iter_mut().enumerate() {
                let d = camera.direction(column as f32, row as f32);
                let jitter = offset(column, row);
                cell.open = 1.0;
                cell.behind = self.sky.glow(Vec3::new(d.x, d.y.max(0.0), d.z).normalize());
                if d.y > -0.02 {
                    cell.behind = self.sky.behind_clouds(d, camera.pixel);
                    (cell.cloud, cell.cover) = self.sky.clouds(d, camera.pixel, jitter);
                }
                if d.y < 0.10 {
                    let (sea, cover) = self.cloud_sea(heights, d, jitter);
                    cell.cloud = cell.cloud * (1.0 - cover) + sea;
                    cell.cover = 1.0 - (1.0 - cell.cover) * (1.0 - cover);
                }
            }
            if !self.platforms.is_empty() {
                self.draw_platforms(heights, column, line);
            }
            return;
        }
        let fine = line.len() * FINE_ROWS;
        let level = self.scene.shape.water.unwrap_or(-99.0);
        let mut seen = [vec![OPEN; fine], vec![OPEN; fine]];
        for (found, shift) in seen.iter_mut().zip(FINE_COLUMNS) {
            let place = (column as f32 + shift).max(0.0);
            // Fine rows are filled from the bottom of the picture upwards.
            let mut next = fine;
            let slope_of =
                |index: usize| camera.slope((index as f32 + 0.5) / FINE_ROWS as f32 - 0.5);
            let across = camera.across(place);
            let cuts = self.blocks.slice(across);
            let mut cuts = cuts.iter().peekable();
            let mut before = f32::NEG_INFINITY;
            let mut z = camera.nearest;
            let growth = STEP.exp_det();
            for row in 0..self.rows {
                while let Some(cut) = cuts.next_if(|cut| cut.near <= z) {
                    // The wall, then the roof if it lies below the eye.
                    let rise = cut.block.top - fall(cut.near) - camera.eye;
                    let (wall, roof) = (rise / cut.near, rise / cut.far);
                    while next > 0 && wall.max(roof) >= slope_of(next - 1) {
                        let wanted = slope_of(next - 1);
                        let on_wall = wanted <= wall;
                        let depth = if on_wall { cut.near } else { rise / wanted };
                        found[next - 1] = Hit {
                            row: heights.row_of(depth),
                            block: Some((
                                cut.block,
                                if !on_wall {
                                    Face::Roof
                                } else if cut.side {
                                    Face::Side
                                } else {
                                    Face::Front
                                },
                            )),
                        };
                        next -= 1;
                    }
                }
                let slope = (heights.at(place, row as f32) - camera.eye) / z;
                while next > 0 && slope >= slope_of(next - 1) {
                    let wanted = slope_of(next - 1);
                    let part = if slope - before > 1e-9 && before.is_finite() {
                        clamp01((wanted - before) / (slope - before))
                    } else {
                        1.0
                    };
                    found[next - 1] = Hit {
                        row: (row as f32 - 1.0 + part).max(0.0),
                        block: None,
                    };
                    next -= 1;
                }
                if next == 0 {
                    break;
                }
                before = slope;
                // An edge that drops away between two rows is followed to
                // where it really ends, or it would look like a saw.
                let height = heights.at(place, row as f32);
                let drop = height - heights.at(place, row as f32 + 1.0);
                if z < SHARP
                    && drop > 2.0 * z * camera.pixel
                    && slope >= slope_of(next.min(fine - 1))
                {
                    let (mut on, mut off, mut lip) = (0.0_f32, 1.0_f32, slope);
                    for _ in 0..5 {
                        let part = (on + off) * 0.5;
                        let z = z * (part * STEP).exp_det();
                        let ground = self.scene.shape.at(across * z, z, self.table_lod(z)).h;
                        let there = ground.max(level) - fall(z);
                        if there > height - drop * 0.35 {
                            (on, lip) = (part, (there - camera.eye) / z);
                        } else {
                            off = part;
                        }
                    }
                    while next > 0 && lip >= slope_of(next - 1) {
                        found[next - 1] = Hit {
                            row: row as f32 + on,
                            block: None,
                        };
                        next -= 1;
                    }
                    before = before.max(lip);
                }
                z *= growth;
            }
        }

        for (row, cell) in line.iter_mut().enumerate() {
            const SAMPLES: usize = FINE_ROWS * 2;
            if again.is_some_and(|marked| marked[row] == 0) {
                continue;
            }
            *cell = EMPTY;
            let most = match again {
                Some(marked) if marked[row] > 1 => 2,
                Some(_) => 4,
                None => SAMPLES,
            };
            let mut depths = [OPEN; SAMPLES];
            for index in 0..FINE_ROWS {
                depths[index * 2] = seen[0][row * FINE_ROWS + index];
                depths[index * 2 + 1] = seen[1][row * FINE_ROWS + index];
            }
            depths.sort_by(|a, b| {
                a.order()
                    .total_cmp(&b.order())
                    .then(a.row.total_cmp(&b.row))
            });
            let mut start = 0;
            while start < SAMPLES {
                // Samples on one surface are lit once, at their middle.
                let mut end = start + 1;
                let first = depths[start];
                while end < SAMPLES
                    && (end - start < most || first.row.is_infinite())
                    && first.order() == depths[end].order()
                    && (depths[end].row <= first.row + 0.042 / STEP
                        || first.row.is_infinite()
                        || first.block.is_some())
                {
                    end += 1;
                }
                let share = (end - start) as f32 / SAMPLES as f32;
                if first.row.is_infinite() {
                    let d = camera.direction(column as f32, row as f32);
                    let jitter = offset(column, row);
                    cell.behind = self.sky.behind_clouds(d, camera.pixel);
                    let (cloud, cover) = self.sky.clouds(d, camera.pixel, jitter);
                    (cell.cloud, cell.cover, cell.open) = (cloud, cover, share);
                } else {
                    // Halfway, unless a gap lies there: a crack between two edges
                    // must not lend its light to both.
                    let last = depths[end - 1].row;
                    let inner = depths[(start + end - 1) / 2].row;
                    let gap = depths[start..end]
                        .windows(2)
                        .fold(0.0_f32, |most, pair| most.max(pair[1].row - pair[0].row));
                    let middle = if gap * 2.0 > last - first.row {
                        inner
                    } else {
                        (first.row + last) * 0.5
                    };
                    let z = camera.nearest * (middle * STEP).exp_det();
                    // Points of one pixel lie on both sides of its middle.
                    let shift = match again {
                        Some(_) => FINE_COLUMNS[start / most % 2],
                        None => 0.0,
                    };
                    let place = column as f32 + shift;
                    let lit = match first.block {
                        Some((block, face)) => {
                            self.light_block(heights, place, row, z, &block, face)
                        }
                        None => self.light_ground(heights, place, middle, z),
                    };
                    cell.light += lit.light * share;
                    cell.mirror += lit.mirror * share;
                    if z < cell.z {
                        cell.z = z;
                        cell.tilt = lit.tilt;
                    }
                }
                start = end;
            }
        }
    }

    /// The heights hold a steep front as one long step between two rows. This
    /// finds where the line of sight really meets it.
    fn settle(&self, heights: &Heights, column: f32, row: f32, z: f32) -> (f32, f32) {
        let camera = &self.camera;
        let first = (row - 0.02).floor().max(0.0);
        let (low, high) = (heights.at(column, first), heights.at(column, first + 1.0));
        if z > SHARP || high - low < 2.5 * z * camera.pixel {
            return (row, z);
        }
        let slope = (heights.at(column, row) - camera.eye) / z;
        let across = camera.across(column);
        let level = self.scene.shape.water.unwrap_or(-99.0);
        let meets = |row: f32| {
            let z = camera.nearest * (row * STEP).exp_det();
            let ground = self.scene.shape.at(across * z, z, self.table_lod(z)).h;
            ground.max(level) - fall(z) - camera.eye >= slope * z
        };
        // Between two columns the table is a mix, so the front may stand one
        // row further on.
        let (mut near, mut far) = (first, first + 1.0);
        for _ in 0..2 {
            if meets(far) {
                break;
            }
            (near, far) = (far, far + 1.0);
        }
        for _ in 0..5 {
            let middle = (near + far) * 0.5;
            if meets(middle) {
                far = middle;
            } else {
                near = middle;
            }
        }
        (far, camera.nearest * (far * STEP).exp_det())
    }

    /// Detail that the table of heights can hold.
    fn table_lod(&self, z: f32) -> Lod {
        Lod {
            max_frequency: 0.36 / (z * self.camera.pixel.max(0.0018)),
        }
    }

    fn light_ground(&self, heights: &Heights, column: f32, row: f32, z: f32) -> Cell {
        let camera = &self.camera;
        let (row, z) = self.settle(heights, column, row, z);
        let x = camera.across(column) * z;
        let shape = &self.scene.shape;
        // At a flat angle a pixel covers a long strip of ground. Detail it
        // cannot hold is left out before lighting, or it would turn to noise.
        let base = heights.at(column, row) + fall(z);
        let drop = (camera.eye - heights.at(column, row)).abs() / z;
        let rise = smoothstep(0.03, 0.40, base);
        let strip = 1.0 / (drop + 0.05 + 0.45 * rise).min(1.0);
        let blur = strip.sqrt().sqrt() * (1.4 + 0.5 * rise);
        let lod = self.lod(z * (1.0 + (blur - 1.0) * smoothstep(0.2, 1.2, z)));
        let ground = shape.at(x, z, lod);
        let level = shape.water.unwrap_or(-99.0);
        let wet = ground.h < level;
        let height = ground.h.max(level);
        let place = Vec3::new(x, height, z);
        let view = Vec3::new(x, height - fall(z) - camera.eye, z);
        let distance = view.length();
        let view = view * (1.0 / distance);

        let mut out = if wet {
            let reach = 2.0 * z * camera.pixel;
            let right = shape.at(x + reach, z, lod).h - ground.h;
            let ahead = shape.at(x, z + reach, lod).h - ground.h;
            let bank = (right * right + ahead * ahead).sqrt() / reach;
            let depth = level - ground.h;
            self.light_water(
                heights,
                place,
                view,
                (depth, depth / bank.max(0.015)),
                self.lod(z),
            )
        } else {
            let reach = z * camera.pixel;
            let far = reach * strip.sqrt();
            let right = shape.at(x + reach, z, lod).h;
            let ahead = shape.at(x, z + far, lod).h;
            let tilt = ((right - ground.h) / reach, (ahead - ground.h) / far);
            let light = self.light_solid(heights, column, row, place, view, &ground, tilt, lod);
            Cell { light, ..EMPTY }
        };

        self.veil(&mut out, view, distance, height);
        out
    }

    /// Lights one wall or roof.
    #[allow(clippy::too_many_arguments)]
    fn light_block(
        &self,
        heights: &Heights,
        column: f32,
        row: usize,
        z: f32,
        block: &Block,
        face: Face,
    ) -> Cell {
        let camera = &self.camera;
        let sky = &self.sky;
        let x = camera.across(column) * z;
        let height = match face {
            Face::Roof => block.top,
            _ => (camera.eye + camera.slope(row as f32) * z + fall(z)).min(block.top),
        };
        let place = Vec3::new(x, height, z);
        let normal = match face {
            Face::Roof => Vec3::Y,
            _ if block.round => block.outward(x, z),
            Face::Front => Vec3::new(0.0, 0.0, -1.0),
            Face::Side => Vec3::new(if x > 0.0 { -1.0 } else { 1.0 }, 0.0, 0.0),
        };
        let view = Vec3::new(x, height - fall(z) - camera.eye, z);
        let distance = view.length();
        let view = view * (1.0 / distance);
        let paint = self
            .scene
            .paint_block(place, block, face, self.lod(z), self.lamps);
        let facing = normal.dot(sky.sun).max(0.0);
        let from = place + normal * (z * camera.pixel * 0.2 + 1e-4);
        let sunny = if facing > 0.0
            && !self.blocks.shades(from, sky.sun)
            && !self.platforms.iter().any(|b| b.meets(from, sky.sun))
        {
            self.sun_shadow(heights, from, 0.6) * sky.sun_through_cloud(place)
        } else {
            0.0
        };
        // Streets are darker than roofs.
        let street = 1.0 - exp_fast(-(height - block.foot - 0.02).max(0.0) * 26.0);
        let open = (0.55 + 0.45 * normal.y) * (0.30 + 0.70 * street);
        let bounce = sky.sunlight * (0.045 * (0.4 + 0.6 * street));
        let light = sky.sunlight * (facing * sunny) + sky.ambient * open + bounce;
        let mut colour = mul3(paint.albedo, light) + paint.glow;
        if paint.gloss > 0.0 {
            // Glass shows the sky and, at the right angle, the sun.
            let up = view - normal * (2.0 * view.dot(normal));
            let rim = 1.0 - clamp01(-view.dot(normal));
            let share = (0.10 + 0.90 * rim.sq().sq() * rim) * paint.gloss;
            let mirrored = Vec3::new(up.x, up.y.abs() + 0.05, up.z).normalize();
            colour += sky.glow(mirrored) * (share * (0.35 + 0.65 * street));
            colour += sky.glint * (clamp01(up.dot(sky.sun)).pow_det(90.0) * 1.4 * share * sunny);
        }
        let mut out = Cell {
            light: colour,
            ..EMPTY
        };
        self.veil(&mut out, view, distance, height);
        out
    }

    /// Air between here and there takes light away and adds its own.
    fn veil(&self, out: &mut Cell, view: Vec3, distance: f32, height: f32) {
        let camera = &self.camera;
        let level = self.scene.shape.water.unwrap_or(-99.0);
        let middle = (camera.eye + height) * 0.5;
        let mut clear = self.sky.air.clear(distance, middle);
        // Mist settles over water and valley floors.
        let damp = exp_fast(-(height - level.max(-0.1)).max(0.0) * 7.0) * self.scene.cover.haze;
        let mist = exp_fast(-distance * 0.010 * damp);
        if self.sky.air.is_visible() {
            clear = clear * mist;
            let toward = Vec3::new(view.x, view.y.max(0.0) + 0.012, view.z).normalize();
            let glow = self.sky.glow(toward);
            out.light = mul3(out.light, clear) + mul3(glow, Vec3::splat(1.0) - clear);
            out.mirror = mul3(out.mirror, clear);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn light_solid(
        &self,
        heights: &Heights,
        column: f32,
        row: f32,
        place: Vec3,
        view: Vec3,
        ground: &Ground,
        tilt: (f32, f32),
        lod: Lod,
    ) -> Vec3 {
        let sky = &self.sky;
        let steep = (tilt.0 * tilt.0 + tilt.1 * tilt.1).sqrt();
        let normal = Vec3::new(-tilt.0, 1.0, -tilt.1).normalize();
        let paint: Paint = self
            .scene
            .paint(place, ground, normal, steep, lod, self.lamps);
        let facing = normal.dot(sky.sun);
        let hollow = self.hollow(heights, column, row, place.y - fall(place.z), place.z);
        let cloud = sky.sun_through_cloud(place);
        let shadow = if facing > 0.0 && !self.blocks.shades(place, sky.sun) {
            // The table is off by up to one row on slopes that face the eye.
            let near = row.floor();
            let steps = [-1.0, 0.0, 1.0, 2.0].map(|step| heights.at(column, near + step));
            let rise = steps.iter().fold(f32::MIN, |a, b| a.max(*b))
                - steps.iter().fold(f32::MAX, |a, b| a.min(*b));
            let table = (rise / place.z).min(0.036) / self.camera.pixel;
            self.sun_shadow(heights, place, 0.6 + (steep.min(3.0) * 1.2).max(table))
        } else {
            0.0
        };
        // Leaves let some light through and shade each other.
        let soft = paint.soft;
        let diffuse =
            facing.max(0.0) * (1.0 - soft * 0.25) + clamp01(facing * 0.5 + 0.35) * soft * 0.35;
        let direct = sky.sunlight * (diffuse * shadow * cloud);
        let open = (0.42 + 0.58 * normal.y) * hollow;
        let bounce = sky.sunlight * (0.055 * (1.0 - normal.y * 0.6) * cloud * hollow);
        let floor = Vec3::new(0.012, 0.013, 0.016) * sky.strength;
        let mut light = mul3(paint.albedo, direct + sky.ambient * open + bounce + floor);
        if paint.gloss > 0.0 {
            let half = (sky.sun - view).normalize();
            let power = paint.rough;
            let lobe = (1.0 + power) * 0.12 * clamp01(normal.dot(half)).pow_det(power);
            light += sky.glint * (lobe * shadow * cloud * paint.gloss);
            let up = view - normal * (2.0 * view.dot(normal));
            let rim = 0.04 + 0.96 * (1.0 - clamp01(-view.dot(normal))).sq().sq();
            light += sky.glow(Vec3::new(up.x, up.y.abs(), up.z)) * (rim * paint.gloss * hollow);
        }
        light + paint.glow
    }

    /// Light from inside the water. What it mirrors is added later.
    fn light_water(
        &self,
        heights: &Heights,
        place: Vec3,
        view: Vec3,
        (depth, shore): (f32, f32),
        lod: Lod,
    ) -> Cell {
        let sky = &self.sky;
        let cover = &self.scene.cover;
        // Seen at a flat angle, a pixel covers a long strip of water.
        let flat = Lod {
            max_frequency: lod.max_frequency * (-view.y).clamp(0.02, 1.0).sqrt() * 0.8,
        };
        let (tilt, rough) = self.scene.waves(place, depth, flat);
        let normal = Vec3::new(-tilt.0, 1.0, -tilt.1).normalize();
        let shaded = self.blocks.shades(place, sky.sun);
        let shadow = if shaded {
            0.0
        } else {
            self.sun_shadow(heights, place, 0.6) * sky.sun_through_cloud(place)
        };
        let body = self.scene.water_colour(place, depth, shore, lod);
        let light = sky.sunlight * (sky.sun.y.max(0.0) * 0.75 * shadow) + sky.ambient * 0.8;
        let mut colour = mul3(body, light);
        let facing = clamp01(-view.dot(normal)).max(0.02);
        let grazing = 1.0 - facing;
        let fresnel = 0.021 + 0.979 * grazing.sq().sq() * grazing;
        // Sun on the waves: many small mirrors, smeared where they are fine.
        let half = (sky.sun - view).normalize();
        let nh = clamp01(normal.dot(half));
        let a2 = rough * rough;
        let d = nh * nh * (a2 - 1.0) + 1.0;
        let lobe = a2 / (std::f32::consts::PI * d * d);
        let shine = (lobe * fresnel / (4.0 * facing.max(0.12))).min(14.0);
        colour += sky.glint * (shine * shadow * if cover.waves > 0.0 { 1.0 } else { 0.4 });
        colour = colour * (1.0 - fresnel * 0.6);
        Cell {
            light: colour,
            z: place.z,
            mirror: Vec3::splat(fresnel.min(0.92)),
            tilt,
            ..EMPTY
        }
    }

    fn mirrored(&self, heights: &Heights, cells: &[Cell], column: usize, row: usize) -> Vec3 {
        let camera = &self.camera;
        let cell = &cells[column * camera.height + row];
        if !cell.z.is_finite() {
            return Vec3::ZERO;
        }
        let z = cell.z;
        let x = camera.across(column as f32) * z;
        let level = self.scene.shape.water.unwrap_or(0.0) - fall(z);
        let view = Vec3::new(x, level - camera.eye, z).normalize();
        let normal = Vec3::new(-cell.tilt.0, 1.0, -cell.tilt.1).normalize();
        let mut d = view - normal * (2.0 * view.dot(normal));
        d.y = d.y.abs().max(0.004);
        let d = d.normalize();
        let mut distance = z * 0.012;
        let mut last = 0.0;
        for _ in 0..64 {
            let (px, py, pz) = (
                x + d.x * distance,
                level + d.y * distance,
                z + d.z * distance,
            );
            if pz < camera.nearest * 1.05 || pz > FARTHEST * 0.98 || py > 4.5 {
                break;
            }
            if heights.over(px, pz).max(self.blocks.top(px, pz) - fall(pz)) > py {
                // Halve the last step a few times to find the very edge.
                let (mut low, mut high) = (last, distance);
                for _ in 0..4 {
                    let mid = (low + high) * 0.5;
                    if heights.over(x + d.x * mid, z + d.z * mid) > level + d.y * mid {
                        high = mid;
                    } else {
                        low = mid;
                    }
                }
                let (px, pz) = (x + d.x * high, z + d.z * high);
                let py = level + d.y * high;
                let c = px / (pz * camera.pixel) + camera.width as f32 * 0.5 - 0.5;
                let r = camera.horizon - 0.5 - (py - camera.eye) / (pz * camera.pixel);
                let c = c.clamp(0.0, (camera.width - 1) as f32) as usize;
                let r = r.clamp(0.0, (camera.height - 1) as f32) as usize;
                let other = &cells[c * camera.height + r];
                if other.z.is_finite() && other.mirror.y < 0.01 {
                    return other.light;
                }
                break;
            }
            last = distance;
            distance *= 1.11;
        }
        self.sky.mirrored(d, camera.pixel)
    }

    /// Darkens hollows and lifts crests, from the heights close by.
    fn hollow(&self, heights: &Heights, column: f32, row: f32, height: f32, z: f32) -> f32 {
        let mut deep = 0.0;
        for (reach, share) in [(0.006_f32, 0.7_f32), (0.028, 0.9), (0.10, 0.6)] {
            let columns = reach / self.camera.pixel;
            let rows = reach / STEP;
            let c = column;
            let around = heights.at(c - columns, row)
                + heights.at(c + columns, row)
                + heights.at(c, row - rows)
                + heights.at(c, row + rows);
            deep += ((around * 0.25 - height) / (reach * z)).clamp(-0.8, 1.2) * share;
        }
        (1.0 - deep * 0.62).clamp(0.30, 1.30)
    }

    /// Share of the sun that clears the ground around, `0..1`.
    fn sun_shadow(&self, heights: &Heights, place: Vec3, lift: f32) -> f32 {
        let sun = self.sky.sun;
        let base = place.y - fall(place.z);
        let pixel = place.z * self.camera.pixel;
        let mut distance = pixel * 2.0 + 0.0004;
        let lift = pixel * lift;
        let mut clear = 1.0_f32;
        let sharpness = if self.sky.air.is_visible() {
            26.0
        } else {
            120.0
        };
        for _ in 0..40 {
            let (x, z) = (place.x + sun.x * distance, place.z + sun.z * distance);
            let y = base + lift + sun.y * distance;
            if z < self.camera.nearest || z > FARTHEST || y > 5.0 {
                break;
            }
            let margin = (y - heights.over(x, z)) / distance;
            clear = clear.min(0.35 + margin * sharpness);
            if clear <= 0.0 {
                return 0.0;
            }
            distance *= 1.30;
        }
        smoothstep(0.0, 1.0, clear)
    }

    fn develop(&self, light: Vec<Vec3>) -> RgbaImage {
        let Camera { width, height, .. } = self.camera;
        // Exposure follows the middle tones, as a photographer would.
        let (mut total, mut weights) = (0.0_f64, 0.0_f64);
        for column in (0..width).step_by(3) {
            for row in (0..height).step_by(3) {
                let c = light[column * height + row];
                let luma = c.x * 0.2126 + c.y * 0.7152 + c.z * 0.0722;
                let weight = if (row as f32) < self.camera.horizon {
                    if self.sky.air.is_visible() {
                        0.45
                    } else {
                        0.02
                    }
                } else {
                    1.0
                };
                total += f64::from((luma + 1e-4).min(6.0).ln_det()) * weight;
                weights += weight;
            }
        }
        let mean = ((total / weights) as f32).exp_det();
        let key = if self.sky.night { 0.085 } else { 0.40 };
        let limits = if self.sky.night {
            (2.0, 30.0)
        } else {
            (0.35, 2.6)
        };
        let exposure = (key / mean.max(1e-4)).clamp(limits.0, limits.1);
        // A dark scene stays a little dark, a bright one a little bright.
        let exposure = exposure.pow_det(0.82);

        let glare = self.glare(&light, exposure);
        let cells = (width.div_ceil(4), height.div_ceil(4));
        let saturation = if self.sky.night { 0.86 } else { 1.10 };
        let mut samples = vec![[0.0_f32; 4]; width * height];
        parallel_rows(&mut samples, width, self.threads, |row, line| {
            for (column, slot) in line.iter_mut().enumerate() {
                let colour = light[column * height + row] * exposure;
                let gx = (column as f32 / 4.0 - 0.375).clamp(0.0, (cells.0 - 1) as f32);
                let gy = (row as f32 / 4.0 - 0.375).clamp(0.0, (cells.1 - 1) as f32);
                let (ix, iy) = (gx as usize, gy as usize);
                let (jx, jy) = ((ix + 1).min(cells.0 - 1), (iy + 1).min(cells.1 - 1));
                let (tx, ty) = (gx - ix as f32, gy - iy as f32);
                let at = |x: usize, y: usize| glare[y * cells.0 + x];
                let halo = at(ix, iy)
                    .lerp(at(jx, iy), tx)
                    .lerp(at(ix, jy).lerp(at(jx, jy), tx), ty);
                let shown = tone_map(colour + halo * 0.22, saturation);
                *slot = [shown.x, shown.y, shown.z, 1.0];
            }
        });
        resolve::resolve(
            &samples,
            (width as u32, height as u32),
            1,
            self.seed,
            self.threads,
        )
    }

    /// Bright light spills over its surroundings. At a quarter of the size.
    fn glare(&self, light: &[Vec3], exposure: f32) -> Vec<Vec3> {
        let Camera { width, height, .. } = self.camera;
        let (w, h) = (width.div_ceil(4), height.div_ceil(4));
        let mut small = vec![Vec3::ZERO; w * h];
        parallel_rows(&mut small, w, self.threads, |row, line| {
            for (column, slot) in line.iter_mut().enumerate() {
                let mut sum = Vec3::ZERO;
                let mut count = 0.0;
                for x in column * 4..(column * 4 + 4).min(width) {
                    for y in row * 4..(row * 4 + 4).min(height) {
                        let c = light[x * height + y] * exposure;
                        let bright = c.x.max(c.y).max(c.z);
                        let share = smoothstep(1.4, 3.6, bright) * (8.0 / bright.max(8.0));
                        sum += c * share;
                        count += 1.0;
                    }
                }
                *slot = sum * (1.0 / count);
            }
        });
        let reach = (width / 220).max(1);
        for _ in 0..3 {
            small = blur(&small, w, h, reach, self.threads);
        }
        small
    }
}

/// Offset of the first step through the clouds. Any small square of pixels
/// holds an even spread of offsets, so averaging it hides the steps.
fn offset(column: usize, row: usize) -> f32 {
    const ORDER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    (f32::from(ORDER[(row & 3) * 4 + (column & 3)]) + 0.5) / 16.0
}

/// Sky of one pixel, its clouds averaged over a 4 by 4 square.
fn open_sky(cells: &[Cell], (width, height): (usize, usize), column: usize, row: usize) -> Vec3 {
    let cell = &cells[column * height + row];
    if cell.open <= 0.0 {
        return Vec3::ZERO;
    }
    let (mut cloud, mut cover, mut count) = (Vec3::ZERO, 0.0, 0.0);
    for c in column.saturating_sub(2)..(column + 2).min(width) {
        for other in &cells[c * height + row.saturating_sub(2)..c * height + (row + 2).min(height)]
        {
            if other.open > 0.0 {
                cloud += other.cloud;
                cover += other.cover;
                count += 1.0;
            }
        }
    }
    let share = 1.0 / count;
    (cell.behind * (1.0 - cover * share) + cloud * share) * cell.open
}

/// Box blur along rows, then transposed, twice.
fn blur(source: &[Vec3], width: usize, height: usize, reach: usize, threads: usize) -> Vec<Vec3> {
    let along = |source: &[Vec3], width: usize, height: usize| {
        let mut out = vec![Vec3::ZERO; width * height];
        parallel_rows(&mut out, height, threads, |column, line| {
            for (row, slot) in line.iter_mut().enumerate() {
                let (from, to) = (
                    column.saturating_sub(reach),
                    (column + reach).min(width - 1),
                );
                let mut sum = Vec3::ZERO;
                for x in from..=to {
                    sum += source[row * width + x];
                }
                *slot = sum * (1.0 / (to - from + 1) as f32);
            }
        });
        out
    };
    along(&along(source, width, height), height, width)
}

/// Falls smoothly from 1 to 0 over `reach`.
fn fade_to(distance: f32, reach: f32) -> f32 {
    let left = clamp01(1.0 - distance / reach);
    left * left
}

fn fall(z: f32) -> f32 {
    z * z / (2.0 * PLANET_RADIUS)
}

/// Natural logarithm to about five digits.
fn ln_fast(x: f32) -> f32 {
    let bits = x.max(1e-20).to_bits();
    let mut exponent = (bits >> 23) as i32 - 127;
    let mut mantissa = f32::from_bits((bits & 0x007F_FFFF) | 0x3F80_0000);
    if mantissa > std::f32::consts::SQRT_2 {
        mantissa *= 0.5;
        exponent += 1;
    }
    let t = (mantissa - 1.0) / (mantissa + 1.0);
    let t2 = t * t;
    exponent as f32 * std::f32::consts::LN_2
        + 2.0 * t * (1.0 + t2 * (0.333_333 + t2 * (0.2 + t2 * 0.142_857)))
}

/// Tries several places and keeps the one with the best outline: a clear
/// foreground, a varied skyline that is not too high, and the wanted water.
fn compose(profile: &PlanetVisualProfile, scene: &mut Scene, camera: &mut Camera) {
    const TRIES: usize = 28;
    const COLUMNS: usize = 36;
    const ROWS: usize = 110;
    let mut rolls = Rolls::new(profile.seed, 0x51E7);
    let aspect = camera.width as f32 / camera.height as f32;
    // Judged for a wide picture, so that every size shows the same place.
    let half = 0.34 * 2.667 * (aspect / 2.667).clamp(0.6, 1.0);
    let lod = Lod { max_frequency: 5.0 };
    let mut best = (f32::MAX, scene.shape, 0.0);
    for _ in 0..TRIES {
        let mut shape = scene.shape;
        shape.origin = (rolls.range(-400.0, 400.0), rolls.range(-400.0, 400.0));
        let level = shape.water.unwrap_or(-9.0);
        let mut uneven = 0.0_f32;
        if let Some(mut town) = shape.town {
            shape.town = None;
            let site = shape.at(town.x, town.z, lod).h;
            town.level = site.max(level + 0.012);
            if !town.is_endless() {
                for step in 0..12 {
                    let (s, c) = (step as f32 / 12.0 * TAU).sin_cos_det();
                    let (x, z) = (town.x + s * town.radius, town.z + c * town.radius);
                    uneven = uneven.max((shape.at(x, z, lod).h - town.level).abs());
                }
            }
            shape.town = Some(town);
        }
        let mut stand = shape.at(0.0, 0.02, lod).h.max(level);
        for step in 1..10 {
            let z = step as f32 * 0.06;
            for x in [-0.4_f32, 0.0, 0.4] {
                stand = stand.max(shape.at(x * z, z, lod).h);
            }
        }
        // A settlement is seen from a little above, or it is only a line.
        let over = |town: Town| town.level + town.z * 0.035;
        let site = shape.town.filter(|town| !town.is_endless());
        let eye = (stand + scene.eye).max(site.map_or(f32::MIN, over));
        let (mut sum, mut squares, mut wet, mut seen, mut near, mut buried) =
            (0.0, 0.0, 0.0, 0.0, 0.0_f32, 0.0_f32);
        for column in 0..COLUMNS {
            let across = ((column as f32 + 0.5) / COLUMNS as f32 * 2.0 - 1.0) * half;
            let mut top = -0.36_f32;
            for row in 0..ROWS {
                let z = 0.15 * (row as f32 / ROWS as f32 * 6.2).exp_det();
                let h = shape.at(across * z, z, lod).h;
                let slope = (h.max(level) - fall(z) - eye) / z;
                if slope > top {
                    let share = slope.min(0.0) - top.min(0.0);
                    seen += share;
                    if h < level {
                        wet += share;
                    }
                    if z < 1.6 {
                        near = near.max(slope);
                    }
                    top = slope;
                }
            }
            sum += top;
            squares += top * top;
            if let Some(town) = &shape.town {
                if town.radius < 50.0 && (across * town.z - town.x).abs() < town.radius {
                    // Nothing in front may hide the settlement.
                    for step in 1..12 {
                        let z = town.z * step as f32 / 13.0;
                        let line = (town.level - eye) / town.z;
                        let h = shape.at(across * z, z, lod).h;
                        buried = buried.max((h - eye) / z - line);
                    }
                }
            }
        }
        let count = COLUMNS as f32;
        let mean = sum / count;
        let spread = (squares / count - mean * mean).max(0.0).sqrt();
        let mut fault = (mean - 0.075).abs() * 6.0 + (0.045 - spread).max(0.0) * 14.0;
        fault += (near + 0.03).max(0.0) * 9.0 + buried * 12.0;
        // Ground that would have to be cut or raised far for a settlement.
        fault += (uneven - 0.05).max(0.0) * 9.0;
        if let Some(town) = &shape.town {
            let site = shape.at(town.x, town.z, lod).h;
            if site < level + 0.004 && town.radius < 50.0 {
                fault += 3.0;
            }
        }
        if let Some(wanted) = scene.water_share {
            fault += (wet / seen.max(1e-3) - wanted).abs() * 2.2;
        }
        if fault < best.0 {
            best = (fault, shape, eye);
        }
    }
    scene.shape = best.1;
    camera.eye = best.2;
}

/// Where the far end of the ground stands in a landscape, from the top.
pub(crate) fn horizon_share(size: RenderSize, deck: bool) -> f32 {
    Camera::new(size, deck).horizon / size.height as f32
}

/// Whether the sun over the landscape stands to the right of the viewer. What
/// a page lays over the picture is mirrored then.
pub fn surface_sun_is_right(profile: &PlanetVisualProfile) -> bool {
    let spec = GlobeFamily::of(profile).spec(profile, GlobePhase::Day.sun());
    scenes::of(profile, &spec).sun_side > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProfileSeedInput;

    #[test]
    fn tidal_settlements_see_a_low_sun_and_moons_have_no_skylight() {
        let view = |key| {
            Vista::new(
                &planet(key, 11),
                RenderSize {
                    width: 128,
                    height: 48,
                },
                SurfaceScene {
                    night: false,
                    development: 3,
                },
                1,
            )
        };
        for key in ["twilight-belt", "tidally-locked-eyeball"] {
            let built = view(key);
            assert!(built.scene.shape.town.is_some());
            assert!((0.05..0.06).contains(&built.sky.sun.y));
        }
        for &key in &crate::pictures::MOON_ARCHETYPES {
            let moon = view(key);
            assert!(!moon.sky.air.is_visible(), "{key}");
            assert!(moon.sky.ambient.dot(moon.sky.ambient) < 1e-6);
        }
    }

    #[test]
    fn abandoned_towers_are_ruins_until_their_quarter_is_rebuilt() {
        let city = planet("ecumenopolis", 6);
        let view = |development| {
            Vista::new(
                &city,
                RenderSize {
                    width: 128,
                    height: 48,
                },
                SurfaceScene {
                    night: false,
                    development,
                },
                1,
            )
        };
        let wild = view(0);
        let restored = view(MAX_DEVELOPMENT);
        let mut taller = 0;
        for i in 0..40 {
            let x = (i as f32 - 20.0) * 0.035;
            for j in 0..40 {
                let z = 1.2 + j as f32 * 0.035;
                if restored.blocks.top(x, z) > wild.blocks.top(x, z) + 0.01 {
                    taller += 1;
                }
            }
        }
        assert!(taller > 10, "only {taller} restored roof samples");
    }

    // Sample the landscape before lighting and post-processing. These are world
    // coordinates, so a change of exposure or display size cannot move a hill.
    #[test]
    fn familiar_landscapes_keep_their_hills_and_shores() {
        let size = RenderSize {
            width: 256,
            height: 96,
        };
        let lod = Lod {
            max_frequency: 64.0,
        };
        // A header names the world, camera origin and water level. Its five
        // rows give heights across the scene, nearest row first.
        let mut lines = include_str!("landscapes.txt").lines();
        let mut worlds = 0;
        while let Some(header) = lines.next() {
            let mut fields = header.split_whitespace();
            let key = fields.next().unwrap();
            let seed = fields.next().unwrap().parse().unwrap();
            let profile = planet(key, seed);
            let vista = Vista::new(&profile, size, SurfaceScene::default(), 1);
            let shape = &vista.scene.shape;
            let origin = (
                fields.next().unwrap().parse().unwrap(),
                fields.next().unwrap().parse().unwrap(),
            );
            assert_eq!(shape.origin, origin, "{header}");
            let water = match fields.next().unwrap() {
                "None" => None,
                value => Some(value.parse().unwrap()),
            };
            assert_eq!(shape.water, water, "{header}");
            for z in [0.25, 0.75, 1.5, 3.0, 6.0] {
                let mut row = lines.next().unwrap().split_whitespace();
                for across in [-0.75, -0.375, 0.0, 0.375, 0.75] {
                    let expected: f32 = row.next().unwrap().parse().unwrap();
                    let actual = shape.at(across * z, z, lod).h;
                    assert!(
                        (actual - expected).abs() < 0.0001,
                        "{header} across {across} at {z}: {actual} instead of {expected}"
                    );
                    if let Some(level) = water {
                        assert_eq!(actual < level, expected < level, "shore moved on {header}");
                    }
                }
                assert!(row.next().is_none());
            }
            worlds += 1;
        }
        assert_eq!(worlds, 6);
    }

    #[test]
    fn construction_moves_neither_the_land_nor_the_sun() {
        let size = RenderSize {
            width: 128,
            height: 48,
        };
        let mut right = 0;
        for key in ["earth-like", "mars-like", "exomoon", "venus-like"] {
            for seed in 0..10 {
                let planet = planet(key, seed);
                let view = |development| {
                    let scene = SurfaceScene {
                        night: false,
                        development,
                    };
                    Vista::new(&planet, size, scene, 1)
                };
                let wild = view(0);
                assert!(wild.scene.shape.town.is_none() && wild.blocks.is_empty());
                for stage in [1, 3, MAX_DEVELOPMENT] {
                    let built = view(stage);
                    assert!(built.scene.shape.town.is_some(), "{key} {seed} {stage}");
                    assert_eq!(built.scene.shape.origin, wild.scene.shape.origin);
                    assert_eq!(built.camera.eye, wild.camera.eye, "{key} {seed} {stage}");
                    let (a, b) = (built.sky.sun, wild.sky.sun);
                    assert_eq!((a.x, a.y, a.z), (b.x, b.y, b.z), "{key} {seed} {stage}");
                }
                assert_eq!(wild.sky.sun.x > 0.0, surface_sun_is_right(&planet));
                right += usize::from(wild.sky.sun.x > 0.0);
            }
        }
        assert!((8..=32).contains(&right), "{right} of 40 on the right");
    }

    #[test]
    fn no_type_of_planet_has_lamps_before_something_is_built() {
        let mut cities = 0;
        for key in crate::known_planet_archetype_keys() {
            let key = key.strip_prefix("catalog.archetype.").unwrap_or(key);
            for seed in 0..4 {
                let planet = planet(key, seed);
                let spec = GlobeFamily::of(&planet).spec(&planet, GlobePhase::Day.sun());
                // The strongest light of the settlement over the whole view.
                let burning = |development| {
                    let mut scene = scenes::of(&planet, &spec);
                    scene.build_up(development);
                    scene.shape.town.map(|town| {
                        let places = (0..400).map(|i| ((i % 20) as f32 - 9.5, (i / 20) as f32));
                        places.fold(0.0_f32, |most, (x, z)| most.max(town.lived_in(x * 0.2, z)))
                    })
                };
                match burning(0) {
                    None => {}
                    // Only an abandoned city stands before the player comes.
                    Some(light) => {
                        cities += 1;
                        assert_eq!(light, 0.0, "{key} {seed}");
                        assert_eq!(burning(1), Some(1.0), "{key} {seed}");
                    }
                }
            }
        }
        assert!(cities >= 4, "no city among the planets");
    }

    fn planet(key: &str, seed: u64) -> PlanetVisualProfile {
        PlanetVisualProfile::from_seed_input(
            ProfileSeedInput::new(seed).with_archetype_key(format!("catalog.archetype.{key}")),
        )
    }

    #[test]
    fn camera_widens_with_the_picture_and_looks_up_and_down_in_tall_ones() {
        let camera = |width, height| Camera::new(RenderSize { width, height }, false);
        let (wide, square, tall) = (camera(1920, 720), camera(800, 800), camera(720, 1280));
        let across = |c: &Camera| c.across(c.width as f32);
        assert!(across(&wide) > across(&square) && across(&square) > across(&tall));
        assert!(tall.slope(0.0) > square.slope(0.0) && square.slope(0.0) > wide.slope(0.0));
    }

    #[test]
    fn air_takes_blue_first_and_more_with_distance() {
        let spec = GlobeFamily::Temperate.spec(&planet("earth-like", 3), GlobePhase::Day.sun());
        let air = Air::of(&spec.air, 1.0);
        let (near, far) = (air.clear(5.0, 0.0), air.clear(40.0, 0.0));
        assert!(near.x > near.z && far.x > far.z);
        assert!(far.x < near.x && far.z < near.z && far.z >= 0.0 && near.x < 1.0);
    }

    #[test]
    fn fast_logarithm_is_close() {
        for x in [0.004_f32, 0.3, 1.0, 1.7, 42.0, 9000.0] {
            assert!((ln_fast(x) - x.ln_det()).abs() < 2e-4, "{x}");
        }
    }
}
