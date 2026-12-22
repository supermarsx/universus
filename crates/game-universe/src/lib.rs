//! Rules for the settings and life of a universe (UNI-004). The universes
//! themselves are in the database.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;

pub const MIN_SPEED: i32 = 1;
pub const MAX_SPEED: i32 = 1_000;
/// Fleet multiplier in thousandths: 0.1 to 100.
pub const MIN_FLEET_SPEED_MILLI: i32 = 100;
pub const MAX_FLEET_SPEED_MILLI: i32 = 100_000;
/// Largest whole number that JSON clients keep exact.
pub const MAX_SEED: i64 = 9_007_199_254_740_991;
pub const NAME_LENGTH: std::ops::RangeInclusive<usize> = 3..=50;
pub const MAX_NOTICE_LENGTH: usize = 2_000;

pub const LOCALES: [&str; 6] = ["de-DE", "en-US", "es-ES", "fr-FR", "it-IT", "pt-PT"];
/// Shown to a reader whose own language has no text.
pub const FALLBACK_LOCALE: &str = "en-US";

/// A text in each language that has one.
pub type LocalizedText = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UniverseState {
    /// Being prepared: no registration and no play.
    Creating,
    Online,
    /// Staff can work, players cannot. Timed events wait.
    Maintenance,
    Closed,
}

impl UniverseState {
    pub const ALL: [Self; 4] = [
        Self::Creating,
        Self::Online,
        Self::Maintenance,
        Self::Closed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Online => "online",
            Self::Maintenance => "maintenance",
            Self::Closed => "closed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == value)
    }

    /// Whether an admin can move a universe from `self` to `next`. A universe
    /// never becomes `Creating` again, and only a running one is maintained.
    pub const fn can_become(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Creating, Self::Online | Self::Closed)
                | (Self::Online, Self::Maintenance | Self::Closed)
                | (Self::Maintenance, Self::Online | Self::Closed)
                | (Self::Closed, Self::Online)
        )
    }
}

impl fmt::Display for UniverseState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Why a setting is refused, for the admin who sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSetting(pub String);

impl fmt::Display for InvalidSetting {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for InvalidSetting {}

pub fn validate_name(name: &str) -> Result<String, InvalidSetting> {
    let name = name.trim();
    if !NAME_LENGTH.contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(InvalidSetting(format!(
            "The name must have {} to {} characters",
            NAME_LENGTH.start(),
            NAME_LENGTH.end()
        )));
    }
    Ok(name.to_string())
}

fn validate_range(what: &str, value: i64, min: i32, max: i32) -> Result<i32, InvalidSetting> {
    i32::try_from(value)
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| InvalidSetting(format!("{what} must be between {min} and {max}")))
}

pub fn validate_speed(speed: i64) -> Result<i32, InvalidSetting> {
    validate_range("The speed", speed, MIN_SPEED, MAX_SPEED)
}

pub fn validate_fleet_speed_milli(milli: i64) -> Result<i32, InvalidSetting> {
    validate_range(
        "The fleet multiplier in thousandths",
        milli,
        MIN_FLEET_SPEED_MILLI,
        MAX_FLEET_SPEED_MILLI,
    )
}

pub fn validate_seed(seed: i64) -> Result<i64, InvalidSetting> {
    if (0..=MAX_SEED).contains(&seed) {
        Ok(seed)
    } else {
        Err(InvalidSetting(format!(
            "The seed must be between 0 and {MAX_SEED}"
        )))
    }
}

/// An empty text means none. Any other needs the fallback language.
pub fn validate_notice(texts: LocalizedText) -> Result<Option<LocalizedText>, InvalidSetting> {
    if texts.is_empty() {
        return Ok(None);
    }
    let mut accepted = LocalizedText::new();
    for (locale, text) in texts {
        if !LOCALES.contains(&locale.as_str()) {
            return Err(InvalidSetting(format!(
                "Unknown language {locale}; use {}",
                LOCALES.join(", ")
            )));
        }
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_NOTICE_LENGTH {
            return Err(InvalidSetting(format!(
                "The text for {locale} must have 1 to {MAX_NOTICE_LENGTH} characters"
            )));
        }
        accepted.insert(locale, text.to_string());
    }
    if !accepted.contains_key(FALLBACK_LOCALE) {
        return Err(InvalidSetting(format!(
            "A text for {FALLBACK_LOCALE} is required"
        )));
    }
    Ok(Some(accepted))
}

/// Tells the players of two universes that a merge is coming. `until` is a date
/// and time in UTC.
pub fn merge_notice(source: &str, target: &str, until: &str) -> LocalizedText {
    [
        ("de-DE", format!(
            "Die Universen {source} und {target} werden zusammengelegt. Ab sofort starten keine \
             neuen Flotten, Handel und Raketen. Alles, was unterwegs ist, kommt noch an. Was am \
             {until} UTC noch fliegt, kehrt sofort heim. Danach folgt eine kurze Wartung."
        )),
        ("en-US", format!(
            "The universes {source} and {target} will be joined. From now on no new fleets, trades \
             or missiles start. Everything under way still arrives. Whatever still flies on {until} \
             UTC comes home at once. A short maintenance follows."
        )),
        ("es-ES", format!(
            "Los universos {source} y {target} se van a unir. Desde ahora no salen nuevas flotas, \
             comercios ni misiles. Todo lo que está en camino llegará. Lo que siga en vuelo el \
             {until} UTC volverá de inmediato. Después habrá un breve mantenimiento."
        )),
        ("fr-FR", format!(
            "Les univers {source} et {target} vont être réunis. Dès maintenant, aucune flotte, \
             aucun échange et aucun missile ne peut partir. Tout ce qui est en route arrivera. Ce \
             qui vole encore le {until} UTC rentrera aussitôt. Une courte maintenance suivra."
        )),
        ("it-IT", format!(
            "Gli universi {source} e {target} saranno uniti. Da ora non partono nuove flotte, \
             scambi o missili. Tutto ciò che è in viaggio arriverà. Ciò che sarà ancora in volo il \
             {until} UTC rientrerà subito. Seguirà una breve manutenzione."
        )),
        ("pt-PT", format!(
            "Os universos {source} e {target} vão ser unidos. A partir de agora não partem novas \
             frotas, trocas nem mísseis. Tudo o que está a caminho ainda chega. O que ainda voar \
             em {until} UTC regressa de imediato. Segue-se uma curta manutenção."
        )),
    ]
    .into_iter()
    .map(|(locale, text)| (locale.to_string(), text))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(entries: &[(&str, &str)]) -> LocalizedText {
        entries
            .iter()
            .map(|(locale, text)| (locale.to_string(), text.to_string()))
            .collect()
    }

    #[test]
    fn the_notice_of_a_merge_is_a_valid_text_in_every_language() {
        let long = "x".repeat(*NAME_LENGTH.end());
        let notice = merge_notice(&long, "Vega", "2030-01-02 03:04");
        assert_eq!(notice.len(), LOCALES.len());
        for text in notice.values() {
            assert!(text.contains(&long) && text.contains("Vega"), "{text}");
            assert!(text.contains("2030-01-02 03:04 UTC"), "{text}");
        }
        assert_eq!(validate_notice(notice.clone()), Ok(Some(notice)));
    }

    #[test]
    fn states_round_trip_and_follow_the_life_cycle() {
        use UniverseState::*;
        for state in UniverseState::ALL {
            assert_eq!(UniverseState::parse(state.as_str()), Some(state));
            assert!(!state.can_become(state));
            assert!(!state.can_become(Creating));
        }
        assert_eq!(UniverseState::parse("Online"), None);
        assert!(Creating.can_become(Online));
        assert!(Online.can_become(Maintenance) && Maintenance.can_become(Online));
        assert!(Closed.can_become(Online), "a closed universe can reopen");
        assert!(!Creating.can_become(Maintenance));
        assert!(!Closed.can_become(Maintenance));
    }

    #[test]
    fn numbers_outside_their_range_are_refused() {
        assert_eq!(validate_speed(1), Ok(1));
        assert_eq!(validate_speed(1_000), Ok(1_000));
        for speed in [i64::MIN, -1, 0, 1_001, i64::from(i32::MAX) + 2, i64::MAX] {
            assert!(validate_speed(speed).is_err(), "{speed}");
        }
        assert!(validate_fleet_speed_milli(99).is_err());
        assert_eq!(validate_fleet_speed_milli(1_500), Ok(1_500));
        assert!(validate_seed(-1).is_err());
        assert_eq!(validate_seed(MAX_SEED), Ok(MAX_SEED));
        assert!(validate_seed(MAX_SEED + 1).is_err());
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(validate_name("  Vega "), Ok("Vega".to_string()));
        for name in ["", "  ab ", "Ve\nga", &"x".repeat(51)] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn notices_need_known_languages_and_the_fallback() {
        assert_eq!(validate_notice(LocalizedText::new()), Ok(None));
        let both = texts(&[
            ("en-US", " Back at noon "),
            ("pt-PT", "Voltamos ao meio-dia"),
        ]);
        assert_eq!(
            validate_notice(both).unwrap().unwrap()["en-US"],
            "Back at noon"
        );
        for refused in [
            texts(&[("pt-PT", "Só português")]),
            texts(&[("en-US", "Hello"), ("xx-XX", "?")]),
            texts(&[("en-US", "  ")]),
        ] {
            assert!(validate_notice(refused).is_err());
        }
    }
}
