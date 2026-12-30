//! Style sheet, scripts, icons, font and pictures. They are served under the
//! secret address, so nothing tells an own port or a shared one apart from a
//! site without them. Like everything here they are never kept by a browser.

use std::borrow::Cow;
use std::sync::LazyLock;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::packed::PackedFile;
use crate::{client, locale, styles};

macro_rules! shared {
    ($path:literal) => {
        Cow::Borrowed(&include_bytes!(concat!("../../app-web-frontend/static/", $path))[..])
    };
}

type File = (Cow<'static, str>, Cow<'static, [u8]>);

static FILES: LazyLock<Vec<(Cow<'static, str>, PackedFile)>> = LazyLock::new(|| {
    let mut files: Vec<File> = [
        ("site.css", styles::style_sheet().into_bytes().into()),
        (
            "picker.css",
            Cow::Borrowed(&include_bytes!("../../app-web-frontend/src/styles/picker.css")[..]),
        ),
        ("site.js", client::script().into_bytes().into()),
        (
            "sky.js",
            Cow::Borrowed(&include_bytes!("../../app-web-frontend/src/client/sky.js")[..]),
        ),
        ("button-grain.webp", shared!("art/button-grain.webp")),
        ("brushed-metal.webp", shared!("art/brushed-metal.webp")),
        ("sky-surface.webp", shared!("art/sky-surface.webp")),
        ("sky-band.webp", shared!("art/sky-band.webp")),
        ("sky-moon.webp", shared!("art/sky-moon.webp")),
        ("icons.svg", shared!("icons.svg")),
        ("metal-128.webp", shared!("objects/metal-128.webp")),
        ("crystal-128.webp", shared!("objects/crystal-128.webp")),
        ("deuterium-128.webp", shared!("objects/deuterium-128.webp")),
        ("energy-128.webp", shared!("objects/energy-128.webp")),
        (
            "dark_matter-128.webp",
            shared!("objects/dark_matter-128.webp"),
        ),
        ("archivo.woff2", shared!("fonts/archivo.woff2")),
        ("inter.woff2", shared!("fonts/inter.woff2")),
        ("service-pins.webp", shared!("art/service-pins.webp")),
        ("shop-pins.webp", shared!("art/shop-pins.webp")),
        ("shop-premium.webp", shared!("art/shop-premium.webp")),
        ("shop-beams.webp", shared!("art/shop-beams.webp")),
        ("shop-legends.webp", shared!("art/shop-legends.webp")),
        ("matrix-sentinel.webp", shared!("art/matrix-sentinel.webp")),
        ("event-horizon.webp", shared!("art/event-horizon.webp")),
        ("void-whale.webp", shared!("art/void-whale.webp")),
        ("archivist.webp", shared!("art/archivist.webp")),
        ("spore.webp", shared!("art/spore.webp")),
        ("solaris.webp", shared!("art/solaris.webp")),
        ("eclipse.webp", shared!("art/eclipse.webp")),
        ("solar-foundry.webp", shared!("art/solar-foundry.webp")),
        ("uwu.webp", shared!("art/uwu.webp")),
        ("office-outlaw.webp", shared!("art/office-outlaw.webp")),
        ("space-mate.webp", shared!("art/space-mate.webp")),
        (
            "programmer-socks.webp",
            shared!("art/programmer-socks.webp"),
        ),
        ("shop-avatars.webp", shared!("art/shop-avatars.webp")),
        ("shop-matrix.webp", shared!("art/shop-matrix.webp")),
        ("shop-matter.webp", shared!("art/shop-matter.webp")),
        ("shop-themes.webp", shared!("art/shop-themes.webp")),
        ("command-console.webp", shared!("art/command-console.webp")),
        ("first-signal.webp", shared!("art/first-signal.webp")),
        ("goals-a.webp", shared!("art/goals-a.webp")),
        ("goals-b.webp", shared!("art/goals-b.webp")),
        ("secret.webp", shared!("art/secret.webp")),
        ("first-light.webp", shared!("art/first-light.webp")),
        ("horizon.webp", shared!("art/horizon.webp")),
        ("horizon-small.webp", shared!("art/horizon-small.webp")),
        ("sky-still.webp", shared!("art/sky-still.webp")),
        ("sky-uhd.webp", shared!("art/sky-uhd.webp")),
        ("sky-still-globe.webp", shared!("art/sky-still-globe.webp")),
        ("world-0.webp", shared!("art/world-0.webp")),
        ("world-3.webp", shared!("art/world-3.webp")),
    ]
    .map(|(name, bytes): (&str, _)| (name.into(), bytes))
    .into();
    // Keep staff order portraits on the staff origin. Only the small size is needed.
    macro_rules! order_portraits {
        ($($name:literal),+ $(,)?) => {
            $(files.push((concat!($name, "-128.webp").into(),
                Cow::Borrowed(&include_bytes!(concat!("../../app-web-frontend/static/objects/", $name, "-128.webp"))[..])));)+
        };
    }
    order_portraits!(
        "energy_technology",
        "laser_technology",
        "ion_technology",
        "hyperspace_technology",
        "plasma_technology",
        "combustion_drive",
        "impulse_drive",
        "hyperspace_drive",
        "espionage_technology",
        "computer_technology",
        "astrophysics",
        "intergalactic_research_network",
        "graviton_technology",
        "weapons_technology",
        "shielding_technology",
        "armour_technology",
        "small_cargo",
        "large_cargo",
        "light_fighter",
        "heavy_fighter",
        "cruiser",
        "battleship",
        "battlecruiser",
        "bomber",
        "destroyer",
        "deathstar",
        "recycler",
        "espionage_probe",
        "colony_ship",
        "salvager",
        "surveyor",
        "solar_satellite",
        "excavator",
        "rocket_launcher",
        "light_laser",
        "heavy_laser",
        "gauss_cannon",
        "ion_cannon",
        "plasma_turret",
        "small_shield_dome",
        "large_shield_dome",
        "anti_ballistic_missile",
        "interplanetary_missile",
        "metal_mine",
        "crystal_mine",
        "deuterium_synthesizer",
        "solar_plant",
        "fusion_reactor",
        "metal_storage",
        "crystal_storage",
        "deuterium_tank",
        "robotics_factory",
        "shipyard",
        "research_lab",
        "nanite_factory",
        "terraformer",
        "missile_silo",
        "alliance_depot",
        "space_dock",
        "lunar_base",
        "sensor_phalanx",
        "jump_gate",
    );
    files.extend(locale::all().iter().map(|locale| {
        let script = locale.script().into_bytes();
        (locale.script_name().into(), script.into())
    }));
    files.extend(
        crate::pages::guide::files().map(|(name, text)| (name.into(), text.into_bytes().into())),
    );
    let packed = files.into_iter().map(|(name, bytes)| {
        let (_, extension) = name.rsplit_once('.').expect("file name with extension");
        let file = PackedFile::new(extension, bytes);
        (name, file)
    });
    packed.collect()
});

/// Packs the files, so that the first visitor does not wait for it.
pub(crate) fn prepare() {
    LazyLock::force(&FILES);
}

pub(crate) fn serve(name: &str, asked: &HeaderMap) -> Response {
    match FILES.iter().find(|(known, _)| *known == name) {
        Some((_, file)) => file.answer(asked),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sign_in_sky_uses_local_assets_and_translated_controls() {
        for locale in locale::all() {
            let visit = crate::site::Visit {
                base: "/staff".into(),
                path: "/".into(),
                method: axum::http::Method::GET,
                headers: HeaderMap::new(),
                client_address: None,
                game_url: None,
                locale,
            };
            let page = crate::layout::outside(&visit, crate::session::Visitor::SignedOut);
            let bytes = hyper::body::to_bytes(page.into_body()).await.unwrap();
            let html = std::str::from_utf8(&bytes).unwrap();
            assert!(html.contains(r#"<footer class="site-footer">"#));
            for name in [
                "picker.css",
                "sky.js",
                "sky-surface.webp",
                "sky-band.webp",
                "sky-moon.webp",
            ] {
                assert!(html.contains(&format!("/staff/assets/{name}")));
                assert_eq!(serve(name, &visit.headers).status(), StatusCode::OK);
            }
            for key in ["public.sky.pause", "public.sky.play"] {
                assert_ne!(locale.text(key), key);
            }
        }
    }

    #[test]
    fn every_file_the_style_sheet_names_exists() {
        for part in styles::style_sheet().split("url(").skip(1) {
            let name = part.split(')').next().unwrap();
            let answer = serve(name, &HeaderMap::new());
            assert_eq!(answer.status(), StatusCode::OK, "{name}");
        }
        let answer = serve("../Cargo.toml", &HeaderMap::new());
        assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    }
}
