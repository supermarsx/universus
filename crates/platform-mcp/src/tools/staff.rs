//! Tools of the staff server. Each asks for the same permission as its route,
//! and the route hides universes that the permission does not cover.
//!
//! Left out on purpose: roles, staff, sign-in security, payments, privacy
//! requests, the audit export and the MCP policy itself. Bots have no admin
//! routes yet.

use platform_auth::Permission;
use platform_policy::Server;

use super::{filter, id, Kind, Param, Tool, ANY_ID, LARGE_ID};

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
        route,
        permission: Some(permission),
        params,
        marks: false,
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
        "Registrations, activity and returning players by day.",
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
];
