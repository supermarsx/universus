//! The numbers that the texts name, each with the place it comes from.
//!
//! - [`Source::Rule`]: calculated by the rules crates.
//! - [`Source::Setting`]: a setting of the operator with its usual value. The
//!   guide marks it. `crates/platform-db/tests/guide_postgres.rs` compares it
//!   with a new database.
//! - [`Source::Constant`]: a constant that another program keeps to itself.
//!   A test reads it from the source.
//! - [`Source::Words`]: a number inside of a statement. A test looks for it.

use game_economy::{Building, Drive, Unit};
use game_moon::mechanics::MoonRules;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Number,
    /// The value is in percent.
    Percent,
    /// The value is in seconds.
    Time,
}

#[derive(Debug, Clone, Copy)]
pub enum Source {
    Rule(fn() -> f64),
    /// Key, and by what the stored value is multiplied.
    Setting(&'static str, f64),
    /// File below `crates/`, name, and by what the constant is divided.
    Constant(&'static str, &'static str, f64),
    /// File below the repository and words in it.
    Words(&'static str, &'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct Fact {
    pub name: &'static str,
    pub show: Show,
    pub value: f64,
    pub source: Source,
}

impl Fact {
    pub fn value(&self) -> f64 {
        match self.source {
            Source::Rule(rule) => rule(),
            _ => self.value,
        }
    }

    pub fn is_setting(&self) -> bool {
        matches!(self.source, Source::Setting(..))
    }
}

const fn rule(name: &'static str, show: Show, rule: fn() -> f64) -> Fact {
    Fact {
        name,
        show,
        value: f64::NAN,
        source: Source::Rule(rule),
    }
}

const fn setting(name: &'static str, show: Show, value: f64, key: &'static str) -> Fact {
    scaled(name, show, value, key, 1.0)
}

const fn scaled(name: &'static str, show: Show, value: f64, key: &'static str, scale: f64) -> Fact {
    Fact {
        name,
        show,
        value,
        source: Source::Setting(key, scale),
    }
}

const fn constant(
    name: &'static str,
    value: f64,
    file: &'static str,
    constant: &'static str,
    divided: f64,
) -> Fact {
    Fact {
        name,
        show: Show::Number,
        value,
        source: Source::Constant(file, constant, divided),
    }
}

const fn words(name: &'static str, value: f64, file: &'static str, words: &'static str) -> Fact {
    Fact {
        name,
        show: Show::Number,
        value,
        source: Source::Words(file, words),
    }
}

use Show::{Number, Percent, Time};

const HOUR: f64 = 3_600.0;
const DAY: f64 = 86_400.0;

pub const FACTS: &[Fact] = &[
    // Beginning
    setting("start_metal", Number, 500.0, "resources.starting_metal"),
    setting("start_crystal", Number, 500.0, "resources.starting_crystal"),
    setting(
        "start_deuterium",
        Number,
        0.0,
        "resources.starting_deuterium",
    ),
    constant(
        "start_dark_matter",
        1_500.0,
        "platform-db/src/gameplay/registration.rs",
        "STARTING_DARK_MATTER",
        1.0,
    ),
    constant(
        "base_metal",
        30.0,
        "platform-db/src/gameplay/settle.rs",
        "BASE_METAL_PER_HOUR",
        1.0,
    ),
    constant(
        "base_crystal",
        15.0,
        "platform-db/src/gameplay/settle.rs",
        "BASE_CRYSTAL_PER_HOUR",
        1.0,
    ),
    rule("plan_temperature", Number, || {
        f64::from(crate::plan::TEMPERATURE)
    }),
    // The map
    setting("galaxies", Number, 9.0, "universe.max_galaxies"),
    setting("systems", Number, 499.0, "universe.max_systems"),
    setting("positions", Number, 15.0, "universe.max_planets"),
    words(
        "expedition_position",
        16.0,
        "crates/platform-db/src/bots.rs",
        "expedition_position: rules.max_positions + 1",
    ),
    // Building
    rule("room_without_storage", Number, || {
        game_economy::storage_capacity(0) as f64
    }),
    setting("building_queue", Number, 5.0, "buildings.max_queue_size"),
    setting(
        "units_per_order",
        Number,
        10_000_000.0,
        "ships.max_units_per_order",
    ),
    setting(
        "waiting_unit_orders",
        Number,
        10.0,
        "ships.max_waiting_orders",
    ),
    constant(
        "fields_per_terraformer",
        5.0,
        "platform-db/src/gameplay/types.rs",
        "FIELDS_PER_TERRAFORMER",
        1.0,
    ),
    words(
        "home_fields",
        163.0,
        "database/sql/steps/124_planet_traits.sql",
        "CASE WHEN p_home THEN 163",
    ),
    constant(
        "silo_slots",
        10.0,
        "platform-db/src/gameplay/defenses.rs",
        "SILO_SLOTS_PER_LEVEL",
        1.0,
    ),
    words(
        "dock_base",
        25.0,
        "crates/platform-db/src/gameplay/effects.rs",
        "(250 + 25 * i128::from(level)).min(500)",
    ),
    words(
        "dock_most",
        50.0,
        "crates/platform-db/src/gameplay/effects.rs",
        "(250 + 25 * i128::from(level)).min(500)",
    ),
    constant(
        "dock_hours",
        72.0,
        "platform-db/src/gameplay/effects.rs",
        "DOCK_CLAIM_SECONDS",
        HOUR,
    ),
    constant(
        "name_length",
        32.0,
        "platform-db/src/gameplay/settle.rs",
        "MAX_PLANET_NAME",
        1.0,
    ),
    // Flying
    rule("combustion_bonus", Percent, || {
        Drive::Combustion.percent_per_level() as f64
    }),
    rule("impulse_bonus", Percent, || {
        Drive::Impulse.percent_per_level() as f64
    }),
    rule("hyperspace_bonus", Percent, || {
        Drive::Hyperspace.percent_per_level() as f64
    }),
    setting(
        "fleets_per_place",
        Number,
        16.0,
        "fleet.max_active_per_planet",
    ),
    setting("launches_per_hour", Number, 30.0, "fleet.launches_per_hour"),
    scaled(
        "hold_hours",
        Number,
        game_acs::MAX_HOLD_SECONDS as f64 / HOUR,
        "fleet.acs_max_hold_seconds",
        1.0 / HOUR,
    ),
    // Missiles
    setting(
        "missile_range",
        Number,
        5.0,
        "missiles.range_per_drive_level",
    ),
    setting(
        "missile_range_less",
        Number,
        1.0,
        "missiles.range_reduction",
    ),
    setting("missile_base", Time, 30.0, "missiles.flight_base_seconds"),
    setting(
        "missile_per_system",
        Time,
        60.0,
        "missiles.flight_seconds_per_system",
    ),
    // Spying
    setting(
        "spy_per_minute",
        Number,
        5.0,
        "fleet.espionage_launches_per_minute",
    ),
    setting(
        "spy_per_target",
        Number,
        10.0,
        "fleet.espionage_launches_per_target",
    ),
    // Battles
    setting("rounds", Number, 6.0, "combat.max_battle_rounds"),
    scaled("loot", Percent, 50.0, "combat.loot_percentage", 100.0),
    scaled(
        "debris",
        Percent,
        30.0,
        "combat.debris_field_percentage",
        100.0,
    ),
    scaled("rebuild", Percent, 70.0, "defense.rebuild_chance", 100.0),
    words(
        "tech_bonus",
        10.0,
        "crates/game-combat/src/battle.rs",
        "10%",
    ),
    constant(
        "simulator_fleets",
        10.0,
        "platform-db/src/fleet/simulator.rs",
        "SIMULATED_FLEETS_PER_SIDE",
        1.0,
    ),
    constant(
        "simulator_units",
        1_000_000.0,
        "platform-db/src/fleet/simulator.rs",
        "SIMULATED_UNITS_PER_SIDE",
        1.0,
    ),
    rule("cruiser_shots", Number, || {
        f64::from(Unit::Cruiser.spec().rapid_fire_against(Unit::LightFighter))
    }),
    rule("cruiser_again", Percent, || {
        let shots = f64::from(Unit::Cruiser.spec().rapid_fire_against(Unit::LightFighter));
        (shots - 1.0) / shots * 100.0
    }),
    rule("example_metal", Number, || {
        crate::tables::example().loot.metal as f64
    }),
    rule("example_crystal", Number, || {
        crate::tables::example().loot.crystal as f64
    }),
    rule("example_deuterium", Number, || {
        crate::tables::example().loot.deuterium as f64
    }),
    rule("example_debris_metal", Number, || {
        crate::tables::example().debris.metal as f64
    }),
    rule("example_debris_crystal", Number, || {
        crate::tables::example().debris.crystal as f64
    }),
    rule("example_rounds", Number, || {
        crate::tables::example().rounds.len() as f64
    }),
    rule("example_recyclers", Number, || {
        let debris = &crate::tables::example().debris;
        let hold = Unit::Recycler.spec().cargo;
        ((debris.metal + debris.crystal) as f64 / hold as f64).ceil()
    }),
    // Moons
    setting("moon_unit", Number, 100_000.0, "moon.chance_unit"),
    setting("moon_most", Percent, 20.0, "moon.chance_cap_percent"),
    setting("scan_cost", Number, 5_000.0, "moon.scan_cost_deuterium"),
    setting("scan_pause", Time, 3.0, "moon.scan_cooldown_seconds"),
    setting(
        "gate_pause",
        Time,
        3_600.0,
        "moon.jump_gate_cooldown_seconds",
    ),
    setting(
        "destroy_flight",
        Time,
        1_800.0,
        "fleet.min_destroy_flight_seconds",
    ),
    setting(
        "destroy_pause",
        Time,
        3_600.0,
        "moon.destroy_launch_pause_seconds",
    ),
    setting(
        "lunar_base_fields",
        Number,
        3.0,
        "moon.fields_per_lunar_base",
    ),
    setting("lunar_base_most", Number, 10.0, "moon.max_lunar_base"),
    rule("moon_debris_for_most", Number, || {
        let rules = MoonRules::default();
        (rules.chance_unit * i64::from(rules.chance_cap_percent)) as f64
    }),
    // Expeditions
    setting(
        "expedition_find",
        Number,
        655_350.0,
        "fleet.expedition_max_metal",
    ),
    setting(
        "expedition_crystal",
        Number,
        327_675.0,
        "fleet.expedition_max_crystal",
    ),
    setting(
        "expedition_deuterium",
        Number,
        218_450.0,
        "fleet.expedition_max_deuterium",
    ),
    setting(
        "expedition_pirates",
        Percent,
        30.0,
        "fleet.expedition_pirate_percent",
    ),
    setting(
        "expedition_aliens",
        Percent,
        50.0,
        "fleet.expedition_alien_percent",
    ),
    constant(
        "expedition_dark_matter",
        255.0,
        "platform-db/src/fleet/expedition.rs",
        "LARGEST_DARK_MATTER_FIND",
        1.0,
    ),
    // Alliances and joint attacks
    rule("alliance_name_min", Number, || {
        game_alliance::NAME_MIN_CHARS as f64
    }),
    rule("alliance_name_max", Number, || {
        game_alliance::NAME_MAX_CHARS as f64
    }),
    rule("alliance_tag_min", Number, || {
        game_alliance::TAG_MIN_CHARS as f64
    }),
    rule("alliance_tag_max", Number, || {
        game_alliance::TAG_MAX_CHARS as f64
    }),
    rule("war_days", Number, || f64::from(game_alliance::WAR_DAYS)),
    setting("alliance_cost", Number, 50_000.0, "alliance.creation_cost"),
    setting("alliance_members", Number, 100.0, "alliance.max_members"),
    setting(
        "treasury_in",
        Number,
        5_000_000.0,
        "alliance.treasury_daily_deposit",
    ),
    setting(
        "treasury_out",
        Number,
        1_000_000.0,
        "alliance.treasury_daily_withdrawal",
    ),
    constant(
        "open_applications",
        5.0,
        "platform-db/src/alliance/members.rs",
        "MAX_OPEN_APPLICATIONS",
        1.0,
    ),
    setting("joint_players", Number, 5.0, "fleet.acs_max_participants"),
    setting("joint_delay", Percent, 30.0, "fleet.acs_max_delay_percent"),
    setting(
        "depot_supply",
        Number,
        10_000.0,
        "fleet.depot_deuterium_per_hour",
    ),
    setting(
        "holding_fleets",
        Number,
        15.0,
        "fleet.acs_max_holding_fleets",
    ),
    // Market
    setting("market_fee", Percent, 10.0, "marketplace.fee_percent"),
    setting(
        "market_hours",
        Number,
        48.0,
        "marketplace.listing_duration_hours",
    ),
    setting("market_factor", Number, 2.0, "marketplace.max_ratio_factor"),
    setting("market_open", Number, 10.0, "marketplace.max_open_listings"),
    setting(
        "market_per_hour",
        Number,
        20.0,
        "marketplace.listings_per_hour",
    ),
    // Messages and chat
    words(
        "message_edit_minutes",
        30.0,
        "crates/platform-db/src/chat.rs",
        "INTERVAL '30 minutes'",
    ),
    words(
        "message_delete_minutes",
        5.0,
        "crates/platform-db/src/chat.rs",
        "INTERVAL '5 minutes'",
    ),
    rule("message_length", Number, || {
        game_messaging::BODY_MAX_CHARS as f64
    }),
    rule("report_messages", Number, || {
        game_messaging::REPORT_CONTEXT_MESSAGES as f64
    }),
    setting("messages_per_minute", Number, 10.0, "messages.per_minute"),
    constant(
        "blocked_players",
        500.0,
        "platform-db/src/blocks.rs",
        "MAX_PLAYER_BLOCKS",
        1.0,
    ),
    words(
        "chat_length",
        500.0,
        "database/sql/steps/149_chat.sql",
        "kind.name, NEW.id, 500, kind.seconds",
    ),
    words(
        "chat_alliance_length",
        1_000.0,
        "database/sql/steps/149_chat.sql",
        "'alliance', NEW.id, 1000, 2)",
    ),
    words(
        "chat_pause",
        3.0,
        "database/sql/steps/149_chat.sql",
        "('global', 3)",
    ),
    words(
        "chat_long_pause",
        5.0,
        "database/sql/steps/149_chat.sql",
        "('trade', 5), ('help', 5)",
    ),
    // Protection and vacation
    setting(
        "protected_below",
        Number,
        5_000.0,
        "combat.noob_protection_points",
    ),
    setting(
        "protected_factor",
        Number,
        5.0,
        "combat.noob_protection_multiplier",
    ),
    constant(
        "vacation_hours",
        48.0,
        "platform-db/src/gameplay/vacation.rs",
        "MIN_VACATION_SECONDS",
        HOUR,
    ),
    // Rankings
    rule("per_point", Number, || {
        game_leaderboard::RESOURCES_PER_POINT as f64
    }),
    constant(
        "shown_badges",
        3.0,
        "game-achievements/src/lib.rs",
        "MAX_SHOWN_BADGES",
        1.0,
    ),
    // Account
    constant(
        "backup_codes",
        10.0,
        "platform-auth/src/second_factor.rs",
        "RECOVERY_CODE_COUNT",
        1.0,
    ),
    words(
        "sessions",
        5.0,
        "crates/platform-auth/src/lib.rs",
        "max_sessions_per_user: 5,",
    ),
    constant(
        "verify_hours",
        24.0,
        "platform-db/src/auth/action_tokens.rs",
        "EMAIL_VERIFICATION_SECONDS",
        HOUR,
    ),
    words(
        "verify_days",
        7.0,
        "database/sql/steps/248_sessions_verification_limit_dead_messages.sql",
        "NEW.verification_due_at := now() + interval '7 days'",
    ),
    constant(
        "undo_days",
        7.0,
        "platform-db/src/auth/action_tokens.rs",
        "EMAIL_CHANGE_UNDO_SECONDS",
        DAY,
    ),
    constant(
        "reset_hours",
        1.0,
        "platform-db/src/auth/action_tokens.rs",
        "PASSWORD_RESET_SECONDS",
        HOUR,
    ),
    // Assistants
    setting("tokens", Number, 10.0, "mcp.tokens_per_person"),
    setting("token_days", Number, 365.0, "mcp.token_days_max"),
    // Privacy
    words(
        "export_days",
        7.0,
        "crates/app-privacy-worker/src/lib.rs",
        "7 * 24 * 60 * 60",
    ),
    words(
        "export_minutes",
        15.0,
        "crates/app-privacy-worker/src/lib.rs",
        "15 * 60",
    ),
    words(
        "erasure_days",
        14.0,
        "database/sql/steps/52_privacy_lifecycle.sql",
        "INTERVAL '14 days'",
    ),
    // Fair play
    constant(
        "appeal_length",
        2_000.0,
        "platform-db/src/antiabuse/appeals.rs",
        "APPEAL_MAX_CHARS",
        1.0,
    ),
    constant(
        "household",
        5.0,
        "platform-db/src/antiabuse/appeals.rs",
        "MAX_HOUSEHOLD",
        1.0,
    ),
    rule("shipyard_for_probe", Number, || {
        level_of(Unit::EspionageProbe, Building::Shipyard)
    }),
    rule("silo_for_interceptor", Number, || {
        level_of(Unit::AntiBallisticMissile, Building::MissileSilo)
    }),
    rule("silo_for_missile", Number, || {
        level_of(Unit::InterplanetaryMissile, Building::MissileSilo)
    }),
];

fn level_of(unit: Unit, wanted: Building) -> f64 {
    unit.spec()
        .requirements
        .iter()
        .find_map(|requirement| match requirement {
            game_economy::Requirement::Building(building, level) if *building == wanted => {
                Some(f64::from(*level))
            }
            _ => None,
        })
        .unwrap_or(0.0)
}

/// Chances in percent, as `fleet.expedition_outcomes` stores them.
pub const EXPEDITIONS: [(&str, i32); 8] = [
    ("nothing", 25),
    ("metal", 30),
    ("crystal", 15),
    ("deuterium", 10),
    ("darkMatter", 5),
    ("shipLoss", 5),
    ("pirates", 6),
    ("aliens", 4),
];

/// Of each position: highest temperature of the coolest planet, the fewest and
/// the most fields of a colony. `planet_traits` in the database decides.
pub const POSITIONS: [(i32, i32, i32); 15] = [
    (220, 95, 108),
    (170, 97, 110),
    (120, 98, 137),
    (70, 123, 203),
    (60, 148, 210),
    (50, 148, 226),
    (40, 141, 273),
    (30, 169, 246),
    (20, 161, 238),
    (10, 154, 224),
    (0, 148, 204),
    (-10, 136, 171),
    (-50, 109, 121),
    (-90, 81, 93),
    (-130, 65, 74),
];
/// By how much the highest temperature of two planets at one place can differ.
pub const TEMPERATURE_RANGE: i32 = 40;

pub fn find(name: &str) -> Option<&'static Fact> {
    FACTS.iter().find(|fact| fact.name == name)
}

pub(crate) fn value(name: &str) -> f64 {
    find(name).expect("a fact of this list").value()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// `48 * 60 * 60`, `604_800`, `30.0`
    fn calculate(text: &str) -> Option<f64> {
        text.split('*').try_fold(1.0, |product, part| {
            let number: f64 = part.trim().replace('_', "").parse().ok()?;
            Some(product * number)
        })
    }

    #[test]
    fn numbers_of_other_programs_are_theirs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |file: &str| {
            std::fs::read_to_string(root.join(file))
                .unwrap_or_else(|error| panic!("{file}: {error}"))
        };
        let mut wrong = Vec::new();
        for fact in FACTS {
            match fact.source {
                Source::Constant(file, name, divided) => {
                    let text = read(&format!("crates/{file}"));
                    let start = format!("const {name}: ");
                    let found = text
                        .split_once(&start)
                        .and_then(|(_, rest)| rest.split_once(" = "))
                        .and_then(|(_, rest)| rest.split_once(';'))
                        .and_then(|(number, _)| calculate(number));
                    if found.map(|number| number / divided) != Some(fact.value) {
                        wrong.push(format!("{}: {found:?} in {file}", fact.name));
                    }
                }
                Source::Words(file, words) => {
                    if !read(file).contains(words) {
                        wrong.push(format!("{}: {file} no longer says {words}", fact.name));
                    }
                }
                Source::Rule(rule) => {
                    if !rule().is_finite() {
                        wrong.push(fact.name.to_string());
                    }
                }
                Source::Setting(..) => {}
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_name_stands_for_one_number() {
        let mut names: Vec<_> = FACTS.iter().map(|fact| fact.name).collect();
        names.sort_unstable();
        let all = names.len();
        names.dedup();
        assert_eq!(names.len(), all);
        assert_eq!(
            EXPEDITIONS.iter().map(|(_, chance)| chance).sum::<i32>(),
            100
        );
    }

    /// The rules crates carry the same defaults as the settings.
    #[test]
    fn settings_agree_with_the_rules() {
        let (moon, combat) = (MoonRules::default(), game_combat::CombatRules::default());
        for (name, rule) in [
            ("moon_unit", moon.chance_unit as f64),
            ("moon_most", f64::from(moon.chance_cap_percent)),
            ("scan_cost", moon.scan_cost_deuterium as f64),
            ("scan_pause", moon.scan_cooldown_seconds as f64),
            ("gate_pause", moon.jump_gate_cooldown_seconds as f64),
            ("lunar_base_fields", f64::from(moon.fields_per_lunar_base)),
            ("lunar_base_most", f64::from(moon.max_lunar_base)),
            ("rounds", f64::from(combat.max_rounds)),
            ("loot", f64::from(combat.loot_share) / 100.0),
            ("debris", f64::from(combat.debris_metal_share) / 100.0),
            ("rebuild", f64::from(combat.defence_rebuild_chance) / 100.0),
        ] {
            assert_eq!(value(name), rule, "{name}");
        }
    }
}
