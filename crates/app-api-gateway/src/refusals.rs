//! Codes and facts of the refusals that players see.
//!
//! The rules say no in English, and tools read those texts, so they stay as
//! they are. This table gives each of them a code that never changes and takes
//! the facts out of it, for pages that speak another language. The site has a
//! text for every code in `locales/*/refusals.json`.
//!
//! `{name}` in a text stands for a fact. The names in [`fact`] have a form of
//! their own. `tests/refusal_codes.rs` walks the places that refuse and fails
//! on a text that is not here.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

/// The code of a 503, whatever its text.
pub const UNAVAILABLE: &str = "temporarily_unavailable";

/// The code of a 500.
pub const INTERNAL: &str = "internal_error";

/// Server text and code. Of several that fit, the first counts, so those with
/// facts stand behind the plain ones, the most specific first.
#[rustfmt::skip]
const REFUSALS: &[(&str, &str)] = &[
    ("Missing badge choice", "badge_choice_required"),
    ("Event reward unavailable", "event_reward_unavailable"),
    ("HelpBot is disabled", "helpbot_disabled"),
    ("HelpBot could not answer. Try the player guide.", "helpbot_no_answer"),
    ("Receipt delivery pending", "receipt_delivery_pending"),
    ("Unsupported currency", "unsupported_currency"),
    ("Confirm the amount and payment conditions", "payment_confirmation_required"),
    ("This amount or payment option is unavailable", "payment_option_unavailable"),
    ("Password and email login choice required", "email_login_choice_required"),
    ("Email login requires a verified player email address.", "email_login_verification_required"),
    ("Provide either one order or a batch", "shipyard_order_choice"),
    ("A commandId is required for a batch", "shipyard_batch_id_required"),
    ("A shipyard batch requires 1 to 32 items", "shipyard_batch_size"),
    ("Provide a positive quantity once per ship or defence type", "shipyard_batch_quantities"),
    ("Game session required", "game_session_required"),
    ("Read-only session", "read_only_session"),
    ("Relationship unavailable", "relationship_unavailable"),
    ("The war or orders have changed", "war_orders_changed"),
    ("Remove contact details from the question", "helpbot_contact_details"),
    ("Ask HelpBot separately", "helpbot_private"),
    ("This command is only for alliance chat", "alliance_chat_only"),
    ("Empty shipyard order", "shipyard_order_empty"),
    ("Mixed shipyard sites", "shipyard_mixed_sites"),
    ("The trade quote has changed. Request a new quote", "trade_quote_changed"),
    ("unknown notification preset", "unknown_notification_preset"),
    ("Messages can be edited for 30 minutes", "chat_edit_expired"),
    ("Messages can be deleted for 5 minutes", "chat_delete_expired"),
    ("Links and requests for credentials are not allowed", "unsafe_player_text"),
    ("Staff names are reserved", "username_reserved"),
    ("Links and requests for passwords or security codes are not allowed", "unsafe_player_text"),
    ("demolition_disabled", "demolition_disabled"),
    ("demolition_busy", "demolition_busy"),
    ("demolition_storage", "demolition_storage"),
    ("demolition_fields", "demolition_fields"),
    ("demolition_silo", "demolition_silo"),
    ("demolition_dependency", "demolition_dependency"),
    ("demolition_wrecks", "demolition_wrecks"),
    ("Invalid demolition payload", "invalid_request"),
    ("Expected level must be positive", "invalid_request"),
    ("Invalid building for demolition", "invalid_request"),
    ("commandId is required", "invalid_request"),
    ("Order not found", "order_not_found"),
    ("the universe is not online", "universe_offline"),
    ("This universe will be merged soon. No new fleets, trades or missiles can start", "universe_merging"),
    ("This universe will be merged soon. Nothing is delivered to planets", "universe_merging"),
    ("Unauthorized", "session_over"),
    ("Authenticated account is unavailable", "session_over"),
    ("A valid email address is required", "email_invalid"),
    ("This is already your address", "email_unchanged"),
    ("The new address and your password are required", "email_and_password_required"),
    ("The link is incomplete", "link_incomplete"),
    ("The link and a new password are required", "link_incomplete"),
    ("The current and the new password are required", "passwords_required"),
    ("Password is too long", "password_too_long"),
    ("Vacation mode is disabled", "vacation_disabled"),
    ("Invalid vacation schedule", "invalid_vacation_schedule"),
    ("Vacation mode is already on", "vacation_running"),
    ("Vacation mode is not on", "vacation_not_running"),
    ("There is no such theme", "theme_not_found"),
    ("The session belongs to no universe", "wrong_universe"),
    ("before and limit must be whole numbers", "invalid_request"),
    ("limit must be 1 to 100, and before the id of a fleet", "invalid_request"),
    ("page and language are required", "invalid_request"),
    ("page, placement and language are required", "invalid_request"),
    ("campaign and placement are required", "invalid_request"),
    ("allow is required", "invalid_request"),
    ("version and adultAge are required", "invalid_request"),
    ("commandId must have 1 to 64 letters, digits, - or _", "invalid_request"),
    ("command id is outside supported bounds", "invalid_request"),
    ("The account id is not valid", "invalid_request"),
    ("No account", "invalid_request"),
    ("The session names no account", "invalid_request"),
    ("after must be like 1:2:3", "invalid_request"),
    ("At most 40 names at a time", "invalid_request"),
    ("box must be inbox or outbox", "invalid_request"),
    ("scope must be all, chat or messages", "invalid_request"),
    ("Unknown public report subject", "invalid_request"),
    ("locked must be true or false", "invalid_request"),
    ("Use before or after, not both", "invalid_request"),
    ("blockedUserId or username is required", "invalid_request"),
    ("No preference given", "invalid_request"),
    ("entry and status are required", "invalid_request"),
    ("Type, title and message are required", "invalid_request"),
    ("Fleet ship counts must be positive and unique by type", "invalid_request"),
    ("Source kind must be planet or moon", "invalid_request"),
    ("planet source cannot include origin moon id", "invalid_request"),
    ("moon source requires origin moon id", "invalid_request"),
    ("only a fleet that joins an attack names its group", "invalid_request"),
    ("a fleet that joins an attack must name the group", "invalid_request"),
    ("building queue cannot include quantity", "invalid_request"),
    ("building target level is required", "invalid_request"),
    ("research queue cannot include quantity", "invalid_request"),
    ("research target level is required", "invalid_request"),
    ("shipyard queue cannot include target level", "invalid_request"),
    ("queue item type is required", "invalid_request"),
    ("queue costs cannot be negative", "invalid_request"),
    ("Galaxy, system, position and deathstars are required", "invalid_request"),
    ("Fleet actions require a universe-scoped session", "wrong_universe"),
    ("Missiles require a universe-scoped session", "wrong_universe"),
    ("Reports require a universe-scoped session", "wrong_universe"),
    ("The session names no universe", "wrong_universe"),
    ("universe id must be positive", "wrong_universe"),
    ("Someone else changed this at the same moment. Try again", "changed_meanwhile"),
    ("the target changed during the launch", "changed_meanwhile"),
    ("the silo changed during the launch", "changed_meanwhile"),
    ("Planet not found", "planet_not_found"),
    ("Moon not found", "moon_not_found"),
    ("There is no moon at these coordinates", "moon_not_found"),
    ("There is no planet at these coordinates", "no_planet_there"),
    ("Player not found", "player_not_found"),
    ("No such player", "player_not_found"),
    ("No such player or entry", "player_not_found"),
    ("Alliance not found", "alliance_not_found"),
    ("Proposal not found", "proposal_not_found"),
    ("Application not found", "application_not_found"),
    ("Invitation not found", "invitation_not_found"),
    ("Logo not found", "logo_not_found"),
    ("Member not found", "member_not_found"),
    ("Message not found", "message_not_found"),
    ("Report not found", "report_not_found"),
    ("Case not found", "report_not_found"),
    ("Listing not found", "listing_not_found"),
    ("This listing is no longer open", "listing_gone"),
    ("Block not found", "block_not_found"),
    ("Debris field not found", "debris_not_found"),
    ("Fleet not found", "fleet_not_found"),
    ("Planet or fleet not found", "fleet_not_found"),
    ("Joint attack not found", "joint_attack_not_found"),
    ("Planet or target not found", "target_not_found"),
    ("Fleet source or target not found", "target_not_found"),
    ("fleet source or target was not found", "target_not_found"),
    ("No such season", "season_not_found"),
    ("Notification not found", "notification_not_found"),
    ("Notification type not found", "unknown_notification_type"),
    ("unknown notification type", "unknown_notification_type"),
    ("Chat channel not found", "channel_not_found"),
    ("Chat line not found", "line_not_found"),
    ("Not found", "not_found"),
    ("Building type not found", "unknown_building"),
    ("Building type is required", "unknown_building"),
    ("Research technology not found", "unknown_research"),
    ("Technology type is required", "unknown_research"),
    ("Unit type not found", "unknown_unit"),
    ("Unsupported ship type", "unknown_unit"),
    ("unsupported ship type", "unknown_unit"),
    ("Ship type is required", "unknown_unit"),
    ("A planet is required", "planet_required"),
    ("Planet id is required", "planet_required"),
    ("Unknown board", "unknown_board"),
    ("Unknown ranking category", "unknown_board"),
    ("commandId was already used for another message", "command_reused"),
    ("commandId was already used for another line", "command_reused"),
    ("command id was already used with a different launch request", "command_reused"),
    ("This commandId was used for another transfer", "command_reused"),
    ("This commandId was used for another listing", "command_reused"),
    ("This commandId was used for another order", "command_reused"),
    ("This account is restricted", "account_restricted"),
    ("account is restricted from fleet actions", "account_restricted"),
    ("This account cannot play now", "account_restricted"),
    ("Your account cannot trade", "account_restricted"),
    ("Your account cannot use the treasury", "account_restricted"),
    ("Verify your email address before you trade", "email_unverified"),
    ("Verify your email address before you write messages", "email_unverified"),
    ("Confirm your email address before you write in the chat", "email_unverified"),
    ("verify your email address before you join others", "email_unverified"),
    ("Confirm your email address first", "email_unverified"),
    ("This is not possible in vacation mode", "on_vacation"),
    ("Vacation mode is on", "on_vacation"),
    ("vacation mode blocks fleet actions", "on_vacation"),
    ("Trade is not possible during your vacation", "on_vacation"),
    ("The treasury is closed to you while you are on vacation", "on_vacation"),
    ("A jump is not possible in vacation mode", "on_vacation"),
    ("The phalanx does not work in vacation mode", "on_vacation"),
    ("The universe is in maintenance", "universe_maintenance"),
    ("A conflicting gameplay order is active", "order_conflict"),
    ("Universe has no free coordinates", "universe_full"),
    ("Insufficient resources or available energy", "not_enough_resources"),
    ("Not enough resources", "not_enough_resources"),
    ("Not enough resources or fuel on this planet", "not_enough_here"),
    ("source has insufficient resources or fuel", "not_enough_here"),
    ("source has insufficient ships", "not_enough_ships"),
    ("There are not that many ships on the moon", "not_enough_ships"),
    ("Not enough cargo ships on this planet", "not_enough_cargo_ships"),
    ("no fleet slots are available", "no_fleet_slot"),
    ("No fleet slot is free", "no_fleet_slot"),
    ("Quantity must be greater than zero", "quantity_required"),
    ("Count must be greater than zero", "quantity_required"),
    ("the quantity must be at least 1", "quantity_required"),
    ("the level must be at least 1", "quantity_required"),
    ("Calculated order exceeds supported limits", "order_too_large"),
    ("amount exceeds supported limits", "order_too_large"),
    ("unit inventory would overflow", "order_too_large"),
    ("queue duration is outside the supported range", "order_too_large"),
    ("This moon needs a lunar base first", "needs_lunar_base"),
    ("There are no ships in the space dock", "no_ships_in_dock"),
    ("This order is already finished or cancelled", "order_over"),
    ("The research lab is being upgraded", "laboratory_upgrading"),
    ("The shipyard is being upgraded", "shipyard_upgrading"),
    ("This building cannot stand on a moon", "not_on_a_moon"),
    ("This unit cannot be built on a moon", "not_on_a_moon"),
    ("The password is required", "password_required"),
    ("a gate cannot jump to itself", "same_moon"),
    ("no ships selected", "no_ships_selected"),
    ("fleet requires at least one ship type", "no_ships_selected"),
    ("fleet has no ships", "no_ships_selected"),
    ("a battle needs an attacker and a defender", "no_ships_selected"),
    ("choose the cargo ships that carry the goods", "no_ships_selected"),
    ("This moon has no sensor phalanx", "no_phalanx"),
    ("The target is out of range", "out_of_phalanx_range"),
    ("The owner of this planet is in vacation mode, so it cannot be scanned", "target_on_vacation"),
    ("At least one deathstar is needed", "deathstar_required"),
    ("speed must be 10 to 100 percent in steps of 10", "speed_invalid"),
    ("colonization target is occupied", "target_occupied"),
    ("astrophysics level does not allow another colony", "too_many_colonies"),
    ("hostile mission cannot target self or an ally", "own_or_allied_target"),
    ("deploy missions require a self-owned destination", "own_planet_required"),
    ("ships can only hold at your own planets and those of allies", "holding_not_allowed"),
    ("an expedition needs astrophysics level 1", "astrophysics_required"),
    ("target is protected from this mission", "target_protected"),
    ("ACS defense hold time must be between 60 seconds and 48 hours", "hold_time_invalid"),
    ("expedition hold time must be between 0 and 48 hours", "expedition_time_invalid"),
    ("hold time is only valid for ACS defense and expedition missions", "hold_time_not_possible"),
    ("fleet travel duration is outside supported bounds", "flight_too_long"),
    ("fleet arrival overflow", "flight_too_long"),
    ("fleet hold overflow", "flight_too_long"),
    ("fleet return overflow", "flight_too_long"),
    ("drive level or ship speed is out of range", "flight_not_possible"),
    ("fleet planning configuration is outside supported bounds", "flight_not_possible"),
    ("fleet calculation exceeds i64", "flight_not_possible"),
    ("fleet fuel overflow", "flight_not_possible"),
    ("fleet cargo overflow", "flight_not_possible"),
    ("deuterium deduction overflow", "flight_not_possible"),
    ("fleet cargo resources cannot be negative", "cargo_negative"),
    ("Amounts must not be negative", "cargo_negative"),
    ("fleet coordinates are outside universe bounds", "outside_universe"),
    ("expedition missions must target the configured expedition position", "expedition_position"),
    ("only expedition missions may target the expedition position", "expedition_position"),
    ("only an outbound fleet can be recalled", "not_recallable"),
    ("the fleet has already arrived", "already_arrived"),
    ("a trade delivery cannot be recalled", "trade_not_recallable"),
    ("the alliance has ended; this fleet must collect the resources", "treasury_not_recallable"),
    ("only a fleet that is on its way can open a joint attack", "joint_attack_needs_fleet"),
    ("a joint attack is opened from an attack that is already on its way", "joint_attack_needs_fleet"),
    ("only an attack can become a joint attack", "joint_attack_needs_attack"),
    ("the joint attack is over", "joint_attack_over"),
    ("only the leader of the joint attack can invite", "not_joint_leader"),
    ("this player has already answered", "player_already_answered"),
    ("this joint attack has sent all its invitations", "joint_invitations_used"),
    ("this player cannot be invited", "cannot_invite"),
    ("the group attacks another target", "joint_other_target"),
    ("the joint attack is full", "joint_attack_full"),
    ("repeated attack limit reached", "bash_limit"),
    ("joint attacks are disabled", "acs_attack_disabled"),
    ("joint defence is disabled", "acs_defend_disabled"),
    ("the stay exceeds the joint defence limit", "acs_hold_limit"),
    ("alliance depot supply is disabled", "depot_supply_disabled"),
    ("you are no longer allied with the player who invited you", "no_longer_allied"),
    ("the stay can be extended by 1 minute to 48 hours", "stay_length_invalid"),
    ("this fleet does not hold at the planet", "not_holding_here"),
    ("the depot supplies fleets of allies", "depot_for_allies"),
    ("a fleet can hold for 48 hours in all", "hold_limit_reached"),
    ("the planet has no alliance depot", "no_depot"),
    ("the fleet is too large to supply", "fleet_too_large_to_supply"),
    ("at least one missile must be launched", "missiles_required"),
    ("the primary target must be a defence", "primary_target_invalid"),
    ("missiles cannot leave their galaxy", "missiles_other_galaxy"),
    ("the impulse drive is not developed enough for missiles", "impulse_drive"),
    ("You are not in an alliance", "not_member"),
    ("Your rank in the alliance does not allow this", "rank_not_allowed"),
    ("This is your own alliance", "own_alliance"),
    ("Your alliances are at war", "at_war"),
    ("Your alliances are already at war", "at_war"),
    ("You already have a pact", "pact_exists"),
    ("Your alliances are not at war", "not_at_war"),
    ("One of you has already proposed this; it waits for an answer", "already_proposed"),
    ("This war is already over", "war_over"),
    ("End your pact before you declare war", "end_pact_first"),
    ("You are already in an alliance", "already_in_alliance"),
    ("This player is already in an alliance", "player_in_alliance"),
    ("This alliance does not take applications", "applications_closed"),
    ("You have already applied to this alliance", "already_applied"),
    ("This alliance refused you less than 24 hours ago", "refused_recently"),
    ("You have too many applications open", "too_many_applications"),
    ("This player is already invited", "already_invited"),
    ("This player declined less than 24 hours ago", "declined_recently"),
    ("The alliance has too many invitations open", "too_many_invitations"),
    ("You cannot act on a member of equal or higher rank", "rank_too_high"),
    ("You cannot act on a member of equal or higher rank, or give rights you lack", "rank_too_high"),
    ("The founder and leaders always have every right", "fixed_rights"),
    ("You are already the founder", "already_founder"),
    ("This member cannot lead the alliance", "cannot_lead"),
    ("Transfer the alliance to another member before you leave", "transfer_first"),
    ("Type the tag of your alliance to disband it", "tag_mismatch"),
    ("The circular has no text", "circular_empty"),
    ("The circular has no subject", "circular_empty"),
    ("Wait a minute between two circulars", "circular_wait"),
    ("The alliance is full", "alliance_full"),
    ("This alliance name is taken", "name_taken"),
    ("This alliance tag is taken", "tag_taken"),
    ("The alliance name must have 3 to 50 characters", "alliance_name_length"),
    ("The alliance tag must have 2 to 8 letters or digits", "alliance_tag_invalid"),
    ("The alliance name contains characters that cannot be shown", "text_unshowable"),
    ("The text contains characters that cannot be shown", "text_unshowable"),
    ("text contains a null character", "text_unshowable"),
    ("A chat line cannot contain line breaks or tabs", "line_breaks"),
    ("The line is empty", "line_empty"),
    ("The message has no text", "line_empty"),
    ("The message has no subject", "subject_empty"),
    ("The message has no recipient", "recipient_missing"),
    ("The logo is too large", "logo_too_large"),
    ("The logo must not exceed 256 KB", "logo_too_large"),
    ("The logo must be a PNG or WebP picture", "logo_format"),
    ("The logo file is damaged", "logo_damaged"),
    ("The logo must not be animated", "logo_animated"),
    ("The logo must be at most 1024 by 1024 pixels", "logo_dimensions"),
    ("The amount is too large", "amount_too_large"),
    ("Choose an amount", "amount_required"),
    ("No member has a planet", "no_member_planet"),
    ("You cannot block yourself", "cannot_block_self"),
    ("Your block list is full", "block_list_full"),
    ("You cannot report yourself", "cannot_report_self"),
    ("You cannot write to yourself", "cannot_write_self"),
    ("Only messages of other players can be reported", "only_player_messages"),
    ("Message not sent. No player with this name can receive messages from you", "undeliverable"),
    ("You have blocked this player. Remove the block to write", "blocked_by_you"),
    ("You are muted in this chat", "muted"),
    ("The line contains a word that is not allowed here", "blocked_word"),
    ("This is your own listing", "own_listing"),
    ("This is not your listing", "not_your_listing"),
    ("Trade with this player is not possible", "no_trade_with_player"),
    ("The seller cannot trade at present", "seller_cannot_trade"),
    ("You have too many open listings", "too_many_listings"),
    ("Goods cannot be listed while a hostile fleet approaches this planet", "planet_under_attack"),
    ("Offer one resource for a different one", "same_resource"),
    ("Amounts must be whole numbers from 1 to 1,000,000,000,000", "trade_amount_invalid"),
    ("The price is too far from the reference of 3 metal : 2 crystal : 1 deuterium", "price_out_of_range"),
    ("this notification type cannot be switched off", "mandatory_notification"),
    ("Choose up to three different badges", "too_many_badges"),
    ("You have not earned this badge", "badge_not_earned"),
    ("Theme key cannot be empty", "theme_name_missing"),
    ("Custom CSS too large", "theme_too_large"),
    ("the fleet is too slow: it would delay the group by more than {percent}% of the remaining time", "too_slow_to_join"),
    ("All {total} building fields of this planet are in use. A terraformer adds more", "no_free_field"),
    ("planet name must contain 1-{max} characters and no control characters", "planet_name_invalid"),
    ("Daily treasury limit reached; {remaining} more resources are possible now", "treasury_limit"),
    ("commandId must have 1 to {max} printable characters without spaces", "invalid_request"),
    ("The jump gate of moon {moonId} is recharging. Try again in {retryAfterSeconds} seconds", "jump_gate_recharging"),
    ("This phalanx can make {limit} scans a day. Try again in {retryAfterSeconds} seconds", "phalanx_daily_limit"),
    ("the depot can hand out {available} deuterium now, and this takes {deuterium}", "depot_output"),
    ("Insufficient resources or available energy. Missing: {missing}", "not_enough_resources_missing"),
    ("The missile silo has {free} of {capacity} slots free, but {needed} are needed", "silo_full"),
    ("the target is {systems} systems away, but missiles reach only {range}", "missile_range"),
    ("The {building} cannot be upgraded while it has unit orders", "building_in_use"),
    ("The phalanx is recharging. Try again in {retryAfterSeconds} seconds", "phalanx_recharging"),
    ("The building queue of a {site} holds at most {limit} orders", "building_queue_full"),
    ("A planet can hold only {limit} {unit}, counting queued ones", "defence_limit"),
    ("astrophysics level allows {limit} expeditions at once", "expedition_limit"),
    ("{limit} fleets already hold there or are on their way", "too_many_holding"),
    ("The {field} contains characters that cannot be shown", "text_unshowable"),
    ("All {total} building fields of this moon are in use", "no_free_moon_field"),
    ("launch limit reached; try again in {retryAfterSeconds} seconds", "launch_limit"),
    ("ship count for {unit} is outside supported bounds", "ship_count_invalid"),
    ("The {building} cannot be upgraded while it is in use", "building_in_use"),
    ("the {site} cannot hold more units of this type", "unit_count_full"),
    ("Chat unlocks in {retryAfterSeconds} seconds", "chat_account_age"),
    ("Trading unlocks in {retryAfterSeconds} seconds", "trade_account_age"),
    ("Attacking unlocks in {retryAfterSeconds} seconds", "attack_account_age"),
    ("Too many listings; try again in {retryAfterSeconds} seconds", "listing_limit"),
    ("fleet cargo exceeds usable capacity of {capacity}", "cargo_too_large"),
    ("the silo holds {available} interplanetary missiles", "missiles_available"),
    ("Too many at once; try again in {retryAfterSeconds} seconds", "sending_too_fast"),
    ("planet name must contain 1-{max} characters", "planet_name_invalid"),
    ("A scan costs {cost} deuterium. The moon has {available}", "scan_fuel_missing"),
    ("position must be between 1 and {max}, not {value}", "position_out_of_range"),
    ("Only {limit} orders can wait in the shipyard", "shipyard_queue_full"),
    ("{unit} cannot participate in a moving fleet", "cannot_fly"),
    ("commandId must have 1 to {max} characters", "invalid_request"),
    ("The text must not exceed {max} characters", "text_too_long"),
    ("galaxy must be between 1 and {max}, not {value}", "galaxy_out_of_range"),
    ("system must be between 1 and {max}, not {value}", "system_out_of_range"),
    ("{mission} fleets cannot be launched directly", "invalid_request"),
    ("a missile silo of level {needed} is needed", "silo_level"),
    ("A line must not exceed {max} characters", "text_too_long"),
    ("The {field} must not exceed {max} characters", "text_too_long"),
    ("Quantity must be between 1 and {max}", "quantity_out_of_range"),
    ("A lunar base has at most level {max}", "lunar_base_complete"),
    ("The planet cannot be given up. {reasons}", "planet_not_abandonable"),
    ("{mission} missions require at least one {unit}", "special_ship_required"),
    ("unknown building type for a {site}: {building}", "unknown_building"),
    ("unsupported fleet ship type: {unit}", "unknown_unit"),
    ("limit must be between 1 and {max}", "invalid_request"),
    ("gate on moon {moonId} is ready in {retryAfterSeconds} s", "jump_gate_recharging"),
    ("duplicate fleet ship type: {unit}", "invalid_request"),
    ("unknown fleet target kind: {what}", "invalid_request"),
    ("unknown notification type: {what}", "invalid_request"),
    ("{unit} cannot be built on a moon", "not_on_moons"),
    ("{mission} missions cannot target {target}", "invalid_request"),
    ("unknown research type: {technology}", "unknown_research"),
    ("{unit} cannot use a jump gate", "unit_cannot_jump"),
    ("unknown mission type: {what}", "invalid_request"),
    ("invalid notification: {what}", "invalid_request"),
    ("Missing prerequisite: {missingRequirements}", "missing_requirements"),
    ("moon {moonId} has no jump gate", "no_jump_gate"),
    ("invalid preference: {what}", "invalid_request"),
    ("unknown technology: {technology}", "unknown_research"),
    ("unknown unit type: {unit}", "unknown_unit"),
    ("unknown building: {building}", "unknown_building"),
    ("{unit} is listed twice", "invalid_request"),
    ("invalid level: {level}", "invalid_request"),
    ("unknown unit: {unit}", "unknown_unit"),
    ("{unit} is not a ship", "unknown_unit"),
    ("Vacation cannot start while fleets are in flight: {fleets}", "vacation_needs_fleets_home"),
    ("Vacation lasts at least 48 hours. It can end from {earliestEnd}", "vacation_too_short"),
    ("Invalid email or password", "credentials_wrong"),
    ("Invalid refresh token", "session_over"),
    ("A valid email and password are required", "credentials_wrong"),
    ("Username must be 3-32 characters using letters, numbers, '_' or '-'", "username_invalid"),
    ("Username or email is already registered", "account_exists"),
    ("You already have an account. Sign in again.", "already_signed_up"),
    ("weak password: must be at least 8 characters", "password_too_short"),
    ("weak password: must contain at least one uppercase letter", "password_needs_upper"),
    ("weak password: must contain at least one lowercase letter", "password_needs_lower"),
    ("weak password: must contain at least one digit", "password_needs_digit"),
    ("Device label must be 1-128 characters", "device_name_too_long"),
    ("Account not found", "account_not_found"),
    ("Remove the current second factor first", "second_factor_running"),
    ("Start the enrolment again", "second_factor_start_again"),
    ("There is no second factor", "second_factor_missing"),
    ("The code is required", "code_missing"),
    ("The password and a code are required", "password_and_code_required"),
    ("The number is required", "phone_missing"),
    ("The language is required", "language_not_offered"),
    ("This language is not offered", "language_not_offered"),
    ("The provider is required", "provider_not_offered"),
    ("This provider is not offered here", "provider_not_offered"),
    ("This provider is not linked", "provider_not_linked"),
    ("Universe not found", "universe_unknown"),
    ("attackers and defenders are required", "invalid_request"),
    ("The request is larger than 1 MiB", "request_too_large"),
    ("Use the public chat language listed in Universe rules", "public_chat_language"),
    ("invalid browser preferences", "invalid_request"),
    ("relocation_changed", "relocation_changed"),
    ("relocation_disabled", "relocation_disabled"),
    ("relocation_vacation", "relocation_vacation"),
    ("relocation_busy", "relocation_busy"),
    ("relocation_position", "relocation_position"),
    ("relocation_taken", "relocation_taken"),
    ("relocation_cooldown", "relocation_cooldown"),
    ("relocation_expired", "relocation_expired"),
    ("relocation_limit", "relocation_limit"),
    ("relocation_funds", "relocation_funds"),
    ("relocation_verification", "relocation_verification"),
    ("transfer_push", "transfer_push"),
    ("transfer_pull", "transfer_pull"),
    ("transfer_weekly", "transfer_weekly"),
    ("transfer_overdue", "transfer_overdue"),
    ("transfer_embargo", "transfer_embargo"),
    ("Forbidden", "permission_denied"),
    ("Method not allowed", "invalid_request"),
    ("Invalid {what}", "invalid_request"),
    ("Unknown {what}", "invalid_request"),
];

/// Code and facts of a refusal, or `None` for a text that is not in the table.
pub fn lookup(text: &str) -> Option<(&'static str, Map<String, Value>)> {
    REFUSALS
        .iter()
        .find_map(|(pattern, code)| facts(pattern, text).map(|facts| (*code, facts)))
}

/// Every code of the table, once.
pub fn codes() -> Vec<&'static str> {
    let mut codes: Vec<_> = REFUSALS.iter().map(|(_, code)| *code).collect();
    codes.extend([UNAVAILABLE, INTERNAL]);
    codes.sort_unstable();
    codes.dedup();
    codes
}

/// The body of a refusal: the text, and its code and facts if it has any.
pub fn body(text: &str) -> Value {
    let mut body = json!({ "success": false, "error": text });
    if let Some((code, facts)) = lookup(text) {
        body["code"] = json!(code);
        for (name, value) in facts {
            body[name] = value;
        }
    }
    body
}

fn facts(pattern: &str, text: &str) -> Option<Map<String, Value>> {
    let mut found = Map::new();
    let mut parts = pattern.split('{');
    let mut rest = text.strip_prefix(parts.next()?)?;
    for part in parts {
        let (name, literal) = part.split_once('}')?;
        let end = if literal.is_empty() {
            rest.len()
        } else {
            rest.find(literal)?
        };
        let value = &rest[..end];
        if value.is_empty() {
            return None;
        }
        found.insert(name.to_string(), fact(name, value)?);
        rest = &rest[end + literal.len()..];
    }
    rest.is_empty().then_some(found)
}

/// Names of things become their keys, numbers become numbers.
fn fact(name: &str, value: &str) -> Option<Value> {
    Some(match name {
        "missing" => json!(resources(value)?),
        "missingRequirements" => json!(value
            .split(", ")
            .map(requirement)
            .collect::<Option<Vec<_>>>()?),
        "unit" | "building" | "technology" => {
            json!(crate::routes::camel_case(
                &value.to_lowercase().replace(' ', "_")
            ))
        }
        _ => value
            .parse::<i64>()
            .map_or_else(|_| json!(value), |number| json!(number)),
    })
}

/// `120 metal, 3 energy`
fn resources(value: &str) -> Option<BTreeMap<&str, i64>> {
    value
        .split(", ")
        .map(|part| {
            let (amount, name) = part.split_once(' ')?;
            Some((name, amount.parse().ok()?))
        })
        .collect()
}

/// `Robotics Factory level 10 (current 2)`, in the form of the moon buildings.
fn requirement(value: &str) -> Option<Value> {
    let (name, levels) = value.split_once(" level ")?;
    let (level, current) = levels.strip_suffix(')')?.split_once(" (current ")?;
    Some(json!({
        "id": fact("building", name)?,
        "level": level.parse::<i64>().ok()?,
        "currentLevel": current.parse::<i64>().ok()?,
    }))
}

#[cfg(test)]
mod tests {
    use game_economy::{Building, Requirement};
    use platform_db::quotes::CatalogError;
    use platform_db::{FleetWriteError, MarketError};

    use super::*;

    #[test]
    fn a_plain_refusal_has_a_code_and_keeps_its_text() {
        assert_eq!(
            body(&MarketError::Gone.to_string()),
            json!({
                "success": false,
                "error": "This listing is no longer open",
                "code": "listing_gone"
            })
        );
    }

    #[test]
    fn facts_are_fields() {
        let told = |text: &str| Value::Object(lookup(text).unwrap().1);
        assert_eq!(
            told("Insufficient resources or available energy. Missing: 120 metal, 3 energy"),
            json!({ "missing": { "metal": 120, "energy": 3 } })
        );
        assert_eq!(
            told("The Robotics Factory cannot be upgraded while it is in use"),
            json!({ "building": "roboticsFactory" })
        );
        assert_eq!(
            told("the target is 9 systems away, but missiles reach only 4"),
            json!({ "systems": 9, "range": 4 })
        );
        let limited = FleetWriteError::RateLimited {
            retry_after_seconds: 7,
        };
        assert_eq!(
            told(&limited.to_string()),
            json!({ "retryAfterSeconds": 7 })
        );
    }

    #[test]
    fn missing_requirements_keep_their_levels() {
        let missing = CatalogError::MissingPrerequisites(vec![(
            Requirement::Building(Building::RoboticsFactory, 10),
            2,
        )]);
        let (code, facts) = lookup(&missing.to_string()).unwrap();
        assert_eq!(code, "missing_requirements");
        assert_eq!(
            Value::Object(facts),
            json!({ "missingRequirements": [
                { "id": "roboticsFactory", "level": 10, "currentLevel": 2 }
            ] })
        );
    }

    #[test]
    fn a_text_nobody_knows_has_no_code() {
        assert!(lookup("Something else").is_none());
        assert!(lookup("This listing is no longer open, sorry").is_none());
        assert_eq!(body("Something else").get("code"), None);
    }

    #[test]
    fn no_text_is_hidden_behind_another() {
        for (index, (pattern, code)) in REFUSALS.iter().enumerate() {
            let earlier = REFUSALS[..index].iter().find(|(other, _)| other == pattern);
            assert!(earlier.is_none(), "{pattern}: {code}");
        }
    }
}
