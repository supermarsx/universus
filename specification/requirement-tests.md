# The test of each requirement

Part of the [specification](spec.md). One line for each requirement: the test that proves it, or why there is none. `node scripts/check-documents.mjs` fails if a requirement is missing here or a test does not exist.

- **(part)** after a test: it proves only a part of the requirement; the rest was compared by reading the program.
- **By hand:** no automatic test. The program was compared by reading it, or a person has to judge.
- **Open:** not built, or nothing proves it yet. [Section 8 of spec.md](spec.md#8-where-the-program-differs) says what differs.

Short names of the test files:

| Short | File |
| --- | --- |
| `db/` | `crates/platform-db/tests/*_postgres.rs` |
| `dbsrc/` | `crates/platform-db/src/*.rs` |
| `gw/` | `crates/app-api-gateway/tests/*_postgres.rs` |
| `adm/` | `crates/app-admin-api/tests/*_postgres.rs` |
| `mcp/` | `crates/app-mcp-gateway/tests/*_postgres.rs` |
| `sch/` | `crates/app-scheduler-worker/tests/*_postgres.rs` |
| `mail/` | `crates/app-email-worker/tests/*_postgres.rs` |
| `pics/` | `crates/app-planet-worker/tests/*_postgres.rs` |
| `priv/` | `crates/app-privacy-worker/tests/*_postgres.rs` |
| `shard/` | `crates/app-sharding-worker/tests/*_postgres.rs` |
| `bots/` | `crates/app-bot-api/tests/*_postgres.rs` |
| `live/` | `crates/app-realtime-gateway/tests/*.rs` |
| `site/` | `crates/app-web-frontend/src/*.rs` |
| `pages/` | `crates/app-web-frontend/tests/*.rs` |
| `staff/` | `tests/**.rs` |
| `econ/` | `crates/game-economy/tests/*.rs` |
| `fleet/` | `crates/game-fleet/tests/*.rs` |
| `combat/` | `crates/game-combat/tests/*.rs` |
| `moon/` | `crates/game-moon/tests/*.rs` |
| `pay/` | `crates/adapter-provider-payments/tests/*.rs` |

Tests of the page scripts are in `crates/app-web-frontend/tests/client`; `pages/client::browser_script_tests_pass` runs them.

## General, settings, release

| Requirement | Test |
| --- | --- |
| GEN-001 | By hand: the workspace is Rust, the pages come from Rust, and all state is in PostgreSQL |
| GEN-002 | `sch/world::doubling_the_speed_changes_flights_and_production_from_then_on` |
| GEN-003 | `gw/fleet_routes::a_preview_refuses_what_a_launch_would_refuse` (part) |
| GEN-004 | `db/clock_steps::due_orders_of_all_queues_are_done_in_the_pass_that_finds_them`, `db/fleet::durable_fleet_is_idempotent_tenant_safe_and_restart_deterministic` (part) |
| GEN-005 | `gw/notifications::a_failing_query_is_a_503` (part) |
| GEN-006 | `gw/notifications::a_failing_query_is_a_503`, `crates/app-api-gateway/tests/routes/config.rs::settings_answer_503_without_a_working_database` |
| GEN-007 | `db/premium::two_purchases_at_once_with_funds_for_one`, `db/marketplace::mkt_004_fifty_acceptances_at_once_make_one_trade` |
| GEN-008 | `crates/app-web-frontend/tests/client/clock.test.mjs` |
| GEN-009 | By hand: a rule for how work is reported |
| GEN-010 | `sch/world::a_player_in_another_universe_sees_nothing`, `db/moons::another_players_moon_is_not_found` |
| GEN-011 | `db/promotions::cosmetics_change_nothing_in_the_game` (part) |
| GEN-012 | `gw/orders::an_amount_that_is_no_whole_number_is_a_bad_request` |
| SET-001 | `db/config::set_004_every_shipped_default_is_accepted_and_every_group_exists`, `db/setting_bounds::settings_that_do_nothing_are_not_offered` |
| SET-002 | `db/config::set_002_a_refused_value_leaves_the_old_one_in_force`, `gw/setting_bounds::the_game_goes_on_at_both_bounds_of_every_setting`, `db/setting_bounds::a_map_does_not_shrink_past_a_planet_or_a_debris_field` |
| SET-003 | `db/config::set_003_004_005_a_change_reaches_other_instances_is_recorded_and_resets` |
| SET-004 | `db/config::set_004_a_category_resets_as_a_whole_and_leaves_the_others` |
| SET-005 | `crates/app-api-gateway/tests/routes/config.rs::act_013_an_administrator_changes_and_resets_settings_on_every_instance` |
| SET-006 | `crates/app-api-gateway/tests/routes/config.rs::set_006_players_see_the_balance_without_secrets_or_limits` |
| SET-007 | `db/config::set_007_a_snapshot_never_mixes_two_changes` |
| SET-008 | `sch/world::doubling_the_speed_changes_flights_and_production_from_then_on`, `db/galaxy::doubling_the_speed_shortens_the_next_flight_only` |
| REL-001 | By hand: a rule for the release |
| REL-002 | By hand: a rule for the release |
| REL-003 | Open: the restart segment passed, but two consecutive clean full journeys are still required. |
| REL-004 | Open: [the million-request trial](acceptance-2026-12-26.md) reported 14 unexplained resource and 14 ship changes. Repeat with the corrected ledger. |
| REL-005 | By hand: [Release notes and outstanding reviews](release-notes.md) |
| REL-006 | By hand: a rule for the release |

## Universe, planets, economy

| Requirement | Test |
| --- | --- |
| UNI-001 | `db/setting_bounds::a_map_does_not_shrink_past_a_planet_or_a_debris_field`, `db/setting_bounds::the_map_cannot_be_larger_than_the_planets_table`, `db/setting_bounds::a_colony_fleet_to_a_place_outside_the_map_comes_home` |
| UNI-002 | `gw/universe_maintenance::a_player_chooses_the_universe_and_a_closed_one_refuses` |
| UNI-003 | `db/galaxy::uni_003_players_see_only_their_own_universe`, `gw/galaxy_routes::two_players_see_each_other_and_nobody_from_another_universe` |
| UNI-004 | `db/galaxy::uni_004_settings_are_checked_saved_and_recorded`, `gw/sharding::an_announcement_reaches_the_universe_it_is_for` |
| UNI-005 | `db/galaxy::uni_005_registration_reads_the_switch_and_the_state`, `db/universe_checks::uni_005_a_closed_universe_refuses_a_sign_up` |
| UNI-006 | `db/universe_checks::uni_006_due_events_wait_for_the_end_of_maintenance`, `gw/universe_maintenance::every_state_that_stops_play_has_its_code` |
| UNI-007 | `db/galaxy::uni_007_statistics_are_the_counts_in_the_database` |
| UNI-008 | `gw/universe_landing::staff_can_start_the_merge_themselves_and_cancel_until_it_switches`, `gw/universe_landing::only_a_superadmin_with_a_recent_proof_announces_and_no_launch_slips_past` |
| UNI-009 | `db/galaxy::uni_009_a_merge_keeps_everything_and_moves_colliding_planets`, `db/galaxy::a_merge_of_two_speeds_credits_each_planet_at_its_own` |
| UNI-010 | `db/galaxy::uni_010_a_merge_waits_for_maintenance_fleets_and_trades`, `gw/universe_landing::universes_with_fleets_of_every_mission_land_and_merge` |
| UNI-011 | `gw/galaxy_routes::two_players_see_each_other_and_nobody_from_another_universe` |
| UNI-012 | `gw/galaxy_routes::two_players_see_each_other_and_nobody_from_another_universe` (part) |
| PLN-001 | `db/registration::pln_001_homes_are_on_positions_4_to_12_and_spread_even_when_many_register_at_once`, `db/registration::pln_001_the_last_free_place_is_found_and_then_registration_is_refused` |
| PLN-002 | `db/gameplay::a_new_planet_gets_the_saved_starting_stock`, `db/config::shipped_defaults_match_the_rules_crates_and_the_specification` |
| PLN-003 | `db/gameplay::planets_keep_their_traits` |
| PLN-004 | `db/gameplay::a_colony_without_mines_earns_the_base_income` |
| PLN-005 | `gw/gameplay_routes::a_full_planet_refuses_buildings_and_shows_its_fields` |
| PLN-006 | `db/gameplay::a_full_planet_needs_a_terraformer`, `dbsrc/gameplay/types::a_full_planet_takes_only_a_terraformer` |
| PLN-007 | `db/fleet_rules::six_colony_ships_with_room_for_one_give_one_colony`, `db/abandon::the_place_and_the_colony_slot_are_free_again` (part) |
| PLN-008 | `db/gameplay::a_planet_name_has_1_to_32_characters` |
| PLN-009 | `db/abandon::a_colony_goes_with_its_moon_stock_orders_and_points`, `db/abandon::own_fleets_to_or_from_the_colony_block_it`, `db/abandon::foreign_fleets_under_way_return_with_all_they_carry`, `gw/colony_routes::a_colony_is_given_up_after_the_password` |
| PLN-010 | `db/missiles::the_rules_that_protect_from_attacks_protect_from_missiles`, `db/acs::every_participant_must_pass_the_rules_of_an_attack` |
| PLN-011 | `db/relocation::relocation_is_scoped_timed_and_paid_exactly_once`, `db/config::planet_relocation_uses_bounded_inheritable_settings` |
| ECO-001 | By hand: read in `crates/game-economy/src/lib.rs` |
| ECO-002 | `crates/game-economy/src/lib.rs::test_metal_production_level_10_speed_4`, `crates/game-economy/src/lib.rs::test_deuterium_production_level_5_temp50_speed1`, `db/gameplay::every_production_setting_changes_what_a_planet_earns` |
| ECO-003 | `crates/game-economy/src/lib.rs::test_fusion_reactor_energy_level_5_tech3`, `dbsrc/gameplay/settle::fusion_depletion_splits_the_interval_and_never_grants_post_fuel_output` |
| ECO-004 | `crates/game-economy/src/lib.rs::test_energy_consumption_metal_mine_level_5`, `crates/game-economy/src/lib.rs::test_energy_consumption_deuterium_level_3` |
| ECO-005 | `dbsrc/gameplay/settle::energy_deficit_clamps_mine_output_to_available_generation` |
| ECO-006 | `crates/game-economy/src/lib.rs::test_storage_capacity_level_1`, `crates/game-economy/src/lib.rs::test_storage_capacity_level_10` |
| ECO-007 | `dbsrc/gameplay/settle::storage_caps_new_production_without_destroying_existing_overflow` |
| ECO-008 | `db/gameplay::the_stock_does_not_depend_on_how_often_a_planet_is_read`, `db/galaxy::a_speed_change_does_not_reach_back`, `db/gameplay::a_year_with_many_changes_is_settled_at_once` |
| ECO-009 | `db/gameplay::modifiers_feed_the_displayed_rate_and_the_credited_amount` |
| ECO-010 | `dbsrc/gameplay/settle::the_cases_for_the_forecast_of_the_pages_are_up_to_date`, `crates/app-web-frontend/tests/client/forecast.test.mjs`, `tests/a11y/forecast.mjs` |
| ECO-011 | `crates/app-web-frontend/tests/client/forecast.test.mjs`, `tests/a11y/forecast.mjs` |
| ECO-012 | `crates/app-web-frontend/tests/client/forecast.test.mjs`, `tests/a11y/forecast.mjs` (part: one planet) |
| ECO-013 | `gw/gameplay_routes::a_shortage_of_energy_is_explained_with_its_ways_out`, `crates/app-web-frontend/tests/client/energy.test.mjs`, `crates/app-web-frontend/tests/client/tooltip.test.mjs` |
| ECO-014 | `gw/gameplay_routes::a_shortage_of_energy_is_explained_with_its_ways_out`, `crates/app-web-frontend/tests/client/energy.test.mjs` |
| ECO-015 | `gw/gameplay_routes::a_shortage_of_energy_is_explained_with_its_ways_out`, `dbsrc/gameplay/outlook::a_mine_too_many_lowers_the_output`, `crates/app-web-frontend/tests/client/energy.test.mjs` |
| ECO-016 | `gw/gameplay_routes::a_shortage_of_energy_is_explained_with_its_ways_out`, `dbsrc/gameplay/outlook::the_smallest_order_that_covers_the_demand_is_found`, `dbsrc/gameplay/outlook::a_reactor_that_burns_the_stock_empty_is_no_way_out` |
| ECO-017 | `crates/app-web-frontend/tests/client/energy.test.mjs` |

## Buildings, research, units

| Requirement | Test |
| --- | --- |
| BLD-001 | `econ/unit_table::level_costs_match_hand_calculation`, `gw/gameplay_routes::saved_prices_and_times_apply_to_quotes_and_orders` |
| BLD-002 | `gw/gameplay_routes::demolition_requires_an_explicit_level_and_obeys_the_admin_switch`, `db/gameplay::durable_gameplay_schema_and_repository_round_trip` (part) |
| BLD-003 | `db/gameplay::buildings_wait_for_each_other_up_to_the_saved_limit`, `db/premium::the_commander_makes_the_building_queue_longer` |
| BLD-004 | `crates/game-economy/src/lib.rs::test_building_construction_time_with_robotics_and_nanite`, `gw/gameplay_routes::saved_prices_and_times_apply_to_quotes_and_orders` |
| BLD-005 | `db/gameplay::a_waiting_building_is_paid_when_it_starts` |
| BLD-006 | `db/gameplay::concurrent_cancels_refund_once`, `db/gameplay::buildings_wait_for_each_other_up_to_the_saved_limit` |
| BLD-007 | `db/gameplay::one_poisoned_row_does_not_stop_the_others`, `db/gameplay::a_refund_that_cannot_be_paid_is_owed_and_paid_once_later` |
| BLD-008 | `db/live_events::every_completion_reaches_its_player_once` |
| BLD-009 | `db/gameplay::linked_laboratories_take_part_in_research`, `db/gameplay::a_space_dock_returns_part_of_the_lost_ships`, `db/acs::a_depot_pays_for_a_longer_stay_once_and_within_its_limit` |
| BLD-010 | `db/gameplay::a_facility_in_use_cannot_be_upgraded` |
| BLD-011 | `db/gameplay::a_space_dock_returns_part_of_the_lost_ships`, `db/fleet_rules::a_space_dock_keeps_ships_out_of_the_debris`, `gw/gameplay_routes::ships_are_claimed_from_the_space_dock` |
| BLD-012 | `econ/unit_table::unknown_names_are_errors`, `econ/unit_table::impossible_levels_and_amounts_are_errors` |
| RES-001 | `econ/unit_table::level_costs_match_hand_calculation` (part) |
| RES-002 | By hand: the refusal of a second research was read; no test sends one |
| RES-003 | `crates/game-economy/src/lib.rs::test_research_time_basic`, `gw/gameplay_routes::saved_prices_and_times_apply_to_quotes_and_orders` |
| RES-004 | `db/gameplay::linked_laboratories_take_part_in_research`, `db/live_events::every_completion_reaches_its_player_once` (part) |
| RES-005 | `db/gameplay::linked_laboratories_take_part_in_research`, `dbsrc/gameplay/research::the_network_adds_the_best_laboratories_that_qualify` |
| RES-006 | `gw/gameplay_routes::the_tech_tree_agrees_with_the_order_check`, `econ/unit_table::requirements_follow_the_specification_and_the_classic_tree` |
| RES-007 | `gw/gameplay_routes::all_research_costs_together_are_those_of_each_technology_alone` |
| SHP-001 | `econ/unit_table::every_unit_matches_the_published_data_sheet`, `econ/unit_table::rapid_fire_matches_the_published_table` |
| SHP-002 | `crates/game-economy/src/lib.rs::test_shipyard_construction_time_light_fighter` |
| SHP-003 | `db/gameplay::units_arrive_one_by_one_and_a_cancel_refunds_the_rest` |
| SHP-004 | `db/gameplay::defences_and_missiles_are_built_within_their_limits` |
| SHP-005 | `db/gameplay::units_arrive_one_by_one_and_a_cancel_refunds_the_rest` |
| SHP-006 | `econ/unit_table::structure_equals_metal_plus_crystal`, `econ/unit_table::classes_decide_debris_combat_and_limits` |
| SHP-007 | `db/gameplay::units_arrive_one_by_one_and_a_cancel_refunds_the_rest`, `db/live_events::every_completion_reaches_its_player_once` |
| SHP-008 | `db/missiles::a_launch_needs_silo_stock_range_and_one_galaxy`, `db/missiles::an_impact_is_intercepted_first_and_destroys_defences_only` |
| SHP-009 | `db/gameplay::waiting_orders_are_limited_and_follow_without_a_gap` |

## Fleets, espionage, debris

| Requirement | Test |
| --- | --- |
| FLT-001 | `db/hostile_fleet::every_other_mission_type_resolves` (part) |
| FLT-002 | By hand: the conditions of each mission were read; no test goes through all of them |
| FLT-003 | By hand: the check of the owner was read |
| FLT-004 | `db/missiles::the_rules_that_protect_from_attacks_protect_from_missiles`, `db/acs::every_participant_must_pass_the_rules_of_an_attack` |
| FLT-005 | `fleet/movement::battleship_to_the_next_galaxy_takes_15662_seconds`, `fleet/movement::a_moon_is_five_from_its_planet` |
| FLT-006 | `fleet/movement::higher_drives_shorten_the_flight`, `fleet/movement::research_never_makes_a_ship_slower` |
| FLT-007 | `fleet/movement::speed_settings_change_the_duration`, `db/fleet_rules::a_preview_matches_the_launch_and_changes_nothing` |
| FLT-008 | `db/fleet_rules::flights_take_the_documented_time` |
| FLT-009 | `fleet/movement::fuel_follows_the_classic_formula` |
| FLT-010 | `fleet/movement::cargo_must_fit_beside_the_fuel` |
| FLT-011 | `fleet/movement::waiting_costs_a_tenth_of_consumption_per_hour` |
| FLT-012 | `fleet/movement::impossible_fleets_are_refused`, `fleet/movement::the_largest_accepted_fleet_does_not_overflow` (part) |
| FLT-013 | `db/premium_fleet::fleets_are_faster_and_more` (part) |
| FLT-014 | `db/fleet::durable_fleet_is_idempotent_tenant_safe_and_restart_deterministic` |
| FLT-015 | By hand: the transaction of the launch was read |
| FLT-016 | `db/fleet_rules::a_recall_and_an_arrival_never_both_happen`, `db/fleet_rules::a_fleet_that_is_overdue_cannot_be_recalled` |
| FLT-017 | `db/fleet_rules::fleets_that_cross_are_resolved_once_and_without_deadlock`, `db/hostile_fleet::a_crash_in_battle_is_repeated_once_and_then_counted` |
| FLT-018 | `db/hostile_fleet::failing_fleets_return_everything_and_do_not_delay_healthy_ones`, `dbsrc/fleet/attempts::pauses_double_up_to_an_hour` |
| FLT-019 | `gw/fleet_routes::a_transport_is_previewed_sent_delivered_and_comes_home`, `db/fleet_rules::a_changed_target_sends_every_fleet_home_with_its_cargo` |
| FLT-020 | `db/fleet_rules::six_colony_ships_with_room_for_one_give_one_colony`, `db/fleet_rules::two_players_cannot_settle_the_same_position` |
| FLT-021 | `db/acs::an_attack_is_seen_coming_by_the_target_and_its_guests_only`, `db/acs::the_target_is_told_once_that_an_attack_is_over` |
| FLT-022 | `db/fleet_rules::a_fleet_without_its_origin_lands_on_the_home_planet`, `db/hostile_fleet::a_destroyed_moon_neither_swallows_nor_strands_fleets` |
| FLT-023 | `gw/fleet_lists::finished_fleets_are_not_under_way_and_past_flights_come_in_pages`, `crates/app-web-frontend/tests/client/clock.test.mjs` |
| FLT-024 | `db/fleet_rules::a_preview_matches_the_launch_and_changes_nothing` |
| FLT-025 | `gw/fleet_routes::a_transport_is_previewed_sent_delivered_and_comes_home` |
| FLT-026 | `db/galaxy::doubling_the_speed_shortens_the_next_flight_only` |
| FLT-027 | `db/fleet_order::any_number_of_workers_gives_the_result_of_one`, `db/fleet_order::a_few_of_many_due_fleets_are_found_without_a_look_at_all`, `db/fleet_order::a_look_at_a_place_reads_that_place_alone`, `db/fleet_order::a_transport_waits_for_an_attack_that_lands_before_it`, `db/shard_moves_everything::fleets_at_one_place_land_in_their_order_after_a_move`, on Unix `sch/stop::wrk_005_fleets_that_take_too_long_arrive_once_with_the_next_scheduler` |
| EXP-001 | `db/fleet_rules::expeditions_wait_and_bring_what_the_table_says` |
| EXP-002 | `db/fleet_rules::expeditions_wait_and_bring_what_the_table_says` |
| EXP-003 | `dbsrc/fleet/expedition::the_shipped_table_gives_the_documented_shares` |
| EXP-004 | `db/fleet_rules::expeditions_wait_and_bring_what_the_table_says` |
| EXP-005 | `db/fleet_rules::an_expedition_result_does_not_change_when_it_is_retried` |
| EXP-006 | `db/premium::an_expedition_adds_an_entry` |
| ESP-001 | `db/reports::a_spy_report_shows_only_what_was_revealed` |
| ESP-002 | `crates/game-espionage/src/lib.rs::test_report_detail_edge_fleet_boundary`, `db/reports::a_spy_report_shows_only_what_was_revealed` |
| ESP-003 | `db/hostile_fleet::spies_that_are_caught_are_lost_and_bring_no_report`, `crates/game-espionage/src/lib.rs::test_counter_espionage_chance_clamped_at_one` |
| ESP-004 | `db/hostile_fleet::spies_that_are_caught_are_lost_and_bring_no_report` |
| ESP-005 | `db/hostile_fleet::spies_that_are_caught_are_lost_and_bring_no_report` |
| ESP-006 | `db/reports::a_spy_report_shows_only_what_was_revealed` |
| ESP-007 | `db/fleet_rules::espionage_launches_are_limited_per_minute_and_per_target`, `gw/fleet_routes::too_many_espionage_launches_are_told_when_to_come_back` |
| DEB-001 | `combat/invariants::every_battle_keeps_the_books_balanced`, `db/fleet_rules::a_space_dock_keeps_ships_out_of_the_debris` |
| DEB-002 | `db/fleet_rules::debris_makes_a_moon_once` (part) |
| DEB-003 | `db/fleet_rules::recyclers_collect_without_escort_holds_and_never_more_than_there_is`, `db/fleet_rules::specialist_salvagers_take_only_new_wreckage_and_can_harvest_again` |
| DEB-004 | `db/fleet_rules::recyclers_collect_without_escort_holds_and_never_more_than_there_is` |
| DEB-005 | `db/galaxy::uni_003_players_see_only_their_own_universe` |

## Combat, joint attacks, vacation

| Requirement | Test |
| --- | --- |
| CMB-001 | `combat/invariants::every_battle_keeps_the_books_balanced` (part) |
| CMB-002 | `combat/battle_rules::battles_without_an_opponent_end_at_once` |
| CMB-003 | `combat/battle_rules::shots_below_one_percent_of_the_shield_bounce`, `combat/battle_rules::bad_input_is_an_error` |
| CMB-004 | `combat/battle_rules::fire_is_simultaneous`, `crates/game-combat/src/engine.rs::mixed_shots_land_in_random_order_and_all_of_them` |
| CMB-005 | `combat/battle_rules::shots_below_one_percent_of_the_shield_bounce` |
| CMB-006 | `combat/battle_rules::explosion_chance_is_the_share_of_hull_lost` |
| CMB-007 | `combat/battle_rules::rapid_fire_occurs_and_can_be_switched_off` |
| CMB-008 | By hand: read in `crates/game-combat/src/engine.rs` |
| CMB-009 | `combat/battle_rules::mutual_destruction_in_a_joint_battle_is_a_draw`, `db/fleet_rules::mutual_destruction_is_a_draw_without_loot` |
| CMB-010 | `combat/battle_rules::loot_respects_the_share_and_the_free_hold` |
| CMB-011 | `combat/battle_rules::satellites_and_defences_take_part`, `db/config::shipped_defaults_match_the_rules_crates_and_the_specification` (part) |
| CMB-012 | `combat/battle_rules::satellites_and_defences_take_part` |
| CMB-013 | `combat/battle_rules::a_seed_always_gives_the_same_report`, `db/reports::both_sides_read_a_battle_and_nobody_else` |
| CMB-014 | `combat/battle_rules::one_deathstar_beats_a_hundred_light_fighters` |
| CMB-015 | `combat/large_battles::large_battles_stay_far_inside_the_worker_lease` (part: 10 seconds as built for release, 60 as built for tests) |
| CMB-016 | `db/fleet_rules::a_battle_uses_both_sides_and_the_saved_settings_and_can_be_replayed`, `db/acs::a_scheduler_killed_in_a_joint_battle_leaves_nothing_behind` |
| CMB-017 | `db/reports::both_sides_read_a_battle_and_nobody_else`, `db/battle_notices::a_battle_tells_each_side_once_in_every_way` |
| CMB-018 | `db/reports::both_sides_read_a_battle_and_nobody_else`, `db/reports::a_participant_shows_a_battle_to_the_alliance` |
| CMB-019 | By hand: the page for a report was read |
| CMB-020 | `db/acs::the_simulator_gives_the_result_of_the_real_battle`, `gw/simulator::a_request_cannot_load_the_server` |
| CMB-021 | `combat/battle_rules::bad_input_is_an_error` |
| ACS-001 | `db/acs::an_invitation_is_refused_with_one_answer_for_every_reason`, `gw/acs_routes::an_invitation_can_be_declined_and_needs_a_verified_address` |
| ACS-002 | `db/acs::the_group_is_full_at_its_limit` |
| ACS-003 | `crates/game-acs/src/lib.rs::the_latest_departure_is_accepted_and_one_second_later_is_not`, `db/acs::a_slower_fleet_delays_the_group_by_at_most_the_allowed_share` |
| ACS-004 | `crates/game-acs/src/lib.rs::a_fleet_may_hold_up_the_group_by_three_tenths_of_the_remaining_time` |
| ACS-005 | `db/acs::two_attackers_and_an_ally_of_the_defender_fight_one_battle`, `gw/acs_routes::a_joint_attack_goes_over_http_from_the_invitation_to_the_report` |
| ACS-006 | `db/acs::two_attackers_and_an_ally_of_the_defender_fight_one_battle` |
| ACS-007 | `db/acs::a_recall_leaves_the_group_running_under_the_next_leader` |
| ACS-008 | `db/acs::two_attackers_and_an_ally_of_the_defender_fight_one_battle` (part) |
| ACS-009 | `db/acs::every_participant_must_pass_the_rules_of_an_attack`, `db/acs::whoever_may_no_longer_fight_flies_home_and_the_others_go_on` |
| ACS-010 | `db/acs::a_moon_destruction_never_becomes_a_joint_attack` |
| ACS-011 | `db/acs::a_depot_pays_for_a_longer_stay_once_and_within_its_limit`, `crates/game-acs/src/lib.rs::a_depot_gives_its_hourly_amount_and_no_more` |
| ACS-012 | `db/acs::an_invitation_is_refused_with_one_answer_for_every_reason` (part) |
| VAC-001 | `db/gameplay::in_vacation_everything_stands_still`, `gw/gameplay_routes::vacation_is_switched_through_the_routes` |
| VAC-002 | `db/gameplay::in_vacation_everything_stands_still` |
| VAC-003 | `db/gameplay::vacation_protects_and_waits_for_fleets`, `db/missiles::own_missiles_block_vacation_and_incoming_missiles_delay_it` |
| VAC-004 | `db/fleet_rules::a_vacation_turns_hostile_fleets_back_and_lets_deliveries_in` |
| VAC-005 | `db/gameplay::in_vacation_everything_stands_still`, `db/moons::vacation_stops_everything_on_a_moon` |
| VAC-006 | `sch/accounts::scheduled_vacation_starts_and_returns_without_a_player_request`, `db/galaxy::uni_003_players_see_only_their_own_universe`, `adm/admin::act_004_a_banned_player_produces_nothing` |

## Moons

| Requirement | Test |
| --- | --- |
| MOO-001 | `moon/mechanics::moon_chance_follows_section_2`, `db/moons::two_million_debris_and_a_winning_seed_create_one_moon` |
| MOO-002 | `db/moons::two_million_debris_and_a_winning_seed_create_one_moon` |
| MOO-003 | `db/fleet_rules::debris_makes_a_moon_once` |
| MOO-004 | `moon/mechanics::diameters_follow_section_2_1` |
| MOO-005 | `db/fleet_rules::debris_makes_a_moon_once`, `db/moons::a_destroyed_moon_takes_everything_on_it_and_its_points` |
| MOO-006 | `db/galaxy::uni_009_a_merge_keeps_everything_and_moves_colliding_planets`, `db/abandon::a_colony_goes_with_its_moon_stock_orders_and_points` (part) |
| MOO-007 | `db/galaxy::uni_003_players_see_only_their_own_universe` |
| MOO-008 | `db/fleet_rules::debris_makes_a_moon_once` |
| MOO-009 | `moon/mechanics::a_new_moon_has_one_field_and_each_lunar_base_adds_two`, `moon/mechanics::moons_refuse_silos_full_grids_and_an_eleventh_lunar_base` |
| MOO-010 | `dbsrc/gameplay/moon::moo_010_a_bare_moon_takes_only_a_lunar_base` |
| MOO-011 | `moon/mechanics::moon_buildings_follow_section_4`, `econ/unit_table::level_costs_match_hand_calculation` |
| MOO-012 | `econ/unit_table::buildings_know_where_they_may_stand`, `db/moons::moon_buildings_are_paid_by_the_moon_and_use_its_fields` |
| MOO-013 | `db/moons::moon_buildings_are_paid_by_the_moon_and_use_its_fields` |
| MOO-014 | `db/moons::moon_buildings_are_paid_by_the_moon_and_use_its_fields` |
| MOO-015 | `db/moons::a_moon_shipyard_builds_ships_and_defences_on_the_moon` |
| MOO-016 | `db/moons::a_moon_shipyard_builds_ships_and_defences_on_the_moon`, `econ/unit_table::buildings_know_where_they_may_stand` |
| MOO-017 | `db/moons::moon_buildings_are_paid_by_the_moon_and_use_its_fields` |
| MOO-018 | `db/moons::another_players_moon_is_not_found`, `gw/moon_routes::a_moon_is_shown_to_its_owner_and_not_found_for_others` |
| MOO-019 | `moon/mechanics::phalanx_follows_sections_4_2_and_5`, `db/moons::a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs` |
| MOO-020 | `db/moons::a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs` |
| MOO-021 | `gw/moon_routes::refusals_of_phalanx_and_gate_say_how_long_to_wait` |
| MOO-022 | `db/moons::a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs` |
| MOO-023 | `db/moons::a_phalanx_sees_trade_fleets_without_their_cargo` |
| MOO-024 | `gw/moon_routes::refusals_of_phalanx_and_gate_say_how_long_to_wait` |
| MOO-025 | `db/moons::a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs` |
| MOO-026 | `db/moons::a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs` |
| MOO-027 | `db/moons::a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs` |
| MOO-028 | `db/moons::a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs` |
| MOO-029 | `db/moons::a_jump_moves_ships_only_and_starts_both_cooldowns`, `moon/mechanics::jump_gate_follows_section_4_3` |
| MOO-030 | `db/moons::a_jump_moves_ships_only_and_starts_both_cooldowns`, `moon/mechanics::jump_gate_follows_section_4_3` |
| MOO-031 | `db/moons::a_jump_moves_ships_only_and_starts_both_cooldowns` |
| MOO-032 | `db/moons::a_jump_moves_ships_only_and_starts_both_cooldowns` |
| MOO-033 | `db/moons::a_jump_moves_ships_only_and_starts_both_cooldowns` |
| MOO-034 | `db/moons::a_jump_moves_ships_only_and_starts_both_cooldowns` |
| MOO-035 | By hand: the pages for phalanx and gate were read |
| MOO-036 | `db/hostile_fleet::moon_destruction_launches_fights_and_returns` |
| MOO-037 | `fleet/movement::moon_destruction_takes_at_least_thirty_minutes`, `db/acs::a_moon_destruction_never_becomes_a_joint_attack` |
| MOO-038 | `db/moons::one_destroy_mission_per_moon_and_hour`, `gw/colony_routes::a_second_destroy_mission_is_told_how_long_to_wait` |
| MOO-039 | `db/fleet_rules::a_failed_moon_attack_costs_single_deathstars_and_needs_a_victory` |
| MOO-040 | `db/fleet_rules::a_failed_moon_attack_costs_single_deathstars_and_needs_a_victory` |
| MOO-041 | `moon/mechanics::destruction_chances_match_hand_calculation`, `db/moons::ten_thousand_attacks_follow_the_formula` |
| MOO-042 | `moon/mechanics::ten_thousand_attempts_land_within_two_points` |
| MOO-043 | `moon/mechanics::losses_are_rolled_per_ship` |
| MOO-044 | `db/moons::a_destroyed_moon_takes_everything_on_it_and_its_points` |
| MOO-045 | `gw/moon_routes::the_chance_to_destroy_a_moon_is_shown_before_the_launch` |
| MOO-046 | `db/hostile_fleet::a_destroyed_moon_neither_swallows_nor_strands_fleets` |
| MOO-047 | `db/hostile_fleet::a_destroyed_moon_neither_swallows_nor_strands_fleets` |
| MOO-048 | `db/moons::a_destroyed_moon_takes_everything_on_it_and_its_points` |

## Alliances, messages, chat, notifications, delivery

| Requirement | Test |
| --- | --- |
| ALL-001 | `db/alliance::all_001_founding_costs_crystal_and_needs_a_free_player` |
| ALL-002 | `db/alliance::all_002_two_foundations_with_one_tag_give_one_alliance` |
| ALL-003 | `db/alliance::all_003_applications_are_answered_once_by_those_with_the_right`, `db/alliance::all_003_invitations` |
| ALL-004 | `db/alliance::all_004_the_last_place_goes_to_one_and_a_player_joins_one_alliance` |
| ALL-005 | `db/alliance::all_005_all_006_every_action_asks_for_the_rank` |
| ALL-006 | `db/alliance::all_005_all_006_every_action_asks_for_the_rank`, `gw/alliance::members_without_the_right_get_403_and_leaving_ends_membership` |
| ALL-007 | `db/alliance::all_007_membership_and_pacts_decide_who_can_be_attacked` |
| ALL-008 | `db/alliance::all_007_membership_and_pacts_decide_who_can_be_attacked`, `gw/alliance::directory_diplomacy_and_logo` |
| ALL-009 | `db/alliance::all_009_a_war_is_won_by_what_was_destroyed`, `sch/world::a_pact_refuses_attacks_and_a_war_is_scored_and_ends` |
| ALL-010 | `db/alliance::all_010_a_circular_reaches_every_inbox_once` |
| ALL-011 | `db/alliance::all_011_the_founder_hands_over_before_leaving` |
| ALL-012 | `db/alliance::all_012_an_alliance_outlives_its_founder` |
| ALL-013 | `db/alliance::all_013_page_texts_logo_and_directory`, `crates/app-web-frontend/tests/client/social.test.mjs` |
| ALL-014 | `db/alliance::all_014_transports_end_in_the_stock_or_at_home`, `db/alliance::all_014_concurrent_withdrawals_take_out_only_what_is_there`, `db/alliance::all_014_limits_repeats_and_refusals` |
| MSG-001 | `gw/messages::refusals_have_the_right_status`, `db/messaging::sec_009_ten_messages_a_minute_also_when_sent_at_once` |
| MSG-002 | `db/messaging::msg_002_a_message_reaches_only_its_recipient_and_is_kept`, `db/messaging::msg_002_a_retried_send_stores_one_message` |
| MSG-003 | `db/messaging::msg_003_pages_groups_and_reading`, `db/messaging::reports_are_in_the_inbox_by_reference` |
| MSG-004 | `db/messaging::msg_004_deleting_hides_a_message_from_one_side` |
| MSG-005 | `db/messaging::msg_005_blocks`, `db/messaging::unreachable_recipients_all_get_the_same_answer` |
| MSG-006 | `db/messaging::msg_006_moderators_see_the_reported_message_and_five_before_it`, `adm/admin::msg_006_only_reported_messages_open_and_every_opening_is_recorded` |
| MSG-007 | `db/messaging::msg_007_names_alliances_and_circulars`, `db/messaging::reports_have_a_limit` |
| MSG-008 | `crates/app-web-frontend/tests/client/social.test.mjs` (part: names; the text of a message was read) |
| MSG-009 | `db/retention::records_go_after_six_months_and_held_ones_stay` |
| CHT-001 | `db/chat::cht_001_lines_are_stored_paged_and_sent_once`, `db/chat::universes_have_channels_of_their_own` |
| CHT-002 | `db/chat::cht_002_simultaneous_lines_keep_the_pause_and_the_order` |
| CHT-003 | `db/chat::cht_001_lines_are_stored_paged_and_sent_once` |
| CHT-004 | `db/chat::cht_004_alliance_chat_is_for_members_only`, `live/live_sockets::alliance_chat_reaches_members_and_stops_when_they_leave` |
| CHT-005 | `db/chat::cht_005_the_filter_follows_the_settings` |
| CHT-006 | `db/chat::cht_006_a_muted_player_reads_but_does_not_send`, `adm/admin::mutes_and_the_chat_log_act_on_the_real_chat` |
| CHT-007 | `db/chat::cht_006_a_muted_player_reads_but_does_not_send` |
| CHT-008 | `db/chat::cht_008_a_block_hides_lines_from_the_blocker_only`, `live/live_sockets::global_chat_passes_over_those_who_blocked_the_author` |
| CHT-009 | `db/chat::lines_appear_in_the_order_of_their_ids`, `crates/app-web-frontend/tests/client/realtime.test.mjs` |
| CHT-010 | `db/chat::cht_010_staff_sees_public_chat_and_alliance_chat_only_through_a_case` |
| NOT-001 | `db/live_events::every_completion_reaches_its_player_once` (part) |
| NOT-002 | `db/notifications::notification_survives_a_restart_and_is_marked_read_once`, `gw/notifications::a_notification_is_created_listed_and_read_once_across_instances` |
| NOT-003 | `gw/notifications::a_type_that_is_switched_off_is_not_delivered`, `db/notifications::preferences_decide_what_is_stored` |
| NOT-004 | `db/notifications::security_notices_cannot_be_switched_off` |
| NOT-005 | `db/notifications::preferences_decide_what_is_stored` (part) |
| NOT-006 | `mail/delivery::notices_need_consent_and_one_click_ends_them_but_not_security_mail`, `mail/delivery::sms_needs_a_verified_number_and_stays_within_its_limits` |
| NOT-007 | `mail/delivery::a_flood_of_notices_becomes_one_message`, `crates/app-web-frontend/tests/client/social.test.mjs` |
| NOT-008 | `dbsrc/notifications::every_event_has_a_title_in_every_language`, `dbsrc/notifications::only_words_of_a_person_are_stored_as_text`, `db/privacy_coverage::after_an_erasure_nothing_has_a_former_name`, `crates/app-web-frontend/tests/client/social.test.mjs` |
| DLV-001 | `mail/delivery::trouble_with_the_outbox_never_costs_the_notification`, `db/notifications::notify_belongs_to_the_transaction_of_its_caller` |
| DLV-002 | `mail/delivery::two_services_and_a_crash_do_not_send_twice` |
| DLV-003 | `mail/delivery::a_slow_provider_holds_up_nobody_else` |
| DLV-004 | `mail/delivery::failures_are_retried_and_an_unknown_address_gets_nothing_more` |
| DLV-005 | `mail/delivery::notices_need_consent_and_one_click_ends_them_but_not_security_mail`, `mail/delivery::a_signed_complaint_stops_notices_but_not_security_mail` |
| DLV-006 | `mail/delivery::a_receipt_needs_no_consent_but_other_purchase_notices_do` |
| DLV-007 | `mail/delivery::sms_needs_a_verified_number_and_stays_within_its_limits` |
| DLV-008 | `crates/platform-messages/src/email.rs::dlv_008_every_message_renders_in_all_six_languages` |
| DLV-009 | `mail/delivery::a_dead_message_is_queued_again_once_and_dead_links_are_not_sent`, `adm/deliveries::staff_see_dead_messages_and_queue_each_again_once` |
| DLV-010 | `mail/delivery::without_a_provider_the_channel_is_off_and_says_so` |

## Rankings, achievements, market

| Requirement | Test |
| --- | --- |
| RNK-001 | `db/leaderboard::a_completed_building_changes_score_and_rank`, `db/leaderboard::a_recount_gives_the_same_scores` |
| RNK-002 | `db/gameplay::destroyed_units_take_back_the_points_they_gave`, `db/moons::a_destroyed_moon_takes_everything_on_it_and_its_points` |
| RNK-003 | `db/leaderboard::a_completed_building_changes_score_and_rank` |
| RNK-004 | `db/leaderboard::an_alliance_has_the_sum_of_its_members` |
| RNK-005 | `db/leaderboard::pages_own_place_and_daily_history` |
| RNK-006 | `gw/ranking_cache::redis_changes_nothing_and_shards_do_not_mix`, `db/leaderboard::a_cached_order_is_never_served_out_of_date` |
| RNK-007 | `db/leaderboard::pages_own_place_and_daily_history` |
| RNK-008 | `db/leaderboard::banned_erased_and_vacationing_players_are_shown_as_decided`, `db/bots::bots_are_not_ranked_and_buy_nothing` |
| RNK-009 | `gw/rankings::a_profile_tells_others_nothing_private` |
| RNK-010 | `db/leaderboard::a_recount_gives_the_same_scores`, `adm/achievements::seasons_are_created_once_and_score_checks_are_shown`, `tests/admin-pages/browser.mjs` |
| ACH-001 | `db/achievements::every_achievement_is_earned_and_paid_exactly_once` |
| ACH-002 | `db/achievements::playing_earns_achievements` |
| ACH-003 | `db/achievements::every_achievement_is_earned_and_paid_exactly_once` |
| ACH-004 | `db/achievements::every_achievement_is_earned_and_paid_exactly_once` |
| ACH-005 | `db/achievements::playing_earns_achievements`, `db/achievements::mines_produce_and_deliveries_do_not` |
| ACH-006 | `db/achievements::a_secret_stays_secret_until_it_is_earned` |
| ACH-007 | `db/achievements::a_player_shows_up_to_three_own_badges` |
| ACH-008 | `db/achievements::a_season_ends_once_and_pays_once`, `tests/admin-pages/browser.mjs` |
| ACH-009 | `db/achievements::a_season_ends_once_and_pays_once`, `db/leaderboard::a_universe_merge_joins_the_rankings` |
| ACH-010 | `db/achievements::every_achievement_is_earned_and_paid_exactly_once` |
| ACH-011 | `adm/achievements::changing_an_entry_takes_nothing_away`, `tests/admin-pages/browser.mjs` |
| ACH-012 | `db/achievements::playing_earns_achievements` |
| ACH-013 | `crates/platform-messages/src/email.rs::every_achievement_and_badge_is_translated`, `crates/platform-messages/src/email.rs::a_mail_names_the_achievement_in_the_language_of_the_player` |
| ACH-014 | `db/achievements::a_new_entry_counts_what_was_done_before` |
| MKT-001 | `db/marketplace::mkt_004_goods_arrive_only_with_the_fleets` |
| MKT-002 | `crates/game-marketplace/src/lib.rs::mkt_002_two_different_resources_and_real_amounts` |
| MKT-003 | `db/marketplace::mkt_003_you_cannot_list_or_pay_with_what_you_lack` |
| MKT-004 | `db/marketplace::mkt_004_goods_arrive_only_with_the_fleets` |
| MKT-005 | `db/marketplace::mkt_005_deliveries_are_fleets_but_not_the_players_to_command`, `db/moons::a_phalanx_sees_trade_fleets_without_their_cargo` |
| MKT-006 | `db/marketplace::mkt_004_goods_arrive_only_with_the_fleets` |
| MKT-007 | `db/marketplace::mkt_004_fifty_acceptances_at_once_make_one_trade` |
| MKT-008 | `db/marketplace::mkt_008_cancel_and_expiry_return_everything_once` |
| MKT-009 | `crates/game-marketplace/src/lib.rs::mkt_009_the_fee_is_rounded_down`, `db/marketplace::mkt_004_goods_arrive_only_with_the_fleets` |
| MKT-010 | `crates/game-marketplace/src/lib.rs::mkt_010_the_reference_is_three_two_one`, `crates/game-marketplace/src/lib.rs::mkt_010_the_factor_bounds_both_directions` |
| MKT-011 | `db/marketplace::a_restart_and_two_schedulers_deliver_once` |
| MKT-012 | `db/marketplace::mkt_004_goods_arrive_only_with_the_fleets` |
| MKT-013 | `db/marketplace::mkt_013_limits_blocks_vacation_and_warnings`, `db/marketplace::mkt_013_a_ban_ends_listings_and_lets_deliveries_finish` |

## Payments, shop, advertising, bots

| Requirement | Test |
| --- | --- |
| PAY-001 | `db/payments::a_notice_delivered_ten_times_credits_once` |
| PAY-002 | `db/payments::conditions_of_a_purchase`, `crates/app-web-frontend/tests/client/social.test.mjs` |
| PAY-003 | `db/payments::live_payments_wait_for_every_condition` |
| PAY-004 | `gw/payments::from_the_order_to_the_booster` (part) |
| PAY-005 | `gw/payments::from_the_order_to_the_booster` |
| PAY-006 | `db/payments::a_notice_delivered_ten_times_credits_once` |
| PAY-007 | `db/premium::nothing_but_an_entry_changes_a_balance` |
| PAY-008 | `db/payments::a_notice_delivered_ten_times_credits_once`, `db/payments::notices_in_the_wrong_order_end_the_same` |
| PAY-009 | `db/payments::forged_notices_are_refused`, `pay/stripe::bad_webhooks_are_refused` |
| PAY-010 | `db/premium::two_purchases_at_once_with_funds_for_one` |
| PAY-011 | `db/payments::a_refund_after_spending_leaves_a_debt` |
| PAY-012 | `db/payments::partial_refunds_and_disputes` |
| PAY-013 | `db/payments::the_scheduler_credits_a_payment_whose_notice_was_lost`, `db/payments::the_daily_comparison_reports_differences` |
| PAY-014 | `gw/payments::a_notice_finds_the_shard_of_its_order` |
| PAY-015 | `adm/payments::refunds_reviews_and_adjustments` |
| PAY-016 | `db/payments::conditions_of_a_purchase`, `adm/payments::refunds_reviews_and_adjustments` |
| PAY-017 | `pay/no_secrets::logs_errors_and_debug_output_contain_no_secrets` |
| PAY-018 | `pay/stripe::pay_and_deliver_ten_times`, `pay/paypal::approve_capture_and_deliver_ten_times`, `pay/adyen::pay_and_deliver_ten_times`, `pay/mollie::pay_and_deliver_ten_times`, `pay/release::no_service_is_built_with_the_fakes` |
| PAY-019 | `gw/payments::from_the_order_to_the_booster`, `adm/payments::settings_items_and_differences` |
| PAY-020 | `db/payments::conditions_of_a_purchase` (part) |
| PRM-001 | `db/premium_fleet::every_item_can_be_bought` |
| PRM-002 | `db/premium_fleet::every_item_can_be_bought` (part) |
| PRM-003 | `db/premium::a_booster_acts_for_its_time_only` |
| PRM-004 | `db/premium::the_commander_makes_the_building_queue_longer`, `db/premium_fleet::fleets_are_faster_and_more`, `db/premium_fleet::protection_saves_a_third_of_the_loot` |
| PRM-005 | `db/premium::boosters_of_one_group_do_not_add_up` |
| PRM-006 | `db/premium::boosters_of_one_group_do_not_add_up` |
| PRM-007 | `adm/payments::settings_items_and_differences` |
| PRM-008 | `db/premium::a_resource_pack_once_a_day` |
| PRM-009 | `db/premium::gifts_are_accepted_declined_or_returned` |
| COS-001 | `db/promotions::cosmetics_change_nothing_in_the_game` |
| COS-002 | `db/promotions::cosmetics_are_owned_once_and_seen_by_others` |
| COS-003 | `db/promotions::cosmetics_are_owned_once_and_seen_by_others` |
| COS-004 | `db/promotions::codes_that_cannot_be_used_are_refused` |
| COS-005 | `db/promotions::a_single_use_code_works_once_for_fifty_players` |
| COS-006 | `db/promotions::five_wrong_codes_an_hour` |
| COS-007 | `db/promotions::a_sale_price_counts_only_in_its_window`, `db/promotions::the_stock_of_a_sale_never_goes_below_zero` |
| COS-008 | `db/promotions::a_code_and_a_sale_do_not_add_up` |
| COS-009 | `db/promotions::the_matrix_pays_each_level_once` |
| COS-010 | `db/promotions::the_matrix_pays_each_level_once`, `adm/promotions::cosmetics_the_matrix_and_attempts_have_bounds` |
| COS-011 | `adm/promotions::a_cosmetic_is_refunded_at_the_price_paid` |
| COS-012 | By hand: the admin API refuses such an item; read only |
| ADS-001 | `db/ads::everything_is_off_until_staff_turn_it_on`, `adm/ads::staff_changes_reach_players_at_once` |
| ADS-002 | `db/ads::a_campaign_follows_its_schedule_page_and_language`, `site/pages/ads::the_policy_opens_for_the_hosts_of_this_page_only` |
| ADS-003 | `adm/ads::staff_changes_reach_players_at_once`, `db/ads::staff_cannot_save_an_unsafe_ad` |
| ADS-004 | `db/ads::third_party_ads_need_a_current_consent` |
| ADS-005 | `site/pages/ads::the_policy_opens_for_the_hosts_of_this_page_only` |
| ADS-006 | `db/ads::a_consent_covers_only_what_was_asked`, `gw/ads::from_the_question_to_the_ad_and_back` |
| ADS-007 | `db/ads::a_campaign_follows_its_schedule_page_and_language` (part) |
| ADS-008 | `site/pages/ads::frames_get_no_rights_on_this_site`, `site/pages/ads::hosts_cannot_change_the_policy_or_be_this_site` |
| ADS-009 | `db/ads::the_daily_limit_holds_for_pages_opened_at_once` |
| ADS-010 | `site/pages/ads::a_slow_or_broken_gateway_leaves_a_page_without_ads` |
| ADS-011 | `db/ads::paying_players_see_no_ads_until_everything_is_refunded`, `db/ads::play_without_ads_is_sold_for_dark_matter` |
| ADS-012 | `gw/ad_clicks::a_click_counts_once_for_a_view_the_player_really_had`, `db/ads::counts_name_no_player` |
| ADS-013 | By hand: a person has to look at the label of an ad |
| ADS-014 | By hand: nothing in the program rewards watching an ad |
| BOT-001 | `bots/play::personalities_play_differently`, `bots/play::bots_left_alone_for_days_develop_their_planets` |
| BOT-002 | `bots/play::personalities_play_differently`, `db/bots::staff_make_change_and_remove_bots` |
| BOT-003 | `adm/bots::staff_run_the_bots_over_http`, `db/bots::pausing_stops_bots_at_their_next_decision` |
| BOT-004 | `bots/play::the_mark_is_where_names_are`, `db/bots::bots_are_not_ranked_and_buy_nothing` |
| BOT-005 | `bots/play::bots_left_alone_for_days_develop_their_planets` |
| BOT-006 | `bots/play::the_same_state_and_seed_give_the_same_decision`, `bots/play::killed_workers_do_nothing_twice` |
| BOT-007 | `db/bots::raids_between_people_and_bots_have_limits`, `db/bots::a_bot_respects_the_protection_of_new_players` |
| BOT-008 | `db/bots::a_bot_is_marked_and_can_do_nothing_but_play` |
| BOT-009 | `db/bots::rules_leave_bots_alone_but_see_people_who_live_on_them` |
| BOT-010 | `db/bots::staff_make_change_and_remove_bots`, `adm/privacy_admin::staff_approve_only_the_bot_removals_they_were_shown`, `adm/two_shards::bot_removals_are_approved_on_the_server_of_the_bots`, `tests/admin-pages/browser.mjs`, `tests/admin-configuration/two-shards.mjs` |
| BOT-011 | `db/bot_rewards::achievement_rewards_require_active_opt_in_and_survive_pause_and_reenable`, `db/bots::daily_requires_an_active_planned_bot_and_pays_once`, `db/bot_rewards::an_opted_out_bot_earns_nothing_and_a_person_everything`, `db/bot_rewards::bot_defaults_recheck_old_statistics_once_and_respect_opt_outs`, `db/bot_rewards::an_upgrade_takes_back_what_bots_have` |

## Pictures, site, languages, accessibility

| Requirement | Test |
| --- | --- |
| IMG-001 | `pics/pictures::every_address_answers_first_with_a_stand_in_and_then_with_the_picture` (part: quality is judged by eye) |
| IMG-002 | `crates/game-planet-visuals/tests/globe_contract.rs::every_family_has_archetypes_and_seeds_look_different`, `gw/gameplay_routes::stored_planet_types_are_those_of_the_renderer` |
| IMG-003 | `crates/game-planet-visuals/src/pictures.rs::keys_name_the_size_that_is_drawn`, `crates/game-planet-visuals/src/pictures.rs::img_003_every_size_of_the_specification_is_there` |
| IMG-004 | By hand: a person has to look at the pictures |
| IMG-005 | By hand: a person has to look at the pictures |
| IMG-006 | By hand: a person has to score the pictures |
| IMG-007 | `crates/game-planet-visuals/tests/globe_contract.rs::thread_count_never_changes_a_pixel`, `pics/pictures::every_address_answers_first_with_a_stand_in_and_then_with_the_picture` |
| IMG-008 | `crates/game-planet-visuals/tests/visual_archetype_contract.rs::giants_are_banded_along_one_direction`, `crates/game-planet-visuals/tests/globe_contract.rs::only_ringed_planets_reach_past_their_disc_and_the_dark_side_stays_readable` (part) |
| IMG-009 | `crates/game-planet-visuals/tests/vista_contract.rs::settlements_grow_with_development_on_solid_ground` |
| IMG-010 | `pics/pictures::a_large_universe_orders_only_what_is_looked_at` |
| IMG-011 | `pics/pictures::several_workers_draw_every_picture_once` |
| IMG-012 | `pics/pictures::every_address_answers_first_with_a_stand_in_and_then_with_the_picture` |
| IMG-013 | `pics/pictures::a_made_up_address_orders_nothing_and_a_page_can_ask_for_many` |
| IMG-014 | By hand: the times were measured once; no test holds them |
| IMG-015 | `pics/pictures::a_picture_that_cannot_be_drawn_is_tried_later_and_shows_in_the_figures` |
| IMG-016 | By hand: the choice of view was tried in a browser |
| IMG-017 | `crates/app-web-frontend/tests/client/homeworld.test.mjs`, `crates/game-planet-visuals/tests/vista_contract.rs::the_night_from_orbit_is_dark_and_shows_what_is_built`, `crates/game-planet-visuals/tests/vista_contract.rs::no_lamp_burns_on_the_ground_where_nobody_has_built`, `crates/game-planet-visuals/src/vista/mod.rs::no_type_of_planet_has_lamps_before_something_is_built`, `crates/game-planet-visuals/tests/globe_contract.rs::night_shows_lights_only_where_people_could_live`, `crates/game-planet-visuals/tests/globe_contract.rs::an_empty_world_has_no_lights_but_its_night_can_be_read` |
| IMG-018 | `crates/app-web-frontend/tests/client/homeworld.test.mjs`, `crates/game-planet-visuals/tests/vista_contract.rs::nothing_but_stars_stands_beside_a_planet_or_moon` |
| IMG-019 | By hand: motion, pause and calm were tried in a browser |
| IMG-020 | `crates/app-web-frontend/tests/client/homeworld.test.mjs`, `crates/platform-db/tests/home_debris_postgres.rs::debris_is_told_to_its_owner_and_nobody_else` |
| IMG-021 | `crates/app-web-frontend/tests/client/homeworld.test.mjs` |
| IMG-022 | `crates/platform-db/tests/home_debris_postgres.rs::aftermath_tracks_only_the_newest_readable_planet_report` and `crates/app-web-frontend/tests/client/homeworld.test.mjs` (battle effects, shield inventory and deadlines) |
| IMG-023 | Buildings and time of day are covered by `crates/game-planet-visuals/src/vista/mod.rs::construction_moves_neither_the_land_nor_the_sun`, continents by `crates/game-planet-visuals/src/globe/coastlines.rs::coastlines_stay_as_version_36_drew_them`; surface origins, sea levels and 150 terrain samples by `crates/game-planet-visuals/src/vista/mod.rs::familiar_landscapes_keep_their_hills_and_shores` against `landscapes.txt` |
| IMG-024 | Open: not built for every type |
| IMG-025 | `crates/game-planet-visuals/src/vista/mod.rs::abandoned_towers_are_ruins_until_their_quarter_is_rebuilt` and the night lighting tests in IMG-017 |
| IMG-026 | Partial. `crates/game-planet-visuals/tests/vista_contract.rs::cloud_platforms_grow_over_both_kinds_of_giant` covers staged platforms and cloud intakes. Individual buildings and defences have no separate platform placement |
| IMG-027 | `crates/game-planet-visuals/src/globe/mod.rs::tidal_colonies_follow_the_twilight_border`, `crates/game-planet-visuals/src/vista/mod.rs::tidal_settlements_see_a_low_sun_and_moons_have_no_skylight`, `crates/app-web-frontend/tests/client/homeworld.test.mjs` (tidal lock and previews) |
| IMG-028 | `crates/game-planet-visuals/src/vista/mod.rs::tidal_settlements_see_a_low_sun_and_moons_have_no_skylight` and `crates/app-web-frontend/tests/client/homeworld.test.mjs` (parent phase and quarter discs) |
| IMG-029 | `crates/game-galaxy/src/star.rs::a_system_keeps_its_star`, `crates/game-galaxy/src/star.rs::every_class_is_as_frequent_as_planned`, `crates/game-galaxy/src/star.rs::orbits_lie_in_order_and_fit_the_temperature` |
| IMG-030 | `gw/galaxy_routes::two_players_see_each_other_and_nobody_from_another_universe` (part) |
| IMG-031 | `crates/game-object-visuals/tests/lists.rs::every_unit_has_a_picture_and_every_picture_a_unit`, `crates/game-object-visuals/tests/lists.rs::every_building_has_a_picture_and_every_picture_a_building`, `crates/game-object-visuals/tests/lists.rs::every_technology_has_a_picture_and_every_picture_a_technology`, `crates/app-web-frontend/tests/client/art.test.mjs` |
| IMG-032 | `crates/game-object-visuals/src/plan.rs::a_building_has_day_and_night_for_every_stage`, `crates/app-web-frontend/tests/client/art.test.mjs` |
| IMG-033 | `crates/game-object-visuals/tests/same_bytes.rs::threads_do_not_change_a_picture`, `crates/game-object-visuals/tests/same_bytes.rs::a_picture_has_the_same_bytes_on_every_system`, `crates/game-object-visuals/src/plan.rs::a_changed_model_changes_only_its_own_digest` |
| IMG-034 | `crates/game-object-visuals/tests/alike.rs::no_two_icons_of_a_page_are_alike`, `crates/game-object-visuals/src/plan.rs::every_small_design_stands_in_the_sheet`, `crates/app-web-frontend/tests/icons.rs::a_thing_at_48_pixels_is_sharp_on_every_screen`, `crates/app-web-frontend/tests/client/art.test.mjs` |
| IMG-035 | `crates/app-web-frontend/tests/client/details.test.mjs` |
| IMG-037 | `crates/game-planet-visuals/src/kind.rs::every_archetype_has_the_name_of_its_picture`, `gw/gameplay_routes::stored_planet_types_are_those_of_the_renderer`, `gw/galaxy_routes::two_players_see_each_other_and_nobody_from_another_universe`, `crates/game-guide/src/lib.rs::the_guide_describes_every_type_of_planet`, `crates/app-web-frontend/tests/client/world_kind.test.mjs`, `tests/a11y/walk.mjs` (the facts fit at every size) |
| UIX-001 | `pages/pages::game_pages_open_after_signing_in` |
| UIX-002 | By hand: loading, empty and error states were read; `site/pages/ads::a_slow_or_broken_gateway_leaves_a_page_without_ads` proves them for ads |
| UIX-003 | `crates/app-web-frontend/tests/client/view.test.mjs` (part: forms) |
| UIX-004 | By hand: the galaxy page has a list and a form next to the picture; read only |
| UIX-005 | `crates/app-web-frontend/tests/client/clock.test.mjs` |
| UIX-006 | `crates/app-web-frontend/tests/client/realtime.test.mjs` (part) |
| UIX-007 | `site/session::an_expired_token_is_renewed_once_for_parallel_requests`, `crates/app-web-frontend/tests/client/realtime.test.mjs` |
| UIX-008 | Open: only one browser was tried |
| UIX-009 | Partial. `tests/a11y/walk.mjs` uses the 320px narrow size in `tests/a11y/checks.mjs`. `tests/admin-configuration/players.mjs` exercises staff controls from 320 to 1440 pixels. All-page validation remains open. |
| UIX-010 | `gw/themes::a_theme_is_free_or_owned`, `gw/themes::own_css_is_filtered_and_reaches_only_its_owner` |
| UIX-011 | `gw/themes::own_css_is_filtered_and_reaches_only_its_owner`, `site/look::css_that_no_filter_has_seen_is_left_out` |
| UIX-012 | `site/look::only_pages_of_the_game_show_own_css`, `site/look::own_css_can_be_turned_off_from_every_page_that_shows_it` |
| UIX-013 | By hand: the page of the shop was read |
| UIX-014 | By hand: lists come in pages, and ads load when they are seen; read only |
| UIX-015 | `db/messaging::msg_002_a_retried_send_stores_one_message`, `crates/app-web-frontend/tests/client/commands.test.mjs` |
| UIX-016 | By hand: each action of the list asks first; read only |
| UIX-017 | `tests/speed/budgets.mjs` (part: not the frames of advertisers) |
| UIX-018 | `tests/speed/budgets.mjs`, `crates/app-web-frontend/tests/client/answers.test.mjs` |
| UIX-019 | `tests/speed/budgets.mjs` (part: not a ban), `crates/app-web-frontend/tests/client/answers.test.mjs` |
| UIX-020 | `tests/app/run.mjs` (part: what a browser asks for; no device was tried), `site/install::every_language_has_a_manifest_that_browsers_can_install`, `site/install::icons_have_their_size_and_stay_small` |
| UIX-021 | `tests/app/run.mjs`, `site/install::the_offline_page_exists_in_every_language_and_names_nobody` |
| UIX-022 | `tests/app/run.mjs` (part: not the help pages), `site/install::the_worker_names_public_files_only_and_can_be_switched_off` |
| UIX-023 | `tests/app/run.mjs` |
| UIX-030 | `crates/app-web-frontend/src/pages/help.rs::every_chapter_opens_in_every_language`, `crates/app-web-frontend/src/pages/help.rs::every_link_leads_somewhere`, `crates/app-web-frontend/src/pages/help.rs::every_page_of_the_game_leads_to_its_chapter`, `crates/app-web-frontend/src/pages/help.rs::the_repository_has_the_guide`, `crates/game-guide/src/lib.rs::a_translation_leaves_nothing_out` |
| UIX-031 | `db/guide::the_player_guide_shows_the_shipped_settings`, `db/guide::the_player_guide_shows_the_planets_of_the_database`, `crates/game-guide/src/lib.rs::no_text_has_a_number_of_its_own`, `crates/game-guide/src/lib.rs::the_guide_tells_no_threshold_of_the_checks` |
| UIX-032 | `crates/game-guide/tests/search.test.mjs`, `site/look::the_light_guides_can_be_read`, `tests/a11y/guides.mjs` |
| UIX-033 | `crates/app-admin-web/src/pages/guide.rs::everybody_reads_the_guides_of_their_work`, `db/guide::the_moderator_guide_shows_the_rights_of_the_roles` |
| UIX-034 | `crates/game-guide/tests/static_site.rs::the_guides_stand_on_their_own`, `crates/game-guide/src/books.rs::every_guide_can_be_read_and_every_link_leads_somewhere` |
| UIX-024 | `crates/app-web-frontend/tests/client/page_head.test.mjs`, `tests/a11y/looks.mjs` |
| UIX-025 | `site/nav::main_pages_have_a_picture_and_pages_to_read_are_quiet`, `crates/app-web-frontend/tests/client/page_head.test.mjs` |
| UIX-026 | `gw/themes::a_theme_is_free_or_owned`, `site/look::the_choices_of_a_player_are_in_the_sheet`, `tests/a11y/looks.mjs` |
| UIX-027 | `gw/themes::a_theme_is_free_or_owned`, `site/look::the_choices_of_a_player_are_in_the_sheet`, `crates/app-web-frontend/tests/client/motion.test.mjs`, `tests/a11y/looks.mjs` |
| UIX-028 | `site/look::text_can_be_read_on_the_clouds_of_every_theme`, `site/look::the_choices_of_a_player_are_in_the_sheet`, `tests/a11y/looks.mjs` |
| UIX-035 | `tests/a11y/notices.mjs` |
| UIX-036 | `crates/app-web-frontend/tests/client/view.test.mjs` (parts: refused, loads again) |
| UIX-040 | `crates/app-web-frontend/tests/client/sky.test.mjs`, `crates/app-web-frontend/src/pages/public.rs::only_the_pages_for_signing_in_have_a_moving_sky` **(part)**; contrast and drawing were measured by hand |
| I18-001 | `site/i18n::no_text_is_missing_in_any_language`, `crates/app-admin-web/src/locale.rs::every_language_has_every_text_with_its_placeholders_and_plural_forms`, `crates/platform-messages/src/catalogue.rs::no_message_text_is_missing_in_any_language` |
| I18-002 | `site/i18n::no_page_has_hardcoded_text`, `site/i18n::every_used_text_exists_and_every_text_is_used` |
| I18-003 | `site/i18n::keys_belong_to_their_area_and_appear_once` |
| I18-004 | `site/i18n::a_missing_translation_is_shown_in_english` |
| I18-005 | `site/i18n::the_search_for_hardcoded_text_finds_it`, `site/i18n::translations_match_the_english_texts` |
| I18-006 | `site/i18n::plurals_have_the_categories_of_their_language` |
| I18-007 | `site/layout::every_page_brings_the_time_of_the_server`, `crates/app-web-frontend/tests/client/warnings.test.mjs` (part: the rest by reading) |
| I18-008 | `site/layout::the_address_in_the_footer_is_escaped` (part: the player site), `tests/a11y/language.mjs` |
| I18-009 | `site/language::a_choice_is_saved_and_used_for_the_next_page`, `site/i18n::the_saved_choice_wins_over_the_browser`, `gw/identity::the_language_of_the_page_is_that_of_the_first_mail` |
| I18-010 | `site/i18n::names_are_those_of_the_glossary` |
| I18-011 | `site/i18n::portuguese_is_that_of_portugal` |
| I18-012 | By hand: `crates/app-web-frontend/locales/REVIEW.md` lists what awaits a native speaker or a lawyer |
| I18-013 | By hand: a browser looks for cut and overlapping text (`tests/support/text-layout.mjs`), and the pictures were looked at |
| I18-014 | `site/styles::layout_has_no_fixed_left_or_right` |
| I18-015 | By hand: the places that list the languages were read |
| I18-016 | `crates/app-api-gateway/tests/refusal_codes.rs::every_refusal_has_a_code_and_an_english_text`, `crates/app-web-frontend/tests/client/refusals.test.mjs` |
| I18-017 | By hand: `crates/app-web-frontend/locales/GLOSSARY.md` and `REVIEW.md` beside it |
| I18-018 | By hand: a rule for checking translations |
| I18-019 | `tests/a11y/language.mjs`, `site/layout::the_address_in_the_footer_is_escaped` |
| I18-020 | `tests/a11y/language.mjs`, `crates/app-web-frontend/tests/client/language.test.mjs` (part: another window of the admin site is not opened) |
| A11-001 | `tests/a11y/walk.mjs` (part: what axe and the measurements find; no person has judged the pages) |
| A11-002 | `pages/pages::game_pages_open_after_signing_in` (part: the skip link and labels), `tests/a11y/walk.mjs` (part: Tab reaches the controls, and the focus is seen) |
| A11-003 | `tests/a11y/keyboard.mjs` (part: a report is not read) |
| A11-004 | `tests/a11y/walk.mjs` (part: what axe finds) |
| A11-005 | `site/look::every_theme_can_be_read`, `tests/a11y/walk.mjs` (part: not on pictures) |
| A11-006 | `pages/pages::public_pages_open_for_everyone_and_entry_pages_resume_play`, `tests/a11y/walk.mjs` (part: labels) |
| A11-007 | `tests/a11y/keyboard.mjs` |
| A11-008 | `crates/app-web-frontend/tests/client/warnings.test.mjs` (part: the announcement of an attack) |
| A11-009 | `tests/a11y/walk.mjs`, `tests/a11y/keyboard.mjs` |
| A11-010 | `crates/app-web-frontend/tests/client/visual_equivalents.test.mjs` compares the system list and orbital data, battle counts and losses, and leaderboard values against the visualizations. |
| A11-011 | Partial. `tests/a11y/motion.test.mjs` checks non-colour cues, forced colours, motion preferences and peak frequency on individual portrait animation tracks. Combined luminance and canvas effects still need review. |
| A11-012 | `crates/app-web-frontend/tests/client/warnings.test.mjs`, `adm/rbac::adm_008_and_009_sessions_end_and_destructive_actions_need_a_recent_proof` |
| A11-013 | `site/look::only_pages_of_the_game_show_own_css`, `site/look::own_css_is_only_in_the_sheet_for_the_game` |
| A11-014 | `tests/a11y/walk.mjs` |
| A11-015 | `tests/a11y/walk.mjs` (part: the job `accessibility` has not run in CI yet) |
| A11-016 | `tests/a11y/walk.mjs` (part: the job `accessibility` has not run in CI yet) |
| A11-017 | Open: no person has tried it with a screen reader |
| A11-018 | `tests/a11y/pictures.mjs` (part: the kept pictures were made on Windows only) |
| A11-019 | `pages/barrier::every_page_links_to_the_address_for_barriers` and [developer checklist](spec-i18n-a11y.md#developer-and-release-checklist). Release audits require individual results. |
| A11-020 | `tests/a11y/tooltips.mjs` (part: the player site) |
| A11-021 | `tests/a11y/tooltips.mjs`, `crates/app-web-frontend/tests/client/tooltip.test.mjs` |
| A11-022 | By hand: the places were read one by one |
| A11-023 | `tests/a11y/tooltips.mjs`, `crates/app-web-frontend/tests/client/tooltip.test.mjs` |
| A11-024 | `crates/app-web-frontend/tests/client/tooltip.test.mjs`, `tests/a11y/tooltips.mjs` |

## Accounts and sign-in

| Requirement | Test |
| --- | --- |
| IDN-001 | `crates/app-api-gateway/src/routes/auth.rs::validates_username_and_email_boundaries` (part) |
| IDN-002 | `crates/platform-auth/src/lib.rs::password_strength_validation`, `crates/platform-auth/src/lib.rs::hash_and_verify_password` |
| IDN-003 | `gw/oauth::both_boxes_are_needed_and_each_refusal_has_its_code`, `gw/oauth::new_terms_are_asked_once_and_privacy_stays_reachable` |
| IDN-004 | `gw/identity::addresses_are_verified_changed_and_restored_by_link` |
| IDN-005 | `gw/oauth::an_unverified_account_plays_for_a_week`, `sch/accounts::the_scheduler_warns_and_the_site_knows_the_date` |
| IDN-006 | `gw/identity::addresses_are_verified_changed_and_restored_by_link` |
| IDN-007 | `gw/identity::password_reset_works_once_and_reveals_nothing` |
| IDN-008 | `gw/identity::password_change_ends_the_other_sessions_only` |
| IDN-009 | `gw/auth_sessions::durable_session_rotation_replay_invalidation_and_throttling_journey` |
| IDN-010 | `gw/identity::failures_of_one_client_do_not_block_another_behind_the_proxy` |
| IDN-011 | `gw/identity::failures_of_one_client_do_not_block_another_behind_the_proxy` |
| IDN-012 | `gw/sharding::login_says_nothing_about_accounts_and_counts_failures_for_all_shards` |
| IDN-013 | `gw/auth_sessions::durable_session_rotation_replay_invalidation_and_throttling_journey` |
| IDN-014 | `site/proxy::login_tokens_become_cookies_and_reach_no_script`, `site/session::auth_session_cookies_are_http_only_and_same_site` |
| IDN-015 | `gw/identity::the_session_list_names_device_and_coarse_address`, `gw/identity::a_player_cannot_end_the_session_of_another` |
| IDN-016 | `gw/identity::role_changes_and_bans_end_sessions_and_erasure_removes_credentials`, `live/live_sockets::sockets_close_soon_after_the_session_ends` |
| IDN-017 | `gw/identity::second_factor_codes_work_once` |
| IDN-018 | `gw/identity::second_factor_codes_work_once` |
| IDN-019 | `gw/identity::second_factor_codes_work_once` |
| IDN-020 | `gw/identity::wrong_codes_block_the_second_factor` |
| IDN-021 | `gw/identity::second_factor_codes_work_once` |
| IDN-022 | `gw/identity::sensitive_actions_need_a_recent_proof_of_this_session`, `gw/oauth::requests_about_ones_data_need_a_recent_proof`, `gw/identity::whoever_has_a_second_factor_needs_it_for_password_address_and_erasure` |
| IDN-023 | `crates/adapter-provider-oidc/tests/sign_in.rs::an_honest_provider_says_who_it_is`, `crates/adapter-provider-oidc/tests/sign_in.rs::discord_and_github_are_known_by_number` |
| IDN-024 | `gw/oauth::wrong_issuer_audience_nonce_or_signature_is_refused` |
| IDN-025 | `gw/oauth::an_address_never_leads_to_an_account_that_exists` |
| IDN-026 | `gw/oauth::linking_needs_proof_and_the_last_way_in_stays` |
| IDN-027 | `gw/oauth::roles_follow_the_groups_and_never_reach_superadmin`, `adm/admin::a_role_from_a_provider_stays_within_its_rank` |
| IDN-028 | `gw/oauth::the_second_factor_and_bans_apply_after_a_provider_too` |
| IDN-029 | `scripts/test/authentik/run.sh` |
| IDN-030 | `gw/oauth::a_provider_that_is_down_leaves_the_password_login_working` |
| IDN-031 | `gw/oauth::a_challenge_comes_after_failures_and_cannot_be_used_twice` |
| IDN-032 | `gw/oauth::a_challenge_comes_after_failures_and_cannot_be_used_twice`, `crates/app-web-frontend/tests/client/challenge.test.mjs` |
| IDN-033 | `site/security::the_third_party_check_is_allowed_on_forms_only_and_only_if_configured` |

## Admin site, roles, actions

| Requirement | Test |
| --- | --- |
| ADM-001 | `staff/admin-security/address::admin_is_an_unknown_page_for_every_method`, `pages/pages::admin_probes_are_throttled_and_other_old_addresses_are_unknown` |
| ADM-002 | `staff/admin-pages/pages::each_default_role_sees_its_pages_and_the_api_refuses_the_rest` |
| ADM-003 | `staff/admin-security/address::nothing_but_the_host_command_shows_the_address` |
| ADM-004 | `staff/admin-security/address::a_wrong_address_is_any_unknown_page`, `staff/admin-security/address::the_time_of_an_answer_tells_nothing` |
| ADM-005 | `staff/admin-security/address::a_replaced_address_ends_links_pages_and_sessions_at_once` |
| ADM-006 | `staff/admin-security/access::the_address_alone_opens_nothing` |
| ADM-007 | `adm/rbac::adm_007_without_an_approved_second_factor_only_enrolment_opens` |
| ADM-008 | `adm/rbac::adm_008_and_009_sessions_end_and_destructive_actions_need_a_recent_proof` |
| ADM-009 | `adm/rbac::adm_008_and_009_sessions_end_and_destructive_actions_need_a_recent_proof`, `adm/admin::staff_changes_at_the_gateway_need_a_fresh_proof_and_are_recorded` |
| ADM-010 | `adm/rbac::adm_010_the_address_list_cannot_lock_out_its_author_and_the_host_can_empty_it`, `staff/admin-security/access::a_forged_client_address_and_other_api_routes_stay_out` |
| ADM-011 | `staff/admin-security/access::a_player_cookie_is_useless_here_and_a_staff_cookie_in_the_game` |
| ADM-012 | `staff/admin-security/access::other_sites_frames_and_host_tricks_get_nothing` |
| ADM-013 | `staff/admin-security/address::nothing_but_the_host_command_shows_the_address` |
| ADM-014 | `adm/rbac::adm_014_to_016_the_audit_log_is_complete_atomic_and_append_only`, `adm/staff_refusals::a_flood_of_refusals_becomes_a_few_entries_and_a_count` |
| ADM-015 | `adm/rbac::adm_014_to_016_the_audit_log_is_complete_atomic_and_append_only` |
| ADM-016 | `adm/admin::adm_016_the_database_role_of_the_services_cannot_change_the_audit`, `db/service_role::records_cannot_be_rewritten_by_a_service` |
| ADM-017 | `adm/rbac::the_host_command_makes_the_first_superadmin` |
| ADM-018 | `adm/admin::adm_018_the_dashboard_counts_what_is_there` |
| RBA-001 | `adm/rbac::rba_007_every_route_against_every_role` |
| RBA-002 | `adm/rbac::rba_002_the_seeded_roles_and_permissions_are_the_specified_ones` |
| RBA-003 | `adm/rbac::rba_004_nobody_grants_what_they_lack_or_raises_themselves` |
| RBA-004 | `adm/rbac::rba_004_nobody_grants_what_they_lack_or_raises_themselves` |
| RBA-005 | `adm/rbac::rba_005_the_last_superadmin_stays` |
| RBA-006 | `adm/rbac::rba_006_a_removed_permission_role_or_account_counts_from_the_next_request`, `staff/admin-security/access::a_lost_right_ends_the_next_request` |
| RBA-007 | `adm/rbac::rba_007_every_route_against_every_role` |
| RBA-008 | `staff/admin-pages/pages::each_default_role_sees_its_pages_and_the_api_refuses_the_rest` |
| RBA-009 | `adm/rbac::a_limited_role_cannot_be_passed_on_without_its_limits` |
| RBA-010 | `adm/rbac::a_role_ends_at_its_moment_and_not_a_microsecond_later` |
| RBA-011 | `adm/rbac::adm_014_to_016_the_audit_log_is_complete_atomic_and_append_only` |
| RBA-012 | `adm/admin::administrators_can_adjust_their_own_resources_but_not_block_themselves_or_peers` |
| ACT-001 | `adm/admin::act_001_personal_data_is_for_those_who_may_see_it_and_viewing_is_recorded` |
| ACT-002 | `adm/admin::act_002_a_ban_ends_sessions_stops_play_and_ends_by_itself`, `adm/admin::a_mute_and_a_ban_reach_an_open_window_within_seconds` |
| ACT-003 | `adm/admin::act_002_a_ban_ends_sessions_stops_play_and_ends_by_itself` |
| ACT-004 | `adm/admin::act_004_a_banned_player_produces_nothing` |
| ACT-005 | `adm/admin::act_002_a_ban_ends_sessions_stops_play_and_ends_by_itself` |
| ACT-006 | `adm/admin::act_006_holdings_change_once_and_the_player_hears_of_it` |
| ACT-007 | `adm/admin::act_006_holdings_change_once_and_the_player_hears_of_it` |
| ACT-008 | `adm/admin::act_008_and_009_fleets_come_back_and_planets_move` |
| ACT-009 | `adm/admin::act_008_and_009_fleets_come_back_and_planets_move`, `adm/admin::act_009_moves_race_with_moves_and_launches` |
| ACT-010 | `adm/admin::act_010_two_moderators_cannot_decide_the_same_case` |
| ACT-011 | `adm/admin::act_011_a_view_shows_the_game_and_changes_nothing`, `adm/admin::act_011_a_view_ends_by_itself_and_the_player_is_told` |
| ACT-012 | `adm/admin::act_011_a_view_shows_the_game_and_changes_nothing` |
| ACT-013 | `adm/admin::act_013_settings_have_bounds_a_history_and_a_way_back` |
| ACT-014 | `adm/admin::act_014_and_015_universes_are_created_maintained_and_closed` |
| ACT-015 | `adm/admin::act_014_and_015_universes_are_created_maintained_and_closed`, `adm/admin::a_running_merge_and_the_map_refuse_what_would_harm_them` |
| ACT-016 | `adm/admin::act_016_the_audit_is_searched_and_exported` |
| ACT-017 | `adm/admin::act_010_two_moderators_cannot_decide_the_same_case` (part) |
| ACT-018 | `adm/platform::a_change_never_overwrites_a_later_one_unseen` (part) |
| ACT-019 | `adm/admin::act_019_several_players_need_a_second_confirmation` |
| ACT-020 | `adm/value::superadmins_cannot_benefit_household_members_or_self_target_other_actions`, `adm/value::superadmin_can_adjust_own_gameplay_in_both_directions_but_not_peers`, `adm/value::superadmin_self_rewards_and_shop_grants_still_require_applicable_review`, `adm/value::every_route_that_changes_something_says_what_it_is_worth` |
| ACT-021 | `adm/value::dark_matter_above_the_limit_waits_for_somebody_else`, `adm/value::the_limit_holds_for_requests_at_the_same_moment`, `crates/app-api-gateway/tests/authorization_matrix.rs::staff_give_nothing_through_the_player_api` |
| ACT-022 | `adm/value::prices_in_real_money_are_for_finance_and_superadmins` |
| ACT-023 | `adm/value::nobody_gains_from_a_price_they_set` |
| ACT-024 | `adm/value::staff_choose_an_achievement_a_badge_or_a_reward_for_a_player`, `tests/admin-pages/browser.mjs` |
| ACT-025 | `crates/app-admin-api/tests/site_routes.rs::every_route_has_a_page_or_a_reason` |
| ACT-026 | `gw/status::act_026_everybody_reads_title_text_state_and_times_and_nothing_else`, `gw/status::act_026_a_database_error_is_no_empty_list`, `gw/sharding::act_026_players_of_all_shards_and_strangers_read_the_same_incidents`, `crates/app-web-frontend/tests/client/status.test.mjs`, `tests/admin-pages/browser.mjs` |

## Anti-cheat, assistants

| Requirement | Test |
| --- | --- |
| ANT-001 | `adm/anticheat::staff_configure_rules_with_versions_and_limits` |
| ANT-002 | `db/antiabuse_detours::several_ways_a_player_in_between_and_a_ring_are_found`, `db/antiabuse_detours::a_robbed_player_is_never_accused_and_the_raider_only_if_they_know_each_other` |
| ANT-003 | `crates/game-antiabuse/src/signals.rs::ant_003_more_than_half_a_day_of_real_production`, `db/antiabuse::honest_transports_are_not_pushing` |
| ANT-004 | `adm/anticheat::no_setting_lets_gifts_loans_and_trades_ban_by_themselves`, `db/antiabuse::notes_open_a_case_only_when_they_repeat` |
| ANT-005 | `db/antiabuse::weak_evidence_bans_only_after_a_person_confirmed_it` |
| ANT-006 | `db/antiabuse::crossing_the_threshold_bans_tells_and_logs_and_the_ban_ends_by_itself` |
| ANT-007 | `db/antiabuse::players_who_share_an_address_are_flagged_and_never_banned` |
| ANT-008 | `gw/appeals::a_household_is_declared_and_says_nothing_about_others` |
| ANT-009 | `adm/admin::a_rule_bans_once_keeps_its_evidence_and_staff_undo_it` |
| ANT-010 | `gw/appeals::a_banned_player_appeals_without_a_session_and_only_the_own_ban` |
| ANT-011 | `db/antiabuse::an_appeal_is_decided_by_somebody_else_and_restores_everything` |
| ANT-012 | `sch/anticheat::gifts_day_after_day_end_in_one_ban_and_an_appeal_ends_that` |
| ANT-013 | `adm/anticheat::a_case_shows_everything_and_an_appeal_gives_access_back` |
| ANT-014 | `adm/anticheat::without_the_model_everything_else_works`, `crates/adapter-provider-llm/tests/providers.rs::both_formats_send_the_facts_and_read_the_opinion` |
| ANT-015 | `adm/anticheat::whatever_the_model_says_no_account_changes`, `crates/game-antiabuse/src/facts.rs::numbers_are_removed_however_they_are_written`, `crates/game-antiabuse/src/facts.rs::addresses_are_removed_however_they_are_written`, `crates/game-antiabuse/src/facts.rs::names_are_removed_however_they_are_written` |
| ANT-016 | `adm/anticheat::whatever_the_model_says_no_account_changes` |
| ANT-017 | `adm/anticheat::whatever_the_model_says_no_account_changes` |
| ANT-018 | `adm/anticheat::without_the_model_everything_else_works` |
| ANT-019 | `db/antiabuse::a_rule_on_trial_only_says_what_it_would_do` |
| ANT-020 | `db/antiabuse::nobody_hears_that_somebody_else_was_flagged` |
| MCP-001 | `mcp/oauth::the_official_client_goes_the_whole_way`, `mcp/servers::the_official_client_uses_both_servers_as_shipped` |
| MCP-002 | `mcp/access::every_player_tool_answers_as_its_route`, `mcp/approvals::every_staff_write_tool_does_what_its_route_does` |
| MCP-003 | `mcp/access::every_staff_tool_asks_for_the_right_of_its_route` |
| MCP-004 | `db/mcp::tokens_have_bounds` |
| MCP-005 | `db/mcp::a_token_is_kept_as_a_digest_and_ends_with_the_next_call`, `mcp/servers::a_revoked_token_ends_with_the_next_call` |
| MCP-006 | `db/mcp::the_account_decides_at_every_call` |
| MCP-007 | `mcp/access::every_player_tool_answers_as_its_route` |
| MCP-008 | `mcp/writes::every_write_tool_does_what_its_route_does`, `mcp/writes::without_the_scope_or_the_rule_nothing_changes` |
| MCP-009 | `mcp/writes::an_assistant_builds_and_flies_through_mcp_alone` |
| MCP-010 | `mcp/access::every_staff_tool_asks_for_the_right_of_its_route` |
| MCP-011 | `mcp/approvals::a_ban_waits_for_a_second_person_and_happens_once`, `mcp/approvals::no_policy_lets_a_destructive_tool_act_alone`, `mcp/changes_across_shards::a_change_on_another_shard_waits_and_happens_once`, `mcp/changes_across_shards::after_a_crash_a_change_is_finished_and_never_done_twice` |
| MCP-012 | `crates/platform-mcp/src/tools/mod.rs::nothing_reaches_money_or_credentials`, `mcp/approvals::an_assistant_cannot_loosen_its_own_limits` |
| MCP-013 | `mcp/writes::the_policy_limits_what_an_assistant_may_do` |
| MCP-014 | `crates/platform-policy/src/evaluate.rs::deny_beats_approval_beats_allow_and_silence_denies` |
| MCP-015 | `adm/mcp_policy::a_policy_is_edited_compared_and_taken_back`, `db/mcp::policy_versions_are_kept_and_never_overwrite_each_other` |
| MCP-016 | `mcp/servers::the_test_tool_decides_as_the_server_does` |
| MCP-017 | `mcp/servers::a_denied_tool_is_neither_listed_nor_called` |
| MCP-018 | `mcp/servers::text_of_other_players_is_marked` |
| MCP-019 | `mcp/servers::a_rate_of_the_policy_counts_for_one_person`, `crates/platform-policy/tests/cache.rs::instances_share_one_count` (part: no test spends one limit over both ways) |
| MCP-020 | `db/mcp::calls_are_on_record_from_the_start` |
| MCP-021 | `mcp/writes::resources_and_prompts_follow_the_policy` |
| MCP-022 | `db/antiabuse_detours::a_fleet_counts_as_sent_by_an_assistant_only_if_the_server_wrote_that_down` |

## Privacy and retention

| Requirement | Test |
| --- | --- |
| PRV-001 | `db/privacy_inventory::every_table_and_column_is_listed` |
| PRV-002 | `db/privacy_coverage::an_export_has_every_listed_table_and_nothing_of_others` |
| PRV-003 | `db/privacy::privacy_lifecycle_repository_round_trip`, `gw/oauth::requests_about_ones_data_need_a_recent_proof` |
| PRV-004 | `priv/privacy_worker::a_large_export_comes_in_files_that_are_complete_together` |
| PRV-005 | `priv/privacy_worker::privacy_worker_encrypts_recovers_and_dead_letters_without_cross_tenant_claims` |
| PRV-006 | `gw/privacy_routes::erasure_needs_the_account_password`, `gw/identity::whoever_has_a_second_factor_needs_it_for_password_address_and_erasure` |
| PRV-007 | `adm/privacy_admin::privacy_admin_requires_live_tenant_admin_and_preserves_dual_control`, `adm/erased_after_restore::nobody_comes_back_with_a_restored_shard` |
| PRV-008 | `db/privacy_coverage::after_an_erasure_nothing_names_the_person`, `gw/privacy_traces::nothing_names_an_erased_person_in_the_cache_the_broker_or_the_log` |
| PRV-009 | `db/privacy_flow::the_game_of_the_others_goes_on_after_an_erasure` |
| PRV-010 | `db/privacy::a_worker_that_lost_its_lease_can_neither_erase_nor_deliver` |
| PRV-011 | `adm/erased_after_restore::nobody_comes_back_with_a_restored_shard`, `adm/erased_after_restore::nobody_comes_back_when_only_the_list_of_the_backups_is_left`, `db/privacy_flow::an_erasure_is_repeated_after_a_restore`, `db/recovery::what_happened_since_is_neither_repeated_nor_forgotten` |
| PRV-012 | `gw/identity::restricted_players_reach_their_privacy_functions_only` |
| PRV-013 | `gw/privacy_routes::a_restricted_player_can_lift_the_restriction_and_play_again` |
| PRV-014 | `db/privacy::a_hold_on_any_request_of_the_account_stops_a_claimed_erasure`, `adm/privacy_admin::staff_allow_the_deletion_change_periods_and_place_holds` |
| PRV-015 | `db/privacy::second_legal_hold_by_the_same_admin_stops_a_claimed_erasure`, `db/privacy::decisions_that_change_nothing_are_conflicts` |
| PRV-016 | `gw/privacy_routes::analytics_consent_is_off_by_default_and_can_be_withdrawn`, `db/ads::third_party_ads_need_a_current_consent` |
| PRV-017 | `crates/app-privacy-worker/tests/deployment_contract.rs::compose_keeps_privacy_processing_fail_closed_and_migration_gated` |
| PRV-018 | `db/privacy::requests_have_a_due_date_and_say_when_it_is_past` |
| PRV-019 | `crates/platform-observability/src/redact.rs::secrets_and_addresses_are_hidden_and_the_rest_stays`, `scripts/test/logs-without-secrets.mjs` |
| PRV-020 | `site/lib::the_privacy_page_knows_the_period_of_the_backups` (part) |
| PRV-021 | `adm/privacy_admin::privacy_admin_requires_live_tenant_admin_and_preserves_dual_control` |
| PRV-022 | `db/privacy_coverage::after_an_erasure_nothing_has_a_former_name` |
| RET-001 | `db/retention::records_go_after_six_months_and_held_ones_stay` |
| RET-002 | `db/retention::records_go_after_six_months_and_held_ones_stay` |
| RET-003 | `db/privacy::evidence_of_new_requests_is_kept_for_the_configured_months`, `db/privacy::an_existing_database_keeps_its_evidence_and_can_hold_again` |
| RET-004 | By hand: the period has no value until staff set one; read only |
| RET-005 | `db/retention::records_go_after_six_months_and_held_ones_stay` |
| RET-006 | `db/retention::a_million_old_rows_do_not_hold_up_a_fleet`, `db/retention::another_worker_finishes_after_a_crash` |
| RET-007 | `adm/privacy_admin::staff_allow_the_deletion_change_periods_and_place_holds` |
| RET-008 | `db/retention::records_go_after_six_months_and_held_ones_stay` |
| RET-009 | `adm/privacy_admin::staff_allow_the_deletion_change_periods_and_place_holds` |
| RET-010 | `site/lib::the_period_of_the_backups_is_the_one_of_prune`, `site/lib::the_privacy_page_knows_the_period_of_the_backups` |

## Architecture, shards, live updates

| Requirement | Test |
| --- | --- |
| ARC-001 | By hand: true by the shape of the workspace and of `docker-compose.yml` |
| ARC-002 | `live/live_sockets::a_broker_outage_does_not_stop_live_updates`, `gw/analytics::events_reach_the_usage_numbers_with_and_without_the_broker` |
| ARC-003 | By hand: read in `docker-compose.yml` |
| ARC-004 | `gw/rate_limits::two_processes_share_thirty_launches_an_hour`, `sch/two_shards::another_program_finishes_the_task_of_a_killed_one` |
| ARC-005 | `crates/platform-db/tests/crate_rules.rs::arc_005_rules_use_no_database_no_network_and_no_clock` |
| ARC-006 | `db/schema_contract::arc_006_every_statement_prepares_against_the_migrated_schema` |
| ARC-007 | `mcp/access::every_player_tool_answers_as_its_route` (part) |
| ARC-008 | `crates/app-api-gateway/tests/authorization_matrix.rs::every_route_enforces_the_complete_actor_matrix`, `gw/rate_limits::a_body_has_at_most_one_mebibyte` |
| ARC-009 | `adm/admin::act_006_holdings_change_once_and_the_player_hears_of_it`, `db/fleet::durable_fleet_is_idempotent_tenant_safe_and_restart_deterministic`, `gw/orders::an_order_with_a_key_is_given_once_and_answered_twice`, `gw/orders::a_colony_is_given_up_once_and_the_answer_can_be_asked_for_again` (part) |
| ARC-010 | By hand: `scripts/check-documents.mjs` finds documents that name removed crates |
| ARC-011 | By hand: every call of cargo in `.github/workflows/ci.yml` uses the lock file |
| ARC-012 | By hand: the checks at the start were read in several services |
| DAT-001 | By hand: no other database is in the code; see `docs/json-dev-mode.md` |
| DAT-002 | By hand: read in `crates/platform-db/src` |
| DAT-003 | By hand: no sample data was found in a route |
| DAT-004 | `db/schema_contract::dat_004_no_service_contains_ddl`, `db/schema_contract::dat_004_a_role_without_create_rights_can_run_the_repositories` |
| DAT-005 | `database/scripts/test-migrations.sh` |
| DAT-006 | `db/schema_contract::dat_006_a_database_altered_by_old_binaries_ends_with_the_fresh_schema` |
| DAT-007 | `crates/platform-testkit/tests/safety_postgres.rs::refuses_to_drop_a_database_it_did_not_create` |
| DAT-008 | By hand: a definition of words |
| SHD-001 | `gw/sharding::players_on_two_shards_register_log_in_build_and_fly` |
| SHD-002 | `gw/sharding::players_on_two_shards_register_log_in_build_and_fly` |
| SHD-003 | `gw/sharding::a_name_or_address_exists_once_even_in_a_race` |
| SHD-004 | `gw/sharding::players_on_two_shards_register_log_in_build_and_fly` |
| SHD-005 | `gw/sharding::a_single_database_becomes_the_first_of_two_shards` |
| SHD-006 | `gw/sharding::a_name_or_address_exists_once_even_in_a_race` |
| SHD-007 | `gw/sharding::a_registration_that_is_cut_off_leaves_nothing_half_done` |
| SHD-008 | `gw/sharding::a_session_is_good_for_its_own_shard_only` |
| SHD-009 | `gw/sharding::the_same_number_on_two_shards_never_crosses_over_on_any_route` |
| SHD-010 | `gw/sharding::a_stopped_shard_fails_quickly_and_for_its_own_players_only` |
| SHD-011 | `gw/sharding::players_go_on_while_the_directory_is_stopped` |
| SHD-012 | `sch/two_shards::fleets_are_on_time_beside_a_dead_shard_a_hanging_job_and_a_scan` |
| SHD-013 | `sch/two_shards::a_stale_worker_records_nothing` |
| SHD-014 | `sch/two_shards::another_program_finishes_the_task_of_a_killed_one` |
| SHD-015 | `adm/two_shards::staff_drain_a_shard_and_move_a_universe`, `adm/two_shards::every_route_finds_what_is_on_the_second_shard`, `tests/admin-configuration/two-shards.mjs` |
| SHD-016 | `db/shard_moves::a_universe_moves_whole_and_leaves_nothing`, `db/shard_moves_everything::a_universe_with_a_row_in_every_table_moves_there_and_back` |
| SHD-017 | `db/shard_moves::a_kill_at_any_step_loses_nothing` |
| SHD-018 | `shard/operations::a_failed_migration_on_one_shard_leaves_the_other_serving` |
| SHD-019 | `shard/moved_during_play::everything_a_player_holds_follows_the_universe` |
| RTM-001 | `live/live_sockets::a_completed_build_reaches_the_open_socket_of_its_owner`, `sch/live_fleets::arrivals_returns_recalls_and_battles_reach_open_windows` |
| RTM-002 | `live/live_sockets::alliance_chat_reaches_members_and_stops_when_they_leave`, `crates/app-realtime-gateway/src/channels.rs::channel_policy_is_identity_and_role_aware` |
| RTM-003 | `live/live_sockets::sockets_close_soon_after_the_session_ends` |
| RTM-004 | `live/live_sockets::a_slow_client_delays_nobody`, `crates/app-realtime-gateway/src/sessions.rs::heartbeat_idle_policy_expires_only_at_timeout` |
| RTM-005 | `crates/app-web-frontend/tests/client/realtime.test.mjs` |
| RTM-006 | `live/live_sockets::a_broker_outage_does_not_stop_live_updates` (part: no test runs two gateways) |
| RTM-007 | `live/live_sockets::a_broker_outage_does_not_stop_live_updates` |
| RTM-008 | `live/live_sockets::a_completed_build_reaches_the_open_socket_of_its_owner` |
| RTM-009 | `live/realtime_gateway_api::websocket_upgrade_rejects_missing_and_invalid_authentication` (part) |
| RTM-010 | `db/live_events::rows_hold_no_text_and_chat_goes_to_the_members_of_the_moment` |
| ANA-001 | `gw/analytics::events_reach_the_usage_numbers_with_and_without_the_broker`, `crates/app-analytics-worker/tests/broker_postgres.rs::queued_events_survive_faults_and_are_stored_once` |
| ANA-002 | `db/analytics::an_unreachable_database_is_an_error` |
| ANA-003 | `db/analytics::nothing_is_stored_without_current_consent`, `db/analytics::withdrawal_detaches_what_was_collected`, `adm/admin::ana_003_a_withheld_day_is_not_the_month_minus_the_other_days`, `adm/two_shards::statistics_are_those_of_one_server_or_of_all`, `crates/platform-db/src/admin/small_groups.rs` (its tests go through all small cases) |
| ANA-004 | `adm/admin::ana_004_players_are_counted_from_stored_events`, `adm/admin::ana_004_the_figures_are_for_staff_with_the_right_and_for_real_periods` |

## Security, operation, tests

| Requirement | Test |
| --- | --- |
| SEC-001 | By hand: `docker-compose.tls.yml` was read, and `scripts/test/tls-stack.sh` starts it |
| SEC-002 | `crates/app-api-gateway/tests/authorization_matrix.rs::every_route_enforces_the_complete_actor_matrix` |
| SEC-003 | `crates/app-api-gateway/tests/authorization_matrix.rs::every_route_enforces_the_complete_actor_matrix` |
| SEC-004 | `site/security::every_page_has_the_headers_and_nothing_inline` |
| SEC-005 | `site/proxy::gateway_bridge_rejects_cross_origin_auth_and_game_mutations` |
| SEC-006 | `db/schema_contract::arc_006_every_statement_prepares_against_the_migrated_schema`, `crates/app-api-gateway/src/routes/auth.rs::validates_username_and_email_boundaries` (part) |
| SEC-007 | `gw/rate_limits::a_body_has_at_most_one_mebibyte` |
| SEC-008 | `gw/rate_limits::two_processes_share_thirty_launches_an_hour` |
| SEC-009 | `gw/rate_limits::only_launches_that_happened_count`, `gw/rate_limits::sec_009_looking_at_prices_uses_up_no_changes`, `db/fleet_rules::espionage_launches_are_limited_per_minute_and_per_target` |
| SEC-010 | `crates/platform-policy/tests/cache.rs::an_outage_neither_lifts_the_limit_nor_stops_the_game`, `crates/platform-policy/tests/cache.rs::a_full_cache_lifts_no_limit` |
| SEC-011 | `crates/platform-auth/tests/deployment_contract.rs::identity_secrets_are_required_and_only_the_site_may_name_clients` |
| SEC-012 | `crates/platform-testkit/tests/loopback.rs::no_source_listens_on_all_addresses`, `pages/listens::nobody_else_reaches_a_service_outside_of_a_container` (part: the published ports were read in `docker-compose.yml`) |
| SEC-013 | `crates/platform-auth/tests/deployment_contract.rs::services_run_without_root_and_without_privileges` |
| SEC-014 | `scripts/test/check-dependencies.test.mjs`; CI calls it and the check |
| SEC-015 | `tests/player-text/run.mjs`, `crates/platform-messages/src/email.rs::no_mail_has_markup_of_a_player` |
| WRK-001 | `sch/two_shards::a_stale_worker_records_nothing` |
| WRK-002 | `adm/deliveries::staff_see_dead_messages_and_queue_each_again_once` (part) |
| WRK-003 | `sch/two_shards::fleets_are_on_time_beside_a_dead_shard_a_hanging_job_and_a_scan` |
| WRK-004 | `crates/app-api-gateway/tests/authorization_matrix.rs::every_route_enforces_the_complete_actor_matrix` |
| WRK-005 | On Unix, one for each service: `sch/stop::wrk_005_the_job_in_hand_is_finished_and_no_other_is_begun`, `sch/stop::wrk_005_a_job_that_takes_too_long_is_left_to_the_next_scheduler`, `sch/stop::wrk_005_fleets_in_hand_arrive_and_no_others_are_taken`, `sch/stop::wrk_005_fleets_that_take_too_long_arrive_once_with_the_next_scheduler`, `gw/stop::wrk_005_a_request_under_way_gets_its_answer`, `adm/stop::wrk_005_a_request_under_way_gets_its_answer`, `mcp/stop::wrk_005_a_request_under_way_gets_its_answer`, `mail/stop::wrk_005_a_message_under_way_is_recorded_and_not_sent_again`, `pics/stop::wrk_005_a_picture_in_hand_is_given_back_at_once`, `priv/stop::wrk_005_the_request_in_hand_is_carried_out`, `shard/stop::wrk_005_work_that_can_be_broken_off_does_not_hold_it_up`, `bots/stop::wrk_005_the_turns_under_way_are_finished`, `pages/stop::wrk_005_a_request_under_way_gets_its_answer`, `crates/app-bot-worker/tests/stop.rs::wrk_005_the_turns_under_way_are_finished_and_no_others_begun`; the other services have a `stop` test of the same kind |
| WRK-006 | `db/monitoring::ops_003_figures_count_what_is_late_and_stop_when_it_is_done` (part: not under load) |
| WRK-007 | `observability-service/tests/alerts.test.yml` |
| OPS-001 | By hand: someone follows the readme on a clean machine; done on 2026-12-23 |
| OPS-002 | `db/monitoring::ops_002_an_old_schema_and_a_stopped_database_are_not_ready` |
| OPS-003 | `db/monitoring::ops_003_figures_count_what_is_late_and_stop_when_it_is_done`, `crates/app-api-gateway/tests/routes.rs::ops_003_the_public_port_shows_no_metrics` |
| OPS-004 | `observability-service/tests/alerts.test.yml` (part: not the alerts for backups) |
| OPS-005 | `crates/platform-observability/src/logs.rs::a_line_is_json_with_the_request_and_without_secrets` and `crates/platform-observability/src/logs.rs::concurrent_turns_share_an_id_but_never_a_universe` (partial coverage of single-universe operations) |
| OPS-006 | By hand: CI only checks that Compose accepts the files |
| OPS-007 | By hand: `scripts/deploy/staging.ps1` upgrades a filled database |
| OPS-008 | By hand: `scripts/deploy/staging.ps1` returns to the former images |
| OPS-009 | `scripts/check-documents.mjs` |
| OPS-010 | By hand: read in `crates/app-web-frontend/src/static_files.rs` |
| OPS-011 | `site/i18n::translations_match_the_english_texts` (part), `tests/a11y/walk.mjs` (part: its job has not run in CI yet) |
| OPS-012 | By hand: the scripts were read; those below `scripts/test` have tests |
| OPS-013 | `crates/platform-tls/tests/checks.rs::postgres_talks_only_to_the_right_server`, `scripts/test/tls-stack.sh` |
| OPS-014 | Open: see [measurements, failures and reproduction](acceptance-2026-12-26.md) for the real gateway run. |
| BKP-001 | By hand: `database/scripts/backup/verify.sh` restores the newest backup and compares it |
| BKP-002 | By hand: `scripts/backup/recover.sh` was used in a drill; no test repeats it |
| BKP-003 | By hand: `database/scripts/backup/check.sh` and its alerts were read |
| BKP-004 | By hand: `database/scripts/backup/before-migration.sh` runs before each upgrade |
| BKP-005 | `db/recovery::the_directory_and_the_shards_are_brought_together`, `adm/numbers_after_restore::everything_was_restored` |
| BKP-006 | `db/recovery::what_happened_since_is_neither_repeated_nor_forgotten` |
| API-001 | `crates/app-api-gateway/tests/authorization_matrix.rs::every_route_enforces_the_complete_actor_matrix` |
| API-002 | By hand: `spec-rust-route-ownership.md` was compared with the routers |
| API-003 | `crates/app-api-gateway/tests/routes/fleet.rs::the_routes_that_calculated_with_the_clients_numbers_are_gone` (part: no other such route was found by reading) |
| TST-001 | By hand: `scripts/test/pg-harness.sh` is the only way to run tests with a database |
| TST-002 | `crates/platform-testkit/tests/safety_postgres.rs::parallel_tests_cannot_see_each_other` |
| TST-003 | `scripts/test/check-documents.test.mjs` |
| TST-004 | By hand: a rule for those who write tests |
| TST-005 | By hand: a rule for those who write tests |
| TST-006 | By hand: the scripts were read; those below `scripts/test` have tests |
| TST-007 | Open: `tests/e2e` exists, but has not passed twice in a row yet |
