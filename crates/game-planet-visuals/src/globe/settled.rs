//! Lights at night are those of the player's colony (IMG-017), and people live
//! only on dry land without ice.

use super::clouds::CloudField;
use super::noise::Lod;
use super::{to_sphere, Colony, Globe, GlobePhase, GlobeScene, View};
use crate::{PlanetVisualProfile, ProfileSeedInput, MAX_DEVELOPMENT};

#[test]
fn lights_shine_only_on_dry_land_without_ice() {
    let mut lit = 0;
    for archetype in ["temperate-continents", "earth-like", "global-ocean"] {
        for seed in 1..=8 {
            let profile = PlanetVisualProfile::from_seed_input(
                ProfileSeedInput::new(seed)
                    .with_archetype_key(format!("catalog.archetype.{archetype}")),
            );
            let view = View {
                width: 200,
                height: 200,
                centre: (100.0, 100.0),
                radius: 90.0,
                scale: 1,
            };
            let scene = |development| GlobeScene {
                phase: GlobePhase::Night,
                development,
            };
            let globe = Globe::new(&profile, view, scene(MAX_DEVELOPMENT), 1);
            let field = CloudField::new(globe.spec.clouds, globe.seed, globe.time_days);
            let pose = globe.portrait(&field);
            let colony = Colony::new(&globe, &pose, globe.sun);
            let empty = Globe::new(&profile, view, scene(0), 1);
            let nobody = Colony::new(&empty, &pose, empty.sun);
            let lod = Lod {
                max_frequency: 100.0,
            };
            for row in 0..90 {
                for column in 0..90 {
                    let x = (column as f32 + 0.5) / 45.0 - 1.0;
                    let y = 1.0 - (row as f32 + 0.5) / 45.0;
                    if x * x + y * y > 0.95 {
                        continue;
                    }
                    let p = pose.object(to_sphere(x, y));
                    let surface = &globe.spec.surface;
                    let ground = surface.material(p, &surface.relief(p, lod), 0.0, lod);
                    let wild = globe.spec.uninhabitable(&ground);
                    let light = |of: &Colony| of.light(p, wild, 1.0, 0.0, lod).x;
                    assert_eq!(light(&nobody), 0.0, "{archetype} {seed}: nobody lives here");
                    if light(&colony) > 0.05 {
                        lit += 1;
                        let pale = ground.albedo.x.min(ground.albedo.y).min(ground.albedo.z);
                        assert!(
                            ground.water < 0.95 && pale < 0.65,
                            "{archetype} {seed}: light on water {} or ice {pale}",
                            ground.water
                        );
                    }
                }
            }
        }
    }
    assert!(
        lit > 500,
        "only {lit} lit places, too few to prove anything"
    );
}
