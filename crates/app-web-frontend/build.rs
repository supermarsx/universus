//! Lists the pictures in `static/objects`, so that they are embedded without
//! being named one by one.

use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

fn main() {
    let folder = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("static/objects");
    println!("cargo:rerun-if-changed={}", folder.display());
    let mut names: Vec<String> = fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".webp"))
        .collect();
    names.sort();
    let mut code = String::from("&[\n");
    for name in names {
        let path = folder.join(&name);
        println!("cargo:rerun-if-changed={}", path.display());
        let stem = name.trim_end_matches(".webp");
        writeln!(code, "    ({stem:?}, include_bytes!({path:?})),").unwrap();
    }
    code.push_str("]\n");
    let out = env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("objects.rs"), code).unwrap();
    // Not there before the first picture is drawn.
    let metres = fs::read_to_string(folder.join("metres.txt")).unwrap_or_default();
    fs::write(Path::new(&out).join("metres.txt"), metres).unwrap();
}
