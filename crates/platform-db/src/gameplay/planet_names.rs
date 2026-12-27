//! Defaults for newly settled worlds only. The stored name is authoritative.
use rand::seq::IteratorRandom;

// The home worlds from the component gallery and their neighbours.
#[rustfmt::skip]
const WORLDS: &[&str] = &[
    "New Terra", "Halcyon Reach", "Kestrel", "Lumen Vale", "Meridian", "Oriel",
    "Ternhaven", "Vesper", "Sundrift", "Elara", "Amber Shoals", "Caldera",
    "Cirrus", "Eidolon", "Tidal Crown", "Mirador", "Aster Bay", "Virelia",
    "Westering", "Cobalt Sound", "Arden", "Nacre", "Auriga", "Iris Deep",
    "Emberfall", "Eos", "Rook", "Lyra", "Osprey", "Velorum",
    "Verdant Arc", "Larkspur", "Aurelia", "Zephyr", "Tarn", "Seren",
    "Solace", "Cassini", "Hesper", "Far Lantern", "Anemone", "Cinderwake",
    "Isola", "Indigo Shore", "Prospect", "Heliotrope", "Copper Vale", "Argent",
    "Perihelion", "Lacuna", "White Harbor", "Selene", "Azura", "Tessera",
    "Dawnstar", "Evenfall", "Arcturus", "Glasswater", "Blue Meridian", "Antares",
    "Peregrine", "Bellatrix", "Highwater", "Juniper", "Starling", "Opaline",
    "Aquila", "Coral Gate", "Horizon", "Winterlight", "Port Vega", "Asterion",
];

pub(crate) fn default_planet_name(owned: &[String]) -> String {
    let used = |candidate: &str| {
        owned
            .iter()
            .any(|name| name.trim().eq_ignore_ascii_case(candidate))
    };
    let mut rng = rand::thread_rng();
    if let Some(name) = WORLDS
        .iter()
        .copied()
        .filter(|name| !used(name))
        .choose(&mut rng)
    {
        return name.to_owned();
    }
    // Even an unusually large empire can continue founding colonies.
    let mut number = 2;
    loop {
        let name = format!("New Terra {number}");
        if !used(&name) {
            return name;
        }
        number += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_worlds_draw_without_reusing_an_owned_name() {
        let mut owned = vec!["  NEW TERRA  ".to_owned()];
        while owned.len() < WORLDS.len() {
            let name = default_planet_name(&owned);
            assert!(WORLDS.contains(&name.as_str()));
            assert!((3..=30).contains(&name.len()));
            assert!(!owned
                .iter()
                .any(|existing| existing.trim().eq_ignore_ascii_case(&name)));
            owned.push(name);
        }
        owned.push("New Terra 2".into());
        assert_eq!(default_planet_name(&owned), "New Terra 3");
    }
}
