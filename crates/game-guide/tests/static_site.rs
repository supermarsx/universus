//! Builds all guides as files and looks at them as a web server would find
//! them (UIX-034).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "../examples/build-guides.rs"]
mod build_guides;

fn files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.push(path);
        }
    }
}

/// Every value of an attribute.
fn values<'a>(html: &'a str, attribute: &str) -> Vec<&'a str> {
    html.split(&format!(" {attribute}=\""))
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

fn root_capture(name: &str) -> bool {
    include_str!("../../../docs/images/README.md").contains(&format!("]({name})"))
}

#[test]
fn the_guides_stand_on_their_own() {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("guides");
    let _ = std::fs::remove_dir_all(&out);
    let count = build_guides::build(&out).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let result = std::process::Command::new("node")
        .args(["--test", "--test-reporter=spec", "search.test.mjs"])
        .env("GUIDES", &out)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests"))
        .output()
        .expect("this test needs Node.js");
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );

    let mut found = Vec::new();
    files(&out, &mut found);
    assert_eq!(found.len(), count);

    let mut pages = BTreeMap::new();
    for path in &found {
        // As it is delivered: a checkout on Windows adds a byte to each line.
        let bytes = std::fs::read(path).unwrap();
        let size = bytes.iter().filter(|byte| **byte != b'\r').count();
        let name = path.strip_prefix(&out).unwrap().to_str().unwrap();
        let name = name.replace('\\', "/");
        // Light pages, and an index that loads at once. The specification is
        // the largest guide.
        let most = match name.rsplit('.').next().unwrap() {
            "html" if name.starts_with("specification/") => 180,
            "html" => 100,
            "js" if name == "search/developer.js" => 400,
            "js" if name == "search/server.js" => 170,
            "js" if name.starts_with("search/") => 80,
            "js" => 22,
            "webp" if !name.contains('/') && root_capture(&name) => 240,
            _ => 100,
        };
        assert!(size <= most * 1024, "{name} has {} KiB", size / 1024);
        if name.ends_with(".html") {
            pages.insert(name, std::fs::read_to_string(path).unwrap());
        }
    }
    // Six times the player guide with its list, and the other guides.
    assert!(pages.len() > 6 * 27 + 40, "only {} pages", pages.len());

    for link in [
        "standalone.html",
        "gallery.html",
        "https://supermarsx.github.io/universus/demo/",
        "https://supermarsx.github.io/universus/demo/admin/",
    ] {
        assert!(values(&pages["index.html"], "href").contains(&link));
    }
    for (name, html) in &pages {
        assert_eq!(html.matches("<h1").count(), 1, "{name}");
        assert!(!html.contains(" style="), "{name}");
        let images = html.matches("<img").count();
        let example = match name.as_str() {
            "player/en-US/index.html" => Some("../../buildings.webp"),
            "moderator-guide/start.html" => Some("../admin-players.webp"),
            _ => None,
        };
        if name == "gallery.html" {
            assert_eq!(images, 12);
            assert_eq!(html.matches("<figcaption>").count(), images);
            for src in values(html, "src")
                .into_iter()
                .filter(|s| s.ends_with(".webp"))
            {
                assert!(root_capture(src));
                assert!(values(html, "href").contains(&src));
            }
        } else if let Some(src) = example {
            assert_eq!(images, 1, "{name}");
            assert!(html.contains(&format!(r#"<img class="guide-example" src="{src}" alt=""#)));
            assert!(html.contains(r#"width="1440" height="940" loading="lazy">"#));
        } else if name.starts_with("player/")
            && matches!(
                name.rsplit('/').next().unwrap(),
                "ships.html" | "defences.html" | "research.html" | "buildings.html"
            )
        {
            assert!(images > 0, "{name}");
            assert_eq!(
                images,
                html.matches(r#"<th scope="row">"#).count(),
                "{name}"
            );
            assert_eq!(
                images,
                html.matches(r#"<img class="guide-object" src="../../objects/"#)
                    .count(),
                "{name}"
            );
            assert_eq!(
                images,
                html.matches(r#"-128.webp" width="48" height="48" alt="" loading="lazy">"#)
                    .count(),
                "{name}"
            );
        } else {
            assert_eq!(images, 0, "{name}");
        }
        assert!(!html.contains("\"guide:"), "{name}");
        // Nothing is loaded from anywhere else.
        for source in values(html, "src") {
            assert!(!source.contains("//"), "{name} loads {source}");
        }
        for line in html.lines().filter(|line| line.starts_with("<link ")) {
            assert!(!line.contains("//"), "{name}: {line}");
        }
        let folder = name.rsplit_once('/').map_or("", |(folder, _)| folder);
        let addresses = values(html, "href")
            .into_iter()
            .chain(values(html, "src"))
            .chain(
                values(html, "data-indexes")
                    .into_iter()
                    .flat_map(|it| it.split(' ')),
            );
        for address in addresses {
            if address.starts_with("https://") || address.starts_with("mailto:") {
                continue;
            }
            let (file, section) = address.split_once('#').unwrap_or((address, ""));
            let mut path: Vec<&str> = folder.split('/').filter(|it| !it.is_empty()).collect();
            for part in file.split('/').filter(|it| !it.is_empty()) {
                if part == ".." {
                    path.pop().unwrap_or_else(|| panic!("{name}: {address}"));
                } else {
                    path.push(part);
                }
            }
            let target = if file.is_empty() {
                name.clone()
            } else {
                path.join("/")
            };
            assert!(out.join(&target).is_file(), "{name}: {address}");
            if !section.is_empty() {
                let id = format!(" id=\"{section}\"");
                assert!(pages[&target].contains(&id), "{name}: {address}");
            }
        }
    }
}
