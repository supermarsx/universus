//! Tools of the staff server that read. Each asks for the same permission as
//! its route, and the route hides universes that the permission does not cover.
//!
//! Left out on purpose: roles, staff, sign-in security, payments, privacy
//! requests, the audit export and the MCP policy itself.

use platform_auth::Permission;
use platform_policy::Server;

use super::{filter, id, large_id, Kind, Param, Tool, ANY_ID, LARGE_ID};
use crate::measures::NOTHING;

pub const SCOPES: &[(&str, &str)] = &[
    ("players:read", "Look up players and their accounts"),
    ("cases:read", "Moderation cases and the chat log"),
    ("settings:read", "Settings of the game and their history"),
    ("universes:read", "Universes and maintenance"),
    (
        "metrics:read",
        "Figures, the state of the services, stuck fleets and failed orders",
    ),
    ("audit:read", "The audit log of the staff"),
    ("bots:read", "Bots and what they do"),
    (
        "approvals:read",
        "What became of your own requests that need the approval of a colleague",
    ),
    (
        "players:write",
        "Ask for bans, warnings, mutes and changes of what players own",
    ),
    (
        "cases:write",
        "Take cases, add notes, and ask for decisions about them",
    ),
    ("settings:write", "Ask for changes of settings"),
    (
        "universes:write",
        "Ask for changes of universes, maintenance and incidents",
    ),
    (
        "fleets:write",
        "Retry stuck fleets, and ask to call fleets back",
    ),
    ("bots:write", "Ask for changes of bots"),
];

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
        method: "GET",
        route,
        permission: Some(permission),
        params,
        fixed: &[],
        own: None,
        marks: false,
        writes: false,
        approval: false,
        takes_command: false,
        names_price: false,
        moves: NOTHING,
    }
}

const LIMIT: Param = filter(
    "limit",
    "limit",
    Kind::Number { min: 1, max: 200 },
    "How many entries to return at most",
);
const BEFORE: Param = filter(
    "beforeId",
    "beforeId",
    LARGE_ID,
    "Id of the last entry of the previous page, to continue after it",
);
const WORD: Kind = Kind::Text { max: 200 };

pub const TOOLS: &[Tool] = &[
    tool(
        "search_players",
        "players:read",
        "/api/admin/users",
        Permission::UserRead,
        &[
            filter("search", "search", WORD, "Part of a username, or an account id"),
            filter(
                "email",
                "email",
                Kind::Text { max: 254 },
                "The whole email address. Needs the right to see personal data",
            ),
            filter("banned", "banned", Kind::Flag, "Only banned, or only not banned"),
            filter(
                "afterId",
                "afterId",
                ANY_ID,
                "Id of the last player of the previous page",
            ),
            LIMIT,
        ],
        "Finds player accounts.",
    ),
    tool(
        "get_player",
        "players:read",
        "/api/admin/users/:id",
        Permission::UserRead,
        &[id("userId", "id", "Id from search_players")],
        "One player account with planets, fleets, cases, bans and warnings. The audit log records that you opened it.",
    ),
    tool(
        "list_cases",
        "cases:read",
        "/api/admin/cases",
        Permission::ReportsRead,
        &[
            filter("status", "status", Kind::Choice(&["open", "closed"]), "Only these cases"),
            filter("accusedId", "accusedId", ANY_ID, "Only cases against this player"),
            filter("assignedTo", "assignedTo", ANY_ID, "Only cases of this staff member"),
            BEFORE,
            LIMIT,
        ],
        "Moderation cases that players' reports opened.",
    ),
    tool(
        "get_case",
        "cases:read",
        "/api/admin/cases/:id",
        Permission::ReportsRead,
        &[Param {
            kind: LARGE_ID,
            ..id("caseId", "id", "Id from list_cases")
        }],
        "One moderation case with its reports and notes. The audit log records that you opened it.",
    ),
    tool(
        "search_chat",
        "cases:read",
        "/api/admin/chat",
        Permission::ContentModerate,
        &[
            Param {
                required: true,
                ..filter("universeId", "universeId", LARGE_ID, "Id of the universe")
            },
            filter(
                "channel",
                "channel",
                Kind::Choice(&["global", "trade", "help"]),
                "Only this channel",
            ),
            filter("authorId", "authorId", ANY_ID, "Only lines of this player"),
            filter("text", "text", WORD, "Part of the line"),
            BEFORE,
            LIMIT,
        ],
        "Lines of the public chat channels. The audit log records the search.",
    ),
    tool(
        "list_settings",
        "settings:read",
        "/api/admin/settings",
        Permission::GameConfigRead,
        &[filter("category", "category", WORD, "Only this category")],
        "Settings of the game with their values, defaults and bounds.",
    ),
    tool(
        "list_setting_changes",
        "settings:read",
        "/api/admin/settings/history",
        Permission::GameConfigRead,
        &[
            filter("key", "key", WORD, "Only this setting"),
            LIMIT,
        ],
        "Who changed which setting, newest first.",
    ),
    tool(
        "list_universes",
        "universes:read",
        "/api/admin/universes",
        Permission::UniverseManage,
        &[],
        "All universes with their state and settings.",
    ),
    tool(
        "get_maintenance",
        "universes:read",
        "/api/admin/maintenance",
        Permission::GameConfigRead,
        &[],
        "Which universes are in maintenance.",
    ),
    tool(
        "get_dashboard",
        "metrics:read",
        "/api/admin/dashboard",
        Permission::MonitoringRead,
        &[],
        "Players, fleets, orders, cases, tasks and mail in numbers.",
    ),
    tool(
        "get_task_figures",
        "metrics:read",
        "/api/admin/monitoring",
        Permission::MonitoringRead,
        &[],
        "Background tasks by kind and state.",
    ),
    tool(
        "get_analytics",
        "metrics:read",
        "/api/admin/analytics",
        Permission::AnalyticsView,
        &[filter(
            "days",
            "days",
            Kind::Number { min: 1, max: 184 },
            "How many days back, 30 if left out",
        )],
        "Registrations, activity, returning players and use of features. Null means withheld, \
         because the figure is about too few people; do not estimate it. The figures are the sum \
         of all database servers; if unavailableShards names some, their part is missing.",
    ),
    tool(
        "list_incidents",
        "metrics:read",
        "/api/admin/status",
        Permission::MonitoringRead,
        &[],
        "Incidents on the status page.",
    ),
    tool(
        "list_stuck_fleets",
        "metrics:read",
        "/api/admin/fleets/stuck",
        Permission::FleetManage,
        &[],
        "Fleets that should have arrived but could not be processed.",
    ),
    tool(
        "list_failed_orders",
        "metrics:read",
        "/api/admin/orders/failed",
        Permission::GameResources,
        &[],
        "Building, research and ship orders that failed.",
    ),
    tool(
        "search_audit",
        "audit:read",
        "/api/admin/audit",
        Permission::AuditRead,
        &[
            filter("actorUserId", "actorUserId", ANY_ID, "Only this staff member"),
            filter(
                "action",
                "action",
                WORD,
                "Name of an action, or its beginning with a dot, such as player.",
            ),
            filter("targetType", "targetType", WORD, "Kind of the target, such as player"),
            filter("targetId", "targetId", WORD, "Id of the target"),
            filter("fromUnix", "fromUnix", LARGE_ID, "Not before this time, in Unix seconds"),
            filter("untilUnix", "untilUnix", LARGE_ID, "Before this time, in Unix seconds"),
            BEFORE,
            LIMIT,
        ],
        "What staff have done, newest first.",
    ),
    tool(
        "list_bots",
        "bots:read",
        "/api/admin/bots",
        Permission::BotManage,
        &[
            filter("universeId", "universeId", LARGE_ID, "Only bots of this universe"),
            filter(
                "state",
                "state",
                Kind::Choice(&["active", "paused", "removing", "removed"]),
                "Only bots in this state",
            ),
            filter("after", "after", ANY_ID, "nextAfter of the previous page"),
            LIMIT,
        ],
        "The bots with their settings, scores and failures.",
    ),
    tool(
        "get_bot_overview",
        "bots:read",
        "/api/admin/bots/overview",
        Permission::BotManage,
        &[],
        "How many bots each universe has, and whether they keep up.",
    ),
    tool(
        "list_bot_turns",
        "bots:read",
        "/api/admin/bots/:id/turns",
        Permission::BotManage,
        &[id("botId", "id", "Id from list_bots")],
        "The last turns of one bot, and why it did what it did.",
    ),
    tool(
        "list_cheat_cases",
        "cases:read",
        "/api/admin/anticheat/cases",
        Permission::ReportsRead,
        &[
            filter("status", "status", Kind::Choice(&["open", "closed"]), "Only these cases"),
            BEFORE,
            LIMIT,
        ],
        "Cases that the anti-cheat rules opened.",
    ),
    tool(
        "get_cheat_case",
        "cases:read",
        "/api/admin/anticheat/cases/:id",
        Permission::ReportsRead,
        &[large_id("caseId", "id", "Id from list_cheat_cases")],
        "One anti-cheat case with its findings. The audit log records that you opened it.",
    ),
    tool(
        "list_appeals",
        "cases:read",
        "/api/admin/anticheat/appeals",
        Permission::ReportsRead,
        &[BEFORE, LIMIT],
        "Appeals of banned players. The audit log records that you opened them.",
    ),
    tool(
        "list_approval_requests",
        "approvals:read",
        "/api/admin/mcp/requests",
        Permission::McpUse,
        &[BEFORE, LIMIT],
        "Your own requests that needed a colleague's approval, newest first.",
    ),
    tool(
        "get_approval_request",
        "approvals:read",
        "/api/admin/mcp/requests/:id",
        Permission::McpUse,
        &[large_id("approvalId", "id", "Id from the answer that said waiting")],
        "Whether one of your requests is approved, refused or expired, and what came of it.",
    ),
];
