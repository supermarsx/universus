//! Tools of the player server that change something.
//!
//! Left out on purpose: giving up a colony, vacation, founding, leaving or
//! disbanding an alliance, its ranks and wars, chat, and everything that
//! `player.rs` leaves out.

use game_economy::Unit;
use platform_policy::{Measure, Server};

use super::player::{coordinate, RESOURCES};
use super::{
    body, body_id, id, large_id, optional, Kind, Param, Place, Tool, Units, AMOUNT, ANY_ID, MOST,
};
use crate::measures::{Moves, Order, Ordered, NOTHING};

pub(super) const PLANET_BUILDINGS: Kind = Kind::Choice(&[
    "metal_mine",
    "crystal_mine",
    "deuterium_synthesizer",
    "solar_plant",
    "fusion_reactor",
    "metal_storage",
    "crystal_storage",
    "deuterium_tank",
    "robotics_factory",
    "shipyard",
    "research_lab",
    "nanite_factory",
    "terraformer",
    "missile_silo",
    "alliance_depot",
    "space_dock",
]);
const MOON_BUILDINGS: Kind = Kind::Choice(&[
    "robotics_factory",
    "shipyard",
    "lunar_base",
    "sensor_phalanx",
    "jump_gate",
]);
const TECHNOLOGIES: Kind = Kind::Choice(&[
    "energy_technology",
    "laser_technology",
    "ion_technology",
    "hyperspace_technology",
    "plasma_technology",
    "combustion_drive",
    "impulse_drive",
    "hyperspace_drive",
    "espionage_technology",
    "computer_technology",
    "astrophysics",
    "intergalactic_research_network",
    "graviton_technology",
    "weapons_technology",
    "shielding_technology",
    "armour_technology",
]);
const UNIT_NAMES: &[&str] = &[
    "small_cargo",
    "large_cargo",
    "light_fighter",
    "heavy_fighter",
    "cruiser",
    "battleship",
    "battlecruiser",
    "bomber",
    "destroyer",
    "deathstar",
    "recycler",
    "espionage_probe",
    "colony_ship",
    "solar_satellite",
    "salvager",
    "surveyor",
    "excavator",
    "rocket_launcher",
    "light_laser",
    "heavy_laser",
    "gauss_cannon",
    "ion_cannon",
    "plasma_turret",
    "small_shield_dome",
    "large_shield_dome",
    "anti_ballistic_missile",
    "interplanetary_missile",
];
pub(super) const UNITS: Kind = Kind::Choice(UNIT_NAMES);
const DEFENCE: Kind = Kind::Choice(&[
    "rocket_launcher",
    "light_laser",
    "heavy_laser",
    "gauss_cannon",
    "ion_cannon",
    "plasma_turret",
    "small_shield_dome",
    "large_shield_dome",
]);
/// The missions a player orders. A joint attack has tools of its own.
const MISSIONS: Kind = Kind::Choice(&[
    "attack",
    "transport",
    "deploy",
    "espionage",
    "colonize",
    "harvest",
    "expedition",
    "destroy",
    "acs_defend",
]);
const TARGETS: Kind = Kind::Choice(&[
    "planet",
    "moon",
    "debris",
    "empty_coordinate",
    "expedition_slot",
]);
const SOURCES: Kind = Kind::Choice(&["planet", "moon"]);
const SPEED: Kind = Kind::Number { min: 1, max: 100 };

const fn target(name: &'static str, wire: &'static str, description: &'static str) -> Param {
    Param {
        place: Place::Body(wire),
        ..coordinate(name, description)
    }
}

const TARGET_GALAXY: Param = target("galaxy", "targetGalaxy", "Galaxy of the target");
const TARGET_SYSTEM: Param = target("system", "targetSystem", "Solar system of the target");
const TARGET_POSITION: Param = target("position", "targetPosition", "Position of the target");

const FROM_PLANET: Param = body_id(
    "planetId",
    "originPlanetId",
    "Your planet that the fleet leaves from, or the planet below the moon",
);
const SOURCE: Param = optional(body(
    "source",
    "sourceKind",
    SOURCES,
    "Whether it leaves from the planet (default) or from its moon",
));
const FROM_MOON: Param = optional(body_id(
    "moonId",
    "originMoonId",
    "Your moon, if the source is a moon",
));
const SHIPS: Param = body(
    "ships",
    "ships",
    Kind::Units {
        of: Units::Ships,
        as_list: true,
    },
    "How many ships of each type, such as {\"small_cargo\": 5}",
);
const CARGO_METAL: Param = optional(body("metal", "cargo.metal", AMOUNT, "Metal to load"));
const CARGO_CRYSTAL: Param = optional(body("crystal", "cargo.crystal", AMOUNT, "Crystal to load"));
const CARGO_DEUTERIUM: Param = optional(body(
    "deuterium",
    "cargo.deuterium",
    AMOUNT,
    "Deuterium to load, besides the fuel",
));
const SPEED_PERCENT: Param = optional(body(
    "speedPercent",
    "speedPercent",
    SPEED,
    "Speed in percent, 100 if left out",
));

pub(super) const FLEET: &[Param] = &[
    body("mission", "mission", MISSIONS, "What the fleet shall do"),
    FROM_PLANET,
    SOURCE,
    FROM_MOON,
    body(
        "target",
        "targetKind",
        TARGETS,
        "What is at the coordinates: empty_coordinate to colonize, debris to harvest, \
         expedition_slot for an expedition",
    ),
    TARGET_GALAXY,
    TARGET_SYSTEM,
    TARGET_POSITION,
    SHIPS,
    CARGO_METAL,
    CARGO_CRYSTAL,
    CARGO_DEUTERIUM,
    SPEED_PERCENT,
    optional(body(
        "holdSeconds",
        "holdSeconds",
        Kind::Number {
            min: 0,
            max: 172_800,
        },
        "How long to stay, for expedition and acs_defend",
    )),
];

pub(super) const JOINT_FLEET: &[Param] = &[
    id("groupId", "group_id", "Id from list_joint_attacks"),
    FROM_PLANET,
    SOURCE,
    FROM_MOON,
    SHIPS,
    CARGO_METAL,
    CARGO_CRYSTAL,
    CARGO_DEUTERIUM,
    SPEED_PERCENT,
];

pub(super) const MISSILES: &[Param] = &[
    body_id(
        "planetId",
        "originPlanetId",
        "Your planet with the missile silo",
    ),
    TARGET_GALAXY,
    TARGET_SYSTEM,
    TARGET_POSITION,
    body(
        "missiles",
        "missiles",
        Kind::Number {
            min: 1,
            max: 1_000_000,
        },
        "How many interplanetary missiles",
    ),
    optional(body(
        "primaryTarget",
        "primaryTarget",
        DEFENCE,
        "The defence to destroy first",
    )),
];

pub(super) const CARGO_SHIPS: Param = body(
    "ships",
    "ships",
    Kind::Units {
        of: Units::Cargo,
        as_list: false,
    },
    "The cargo ships that carry the goods, such as {\"small_cargo\": 5}",
);

pub(super) const LISTING: &[Param] = &[
    body(
        "planetId",
        "planetId",
        ANY_ID,
        "Your planet that has the goods",
    ),
    body(
        "offeredResource",
        "offered.resource",
        RESOURCES,
        "What you give",
    ),
    body(
        "offeredAmount",
        "offered.amount",
        PRICE,
        "How much you give",
    ),
    body(
        "wantedResource",
        "wanted.resource",
        RESOURCES,
        "What you want for it",
    ),
    body(
        "wantedAmount",
        "wanted.amount",
        PRICE,
        "How much you want for it",
    ),
    CARGO_SHIPS,
];
const PRICE: Kind = Kind::Number { min: 1, max: MOST };

const TRANSFER: &[Param] = &[
    body(
        "planetId",
        "planetId",
        ANY_ID,
        "Your planet that gives or gets the goods",
    ),
    optional(body("metal", "metal", AMOUNT, "Metal")),
    optional(body("crystal", "crystal", AMOUNT, "Crystal")),
    optional(body("deuterium", "deuterium", AMOUNT, "Deuterium")),
    CARGO_SHIPS,
];

const GOODS: &[&str] = &["metal", "crystal", "deuterium"];
const FLIES: Moves = Moves {
    units: Some("ships"),
    resources: GOODS,
    ..NOTHING
};
/// The price depends on levels, which the arguments do not tell.
const PRICE_UNKNOWN: Moves = Moves {
    unknown: &[Measure::Value],
    ..NOTHING
};
const ORDERS: Moves = Moves {
    order: Some(Order {
        unit: Ordered::Named("unitType"),
        count: "quantity",
    }),
    ..NOTHING
};

const PLANET: Param = id(
    "planetId",
    "planet_id",
    "Id of one of your planets, from list_planets",
);
const MOON: Param = id(
    "moonId",
    "moon_id",
    "Id of one of your moons, from list_moons",
);
const fn order(description: &'static str) -> Param {
    id("orderId", "order_id", description)
}
const QUANTITY: Param = body(
    "quantity",
    "quantity",
    Kind::Number {
        min: 1,
        max: 1_000_000,
    },
    "How many",
);

const fn tool(
    name: &'static str,
    scope: &'static str,
    route: &'static str,
    params: &'static [Param],
    moves: Moves,
    description: &'static str,
) -> Tool {
    Tool {
        name,
        description,
        server: Server::Player,
        scope,
        method: "POST",
        route,
        permission: None,
        params,
        fixed: &[],
        own: None,
        marks: false,
        writes: true,
        approval: false,
        takes_command: false,
        names_price: false,
        moves,
    }
}

/// For a route that recognizes a repeated command itself.
const fn once(tool: Tool) -> Tool {
    Tool {
        takes_command: true,
        ..tool
    }
}

const fn delete(tool: Tool) -> Tool {
    Tool {
        method: "DELETE",
        ..tool
    }
}

pub const TOOLS: &[Tool] = &[
    tool(
        "build_building",
        "empire:write",
        "/api/planets/:planet_id/build",
        &[
            PLANET,
            body(
                "buildingType",
                "buildingType",
                PLANET_BUILDINGS,
                "The building",
            ),
        ],
        PRICE_UNKNOWN,
        "Orders the next level of a building on one of your planets and pays for it.",
    ),
    tool(
        "cancel_building",
        "empire:write",
        "/api/planets/:planet_id/build-queue/:order_id/cancel",
        &[PLANET, order("Id from get_building_queue")],
        NOTHING,
        "Cancels a building order on one of your planets. The rules say what you get back.",
    ),
    tool(
        "build_moon_building",
        "empire:write",
        "/api/moons/:moon_id/build",
        &[
            MOON,
            body(
                "buildingType",
                "buildingType",
                MOON_BUILDINGS,
                "The building",
            ),
        ],
        PRICE_UNKNOWN,
        "Orders the next level of a building on one of your moons and pays for it.",
    ),
    tool(
        "cancel_moon_building",
        "empire:write",
        "/api/moons/:moon_id/build-queue/:order_id/cancel",
        &[MOON, order("Id from get_moon_building_queue")],
        NOTHING,
        "Cancels a building order on one of your moons.",
    ),
    tool(
        "start_research",
        "empire:write",
        "/api/research/start",
        &[body(
            "technologyType",
            "technologyType",
            TECHNOLOGIES,
            "The technology",
        )],
        PRICE_UNKNOWN,
        "Orders the next level of a technology and pays for it.",
    ),
    tool(
        "cancel_research",
        "empire:write",
        "/api/research/queue/:order_id/cancel",
        &[order("Id from get_research_queue")],
        NOTHING,
        "Cancels a research order.",
    ),
    tool(
        "build_units",
        "empire:write",
        "/api/shipyard/build",
        &[
            body(
                "planetId",
                "planetId",
                ANY_ID,
                "Your planet that builds them",
            ),
            body("unitType", "shipType", UNITS, "What to build"),
            QUANTITY,
        ],
        ORDERS,
        "Orders ships, defence or missiles on one of your planets and pays for them.",
    ),
    tool(
        "cancel_units",
        "empire:write",
        "/api/shipyard/:planet_id/queue/:order_id/cancel",
        &[PLANET, order("Id from get_ship_queue")],
        NOTHING,
        "Cancels an order of ships or defence on one of your planets.",
    ),
    tool(
        "build_moon_units",
        "empire:write",
        "/api/moons/:moon_id/units",
        &[
            MOON,
            body("unitType", "shipType", UNITS, "What to build"),
            QUANTITY,
        ],
        ORDERS,
        "Orders ships or defence on one of your moons and pays for them.",
    ),
    tool(
        "cancel_moon_units",
        "empire:write",
        "/api/moons/:moon_id/unit-queue/:order_id/cancel",
        &[MOON, order("Id from get_moon_unit_queue")],
        NOTHING,
        "Cancels an order of ships or defence on one of your moons.",
    ),
    tool(
        "rename_planet",
        "empire:write",
        "/api/planets/:planet_id/rename",
        &[
            PLANET,
            body("name", "name", Kind::Text { max: 50 }, "The new name"),
        ],
        NOTHING,
        "Gives one of your planets another name.",
    ),
    tool(
        "claim_repaired_ships",
        "empire:write",
        "/api/planets/:planet_id/space-dock/claim",
        &[PLANET],
        NOTHING,
        "Takes the ships that the space dock of one of your planets has repaired.",
    ),
    tool(
        "scan_with_phalanx",
        "fleet:write",
        "/api/moons/:moon_id/phalanx",
        &[MOON, TARGET_GALAXY, TARGET_SYSTEM, TARGET_POSITION],
        PRICE_UNKNOWN,
        "Shows the fleets that fly to or from a planet. It costs deuterium of the moon.",
    ),
    tool(
        "jump_ships",
        "fleet:write",
        "/api/moons/:moon_id/jump-gate",
        &[
            MOON,
            body(
                "toMoonId",
                "toMoonId",
                ANY_ID,
                "Your other moon with a jump gate",
            ),
            Param {
                kind: Kind::Units {
                    of: Units::Ships,
                    as_list: false,
                },
                ..SHIPS
            },
        ],
        FLIES,
        "Moves ships at once from one of your moons to another through their jump gates.",
    ),
    once(tool(
        "send_fleet",
        "fleet:write",
        "/api/fleet/send",
        FLEET,
        FLIES,
        "Sends a fleet. Look at get_fleet_preview first.",
    )),
    tool(
        "recall_fleet",
        "fleet:write",
        "/api/fleet/:fleet_id/recall",
        &[id(
            "fleetId",
            "fleet_id",
            "Id of your fleet, from list_fleets",
        )],
        NOTHING,
        "Calls one of your fleets back.",
    ),
    tool(
        "open_joint_attack",
        "fleet:write",
        "/api/acs",
        &[body_id(
            "fleetId",
            "fleetId",
            "Id of an attack of yours that is on its way",
        )],
        NOTHING,
        "Turns an attack that is on its way into a joint attack that others can join.",
    ),
    tool(
        "invite_to_joint_attack",
        "fleet:write",
        "/api/acs/:group_id/invitations",
        &[
            id("groupId", "group_id", "Id from list_joint_attacks"),
            body(
                "username",
                "username",
                Kind::Text { max: 60 },
                "Name of the player",
            ),
        ],
        NOTHING,
        "Invites a player to a joint attack of yours.",
    ),
    once(tool(
        "join_joint_attack",
        "fleet:write",
        "/api/acs/:group_id/join",
        JOINT_FLEET,
        FLIES,
        "Sends a fleet that attacks together with the others of a joint attack.",
    )),
    tool(
        "decline_joint_attack",
        "fleet:write",
        "/api/acs/:group_id/decline",
        &[id("groupId", "group_id", "Id from list_joint_attacks")],
        NOTHING,
        "Declines an invitation to a joint attack.",
    ),
    once(tool(
        "supply_held_fleet",
        "fleet:write",
        "/api/depot/:planet_id/supply",
        &[
            PLANET,
            body_id(
                "fleetId",
                "fleetId",
                "Id of the allied fleet, from get_alliance_depot",
            ),
            body(
                "holdSeconds",
                "holdSeconds",
                Kind::Number {
                    min: 1,
                    max: 172_800,
                },
                "How much longer it shall stay",
            ),
        ],
        Moves {
            unknown: &[Measure::Resources, Measure::Value],
            ..NOTHING
        },
        "Gives deuterium of your planet to an allied fleet, so that it can stay longer.",
    )),
    once(tool(
        "launch_missiles",
        "fleet:write",
        "/api/missiles/launch",
        MISSILES,
        Moves {
            order: Some(Order {
                unit: Ordered::Always(Unit::InterplanetaryMissile),
                count: "missiles",
            }),
            ..NOTHING
        },
        "Attacks the defence of a planet with missiles. Look at get_missile_preview first.",
    )),
    once(tool(
        "create_market_listing",
        "market:write",
        "/api/marketplace/listings",
        LISTING,
        Moves {
            units: Some("ships"),
            resources: &["offeredAmount"],
            ..NOTHING
        },
        "Offers goods on the marketplace. They and the ships leave your planet at once.",
    )),
    Tool {
        names_price: true,
        ..once(tool(
            "accept_market_listing",
            "market:write",
            "/api/marketplace/listings/:id/accept",
            &[
                large_id("listingId", "id", "Id from list_market_listings"),
                body(
                    "planetId",
                    "planetId",
                    ANY_ID,
                    "Your planet that pays and gets the goods",
                ),
                Param {
                    place: Place::Here,
                    ..body(
                        "payResource",
                        "",
                        RESOURCES,
                        "What you pay: the resource that the listing wants",
                    )
                },
                Param {
                    place: Place::Here,
                    ..body(
                        "payAmount",
                        "",
                        PRICE,
                        "How much you pay: the amount that the listing wants",
                    )
                },
                CARGO_SHIPS,
            ],
            Moves {
                units: Some("ships"),
                resources: &["payAmount"],
                ..NOTHING
            },
            "Accepts a listing of the marketplace. Nothing happens if the price you name is not \
             the price of the listing.",
        ))
    },
    delete(tool(
        "cancel_market_listing",
        "market:write",
        "/api/marketplace/listings/:id",
        &[large_id("listingId", "id", "Id from list_my_listings")],
        NOTHING,
        "Takes back one of your open listings.",
    )),
    once(tool(
        "send_message",
        "messages:write",
        "/api/messages/send",
        &[
            body("to", "to", Kind::Text { max: 60 }, "Name of the player"),
            body("subject", "subject", Kind::Text { max: 100 }, "The subject"),
            body("body", "body", Kind::Text { max: 5_000 }, "The text"),
        ],
        NOTHING,
        "Sends a message to another player in your name.",
    )),
    tool(
        "mark_messages_read",
        "messages:write",
        "/api/messages/read",
        &[
            body("upToId", "upTo", ANY_ID, "Id of the newest message to mark"),
            optional(body(
                "kind",
                "kind",
                Kind::Choice(&["player", "battle", "espionage", "alliance", "system"]),
                "Only messages of this kind",
            )),
        ],
        NOTHING,
        "Marks your messages up to one of them as read.",
    ),
    delete(tool(
        "delete_message",
        "messages:write",
        "/api/messages/:message_id",
        &[id("messageId", "message_id", "Id from list_messages")],
        NOTHING,
        "Deletes one of your messages for good.",
    )),
    tool(
        "apply_to_alliance",
        "alliance:write",
        "/api/alliances/:alliance_id/applications",
        &[
            id("allianceId", "alliance_id", "Id from search_alliances"),
            optional(body(
                "message",
                "message",
                Kind::Text { max: 1_000 },
                "Text for the alliance",
            )),
        ],
        NOTHING,
        "Applies for membership in an alliance.",
    ),
    delete(tool(
        "withdraw_application",
        "alliance:write",
        "/api/alliance/my-applications/:application_id",
        &[id(
            "applicationId",
            "application_id",
            "Id from list_my_applications",
        )],
        NOTHING,
        "Withdraws one of your applications.",
    )),
    tool(
        "accept_application",
        "alliance:write",
        "/api/alliance/applications/:application_id/accept",
        &[id(
            "applicationId",
            "application_id",
            "Id from list_alliance_applications",
        )],
        NOTHING,
        "Takes an applicant into your alliance, if your rank may.",
    ),
    tool(
        "refuse_application",
        "alliance:write",
        "/api/alliance/applications/:application_id/refuse",
        &[id(
            "applicationId",
            "application_id",
            "Id from list_alliance_applications",
        )],
        NOTHING,
        "Refuses an application to your alliance, if your rank may.",
    ),
    tool(
        "invite_to_alliance",
        "alliance:write",
        "/api/alliance/invitations",
        &[body(
            "username",
            "username",
            Kind::Text { max: 60 },
            "Name of the player",
        )],
        NOTHING,
        "Invites a player to your alliance, if your rank may.",
    ),
    delete(tool(
        "withdraw_invitation",
        "alliance:write",
        "/api/alliance/invitations/:invitation_id",
        &[id(
            "invitationId",
            "invitation_id",
            "Id from list_alliance_invitations",
        )],
        NOTHING,
        "Withdraws an invitation of your alliance, if your rank may.",
    )),
    tool(
        "accept_invitation",
        "alliance:write",
        "/api/alliance/my-invitations/:invitation_id/accept",
        &[id(
            "invitationId",
            "invitation_id",
            "Id from list_my_invitations",
        )],
        NOTHING,
        "Joins the alliance that invited you.",
    ),
    tool(
        "decline_invitation",
        "alliance:write",
        "/api/alliance/my-invitations/:invitation_id/decline",
        &[id(
            "invitationId",
            "invitation_id",
            "Id from list_my_invitations",
        )],
        NOTHING,
        "Declines an invitation to an alliance.",
    ),
    once(tool(
        "send_circular",
        "alliance:write",
        "/api/alliance/circulars",
        &[
            body("subject", "subject", Kind::Text { max: 100 }, "The subject"),
            body("text", "text", Kind::Text { max: 5_000 }, "The text"),
        ],
        NOTHING,
        "Writes to every member of your alliance, if your rank may.",
    )),
    tool(
        "propose_pact",
        "alliance:write",
        "/api/alliance/diplomacy/pacts",
        DIPLOMACY,
        NOTHING,
        "Proposes a pact to another alliance, if your rank may.",
    ),
    tool(
        "propose_peace",
        "alliance:write",
        "/api/alliance/diplomacy/peace",
        DIPLOMACY,
        NOTHING,
        "Proposes peace to an alliance you are at war with, if your rank may.",
    ),
    tool(
        "accept_proposal",
        "alliance:write",
        "/api/alliance/diplomacy/proposals/:proposal_id/accept",
        PROPOSAL,
        NOTHING,
        "Accepts a proposal of another alliance, if your rank may.",
    ),
    tool(
        "refuse_proposal",
        "alliance:write",
        "/api/alliance/diplomacy/proposals/:proposal_id/refuse",
        PROPOSAL,
        NOTHING,
        "Refuses a proposal of another alliance, if your rank may.",
    ),
    once(tool(
        "deposit_to_treasury",
        "alliance:write",
        "/api/alliance/treasury/deposit",
        TRANSFER,
        FLIES,
        "Sends goods to the treasury of your alliance.",
    )),
    once(tool(
        "withdraw_from_treasury",
        "alliance:write",
        "/api/alliance/treasury/withdraw",
        TRANSFER,
        FLIES,
        "Brings goods from the treasury of your alliance to your planet, if your rank may.",
    )),
];

const DIPLOMACY: &[Param] = &[
    body(
        "allianceId",
        "allianceId",
        ANY_ID,
        "Id from search_alliances",
    ),
    optional(body(
        "message",
        "message",
        Kind::Text { max: 500 },
        "Text for the other alliance",
    )),
];
const PROPOSAL: &[Param] = &[id(
    "proposalId",
    "proposal_id",
    "Id from get_alliance_diplomacy",
)];
