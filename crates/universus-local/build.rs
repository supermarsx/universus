use std::{env, fs, path::Path};
fn collect(root: &Path, path: &Path, lines: &mut Vec<String>) {
    for file in fs::read_dir(path).unwrap() {
        let file = file.unwrap();
        let path = file.path();
        if file.file_type().unwrap().is_dir() {
            collect(root, &path, lines);
            continue;
        }
        assert!(file.file_type().unwrap().is_file());
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        let mime = match path.extension().and_then(|s| s.to_str()).unwrap_or("") {
            "js" | "mjs" => "text/javascript",
            "css" => "text/css",
            "html" => "text/html; charset=utf-8",
            "webp" => "image/webp",
            "woff2" => "font/woff2",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "json" => "application/json",
            "jpg" | "jpeg" => "image/jpeg",
            "ico" => "image/x-icon",
            "webmanifest" => "application/manifest+json",
            "avif" => "image/avif",
            _ => continue,
        };
        lines.push(format!(
            "({name:?},{mime:?},include_bytes!({:?})),",
            path.canonicalize().unwrap()
        ));
    }
}
fn main() {
    println!("cargo:rerun-if-env-changed=UNIVERSUS_EMBED_DEMO");
    let mut lines = vec![];
    if env::var("UNIVERSUS_EMBED_DEMO").as_deref() == Ok("1") {
        let root = Path::new("../../dist/demo");
        println!("cargo:rerun-if-changed=../../dist/demo");
        assert!(
            root.join("index.html").is_file() && root.join("admin/index.html").is_file(),
            "Run node scripts/demo/build.mjs dist/demo first"
        );
        collect(root, root, &mut lines);
    }
    lines.sort();
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("demo.rs"),
        format!("&[{}]", lines.join("\n")),
    )
    .unwrap();
}
