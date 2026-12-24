//! The same picture on every system and with any number of threads.

use game_object_visuals::models::subject;
use game_object_visuals::render::draw;
use sha2::{Digest, Sha256};

fn drawn(key: &str, night: bool, threads: usize) -> String {
    let (_, kind, make) = subject(key).unwrap();
    let picture = draw(&make(1), kind.view(night), 40, 2, threads).at(40, 0.35);
    let digest = Sha256::digest(picture.as_raw());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn threads_do_not_change_a_picture() {
    for (key, night) in [("cruiser", false), ("metal_mine", true)] {
        assert_eq!(drawn(key, night, 1), drawn(key, night, 4), "{key}");
    }
}

/// Windows and Linux gave these values. After a change to a model or the engine they are new ones, and the files
/// have to be drawn again.
#[test]
fn a_picture_has_the_same_bytes_on_every_system() {
    let all = [
        drawn("cruiser", false, 2),
        drawn("metal_mine", true, 2),
        drawn("crystal", false, 2),
    ];
    assert_eq!(
        all,
        ["71d6c436b04fed5b", "0b99d1d1b4e87182", "61cefc138ebc4c78"]
    );
}
