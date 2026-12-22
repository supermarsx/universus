//! Tools of the staff server that change something. All but three always wait
//! for the approval of another member of staff (MCP-011).
//!
//! Left out on purpose, besides what `staff.rs` leaves out: Dark Matter,
//! refunds, the shop, advertising, codes and sales, viewing the game as a
//! player, changes of several players at once, and the anti-cheat rules. The
//! database also refuses changes of settings that protect accounts or limit
//! these servers.

use platform_auth::Permission;
use platform_policy::Server;

use super::{
    body, id, large_id, optional, Kind, Literal, Param, Tool, Units, ANY_ID, LARGE_ID, MOST,
};
use crate::measures::{Moves, NOTHING};

const REASON: Param = body(
    "reason",
    "reason",
    Kind::Text { max: 500 },
    "Why. For a player it is what the player reads",
);
const USER: Param = id("userId", "id", "Id from search_players");
const CASE: Param = large_id("caseId", "id", "Id from list_cases");
const FLEET: Param = id("fleetId", "id", "Id from list_stuck_fleets or get_player");
const UNIVERSE: Param = large_id("universeId", "id", "Id from list_universes");
const IN_UNIVERSE: Param = body(
    "universeId",
    "universeId",
    LARGE_ID,
    "Id from list_universes",
);
const BOT: Param = id("botId", "id", "Id from list_bots");
const FOR_CASE: Param = optional(body(
    "caseId",
    "caseId",
    LARGE_ID,
    "The moderation case it belongs to",
));
const ENDS: Param = body(
    "endsAtUnix",
    "endsAtUnix",
    Kind::NumberOrNull {
        min: 1,
        max: 253_402_300_799,
    },
    "When it ends, in Unix seconds. null is for good",
);
const CHANNEL: Param = optional(body(
    "channelId",
    "channelId",
    ANY_ID,
    "Only in this channel, everywhere if left out",
));
const PLANET: Param = optional(body(
    "planetId",
    "planetId",
    ANY_ID,
    "The planet. Give this or moonId",
));
const MOON: Param = optional(body(
    "moonId",
    "moonId",
    ANY_ID,
    "The moon. Give this or planetId",
));
const CHANGE: Kind = Kind::Number {
    min: -MOST,
    max: MOST,
};
const TEXT: Param = body(
    "text",
    "text.en-US",
    Kind::Text { max: 1_000 },
    "What players read, in English",
);
const PERSONALITY: Param = optional(body(
    "personality",
    "personality",
    Kind::Choice(&[
        "aggressive",
        "defensive",
        "trader",
        "explorer",
        "miner",
        "balanced",
    ]),
    "How they play",
));
const DIFFICULTY: Param = optional(body(
    "difficulty",
    "difficulty",
    Kind::Number { min: 1, max: 10 },
    "How well they play",
));
const FROM_HOUR: Param = optional(body(
    "activeFromHour",
    "activeFromHour",
    Kind::Number { min: 0, max: 23 },
    "Hour of the day at which they wake up",
));
const HOURS: Param = optional(body(
    "activeHours",
    "activeHours",
    Kind::Number { min: 1, max: 24 },
    "How many hours a day they play",
));
const PACE: Param = optional(body(
    "actionsPerHour",
    "actionsPerHour",
    Kind::Number { min: 1, max: 30 },
    "How often they act",
));
const INCIDENT: &[Param] = &[
    large_id("incidentId", "id", "Id from list_incidents"),
    TITLE,
    DESCRIPTION,
    STATUS,
    SEVERITY,
    REASON,
];
const TITLE: Param = body("title", "title", Kind::Text { max: 200 }, "The headline");
const DESCRIPTION: Param = optional(body(
    "description",
    "description",
    Kind::Text { max: 4_000 },
    "What players should know",
));
const STATUS: Param = body(
    "status",
    "status",
    Kind::Choice(&["detected", "investigating", "monitoring", "resolved"]),
    "How far it is",
);
const SEVERITY: Param = body(
    "severity",
    "severity",
    Kind::Choice(&["low", "medium", "high", "critical"]),
    "How bad it is",
);

/// Waits for approval.
const fn tool(
    name: &'static str,
    scope: &'static str,
    route: &'static str,
    permission: Permission,
    params: &'static [Param],
    description: &'static str,
) -> Tool {
    Tool {
        name,
        description,
        server: Server::Staff,
        scope,
        method: "POST",
        route,
        permission: Some(permission),
        params,
        fixed: &[],
        own: None,
        marks: false,
        writes: true,
        approval: true,
        takes_command: true,
        names_price: false,
        moves: NOTHING,
    }
}

/// Harmless enough to run at once. The database lets a token do no other
/// change (`rbac/action.rs`).
const fn at_once(tool: Tool) -> Tool {
    Tool {
        approval: false,
        ..tool
    }
}

const fn patch(tool: Tool) -> Tool {
    Tool {
        method: "PATCH",
        ..tool
    }
}

const fn with(fixed: &'static [(&'static str, Literal)], tool: Tool) -> Tool {
    Tool { fixed, ..tool }
}

pub const TOOLS: &[Tool] = &[
    tool(
        "ban_player",
        "players:write",
        "/api/admin/users/:id/block",
        Permission::UserBan,
        &[USER, ENDS, FOR_CASE, REASON],
        "Bans a player, and replaces a ban in force.",
    ),
    tool(
        "unban_player",
        "players:write",
        "/api/admin/users/:id/unblock",
        Permission::UserBan,
        &[USER, REASON],
        "Ends the ban of a player.",
    ),
    tool(
        "warn_player",
        "players:write",
        "/api/admin/users/:id/warn",
        Permission::UserWarn,
        &[USER, FOR_CASE, REASON],
        "Warns a player.",
    ),
    tool(
        "mute_player",
        "players:write",
        "/api/admin/users/:id/mute",
        Permission::UserMute,
        &[USER, CHANNEL, ENDS, REASON],
        "Stops a player from writing in the chat.",
    ),
    tool(
        "unmute_player",
        "players:write",
        "/api/admin/users/:id/unmute",
        Permission::UserMute,
        &[USER, CHANNEL, REASON],
        "Lets a player write in the chat again.",
    ),
    Tool {
        moves: Moves {
            resources: &["metal", "crystal", "deuterium"],
            ..NOTHING
        },
        ..tool(
            "adjust_resources",
            "players:write",
            "/api/admin/users/:id/resources",
            Permission::GameResources,
            &[
                USER,
                PLANET,
                MOON,
                optional(body(
                    "metal",
                    "metal",
                    CHANGE,
                    "Metal to add, negative to take",
                )),
                optional(body(
                    "crystal",
                    "crystal",
                    CHANGE,
                    "Crystal to add, negative to take",
                )),
                optional(body(
                    "deuterium",
                    "deuterium",
                    CHANGE,
                    "Deuterium to add, negative to take",
                )),
                REASON,
            ],
            "Gives resources to a planet or moon of a player, or takes them.",
        )
    },
    Tool {
        moves: Moves {
            units: Some("units"),
            ..NOTHING
        },
        ..tool(
            "adjust_units",
            "players:write",
            "/api/admin/users/:id/units",
            Permission::GameResources,
            &[
                USER,
                PLANET,
                MOON,
                body(
                    "units",
                    "units",
                    Kind::Units {
                        of: Units::Changed,
                        as_list: false,
                    },
                    "Units to add, negative to take, such as {\"cruiser\": 3}",
                ),
                REASON,
            ],
            "Gives ships or defence to a planet or moon of a player, or takes them.",
        )
    },
    tool(
        "set_building_level",
        "players:write",
        "/api/admin/users/:id/buildings",
        Permission::GameResources,
        &[
            USER,
            PLANET,
            MOON,
            body(
                "building",
                "building",
                Kind::Text { max: 60 },
                "Key of the building, such as metal_mine",
            ),
            body(
                "level",
                "level",
                Kind::Number { min: 0, max: 100 },
                "The level it shall have",
            ),
            REASON,
        ],
        "Sets the level of a building of a player.",
    ),
    tool(
        "move_planet",
        "players:write",
        "/api/admin/planets/:id/move",
        Permission::UserWrite,
        &[
            id("planetId", "id", "Id from get_player"),
            body("galaxy", "galaxy", super::COORDINATE, "New galaxy"),
            body("system", "system", super::COORDINATE, "New solar system"),
            body("position", "position", super::COORDINATE, "New position"),
            REASON,
        ],
        "Moves a planet to other coordinates.",
    ),
    tool(
        "recall_player_fleet",
        "fleets:write",
        "/api/admin/fleets/:id/recall",
        Permission::FleetManage,
        &[FLEET, REASON],
        "Calls a fleet of a player back.",
    ),
    at_once(tool(
        "retry_fleet",
        "fleets:write",
        "/api/admin/fleets/:id/retry",
        Permission::FleetManage,
        &[FLEET, REASON],
        "Lets the game try a stuck fleet again.",
    )),
    tool(
        "send_fleet_home",
        "fleets:write",
        "/api/admin/fleets/:id/send-home",
        Permission::FleetManage,
        &[FLEET, REASON],
        "Gives up the mission of a stuck fleet and sends it home.",
    ),
    tool(
        "delete_chat_line",
        "cases:write",
        "/api/admin/chat/lines/:id/delete",
        Permission::ContentModerate,
        &[large_id("lineId", "id", "Id from search_chat"), REASON],
        "Deletes a line of the chat.",
    ),
    at_once(tool(
        "assign_case",
        "cases:write",
        "/api/admin/cases/:id/assign",
        Permission::ReportsWrite,
        &[
            CASE,
            body(
                "staffId",
                "staffId",
                Kind::NumberOrNull {
                    min: 1,
                    max: i32::MAX as i64,
                },
                "Account id of the staff member. null puts the case back into the queue",
            ),
        ],
        "Gives a moderation case to a member of staff.",
    )),
    at_once(tool(
        "add_case_note",
        "cases:write",
        "/api/admin/cases/:id/notes",
        Permission::ReportsWrite,
        &[
            CASE,
            body(
                "note",
                "note",
                Kind::Text { max: 2_000 },
                "The note, for staff only",
            ),
        ],
        "Adds a note to a moderation case.",
    )),
    tool(
        "decide_case",
        "cases:write",
        "/api/admin/cases/:id/decision",
        Permission::ReportsWrite,
        &[
            CASE,
            body(
                "decision",
                "decision",
                Kind::Choice(&["no_action", "warned", "muted", "banned", "removed"]),
                "What was done about it",
            ),
            REASON,
        ],
        "Closes a moderation case.",
    ),
    tool(
        "judge_finding",
        "cases:write",
        "/api/admin/anticheat/findings/:id/judgement",
        Permission::ReportsWrite,
        &[
            large_id("findingId", "id", "Id of a finding, from get_cheat_case"),
            body(
                "confirmed",
                "confirmed",
                Kind::Flag,
                "Whether it was a breach",
            ),
            REASON,
        ],
        "Says whether a finding of an anti-cheat rule was a breach.",
    ),
    tool(
        "decide_appeal",
        "cases:write",
        "/api/admin/anticheat/appeals/:id/decision",
        Permission::UserBan,
        &[
            large_id("appealId", "id", "Id from list_appeals"),
            body("accept", "accept", Kind::Flag, "Whether the ban ends"),
            REASON,
        ],
        "Decides the appeal of a banned player.",
    ),
    tool(
        "set_setting",
        "settings:write",
        "/api/admin/settings",
        Permission::GameConfig,
        &[
            body(
                "key",
                "key",
                Kind::Text { max: 200 },
                "Key from list_settings",
            ),
            body(
                "value",
                "value",
                Kind::Text { max: 4_000 },
                "The new value, as text",
            ),
            REASON,
        ],
        "Changes a setting of the game.",
    ),
    tool(
        "reset_setting",
        "settings:write",
        "/api/admin/settings/reset",
        Permission::GameConfig,
        &[
            body(
                "key",
                "key",
                Kind::Text { max: 200 },
                "Key from list_settings",
            ),
            REASON,
        ],
        "Puts a setting back to its default.",
    ),
    tool(
        "restore_setting",
        "settings:write",
        "/api/admin/settings/history/:id/restore",
        Permission::GameConfig,
        &[
            large_id("changeId", "id", "Id from list_setting_changes"),
            REASON,
        ],
        "Undoes one change of a setting.",
    ),
    tool(
        "start_maintenance",
        "universes:write",
        "/api/admin/maintenance/start",
        Permission::UniverseManage,
        &[IN_UNIVERSE, optional(TEXT), REASON],
        "Closes a universe to players for maintenance.",
    ),
    tool(
        "stop_maintenance",
        "universes:write",
        "/api/admin/maintenance/stop",
        Permission::UniverseManage,
        &[IN_UNIVERSE, REASON],
        "Ends the maintenance of a universe.",
    ),
    tool(
        "create_universe",
        "universes:write",
        "/api/admin/universes",
        Permission::UniverseManage,
        &[
            body("name", "name", Kind::Text { max: 100 }, "Its name"),
            body(
                "speed",
                "speed",
                Kind::Number { min: 1, max: 1_000 },
                "Its speed",
            ),
            body(
                "registrationOpen",
                "registrationOpen",
                Kind::Flag,
                "Whether players can join",
            ),
            REASON,
        ],
        "Makes a new universe.",
    ),
    with(
        &[("change", Literal::Text("speed"))],
        patch(tool(
            "set_universe_speed",
            "universes:write",
            "/api/admin/universes/:id",
            Permission::UniverseManage,
            &[
                UNIVERSE,
                body(
                    "speed",
                    "speed",
                    Kind::Number { min: 1, max: 1_000 },
                    "The new speed",
                ),
                REASON,
            ],
            "Changes the speed of a universe.",
        )),
    ),
    with(
        &[("change", Literal::Text("registration"))],
        patch(tool(
            "set_universe_registration",
            "universes:write",
            "/api/admin/universes/:id",
            Permission::UniverseManage,
            &[
                UNIVERSE,
                body("open", "open", Kind::Flag, "Whether players can join"),
                REASON,
            ],
            "Opens or closes a universe to new players.",
        )),
    ),
    with(
        &[("change", Literal::Text("announcement"))],
        patch(tool(
            "announce_in_universe",
            "universes:write",
            "/api/admin/universes/:id",
            Permission::UniverseManage,
            &[UNIVERSE, TEXT, REASON],
            "Shows an announcement to everybody in a universe.",
        )),
    ),
    with(
        &[("change", Literal::Text("state"))],
        patch(tool(
            "set_universe_state",
            "universes:write",
            "/api/admin/universes/:id",
            Permission::UniverseManage,
            &[
                UNIVERSE,
                body(
                    "state",
                    "state",
                    Kind::Choice(&["online", "maintenance", "closed"]),
                    "The new state",
                ),
                optional(TEXT),
                REASON,
            ],
            "Opens a universe, puts it into maintenance or closes it.",
        )),
    ),
    tool(
        "open_incident",
        "universes:write",
        "/api/admin/status/incidents",
        Permission::MonitoringWrite,
        &[TITLE, DESCRIPTION, STATUS, SEVERITY, REASON],
        "Puts an incident on the public status page.",
    ),
    patch(tool(
        "update_incident",
        "universes:write",
        "/api/admin/status/incidents/:id",
        Permission::MonitoringWrite,
        INCIDENT,
        "Replaces the text and state of an incident on the public status page.",
    )),
    tool(
        "create_bots",
        "bots:write",
        "/api/admin/bots",
        Permission::UniverseGenerateBots,
        &[
            IN_UNIVERSE,
            body(
                "count",
                "count",
                Kind::Number { min: 1, max: 50 },
                "How many",
            ),
            PERSONALITY,
            DIFFICULTY,
            FROM_HOUR,
            HOURS,
            PACE,
            REASON,
        ],
        "Adds bots to a universe.",
    ),
    patch(tool(
        "configure_bot",
        "bots:write",
        "/api/admin/bots/:id",
        Permission::BotConfig,
        &[BOT, PERSONALITY, DIFFICULTY, FROM_HOUR, HOURS, PACE, REASON],
        "Changes how a bot plays. What you leave out stays.",
    )),
    tool(
        "pause_bots",
        "bots:write",
        "/api/admin/bots/pause",
        Permission::BotManage,
        &[
            IN_UNIVERSE,
            body(
                "paused",
                "paused",
                Kind::Flag,
                "Whether they pause or go on",
            ),
            REASON,
        ],
        "Pauses all bots of a universe, or lets them go on.",
    ),
    tool(
        "pause_bot",
        "bots:write",
        "/api/admin/bots/:id/pause",
        Permission::BotManage,
        &[BOT, REASON],
        "Pauses one bot.",
    ),
    tool(
        "resume_bot",
        "bots:write",
        "/api/admin/bots/:id/resume",
        Permission::BotManage,
        &[BOT, REASON],
        "Lets one bot go on.",
    ),
    tool(
        "remove_bot",
        "bots:write",
        "/api/admin/bots/:id/remove",
        Permission::BotManage,
        &[BOT, REASON],
        "Removes one bot from the game for good.",
    ),
];
