//! Colours of ground, buildings, cloud tops and water.

use super::land::Ground;
use super::scenes::{Cover, Scene};
use super::town::{on_street, street_light, Block, PLOT};
use super::Face;
use crate::globe::det::Det;
use crate::globe::families::hex;
use crate::globe::noise::{exp_fast, fbm, floor_i, hash_cell, hash_unit3, noise, Lod};
use crate::math::{clamp01, smoothstep, Vec3};

#[derive(Debug, Clone, Copy)]
pub(super) struct Paint {
    pub(super) albedo: Vec3,
    pub(super) glow: Vec3,
    /// Strength and sharpness of reflections.
    pub(super) gloss: f32,
    pub(super) rough: f32,
    /// 1 for foliage and other loose, translucent matter.
    pub(super) soft: f32,
}

impl Scene {
    pub(super) fn paint(
        &self,
        place: Vec3,
        ground: &Ground,
        normal: Vec3,
        steep: f32,
        lod: Lod,
        lamps: f32,
    ) -> Paint {
        let shape = &self.shape;
        let cover = &self.cover;
        let p = shape.point(place.x, place.z);
        if shape.deck {
            return self.paint_cloud(p, ground, lod);
        }
        if ground.built > 0.0 {
            return self.paint_dome(place, ground, lod, lamps);
        }
        let s = shape.seed;
        let t = &cover.tints;
        let regions = fbm(p, 0.23, 8, 0.55, s ^ 0x80, lod);
        let patches = fbm(p, 3.1, 7, 0.56, s ^ 0x81, lod);
        let grain = fbm(p, 55.0, 6, 0.62, s ^ 0x82, lod);
        let h = place.y;

        let mut colour = t
            .ground
            .lerp(t.pale, clamp01(0.30 + regions * 0.9 + patches * 0.35));
        colour = colour.lerp(
            t.dark,
            smoothstep(0.02, 0.62, patches * 0.55 - regions * 0.75) * 0.60,
        );
        // Rock breaks through where soil cannot hold.
        let leaves = smoothstep(0.05, 0.45, ground.trees);
        let cliff = smoothstep(0.42, 0.95, steep + patches * 0.22 + grain * 0.10) * (1.0 - leaves);
        let bed = h * (22.0 + cover.strata * 16.0) + regions * 2.2 + patches * 0.35;
        let layer = noise(Vec3::new(bed, 1.7, regions), s ^ 0x83)
            + noise(Vec3::new(bed * 3.3, 5.1, regions), s ^ 0x84) * 0.5;
        let rock = t.rock * (0.92 + layer * 0.42 * cover.strata);
        let rock = rock.lerp(t.pale, clamp01(layer) * 0.45 * cover.strata);
        colour = colour.lerp(rock, cliff * 0.88);
        colour = colour.lerp(
            t.accent * 0.8,
            clamp01(patches - 0.12) * 0.32 * (1.0 - cliff * 0.4),
        );
        let mut soft = 0.0;
        let mut gloss = 0.0;
        let mut rough = 40.0;

        if ground.sand > 0.0 {
            let sand = t
                .pale
                .lerp(t.ground, clamp01(0.42 + patches * 0.35 + steep * 0.5));
            colour = colour.lerp(sand, ground.sand * (1.0 - cliff * 0.5) * 0.92);
        }
        let shore = shape.water.map_or(9.0, |level| h - level);
        if cover.green > 0.0 {
            let high = smoothstep(shape.tree_line + 0.55, shape.tree_line, h + patches * 0.10);
            let damp = 0.50 + regions * 0.55 + patches * 0.30;
            let grass = smoothstep(0.62 - cover.green * 0.62, 0.92 - cover.green * 0.40, damp)
                * high
                * (1.0 - cliff)
                * smoothstep(0.003, 0.012, shore);
            let blade = t.grass.lerp(t.plant, clamp01(0.42 - patches * 0.8));
            let blade = blade.lerp(t.ground, clamp01(patches * 0.7 + grain * 0.25) * 0.5);
            colour = colour.lerp(blade * 0.92, grass * 0.92);
            soft = grass * 0.35;
            if leaves > 0.0 {
                let hue = ground.tone;
                let plain = (t.plant.x + t.plant.y + t.plant.z) / 3.0;
                let crown = t.plant.lerp(Vec3::splat(plain), 0.18) * (0.75 + hue * 0.70);
                let crown = crown.lerp(t.grass, clamp01(hue - 0.30) * 0.80);
                colour = colour.lerp(crown * (1.0 + grain * 0.35), leaves * (1.0 - cliff * 0.35));
                soft = soft.max(leaves);
            }
        }
        // A strip of beach, wet and dark at the water's edge.
        let beach = smoothstep(0.013, 0.004, shore + patches * 0.004);
        if beach > 0.0 {
            colour = colour.lerp(t.pale.lerp(t.ground, 0.35), beach * 0.75 * (1.0 - cliff));
            let wet = smoothstep(0.0035, 0.0005, shore);
            colour = colour * (1.0 - wet * 0.45);
            gloss = wet * 0.35;
        }
        if shape.craters > 0.0 {
            colour = colour.lerp(t.pale * 1.18, ground.tone * 0.45);
        }
        colour = colour * (1.0 + grain * 0.24 + patches * 0.08);

        let cold =
            h + patches * 0.17 + grain * 0.03 + regions * 0.16 + normal.z * 0.05 - cover.snow_line;
        let lie = 1.0 - smoothstep(0.62, 1.15, steep + grain * 0.10);
        let snow = smoothstep(-0.02, 0.045, cold) * lie;
        if snow > 0.0 {
            let fresh = t.snow * (0.95 + grain * 0.05);
            let ice = t.snow.lerp(
                t.shelf,
                clamp01(0.10 - patches * 0.9 - regions * 0.4) * cover.sparkle,
            );
            colour = colour.lerp(fresh.lerp(ice, 0.75), snow * 0.97);
            soft *= 1.0 - snow;
            soft = soft.max(snow * 0.45);
        }
        if cover.sparkle > 0.0 {
            // Blue ice, or crystal faces, on bare slopes.
            let bare = cliff * cover.sparkle;
            colour = colour.lerp(t.shelf, bare * 0.42);
            gloss = gloss.max(bare * 0.35 + snow * 0.05);
            rough = 90.0;
        }

        let mut glow = Vec3::ZERO;
        if ground.crack > 0.0 {
            if cover.lava > 0.0 {
                let province = clamp01(0.60 + noise(p * 0.33, s ^ 0x85) * 1.1);
                // Little lava fills only the bottom of the cracks.
                let brim = smoothstep(0.55 * (1.0 - cover.lava), 1.0, ground.crack);
                let heat = ground.crack.min(brim * 1.15)
                    * clamp01(province * (0.35 + 0.65 * cover.lava) + patches * 0.35);
                let fire = hex(0xFF3A0A).lerp(hex(0xFFB648), heat.sq());
                glow += fire * (heat.sq() * 4.2);
                glow += hex(0xFF3A0A) * (heat * 0.18);
                colour = colour * (1.0 - ground.crack * 0.7);
            } else {
                colour = colour.lerp(t.deep, ground.crack * 0.72);
            }
        }
        if let Some(town) = &shape.town {
            let d = ((place.x - town.x).sq() + (place.z - town.z).sq()).sqrt() / town.radius;
            if d < 1.0 && shore > 0.002 {
                let paved = smoothstep(1.0, 0.8, d);
                let grey = Vec3::splat(0.15 + noise(p * 14.0, s ^ 0x86) * 0.03);
                // Streets end at a quay. Low spits between water carry none.
                let quay = smoothstep(0.011, 0.015, shore);
                let road = f32::from(u8::from(!town.domes && on_street(place))) * quay;
                let grey = grey.lerp(Vec3::new(0.085, 0.088, 0.095), road);
                colour = colour.lerp(grey, paved * (0.55 + 0.35 * road));
                let core = exp_fast(-d * d * 2.4);
                let lane = if town.domes {
                    0.25
                } else {
                    street_light(place) * (0.25 + 0.75 * quay)
                };
                let lamps = lamps * town.lived_in(place.x, place.z);
                glow += Vec3::new(1.0, 0.62, 0.30) * (lamps * paved * lane * (0.25 + core * 0.75));
            }
        }
        Paint {
            albedo: Vec3::new(clamp01(colour.x), clamp01(colour.y), clamp01(colour.z)),
            glow,
            gloss,
            rough,
            soft,
        }
    }

    /// Ribbed pressure domes with a band of lit windows near the foot.
    fn paint_dome(&self, place: Vec3, ground: &Ground, lod: Lod, lamps: f32) -> Paint {
        let s = self.shape.seed;
        let rib = noise(Vec3::new(place.x * 260.0, 2.0, place.z * 260.0), s ^ 0x90);
        let band = smoothstep(0.0030, 0.0016, (ground.storey - 0.0048).abs());
        Paint {
            albedo: Vec3::new(0.60, 0.62, 0.65) * (0.95 + rib * 0.10 * lod.weight(260.0)),
            glow: Vec3::new(0.70, 0.90, 1.0) * (lamps * 2.2 * band),
            gloss: 0.35,
            rough: 60.0,
            soft: 0.0,
        }
    }

    pub(super) fn paint_block(
        &self,
        place: Vec3,
        block: &Block,
        face: Face,
        lod: Lod,
        lamps: f32,
    ) -> Paint {
        let tone = block.tone;
        // A negative tone marks windowless flight hardware. Burnished
        // skin catches skylight, with a guide strip on the docking ring.
        if self.shape.deck && tone < 0.0 {
            let seam = noise(place * 91.0, self.shape.seed ^ 0xA1) * 0.055;
            let alloy = Vec3::new(0.58, 0.71, 0.81) * (0.32 - tone * 0.55 + seam);
            let strip = tone < -0.91 && face != Face::Roof;
            return Paint {
                albedo: alloy,
                gloss: 0.78,
                rough: 40.0,
                soft: 0.0,
                glow: if strip {
                    Vec3::new(0.32, 0.72, 1.0) * lamps * 0.18
                } else {
                    Vec3::ZERO
                },
            };
        }
        let s = self.shape.seed;
        // Boxes of one tower share their plan, colours and habits.
        let (mid_x, mid_z) = (
            (block.left + block.right) * 0.5,
            (block.front + block.back) * 0.5,
        );
        // A house is lived in as a whole or not at all.
        let lived_in = self
            .shape
            .town
            .map_or(1.0, |town| town.lived_in(mid_x, mid_z));
        let house = hash_cell(floor_i(mid_x / PLOT), 7, floor_i(mid_z / PLOT), s ^ 0x93);
        let habits = hash_unit3(house);
        let plan = hash_unit3(house.wrapping_mul(0x5851_F42D) ^ (house >> 7));
        let pixel = 0.42 / lod.max_frequency;
        let (width, tall) = (block.right - block.left, block.top - block.foot);
        if width < 0.004 && block.back - block.front < 0.004 {
            // Masts are steel with a red lamp on top.
            let tip = smoothstep(0.006 + pixel * 2.0, 0.0, block.top - place.y);
            return Paint {
                albedo: Vec3::splat(0.38),
                glow: Vec3::new(1.0, 0.12, 0.06) * (tip * lamps * lived_in * 9.0),
                gloss: 0.2,
                rough: 60.0,
                soft: 0.0,
            };
        }
        let cladding = [
            Vec3::new(0.66, 0.67, 0.68),
            Vec3::new(0.40, 0.45, 0.51),
            Vec3::new(0.47, 0.34, 0.23),
            Vec3::new(0.24, 0.26, 0.29),
            Vec3::new(0.58, 0.51, 0.42),
            Vec3::new(0.60, 0.62, 0.62),
        ][((plan.x * 6.0) as usize).min(5)]
            * (0.90 + 0.20 * tone);
        // Long-unoccupied facades have empty window bays, exposed rust
        // and broad runs of lichen. Neither glass nor a lamp survives.
        if lived_in == 0.0 {
            let scale = noise(place * 27.0, s ^ 0xD4);
            let stains = noise(
                Vec3::new(place.x * 91.0, place.y * 8.0, place.z * 91.0),
                s ^ 0xD5,
            );
            let stone = cladding.lerp(Vec3::new(0.37, 0.22, 0.12), clamp01(0.48 + stains));
            let moss = smoothstep(0.02, 0.47, scale + stains * 0.24);
            let course = (place.y - block.foot) / 0.006;
            let void = if face == Face::Roof {
                0.0
            } else {
                (0.32 + 0.30 * (course - floor_i(course) as f32) + scale * 0.27).clamp(0.0, 0.92)
            };
            return Paint {
                albedo: stone.lerp(Vec3::new(0.14, 0.20, 0.09), moss) * (0.70 - void * 0.66),
                glow: Vec3::ZERO,
                gloss: 0.0,
                rough: 1.0,
                soft: 0.0,
            };
        }
        if face == Face::Roof {
            // Plant rooms and gravel, with a pale parapet around them.
            let edge = (place.x - block.left)
                .min(block.right - place.x)
                .min((place.z - block.front).min(block.back - place.z));
            let rim = smoothstep(0.0025, 0.0015, edge) * lod.weight(180.0);
            let gear = noise(place * 160.0, s ^ 0x94) * 0.10 * lod.weight(160.0);
            return Paint {
                albedo: Vec3::splat(0.24 + tone * 0.14 + gear).lerp(cladding, rim),
                glow: Vec3::ZERO,
                gloss: 0.0,
                rough: 1.0,
                soft: 0.0,
            };
        }
        const FLOOR: f32 = 0.0042;
        const BAY: f32 = 0.0050;
        let height = place.y - block.foot;
        let along = if block.round {
            // Length of the arc, near enough.
            let u = ((place.x - mid_x) / (width * 0.5)).clamp(-1.0, 1.0);
            let u2 = u * u;
            (1.0 + u * (1.0 + u2 * (0.1667 + u2 * 0.40))) * width * 0.5
        } else if face == Face::Side {
            place.z - block.front
        } else {
            place.x - block.left
        };
        let (floors, bays) = (height / FLOOR, along / BAY);
        let (row, bay) = (floor_i(floors), floor_i(bays));
        let (fy, fx) = (floors - row as f32, bays - bay as f32);
        let on = |yes: bool| f32::from(u8::from(yes));
        // Four ways to dress a wall: curtain of glass, ribbons, single
        // windows, tall strips between fins. Low houses have windows.
        let high = tall > 0.045;
        let (pane, mean) = match (plan.y * if high { 4.0 } else { 1.6 }) as u32 {
            0 if high => (on(fy > 0.10 && fx > 0.07), 0.84),
            1 => (on(fy > 0.38), 0.62),
            2 | 0 => (
                on((0.24..0.78).contains(&fy) && (0.18..0.82).contains(&fx)),
                0.35,
            ),
            _ => (on(fx > 0.42), 0.58),
        };
        let pane = mean + (pane - mean) * lod.weight(1.2 / FLOOR);
        // The frame of the building, large enough to be seen from afar: belts
        // between groups of storeys, ribs between groups of bays, a solid
        // base and crown, and corners.
        let belts = 6.0 + (plan.z * 5.0).floor();
        let ribs = 3.0 + (habits.y * 3.0).floor();
        let part = |at: f32, every: f32, share: f32| {
            let turns = at / every;
            let f = turns - floor_i(turns) as f32;
            let sharp = on(f < share);
            share + (sharp - share) * lod.weight(0.35 / (every * share))
        };
        let belt = part(height, FLOOR * belts, 1.1 / belts);
        let rib = part(along, BAY * ribs, 0.8 / ribs) * on(high);
        let crown = on(block.top - place.y < FLOOR * if high { 2.0 } else { 0.7 });
        let frame = belt.max(rib * 0.85).max(crown);
        let pane = pane * (1.0 - frame);
        // Far away, lit windows stay sharp points among dark ones: the pattern
        // is coarser there, and never finer than a pixel.
        let mut step = 1;
        while FLOOR * (step as f32) < pixel && step < 64 {
            step *= 2;
        }
        let own = floor_i(block.left * 991.0) ^ floor_i(block.front * 613.0);
        let window = hash_cell(bay.div_euclid(step), row.div_euclid(step), own, s ^ 0x91);
        let chance = hash_unit3(window);
        let storey = hash_unit3(hash_cell(own, row.div_euclid(5), 3, s ^ 0x92));
        let busy = 0.08 + 0.26 * habits.x;
        let lit = on(chance.x < busy) * (0.35 + 1.15 * chance.y.sq());
        let light = pane * (lit + 0.015);
        let warm = Vec3::new(1.0, 0.70, 0.38).lerp(
            Vec3::new(0.75, 0.88, 1.0),
            clamp01(storey.y * 0.7 + chance.z * 0.9 - 0.7),
        );
        let mut glow = warm * (lamps * 2.4 * light);
        if high && habits.z > 0.45 && tall > width * 1.3 {
            // A line of light up one corner, and one under the crown.
            let hue = [
                Vec3::new(0.25, 0.85, 1.0),
                Vec3::new(1.0, 0.62, 0.22),
                Vec3::new(0.55, 0.75, 1.0),
            ][((plan.z * 3.0) as usize).min(2)];
            let line = |off: f32| {
                let half = 0.0012_f32;
                clamp01((half + pixel * 0.5 - off.abs()) / pixel) * (half * 2.0 / pixel).min(1.0)
            };
            let up = line(along - width * if habits.y > 0.5 { 0.07 } else { 0.93 });
            let cap = line(block.top - place.y - FLOOR * 2.2);
            glow += hue * (if lamps > 0.1 { 0.11 } else { 0.25 } * up.max(cap));
        }
        // Panels differ a little, and rain darkens the foot.
        let panel = hash_unit3(hash_cell(
            bay.div_euclid(2),
            row.div_euclid(3),
            own,
            s ^ 0x95,
        ));
        let worn = 0.93 + 0.14 * panel.x * lod.weight(0.4 / FLOOR);
        let wall = cladding * (worn * if crown > 0.0 { 1.08 } else { 1.0 });
        let glass = Vec3::new(0.07, 0.10, 0.14).lerp(cladding * 0.35, 0.25);
        let metal = if plan.x < 0.17 { 0.05 } else { 0.22 };
        Paint {
            albedo: wall.lerp(glass, pane * 0.92),
            glow: glow * lived_in,
            gloss: pane * 0.85 + (1.0 - pane) * metal,
            rough: 120.0,
            soft: 0.0,
        }
    }

    pub(super) fn paint_cloud(&self, p: Vec3, ground: &Ground, lod: Lod) -> Paint {
        let t = &self.cover.tints;
        let s = self.shape.seed;
        let streaks = fbm(
            Vec3::new(p.x * 0.25, 1.0, p.z),
            0.30,
            6,
            0.55,
            s ^ 0xA0,
            lod,
        );
        let mut colour = t.ground.lerp(
            t.pale,
            clamp01(0.25 + ground.tone * 0.5 + ground.belt * 0.6),
        );
        colour = colour.lerp(
            t.dark,
            smoothstep(0.55, 0.05, ground.tone + streaks * 0.35) * 0.65,
        );
        // Gaps show the warmer, darker deck below.
        let deep = smoothstep(-0.10, -1.15, ground.h);
        colour = colour.lerp(t.rock, deep * 0.75);
        let mut glow = Vec3::ZERO;
        if self.cover.lava > 0.0 {
            let heat = clamp01(deep * 1.1 + smoothstep(0.35, 0.0, ground.tone) * 0.4);
            glow = hex(0xFF5A1E).lerp(hex(0xFFB060), heat) * (heat.sq() * 1.1 * self.cover.lava);
        }
        Paint {
            albedo: colour * (1.0 + streaks * 0.10),
            glow,
            gloss: 0.0,
            rough: 1.0,
            soft: 1.0,
        }
    }

    pub(super) fn water_colour(&self, place: Vec3, depth: f32, shore: f32, lod: Lod) -> Vec3 {
        let Cover {
            tints: t, waves, ..
        } = &self.cover;
        let p = self.shape.point(place.x, place.z);
        let currents = fbm(p, 0.8, 5, 0.55, self.shape.seed ^ 0xB0, lod);
        let shallow = exp_fast(-depth * 95.0);
        let shelf = exp_fast(-depth * 24.0);
        let mut colour = t.deep * (0.95 + currents * 0.25);
        colour = colour.lerp(t.shelf * 0.62, shelf * 0.60);
        colour = colour.lerp(t.shelf.lerp(t.pale, 0.35), shallow * 0.40);
        if *waves > 0.05 {
            // Foam in ragged lines along the shore.
            let edge = shore + fbm(p, 21.0, 4, 0.6, self.shape.seed ^ 0xB1, lod) * 0.010;
            let surf = smoothstep(0.0040, 0.0008, (edge - 0.0025).abs())
                + smoothstep(0.0025, 0.0004, (edge - 0.0135).abs()) * 0.45;
            colour = colour.lerp(Vec3::splat(0.80), clamp01(surf) * 0.65 * waves);
        }
        colour
    }

    /// Tilt of the water surface, and the roughness of what is too fine to see.
    pub(super) fn waves(&self, place: Vec3, depth: f32, lod: Lod) -> ((f32, f32), f32) {
        let s = self.shape.seed;
        let strength = self.cover.waves * (0.35 + 0.65 * smoothstep(0.0, 0.02, depth));
        let p = self.shape.point(place.x, place.z);
        let gust = 0.65 + 0.7 * clamp01(0.5 + noise(p * 0.8, s ^ 0xB4));
        let (mut tx, mut tz, mut lost) = (0.0, 0.0, 0.0);
        for (index, (frequency, tilt)) in [
            (9.0_f32, 0.020_f32),
            (31.0, 0.032),
            (105.0, 0.042),
            (380.0, 0.050),
        ]
        .into_iter()
        .enumerate()
        {
            let resolved = lod.weight(frequency * 1.4);
            // Crests run across the wind.
            let q = Vec3::new(p.x * 0.55 + p.z * 0.3, 0.3, p.z) * frequency;
            if resolved > 0.0 {
                let seed = s ^ (0xC0 + index as u32 * 2);
                tx += noise(q, seed) * tilt * 0.7 * resolved;
                tz += noise(q, seed ^ 1) * tilt * resolved;
            }
            lost += (tilt * (1.0 - resolved)).sq();
        }
        let scale = strength * gust;
        let rough = (0.035_f32.sq() + lost * 3.2 * scale * scale).sqrt();
        ((tx * scale, tz * scale), rough.clamp(0.03, 0.30))
    }
}
