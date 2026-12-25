//! The same picture on every system and with any number of threads.

use game_object_visuals::models::small::{small_view, SMALL};
use game_object_visuals::models::subject;
use game_object_visuals::render::{draw, Model, View};
use sha2::{Digest, Sha256};

fn drawn(key: &str, night: bool, threads: usize) -> String {
    let (_, kind, make) = subject(key).unwrap();
    digest_of(&make(1), kind.view(night), threads)
}

fn small(key: &str) -> String {
    let (_, make) = SMALL.iter().find(|(small, _)| *small == key).unwrap();
    digest_of(&make(), small_view(key), 2)
}

fn digest_of(model: &Model, view: View, threads: usize) -> String {
    let picture = draw(model, view, 40, 2, threads).at(40, 0.35);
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
        small("missile_silo"),
    ];
    assert_eq!(
        all,
        [
            "71d6c436b04fed5b",
            "1d5b790a70db6566",
            "af1459f53c7e90a3",
            "14ff584d89ce00d1"
        ]
    );
}

#[test]
fn specialist_hulls_are_distinct_at_icon_size() {
    let pictures = ["salvager", "surveyor", "excavator"].map(|key| {
        let (_, kind, make) = subject(key).unwrap();
        let image = draw(&make(1), kind.view(false), 40, 2, 2).at(40, 0.35);
        assert!(
            image.pixels().filter(|pixel| pixel[3] > 128).count() > 80,
            "{key}"
        );
        image
    });
    for (index, image) in pictures.iter().enumerate() {
        for other in &pictures[..index] {
            assert!(game_object_visuals::sheet::difference(image, other) >= 0.17);
        }
    }
}
