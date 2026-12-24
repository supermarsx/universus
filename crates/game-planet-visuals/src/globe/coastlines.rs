//! Players know their planet by its continents. This compares the visible side
//! of a few fixed planets with maps drawn by renderer version 36.

use super::clouds::CloudField;
use super::noise::Lod;
use super::{to_sphere, Globe, GlobePhase, View};
use crate::{PlanetVisualProfile, ProfileSeedInput};

const PLANETS: [(&str, u64); 5] = [
    ("earth-like", 3),
    ("earth-like", 11),
    ("temperate-continents", 24),
    ("global-ocean", 7),
    ("ammonia-world", 5),
];

/// Land `#` and sea `.` as the player sees them, north at the top.
fn map(archetype: &str, seed: u64) -> String {
    const ROWS: usize = 20;
    const COLUMNS: usize = 40;
    let profile = PlanetVisualProfile::from_seed_input(
        ProfileSeedInput::new(seed).with_archetype_key(format!("catalog.archetype.{archetype}")),
    );
    let view = View {
        width: 64,
        height: 64,
        centre: (32.0, 32.0),
        radius: 30.0,
        scale: 1,
    };
    let globe = Globe::new(&profile, view, GlobePhase::Day.into(), 1);
    let field = CloudField::new(globe.spec.clouds, globe.seed, globe.time_days);
    let pose = globe.portrait(&field);
    let lod = Lod {
        max_frequency: 24.0,
    };
    let mut drawn = format!("{archetype} {seed}\n");
    for row in 0..ROWS {
        let y = 1.0 - (row as f32 + 0.5) / ROWS as f32 * 2.0;
        let mut line = String::new();
        for column in 0..COLUMNS {
            let x = (column as f32 + 0.5) / COLUMNS as f32 * 2.0 - 1.0;
            line.push(if x * x + y * y > 0.98 {
                ' '
            } else if globe.spec.surface.land(pose.object(to_sphere(x, y)), lod) > 0.5 {
                '#'
            } else {
                '.'
            });
        }
        drawn.push_str(line.trim_end());
        drawn.push('\n');
    }
    drawn
}

#[test]
fn coastlines_stay_as_version_36_drew_them() {
    let drawn: String = PLANETS.map(|(key, seed)| map(key, seed)).concat();
    for (key, seed) in PLANETS {
        let one = map(key, seed);
        assert!(
            one.contains('#') && one.contains('.'),
            "{key} {seed} needs land and sea to prove anything:\n{one}"
        );
    }
    let known = include_str!("coastlines.txt").replace('\r', "");
    assert!(
        drawn == known,
        "continents moved; players would not know their planets again. Drawn now:\n{drawn}"
    );
}
