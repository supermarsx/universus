//! Tools of the player server that read. A player sees what the site shows them.
//!
//! Left out on purpose: the profile with its email address, chat, the shop and
//! payments, privacy requests, and everything about signing in.

use platform_policy::Server;

use super::player_write::{CARGO_SHIPS, FLEET, JOINT_FLEET, LISTING, MISSILES, UNITS};
use super::{body, filter, id, large_id, Kind, Param, Place, Tool, ANY_ID, COORDINATE, LARGE_ID};
use crate::measures::NOTHING;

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
    ("rankings:read", "Rankings, seasons and your achievements"),
    (
        "empire:write",
        "Build, research and order ships and defence, and cancel such orders",
    ),
    (
        "fleet:write",
        "Send fleets and missiles, also to attack, and call fleets back",
    ),
    (
        "market:write",
        "Offer goods on the marketplace and accept offers",
    ),
    ("messages:write", "Write to other players in your name"),
    (
        "alliance:write",
        "Act in your alliance as your rank allows: applications, invitations, circulars, diplomacy \
         and the treasury",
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
        method: "GET",
        route,
        permission: None,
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

/// A question that needs a body. It changes nothing.
const fn asking(tool: Tool) -> Tool {
    Tool {
        method: "POST",
        ..tool
    }
}

const fn about_me(tool: Tool) -> Tool {
    Tool {
        own: Some("user_id"),
        ..tool
    }
}

const ONE_PLANET: Param = id(
    "planetId",
    "planet_id",
    "Id of one of your planets, from list_planets",
);
const PLANET: &[Param] = &[ONE_PLANET];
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
pub(super) const RESOURCES: Kind = Kind::Choice(&["metal", "crystal", "deuterium"]);
pub(super) const fn coordinate(name: &'static str, description: &'static str) -> Param {
    Param {
        name,
        description,
        place: Place::Path(name),
        kind: COORDINATE,
        required: true,
    }
}

const BUILDINGS: Kind = super::player_write::PLANET_BUILDINGS;
const RANKING: &[Param] = &[
    filter(
        "category",
        "category",
        Kind::Choice(&["total", "economy", "research", "military"]),
        "Which points, all of them if left out",
    ),
    filter(
        "page",
        "page",
        Kind::Text { max: 6 },
        "Number of the page from 1, or \"own\" for the page with you",
    ),
];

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
    asking(tool(
        "get_building_quote",
        "empire:read",
        "/api/planets/:planet_id/build-quote",
        &[
            ONE_PLANET,
            body("buildingType", "buildingType", BUILDINGS, "The building"),
        ],
        "Cost and time of the next level of a building on one of your planets.",
    )),
    tool(
        "get_unit_options",
        "empire:read",
        "/api/shipyard/:planet_id/build-options",
        &[
            ONE_PLANET,
            filter(
                "locked",
                "locked",
                Kind::Flag,
                "Also list what you cannot build yet",
            ),
        ],
        "Ships, defence and missiles that one of your planets can build, with prices.",
    ),
    asking(tool(
        "get_unit_order_preview",
        "empire:read",
        "/api/shipyard/:planet_id/build-preview",
        &[
            ONE_PLANET,
            body("unitType", "shipType", UNITS, "What to build"),
            body(
                "quantity",
                "quantity",
                Kind::Number { min: 1, max: 1_000_000 },
                "How many",
            ),
        ],
        "Cost and time of an order of ships or defence. Orders nothing.",
    )),
    tool(
        "list_phalanx_scans",
        "empire:read",
        "/api/moons/:moon_id/phalanx/scans",
        MOON,
        "Earlier scans of the phalanx of one of your moons.",
    ),
    asking(tool(
        "get_fleet_preview",
        "fleet:read",
        "/api/fleet/preview",
        FLEET,
        "Flight time, fuel and problems of a fleet as send_fleet would send it. Sends nothing.",
    )),
    asking(tool(
        "get_missile_preview",
        "fleet:read",
        "/api/missiles/preview",
        MISSILES,
        "What a missile attack as launch_missiles would start needs. Launches nothing.",
    )),
    tool(
        "get_moon_destruction_odds",
        "fleet:read",
        "/api/moons/destroy-chance",
        &[
            Param {
                place: Place::Query("galaxy"),
                ..coordinate("galaxy", "Number of the galaxy")
            },
            Param {
                place: Place::Query("system"),
                ..coordinate("system", "Number of the solar system")
            },
            Param {
                place: Place::Query("position"),
                ..coordinate("position", "Position in the solar system")
            },
            Param {
                required: true,
                ..filter(
                    "deathstars",
                    "deathstars",
                    Kind::Number { min: 1, max: 1_000_000 },
                    "Deathstars that survive the battle",
                )
            },
        ],
        "How likely deathstars destroy a moon, and are lost themselves.",
    ),
    tool(
        "list_joint_attacks",
        "fleet:read",
        "/api/acs",
        &[],
        "Joint attacks you lead, take part in or are invited to.",
    ),
    tool(
        "get_joint_attack",
        "fleet:read",
        "/api/acs/:group_id",
        &[id("groupId", "group_id", "Id from list_joint_attacks")],
        "One joint attack with its fleets and guests.",
    ),
    asking(tool(
        "get_joint_attack_preview",
        "fleet:read",
        "/api/acs/:group_id/preview",
        JOINT_FLEET,
        "Whether a fleet can join a joint attack in time, and its fuel. Sends nothing.",
    )),
    tool(
        "get_alliance_depot",
        "fleet:read",
        "/api/depot/:planet_id",
        PLANET,
        "Allied fleets that hold at one of your planets, and what its alliance depot can supply.",
    ),
    asking(tool(
        "get_market_offer_quote",
        "market:read",
        "/api/marketplace/listings/quote",
        LISTING,
        "Fee and flight of a listing as create_market_listing would make it. Offers nothing.",
    )),
    asking(tool(
        "get_market_acceptance_quote",
        "market:read",
        "/api/marketplace/listings/:id/quote",
        &[
            large_id("listingId", "id", "Id from list_market_listings"),
            body("planetId", "planetId", ANY_ID, "Your planet that pays"),
            CARGO_SHIPS,
        ],
        "Price, fuel and flight if you accepted a listing. Accepts nothing.",
    )),
    tool(
        "get_player_ranking",
        "rankings:read",
        "/api/leaderboard/players",
        RANKING,
        "The ranking of the players of your universe, one page at a time.",
    ),
    tool(
        "get_alliance_ranking",
        "rankings:read",
        "/api/leaderboard/alliances",
        RANKING,
        "The ranking of the alliances of your universe, one page at a time.",
    ),
    tool(
        "get_ranking_history",
        "rankings:read",
        "/api/leaderboard/history",
        &[filter(
            "board",
            "board",
            Kind::Choice(&["players", "alliances"]),
            "Your own places, or those of your alliance",
        )],
        "Your places and points over the last weeks.",
    ),
    tool(
        "list_achievements",
        "rankings:read",
        "/api/achievements",
        &[],
        "Every achievement of the game and its reward.",
    ),
    about_me(tool(
        "list_my_achievements",
        "rankings:read",
        "/api/achievements/user/:user_id/achievements",
        &[],
        "Your progress in every achievement.",
    )),
    about_me(tool(
        "list_my_badges",
        "rankings:read",
        "/api/achievements/user/:user_id/badges",
        &[],
        "The badges you have earned.",
    )),
    about_me(tool(
        "list_my_rewards",
        "rankings:read",
        "/api/achievements/user/:user_id/rewards",
        &[],
        "The rewards you got for achievements.",
    )),
    tool(
        "list_seasons",
        "rankings:read",
        "/api/achievements/ladders",
        &[],
        "The seasons of your universe, running and past.",
    ),
    tool(
        "get_season",
        "rankings:read",
        "/api/achievements/ladders/:id",
        &[id("seasonId", "id", "Id from list_seasons")],
        "The best players of a season, and your own place in it.",
    ),
    tool(
        "get_hall_of_fame",
        "rankings:read",
        "/api/achievements/hall-of-fame",
        &[limit(50)],
        "The winners of past seasons.",
    ),
];
