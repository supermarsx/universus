//! Everything in the game's lists has a picture, and nothing is drawn that the
//! game does not know. A new ship without a picture fails here.

use std::collections::BTreeSet;

use game_economy::tech::{Building, Technology};
use game_economy::units::{Unit, UnitClass};
use game_object_visuals::models::{subject, Kind, SUBJECTS};

fn keys_of(kinds: &[Kind]) -> BTreeSet<&'static str> {
    SUBJECTS
        .iter()
        .filter(|(_, kind, _)| kinds.contains(kind))
        .map(|(key, _, _)| *key)
        .collect()
}

#[test]
fn every_unit_has_a_picture_and_every_picture_a_unit() {
    let units: BTreeSet<_> = Unit::ALL.iter().map(|unit| unit.key()).collect();
    let drawn = keys_of(&[Kind::Ship, Kind::Station, Kind::Missile, Kind::Defence]);
    assert_eq!(drawn, units);
    for unit in Unit::ALL {
        let (_, kind, _) = subject(unit.key()).unwrap();
        let fits = match unit.class() {
            UnitClass::Ship => matches!(kind, Kind::Ship | Kind::Station),
            UnitClass::Defence => *kind == Kind::Defence,
            UnitClass::Missile => *kind == Kind::Missile,
        };
        assert!(fits, "{} is drawn as {kind:?}", unit.key());
    }
}

#[test]
fn every_building_has_a_picture_and_every_picture_a_building() {
    let buildings: BTreeSet<_> = Building::ALL.iter().map(|one| one.key()).collect();
    assert_eq!(
        keys_of(&[Kind::Building, Kind::MoonBuilding, Kind::Dock]),
        buildings
    );
}

#[test]
fn every_technology_has_a_picture_and_every_picture_a_technology() {
    let technologies: BTreeSet<_> = Technology::ALL.iter().map(|one| one.key()).collect();
    assert_eq!(keys_of(&[Kind::Research]), technologies);
}

#[test]
fn every_ground_is_used_by_something_that_stands_on_it() {
    let used: BTreeSet<_> = SUBJECTS
        .iter()
        .flat_map(|(_, kind, _)| kind.grounds().iter().copied())
        .collect();
    assert_eq!(keys_of(&[Kind::Ground]), used);
}
