//! The five resources as things one could pick up.

use crate::material::{armour, frame, glass, gold, graphite, light, steel, Material, Pattern};
use crate::math::{v3, V3};
use crate::render::Model;
use crate::shape::{ball, bar, block, crystal, faceted, pipe, rock, rod, section, solid, torus};

/// Three cast bars, one across the others.
pub fn metal() -> Model {
    let mut m = Model::default();
    let cast = |y: f32| {
        faceted(&[
            section(-0.62, y, 0.150, 0.215, 0.22),
            section(-0.54, y, 0.175, 0.255, 0.16),
            section(0.54, y, 0.175, 0.255, 0.16),
            section(0.62, y, 0.150, 0.215, 0.22),
        ])
    };
    let iron = steel().tinted(0.60, 0.62, 0.66).rough(0.30);
    for z in [-0.29, 0.29] {
        m.add(solid(
            iron,
            [
                cast(0.0).at(0.0, 0.0, z),
                block(0.34, 0.03, 0.11, 0.012).at(0.0, 0.185, z).cut(),
            ],
        ));
    }
    m.add(solid(
        iron.tinted(0.72, 0.73, 0.76),
        [
            cast(0.0).ry(68.0).at(0.02, 0.355, 0.0),
            block(0.34, 0.03, 0.11, 0.012)
                .ry(68.0)
                .at(0.02, 0.540, 0.0)
                .cut(),
        ],
    ));
    m
}

fn gem(colour: V3) -> Material {
    Material {
        colour,
        second: colour,
        metal: 0.0,
        rough: 0.06,
        // A breath of light from within, so that no facet is ever black.
        glow: colour * colour * 0.10,
        pattern: Pattern::Clear,
    }
}

/// A cluster of clear blue crystals on a piece of rock.
pub fn crystals() -> Model {
    let mut m = Model::default();
    let blue = v3(0.10, 0.42, 0.95);
    for (x, y, z, lean, turn, radius, half, tone) in [
        (0.0, 0.30, 0.0, 4.0, 0.0, 0.200, 0.36, 1.0),
        (-0.27, 0.10, 0.10, 28.0, 20.0, 0.140, 0.24, 1.15),
        (0.28, 0.12, 0.07, -26.0, -25.0, 0.145, 0.27, 0.85),
        (0.11, 0.00, 0.29, -14.0, -80.0, 0.105, 0.17, 1.3),
        (-0.13, 0.02, -0.25, 14.0, 80.0, 0.120, 0.25, 0.8),
    ] {
        m.add(solid(
            gem(blue * tone),
            [crystal(radius, half, radius * 1.5, 6)
                .up()
                .rz(lean)
                .ry(turn)
                .at(x, y, z)],
        ));
    }
    m.add(solid(
        crate::material::stone()
            .tinted(0.10, 0.11, 0.14)
            .second(0.22, 0.24, 0.29),
        [rock(0.52, 0.19, 0.42, 0.10, 3.0).at(0.0, -0.27, 0.0)],
    ));
    m
}

/// A pressure flask with a window onto the glowing green liquid.
pub fn deuterium() -> Model {
    let mut m = Model::default();
    let green = v3(0.10, 0.90, 0.52);
    m.add(solid(
        light(0.05, green.y, 0.42).pattern(Pattern::Core),
        [rod(0.300, 0.46, 0.05).up()],
    ));
    m.add(solid(
        armour(0.16).tinted(0.66, 0.70, 0.73),
        [
            rod(0.36, 0.13, 0.05).up().at(0.0, 0.52, 0.0),
            rod(0.36, 0.13, 0.05).up().at(0.0, -0.52, 0.0),
        ],
    ));
    m.add(
        solid(
            frame(0.2),
            [rod(0.032, 0.44, 0.008).up().at(0.0, 0.0, 0.335)],
        )
        .around_from(5, 1, 36.0),
    );
    m.add(solid(steel(), [torus(0.325, 0.022).up().at(0.0, -0.16, 0.0)]).row(2, 0.0, 0.32, 0.0));
    m.add(solid(
        steel(),
        [
            rod(0.10, 0.07, 0.015).up().at(0.0, 0.70, 0.0),
            torus(0.12, 0.022).up().at(0.0, 0.79, 0.0),
            bar(v3(-0.11, 0.79, 0.0), v3(0.11, 0.79, 0.0), 0.014),
        ],
    ));
    m
}

/// A bright core between the poles of a holder.
pub fn energy() -> Model {
    let mut m = Model::default();
    let warm = v3(1.0, 0.70, 0.12);
    m.add(solid(
        light(1.9, 0.72, 0.045).pattern(Pattern::Core),
        [ball(0.270)],
    ));
    m.lamp(v3(0.0, 0.0, 0.0), 0.275, warm * 0.30).always();
    for y in [-1.0, 1.0] {
        m.add(solid(
            armour(0.14).tinted(0.60, 0.63, 0.67),
            [
                crate::shape::cone(0.46, 0.25, 0.11, 0.03)
                    .rz(-90.0 * y)
                    .at(0.0, y * 0.58, 0.0),
                rod(0.17, 0.05, 0.0).up().at(0.0, y * 0.46, 0.0).cut(),
            ],
        ));
        m.add(solid(
            gold(),
            [torus(0.225, 0.030).up().at(0.0, y * 0.45, 0.0)],
        ));
    }
    m.add(
        solid(
            graphite(),
            [bar(v3(0.0, -0.55, 0.42), v3(0.0, 0.55, 0.42), 0.040)],
        )
        .around_from(3, 1, 60.0),
    );
    // Sparks from pole to pole.
    for (a, b) in [
        (v3(-0.10, 0.45, 0.10), v3(-0.30, 0.10, 0.14)),
        (v3(-0.30, 0.10, 0.14), v3(-0.22, -0.16, 0.20)),
        (v3(-0.22, -0.16, 0.20), v3(-0.12, -0.45, 0.10)),
        (v3(0.12, 0.45, 0.10), v3(0.27, 0.20, 0.15)),
        (v3(0.27, 0.20, 0.15), v3(0.32, -0.12, 0.12)),
        (v3(0.32, -0.12, 0.12), v3(0.13, -0.45, 0.08)),
    ] {
        m.beam(a, b, (0.014, 0.014), v3(1.0, 0.72, 0.25));
    }
    m
}

/// A black ball that bends violet light about itself, held by a cage.
pub fn dark_matter() -> Model {
    let mut m = Model::default();
    m.add(solid(
        glass().tinted(0.004, 0.002, 0.008).rough(0.12),
        [ball(0.36)],
    ));
    let violet = v3(0.62, 0.22, 1.0);
    m.add(solid(
        light(0.42, 0.07, 1.05).pattern(Pattern::Core),
        [pipe(0.62, 0.19, 0.012, 0.006).up().rz(16.0).rx(14.0)],
    ));
    m.add(solid(
        light(violet.x * 3.0, violet.y * 3.0, violet.z * 3.0),
        [torus(0.385, 0.012).up().rz(16.0).rx(14.0)],
    ));
    m.lamp(v3(0.0, 0.10, 0.52), 0.02, violet * 0.10).always();
    // Two hoops that cross at the poles.
    for turn in [35.0, 125.0] {
        m.add(solid(
            steel().tinted(0.42, 0.40, 0.48),
            [pipe(0.80, 0.055, 0.045, 0.014).ry(turn)],
        ));
    }
    m.add(solid(
        frame(0.1),
        [
            rod(0.13, 0.055, 0.02).up().at(0.0, 0.78, 0.0),
            rod(0.13, 0.055, 0.02).up().at(0.0, -0.78, 0.0),
        ],
    ));
    m
}
