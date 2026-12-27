//! Public handles use ASCII letters, digits, hyphens and underscores.
//! Keep the comparison separate from identity matching and sign-in: an
//! existing account, including a bootstrap administrator, keeps its name.

/// Short role tags must stand alone so that e.g. "Modena" and "Sigma"
/// remain ordinary names. Longer titles are reserved even inside a handle.
pub fn reserved_player_name(name: &str) -> bool {
    fn skeleton(bytes: &[u8], digits: bool) -> String {
        let mut key = String::new();
        for byte in bytes {
            let letter = match byte.to_ascii_lowercase() {
                b'0' if digits => 'o',
                b'1' if digits => 'i',
                b'3' if digits => 'e',
                b'4' if digits => 'a',
                b'5' if digits => 's',
                b'6' if digits => 'g',
                b'7' if digits => 't',
                b'8' if digits => 'b',
                b'l' => 'i',
                byte if byte.is_ascii_alphabetic() => char::from(byte),
                _ => continue,
            };
            if !key.ends_with(letter) {
                key.push(letter);
            }
        }
        key.replace("rn", "m")
    }

    fn tag(key: &str) -> bool {
        matches!(
            key,
            "gm" | "sgm" | "mod" | "smod" | "adm" | "sysop" | "go" | "sgo"
        )
    }

    let bytes = name.trim().as_bytes();
    for digits in [true, false] {
        let key = skeleton(bytes, digits);
        if tag(&key)
            || key == "rot" && bytes.len() > 3
            || [
                "admin",
                "staf",
                "suport",
                "system",
                "moderator",
                "moderador",
                "moderateur",
                "gamemaster",
                "gameoperator",
                "spieimeister",
                "universus",
                "oficiai",
                "oficiei",
                "soporte",
                "assistenzatecnica",
                "heipdesk",
                "heipbot",
            ]
            .iter()
            .any(|title| key.contains(title))
            || bytes
                .split(|b| !b.is_ascii_alphanumeric())
                .any(|part| tag(&skeleton(part, digits)))
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_names_reserve_staff_titles_and_disguised_role_tags() {
        for name in [
            "Admin",
            "HelpBot",
            "He1p_B0t",
            "R00t",
            "A_d-m1n93",
            "uSer_4DM1N",
            "S-t_A_f_f",
            "System_1",
            "5UPP0RT",
            "Admln",
            "adrnin",
            "Aaddmmiinn",
            "SuperGameMaster",
            "GAME_OPERATOR",
            "M0D",
            "SGM_Lara",
            "Odin-gm",
            "moderador",
            "ModErAtEuR",
            "UniVersus_team",
        ] {
            assert!(reserved_player_name(name), "{name}");
        }
        for name in [
            "Commander_1",
            "Admiral",
            "Modena",
            "Sigma",
            "Dragon",
            "Orion-17",
            "Starlight",
        ] {
            assert!(!reserved_player_name(name), "{name}");
        }
    }
}
