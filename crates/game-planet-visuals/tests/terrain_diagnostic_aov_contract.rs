use game_planet_visuals::{
    PlanetRenderer, PlanetVisualProfile, ProfileSeedInput, RenderSize, TerrainDiagnosticAov,
};

const SIZE: RenderSize = RenderSize {
    width: 320,
    height: 180,
};

#[test]
fn layers_agree_with_each_other_and_edges_are_smoothed() {
    let renderer = PlanetRenderer::new(PlanetVisualProfile::from_seed_input(
        ProfileSeedInput::new(0x5EED_1208_0001).with_archetype_key("catalog.archetype.earth-like"),
    ));
    let layer = |aov| renderer.render_terrain_diagnostic_aov(SIZE, aov, false);
    let distance = layer(TerrainDiagnosticAov::Distance);
    let mirror = layer(TerrainDiagnosticAov::WaterMirror);
    let sky = layer(TerrainDiagnosticAov::OpenSky);
    let cloud = layer(TerrainDiagnosticAov::CloudCover);

    let (mut open, mut soft, mut water) = (0, 0, 0);
    for y in 0..SIZE.height {
        for x in 0..SIZE.width {
            let at = |image: &image::RgbaImage| image.get_pixel(x, y)[0];
            if at(&sky) == 255 {
                open += 1;
                assert_eq!(at(&distance), 255, "sky at {x},{y} has a distance");
                assert_eq!(at(&mirror), 0, "sky at {x},{y} mirrors");
            }
            assert!(at(&cloud) <= at(&sky), "cloud before the ground at {x},{y}");
            soft += u32::from((1..255).contains(&at(&sky)));
            water += u32::from(at(&mirror) > 0);
        }
    }
    let total = SIZE.width * SIZE.height;
    assert!(
        open > total / 5 && open < total * 4 / 5,
        "{open} of {total}"
    );
    // The skyline crosses every column and is smoothed on the way.
    assert!(soft > SIZE.width / 3, "only {soft} soft skyline pixels");
    assert!(water > total / 50, "the lake is missing: {water}");

    // Along a column the ground only gets farther towards the horizon, apart
    // from slopes that hide what is behind them.
    let column: Vec<u8> = (0..SIZE.height)
        .rev()
        .map(|y| distance.get_pixel(SIZE.width / 2, y)[0])
        .collect();
    assert!(
        column
            .windows(2)
            .all(|pair| pair[1].saturating_add(1) >= pair[0]),
        "{column:?}"
    );
}
