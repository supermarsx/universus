//! Tools of the player server. A player sees what the site shows them.
//!
//! Left out on purpose: the profile with its email address, chat, the shop and
//! payments, privacy requests, and everything about signing in.

use platform_policy::Server;

use super::{filter, id, Kind, Param, Place, Tool, ANY_ID, LARGE_ID};

pub const SCOPES: &[(&str, &str)] = &[
    (
        "empire:read",
        "Planets, moons, resources, buildings, research and queues",
    ),
    ("fleet:read", "Your fleets and missiles"),
    ("galaxy:read", "The galaxy map and debris fields"),
    ("reports:read", "Your combat, espionage and missile reports"),
    (
        "messages:read",
        "Your messages and notifications. Reading a message marks it as read",
    ),
    (
        "alliance:read",
        "Your alliance and the public profiles of others",
    ),
    (
        "market:read",
        "The marketplace, your listings and your trades",
    ),
];

const fn tool(
    name: &'static str,
    scope: &'static str,
    route: &'static str,
    params: &'static [Param],
    description: &'static str,
) -> Tool {
    Tool {
        name,
        description,
        server: Server::Player,
        scope,
        route,
        permission: None,
        params,
        marks: false,
    }
}

const PLANET: &[Param] = &[id(
    "planetId",
    "planet_id",
    "Id of one of your planets, from list_planets",
)];
const MOON: &[Param] = &[id(
    "moonId",
    "moon_id",
    "Id of one of your moons, from list_moons",
)];
const ALLIANCE: &[Param] = &[id(
    "allianceId",
    "alliance_id",
    "Id of an alliance, from search_alliances",
)];
const fn before(kind: Kind) -> Param {
    filter(
        "before",
        "before",
        kind,
        "Id of the last entry of the previous page, to continue after it",
    )
}
const fn limit(max: i64) -> Param {
    filter(
        "limit",
        "limit",
        Kind::Number { min: 1, max },
        "How many entries to return at most",
    )
}
const RESOURCES: Kind = Kind::Choice(&["metal", "crystal", "deuterium"]);
const COORDINATE: Kind = Kind::Number {
    min: 1,
    max: 10_000,
};
const fn coordinate(name: &'static str, description: &'static str) -> Param {
    Param {
        name,
        description,
        place: Place::Path(name),
        kind: COORDINATE,
        required: true,
    }
}

pub const TOOLS: &[Tool] = &[
    tool(
        "get_resources",
        "empire:read",
        "/api/account/resources",
        &[],
        "Your metal, crystal and deuterium over all planets, and your Dark Matter.",
    ),
    tool(
        "get_vacation",
        "empire:read",
        "/api/account/vacation",
        &[],
        "Whether vacation mode is on, and when it can end.",
    ),
    tool(
        "list_planets",
        "empire:read",
        "/api/planets",
        &[],
        "All your planets with their ids and coordinates. Start here: other tools need these ids.",
    ),
    tool(
        "get_planet",
        "empire:read",
        "/api/planets/:planet_id",
        PLANET,
        "One of your planets in detail.",
    ),
    tool(
        "get_planet_resources",
        "empire:read",
        "/api/planets/:planet_id/resources",
        PLANET,
        "Stock, production per hour, storage and energy of one of your planets.",
    ),
    tool(
        "get_planet_buildings",
        "empire:read",
        "/api/planets/:planet_id/buildings",
        PLANET,
        "Building levels of one of your planets, with costs and requirements of the next levels.",
    ),
    tool(
        "get_building_queue",
        "empire:read",
        "/api/planets/:planet_id/build-queue",
        PLANET,
        "Buildings under construction or waiting on one of your planets.",
    ),
    tool(
        "get_ship_queue",
        "empire:read",
        "/api/shipyard/:planet_id/queue",
        PLANET,
        "Ships, defence and missiles being built on one of your planets.",
    ),
    tool(
        "get_space_dock",
        "empire:read",
        "/api/planets/:planet_id/space-dock",
        PLANET,
        "Wrecks that the space dock of one of your planets can repair.",
    ),
    tool(
        "list_moons",
        "empire:read",
        "/api/moons",
        &[],
        "All your moons with their ids.",
    ),
    tool(
        "get_moon",
        "empire:read",
        "/api/moons/id/:moon_id",
        MOON,
        "One of your moons in detail.",
    ),
    tool(
        "get_moon_buildings",
        "empire:read",
        "/api/moons/:moon_id/buildings",
        MOON,
        "Building levels of one of your moons.",
    ),
    tool(
        "get_moon_building_queue",
        "empire:read",
        "/api/moons/:moon_id/build-queue",
        MOON,
        "Buildings under construction or waiting on one of your moons.",
    ),
    tool(
        "get_moon_units",
        "empire:read",
        "/api/moons/:moon_id/units",
        MOON,
        "Ships and defence stationed on one of your moons.",
    ),
    tool(
        "get_moon_unit_queue",
        "empire:read",
        "/api/moons/:moon_id/unit-queue",
        MOON,
        "Defence being built on one of your moons.",
    ),
    tool(
        "get_research",
        "empire:read",
        "/api/research",
        &[],
        "Your technology levels, with costs and requirements of the next levels.",
    ),
    tool(
        "get_research_queue",
        "empire:read",
        "/api/research/queue",
        &[],
        "Your running and waiting research.",
    ),
    tool(
        "get_tech_tree",
        "empire:read",
        "/api/research/tech-tree",
        &[filter(
            "planetId",
            "planetId",
            ANY_ID,
            "One of your planets whose buildings count towards the requirements",
        )],
        "What every building, technology and unit requires, and what you have reached.",
    ),
    tool(
        "get_game_rules",
        "empire:read",
        "/api/meta/balance",
        &[],
        "Costs, speeds and other numbers of the game rules.",
    ),
    tool(
        "list_fleets",
        "fleet:read",
        "/api/fleet",
        &[],
        "Your fleets in flight, and fleets of others on their way to you as far as you can see them.",
    ),
    tool(
        "get_fleet",
        "fleet:read",
        "/api/fleet/:fleet_id",
        &[id("fleetId", "fleet_id", "Id of a fleet, from list_fleets")],
        "One fleet in detail.",
    ),
    tool(
        "get_fleet_events",
        "fleet:read",
        "/api/fleet/:fleet_id/events",
        &[id("fleetId", "fleet_id", "Id of a fleet, from list_fleets")],
        "What has happened to one of your fleets so far.",
    ),
    tool(
        "get_missiles",
        "fleet:read",
        "/api/missiles",
        &[],
        "Your missiles in stock and in flight.",
    ),
    tool(
        "get_galaxy_size",
        "galaxy:read",
        "/api/galaxy",
        &[],
        "How many galaxies, systems and positions your universe has.",
    ),
    tool(
        "get_system",
        "galaxy:read",
        "/api/galaxy/:galaxy/:system",
        &[
            coordinate("galaxy", "Number of the galaxy"),
            coordinate("system", "Number of the solar system"),
        ],
        "Everything the galaxy map shows of one solar system.",
    ),
    tool(
        "get_position",
        "galaxy:read",
        "/api/galaxy/:galaxy/:system/:position",
        &[
            coordinate("galaxy", "Number of the galaxy"),
            coordinate("system", "Number of the solar system"),
            coordinate("position", "Position in the solar system"),
        ],
        "What the galaxy map shows of one position.",
    ),
    tool(
        "list_debris",
        "galaxy:read",
        "/api/debris",
        &[
            filter("galaxy", "galaxy", COORDINATE, "Only this galaxy"),
            filter("system", "system", COORDINATE, "Only this solar system"),
            limit(100),
        ],
        "Debris fields with their metal and crystal, in the order of their coordinates.",
    ),
    tool(
        "list_combat_reports",
        "reports:read",
        "/api/reports/combat",
        &[before(ANY_ID), limit(100)],
        "Your combat reports, newest first.",
    ),
    tool(
        "get_combat_report",
        "reports:read",
        "/api/reports/combat/:report_id",
        &[id("reportId", "report_id", "Id from list_combat_reports")],
        "One of your combat reports with all rounds.",
    ),
    tool(
        "list_espionage_reports",
        "reports:read",
        "/api/reports/espionage",
        &[before(ANY_ID), limit(100)],
        "Your espionage reports, newest first.",
    ),
    tool(
        "get_espionage_report",
        "reports:read",
        "/api/reports/espionage/:report_id",
        &[id("reportId", "report_id", "Id from list_espionage_reports")],
        "One of your espionage reports.",
    ),
    tool(
        "list_missile_reports",
        "reports:read",
        "/api/missiles/reports",
        &[before(ANY_ID), limit(100)],
        "Your reports of missile attacks, newest first.",
    ),
    tool(
        "get_missile_report",
        "reports:read",
        "/api/missiles/reports/:report_id",
        &[id("reportId", "report_id", "Id from list_missile_reports")],
        "One of your reports of a missile attack.",
    ),
    tool(
        "list_messages",
        "messages:read",
        "/api/messages",
        &[
            filter(
                "box",
                "box",
                Kind::Choice(&["inbox", "outbox"]),
                "Messages you received (default) or sent",
            ),
            filter(
                "kind",
                "kind",
                Kind::Choice(&["player", "battle", "espionage", "alliance", "system"]),
                "Only messages of this kind",
            ),
            before(ANY_ID),
            limit(100),
        ],
        "Senders and subjects of your messages, newest first. Changes nothing.",
    ),
    tool(
        "get_unread_message_count",
        "messages:read",
        "/api/messages/unread-count",
        &[],
        "How many unread messages you have, by kind.",
    ),
    Tool {
        marks: true,
        ..tool(
            "read_message",
            "messages:read",
            "/api/messages/:message_id",
            &[id("messageId", "message_id", "Id from list_messages")],
            "One message with its text. As on the site, it then counts as read.",
        )
    },
    tool(
        "list_notifications",
        "messages:read",
        "/api/notifications",
        &[
            filter(
                "unreadOnly",
                "unreadOnly",
                Kind::Flag,
                "Leave out what you have read",
            ),
            limit(100),
        ],
        "Your notifications, newest first. Changes nothing.",
    ),
    tool(
        "get_unread_notification_count",
        "messages:read",
        "/api/notifications/unread-count",
        &[],
        "How many unread notifications you have.",
    ),
    tool(
        "get_alliance",
        "alliance:read",
        "/api/alliance",
        &[],
        "Your alliance, your rank and your rights in it.",
    ),
    tool(
        "list_alliance_members",
        "alliance:read",
        "/api/alliance/members",
        &[],
        "The members of your alliance.",
    ),
    tool(
        "get_alliance_ranks",
        "alliance:read",
        "/api/alliance/ranks",
        &[],
        "The ranks of your alliance and their rights.",
    ),
    tool(
        "get_alliance_diplomacy",
        "alliance:read",
        "/api/alliance/diplomacy",
        &[],
        "Pacts, wars and proposals of your alliance.",
    ),
    tool(
        "get_alliance_treasury",
        "alliance:read",
        "/api/alliance/treasury",
        &[before(LARGE_ID), limit(100)],
        "Stock and bookings of the treasury of your alliance.",
    ),
    tool(
        "list_alliance_applications",
        "alliance:read",
        "/api/alliance/applications",
        &[],
        "Applications to your alliance, if your rank may see them.",
    ),
    tool(
        "list_alliance_invitations",
        "alliance:read",
        "/api/alliance/invitations",
        &[],
        "Invitations your alliance has sent, if your rank may see them.",
    ),
    tool(
        "list_my_applications",
        "alliance:read",
        "/api/alliance/my-applications",
        &[],
        "Your own applications to alliances.",
    ),
    tool(
        "list_my_invitations",
        "alliance:read",
        "/api/alliance/my-invitations",
        &[],
        "Invitations from alliances to you.",
    ),
    tool(
        "search_alliances",
        "alliance:read",
        "/api/alliances",
        &[
            filter(
                "search",
                "search",
                Kind::Text { max: 100 },
                "Part of a name or tag",
            ),
            filter(
                "page",
                "page",
                Kind::Number { min: 1, max: 10_000 },
                "Number of the page, from 1",
            ),
        ],
        "Public profiles of the alliances of your universe.",
    ),
    tool(
        "get_alliance_profile",
        "alliance:read",
        "/api/alliances/:alliance_id",
        ALLIANCE,
        "The public profile of an alliance.",
    ),
    tool(
        "get_alliance_profile_members",
        "alliance:read",
        "/api/alliances/:alliance_id/members",
        ALLIANCE,
        "The members of an alliance as everybody sees them.",
    ),
    tool(
        "list_market_listings",
        "market:read",
        "/api/marketplace/listings",
        &[
            filter("offered", "offered", RESOURCES, "Only offers of this resource"),
            filter("wanted", "wanted", RESOURCES, "Only listings that ask for this resource"),
            filter("min", "min", LARGE_ID, "Smallest offered amount"),
            filter("max", "max", LARGE_ID, "Largest offered amount"),
            filter(
                "page",
                "page",
                Kind::Number { min: 1, max: 10_000 },
                "Number of the page, from 1",
            ),
            filter(
                "pageSize",
                "pageSize",
                Kind::Number { min: 1, max: 100 },
                "Listings per page",
            ),
        ],
        "Open listings of the marketplace.",
    ),
    tool(
        "get_market_listing",
        "market:read",
        "/api/marketplace/listings/:id",
        &[Param {
            kind: LARGE_ID,
            ..id("listingId", "id", "Id from list_market_listings")
        }],
        "One listing of the marketplace.",
    ),
    tool(
        "list_my_listings",
        "market:read",
        "/api/marketplace/my-listings",
        &[],
        "Your own open listings.",
    ),
    tool(
        "list_my_trades",
        "market:read",
        "/api/marketplace/my-history",
        &[before(LARGE_ID), limit(100)],
        "Your finished trades and closed listings, newest first.",
    ),
];
