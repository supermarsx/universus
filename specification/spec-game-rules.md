# Game rules

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). The test of each requirement is in [requirement-tests.md](requirement-tests.md). Where the program does less than a requirement, [section 8 of spec.md](spec.md#8-where-the-program-differs) says so. Tables marked "generated" come from the Rust rules tables; if they differ, the code wins and this file is corrected.

## 1. Universe and map

- **UNI-001** [OLD, CODE] A universe has galaxies, systems and positions. Defaults: 9 galaxies, 499 systems, 15 positions. Position 16 is the expedition target and never holds a planet. The sizes are settings: 1 to 9 galaxies, 10 to 499 systems, 4 to 15 positions. They cannot be made smaller than what lies on the map; a fleet on its way to a place that is no longer there returns with everything. (The bounds are `NEW`.)
- **UNI-002** [OLD, OPEN-A] A player chooses a universe at registration. The account belongs to that universe, and nothing in the game crosses universes.
- **UNI-003** [PLAN] The galaxy view must show the real planets, moons, debris fields, owners and alliance tags of the caller's universe. Two players in one universe see each other; a player in another sees neither.
- **UNI-004** [PLAN] Each universe stores its name (3 to 50 characters, unique), seed (fixed once planets exist), speed (1 to 1,000), fleet multiplier (0.1 to 100), registration switch, announcement and maintenance notice (up to 2,000 characters per language, en-US required), and lifecycle state (creating, online, maintenance, closed). A new one is in state creating, from which it can only go online or be closed; a closed one can go online again. (The limits are `NEW`.)
- **UNI-005** [PLAN] Closed registration must refuse new accounts for that universe with a clear message. Other universes are unaffected. A universe that is not online refuses them too. The answer is 409 with `registration_closed`, `universe_maintenance`, `universe_unknown`, `universe_full` or `no_universe_open`. (The codes are `NEW`.)
- **UNI-006** [PLAN] Maintenance must refuse player actions with 503 and a maintenance notice, while admins can still work. Timed events are held and complete when maintenance ends, without loss. Account, privacy and the list of universes stay available. The codes are `universe_maintenance`, 403 `universe_not_open` for a universe being created, 403 `universe_closed`, and 409 `universe_merging` for one with an announced merge. (The codes are `NEW`.)
- **UNI-007** [PLAN] Universe statistics (players, active players, planets, fleets in flight) must equal the counts in the database. Active means a sign-in within 7 days. Erased accounts are not counted. (The last two sentences are `NEW`.)
- **UNI-008** [OLD, PLAN] A superadmin can merge a universe into another, with a step-up. A dry run must first list colliding planets, names and alliance tags, and what will happen to each. The merge does exactly that: if anything has changed since the dry run, it is refused (`merge_plan_changed`). (The last sentence is `NEW`.)
- **UNI-009** [PLAN] A merge must keep every planet, moon, ship and resource total. A planet whose position is taken moves to the nearest free position, and its owner is told. Debris at one place is added together. An alliance whose name or tag is taken gets a number (`NS` becomes `NS2`). Production until then counts at the speed of each planet's own universe. Modifiers of the dissolved universe end. Players who moved sign in again. (All after the second sentence is `NEW`.)
- **UNI-010** [NEW] A merge must not begin while either universe has fleets, missiles, joint attacks or trades unresolved, while a privacy request is carried out or messages are being sent, or when it is not in maintenance. Staff can announce it while the universes are in play. From then on no fleet, missile, trade or treasury transport starts in either universe, players are told why and until when, and everything under way still arrives. What is still under way at the end of the time that staff set (1 to 336 hours, 72 by default) ends or comes home at once: missiles and deliveries arrive, all other fleets are home. When nothing is under way, both universes go into maintenance and the merge begins, by itself or by staff, as chosen at the announcement. Until the players change over, staff can cancel: nothing has moved then, and both universes return to their earlier state. After that a cancel is refused and the merge goes on to its end.
- **UNI-011** [PLAN] Galaxy coordinates outside the universe must answer 400.
- **UNI-012** [OLD] The public universe list shows name, speed, state, player count and whether registration is open.

## 2. Planets

- **PLN-001** [OLD, NEW] Registration must create the account and one home planet in the same transaction, on a free position between 4 and 12, in the emptiest systems first. If no position is free, registration is refused (`universe_full`). The account starts with 1,500 Dark Matter.
- **PLN-002** [CODE] The starting stock comes from the settings `resources.starting_metal`, `resources.starting_crystal` and `resources.starting_deuterium`: 500, 500 and 0 by default.
- **PLN-003** [D9] Each planet has a number of fields and a temperature range that depend on its position and seed and never change by themselves.
- **PLN-004** [D9] Each planet earns a base income of metal and crystal even with no mines.
- **PLN-005** [PLAN] Each building level uses one field. A build that would exceed the fields must be refused before resources are taken. Levels in the queue count as used.
- **PLN-006** [PLAN, NEW] Each terraformer level adds five fields and uses one, so a full planet can still order one. While it is in the queue, its fields count for further terraformers only.
- **PLN-007** [CODE] A player may own 1 + floor((astrophysics + 1) / 2) planets. Moons do not count.
- **PLN-008** [OLD] A planet can be renamed by its owner: 1 to 32 characters, trimmed, no control characters. (The limits are `NEW`.)
- **PLN-009** [NEW] A colony, but never the home planet, can be abandoned after password confirmation. It is refused, with the reason, while an own fleet or missile starts or ends there or at its moon, an open trade uses it, research runs there or uses its laboratory, and in vacation or maintenance. Its moon, buildings, units, stock and orders are lost, debris stays, and the score falls. Fleets of others on the way there return with everything; their missiles are lost. The place and the colony slot are free at once.
- **PLN-010** [CODE] Weak players are protected: if either side has fewer than 5,000 points and the other has more than five times as many, attack, joint attack, espionage, moon destruction and missiles are refused before launch. It protects both sides alike. The limits are settings, and staff can switch it off.
- **PLN-011** [CODE] Player relocation defaults to off. When enabled, a player can move a planet and its moon to a vacant slot in the same universe. By default one move is free during the first 48 hours after account creation. Staff can override the window, price, account limit and cooldown per universe. Fleets and missiles in transit, open trades, vacation and universe closures block moves. Confirmation binds the original position, destination and price. Retrying the same order cannot charge twice.

**Starting values (`NEW`).** The plan adopts "classic" values without giving numbers. The table follows the install data of the open-source 2Moons project (MIT licence); `database/sql/steps/124_planet_traits.sql` holds it. Base income is 30 metal and 15 crystal an hour, times universe speed and the setting for production. A home planet has 163 fields. The minimum temperature is 40 degrees below the maximum. The diameter is `floor(1000 * sqrt(fields))` km.

<!-- table:positions -->
| Position | Maximum temperature | Fields of a colony |
| ---: | --- | --- |
| 1 | 220 to 260 | 95 to 108 |
| 2 | 170 to 210 | 97 to 110 |
| 3 | 120 to 160 | 98 to 137 |
| 4 | 70 to 110 | 123 to 203 |
| 5 | 60 to 100 | 148 to 210 |
| 6 | 50 to 90 | 148 to 226 |
| 7 | 40 to 80 | 141 to 273 |
| 8 | 30 to 70 | 169 to 246 |
| 9 | 20 to 60 | 161 to 238 |
| 10 | 10 to 50 | 154 to 224 |
| 11 | 0 to 40 | 148 to 204 |
| 12 | -10 to 30 | 136 to 171 |
| 13 | -50 to -10 | 109 to 121 |
| 14 | -90 to -50 | 81 to 93 |
| 15 | -130 to -90 | 65 to 74 |
<!-- end:positions -->

## 3. Economy

- **ECO-001** [OLD] Resources are metal, crystal and deuterium. Energy is a balance, not a stock. Dark Matter is the premium currency.
- **ECO-002** [CODE] Hourly output at level L and universe speed s: metal mine `30 * L * 1.1^L * s`; crystal mine `20 * L * 1.1^L * s`; deuterium synthesizer `10 * L * 1.1^L * (1.28 - 0.002 * maximum temperature) * s`. The settings for production and the modifiers of ECO-009 multiply it.
- **ECO-003** [CODE] Energy supply: solar plant `20 * L * 1.1^L`; fusion reactor `30 * L * (1.05 + 0.01 * energy technology)^L`, burning `10 * L * 1.1^L` deuterium an hour; solar satellite `max(0, floor(((minimum temperature + maximum temperature) / 2 + 160) / 6))` each. A reactor stops at the moment its fuel is used up; with an empty tank it runs for the share of time that the synthesizer feeds it. (The last sentence is `NEW`.)
- **ECO-004** [CODE] Energy demand: metal and crystal mine `10 * L * 1.1^L` each; synthesizer `20 * L * 1.1^L`.
- **ECO-005** [OLD, NEW] If demand exceeds supply, mine output falls in proportion to supply divided by demand. Base income is not reduced.
- **ECO-006** [CODE] Storage capacity at level L is `5000 * floor(2.5 * e^(20 L / 33))` per resource.
- **ECO-007** [OLD] Production stops at capacity. Goods delivered by a fleet may exceed it and are kept, but nothing more is produced until the stock is below capacity.
- **ECO-008** [OLD] Stocks are calculated when needed from the last update time. Reading a planet often or rarely must give the same stock. A change of speed, settings or modifiers counts from its moment on, for up to 10,000 changes that a planet missed; time before those counts at the rate of then. (The last sentence is `NEW`.)
- **ECO-009** [PLAN] One table of modifiers (technology, officers, boosters, events, settings) must feed both the displayed rate and the credited amount, so that the two always agree. Modifiers of one effect are added, not multiplied, and at least a tenth of the output stays. (The last sentence is `NEW`.)
- **ECO-010** [NEW] The pages must work out the future of a stock from `forecast` in the answer of the server: the exact stock, the exact hourly rates, and the rates once a fusion reactor has burned the last deuterium. The result must be what ECO-002 to ECO-008 credit if nothing changes, and a waiting time ends at the first whole second at which the server takes the price. One calculation serves the resource bar, the pages and the tooltips. It asks the server nothing more, goes on by itself and is right again as soon as a sleeping tab is seen.
- **ECO-011** [NEW] Beside every price in metal, crystal and deuterium that a colony cannot pay, a small mark must show how long the present rate needs. Each amount that is missing has a sign at its own figure. The tooltip of the mark adds the moment by the player's clock, how much of each resource is missing, and which comes last. It says "at the current rate", because waiting orders, finished mines and changing modifiers are not counted. If waiting does not help, the mark has another sign and no time, and its tooltip says every reason: too little free energy, vacation, storage too small with what it holds and the level it needs, not produced here, deuterium burned before then, or a moon. The first of these decides the sign. The spoken name of the mark holds the point itself ("Enough in 5h 17m", "Storage too small"), and the button of the order is described by it. A card is as tall with the mark as without. Where units are ordered it follows the number typed, and the button for the largest number says how many can be built now. Small links with their words in a tooltip lead to the storage that is too small, and, for more than ten minutes of waiting, to a transport from the nearest own planet that has everything missing.
- **ECO-012** [NEW] For each storage the overview must show how full it is in percent, when it is full or, for deuterium that runs down, empty, and once it is full what is lost every hour; with several planets also in one table with the next to fill up first. The resource bar shows the percentage and the time where there is room. Below 90 % the overview shows the time as a mark, with the moment in its tooltip. From 90 % on, and when deuterium runs down, the whole sentence stands there, and a sign and a word mark the storage, not colour alone. None of these times is announced by a screen reader as it changes.
- **ECO-013** [CC, NEW] While mines work slower for want of energy (ECO-005), the answer about a planet must say what each of them loses in an hour: its full output less its real one. Base income and the fuel of the reactor are not counted. The resource bar shows the loss in percent with a sign and leads to the ways out; the overview and the page of the buildings say on top how much energy is missing, at what share the mines work and what is lost, and the tooltip of each resource has its part. A loss under 1 percent or under 1 unit an hour is no warning anywhere; the tooltip of the energy says that it has hardly any effect.
- **ECO-014** [NEW] The price of the next level of a mine ends with an energy mark in the form of the resources beside it: the energy the next level needs in addition. Its tooltip has the real output and the energy the mine needs now, and in a shortage the full output as well.
- **ECO-015** [CC, NEW] The mark on the card of a mine must warn before the order if the next level takes energy below zero, with a sign, the missing energy and words for a screen reader. Its tooltip says, one thought a line, how much is missing, at what share the mines work afterwards, what this mine gains beside what it would gain with enough energy, and what helps. The threshold of ECO-013 holds here too, and two figures that look the same are never compared. If all mines together would make at least 1 unit an hour less than now, metal, crystal and deuterium added up, the mark is bold and says so first, whatever the threshold. The order is never refused for it.
- **ECO-016** [CC, NEW] In a shortage the page of the buildings must list the orders that end it, each with its price and its time: the level of the solar plant, the number of satellites, the level of the fusion reactor. Each is the smallest that covers the demand. Left out is what cannot be ordered, what needs more than ten levels, and a reactor that would burn the deuterium empty. Prices and times of several levels are added up. Levels that wait in the queue already are named as ordered. The server works this out, like ECO-015, with the calculation that credits the stock.
- **ECO-017** [CC, NEW] Lists of planets mark each planet with too little energy with a sign and words, as far as its figures are known.

## 4. Buildings

- **BLD-001** [CODE] Costs, factors and prerequisites are in the table below. Level L costs `floor(base * factor^(L-1))`. Energy must be available but is not spent. The setting `buildings.cost_multiplier` (0.1 to 10) scales the price, but not the energy; a price above zero stays at least 1.
- **BLD-002** [OLD] Each building exists once per planet and rises one level at a time. When `buildings.demolition_enabled` is on (the default), a player may confirm removal of one level on a planet or moon without a refund. Demolition occupies the construction queue for half the time to rebuild that level, rounded up to whole seconds with a 30-second minimum. Vacation pauses the timer. Cancellation preserves the level. Removal takes effect only at completion, subject to a fresh check of the confirmed level, active work, dependencies and capacity limits.
- **BLD-003** [OLD] A planet constructs one building at a time. A moon has its own queue. Further orders wait: at most 5 with the running one (`buildings.max_queue_size`, 1 to 100), and two more with the Commander (PRM-004). (The length is `NEW`.)
- **BLD-004** [CODE] Construction seconds: `3600 * (metal + crystal) / (2500 * (1 + robotics) * 2^nanite * s)`, at least 1, times `buildings.time_multiplier` (0.1 to 10).
- **BLD-005** [OLD] The full cost is deducted when construction starts. If anything is short or a prerequisite is missing, nothing is deducted and the answer names what is missing. A waiting order is paid when it starts, at the price of that moment. If it cannot start then, it leaves the queue with the higher levels of the same building, costs nothing, and the player is told what was missing. (The last two sentences are `NEW`.)
- **BLD-006** [PLAN] A running construction can be cancelled for a full refund of its cost. Two simultaneous cancels refund once. Higher levels of the same building that wait behind it go too. (The last sentence is `NEW`.)
- **BLD-007** [PLAN] One order that fails to complete must not delay any other order. It is tried 6 times, with pauses that begin at 10 s and double, then refunded, marked failed and shown to staff. A refund that cannot be paid is owed and tried again every hour. (The numbers and the refund are `NEW`.)
- **BLD-008** [PLAN] Completion raises the level once, sends a live event, and creates a notification according to preferences.
- **BLD-009** [PLAN] The Intergalactic Research Network, terraformer, space dock, missile silo and alliance depot must have the effects stated in RES-005, PLN-006, BLD-011, SHP-008 and ACS-011.
- **BLD-010** [NEW] The shipyard cannot be upgraded while it has unit orders, nor the research lab while research runs that uses it, also through the research network. While one of them is being upgraded, it takes no orders.
- **BLD-011** [PLAN, NEW] A space dock lets the defender recover part of the ships lost on that planet. It saves 25% plus 2.5 points per dock level, at most 50%, of each type that can fly, rounded down. The ships can be claimed for 72 hours, but not in vacation, and leave no debris. Claiming them gives back their points.
- **BLD-012** [CODE] An unknown building or a level below 1 is an error, never a zero cost.

<!-- table:buildings -->
| Building | Metal | Crystal | Deuterium | Energy | Factor | Requires |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| metal_mine | 60 | 15 | 0 | 0 | 1.5 | none |
| crystal_mine | 48 | 24 | 0 | 0 | 1.6 | none |
| deuterium_synthesizer | 225 | 75 | 0 | 0 | 1.5 | none |
| solar_plant | 75 | 30 | 0 | 0 | 1.5 | none |
| fusion_reactor | 900 | 360 | 180 | 0 | 1.8 | deuterium_synthesizer 5, energy_technology 3 |
| metal_storage | 1,000 | 0 | 0 | 0 | 2 | none |
| crystal_storage | 1,000 | 500 | 0 | 0 | 2 | none |
| deuterium_tank | 1,000 | 1,000 | 0 | 0 | 2 | none |
| robotics_factory | 400 | 120 | 200 | 0 | 2 | none |
| shipyard | 400 | 200 | 100 | 0 | 2 | robotics_factory 2 |
| research_lab | 200 | 400 | 200 | 0 | 2 | none |
| nanite_factory | 1,000,000 | 500,000 | 100,000 | 0 | 2 | robotics_factory 10, computer_technology 10 |
| terraformer | 0 | 50,000 | 100,000 | 1,000 | 2 | nanite_factory 1, energy_technology 12 |
| missile_silo | 20,000 | 20,000 | 1,000 | 0 | 2 | shipyard 1 |
| alliance_depot | 20,000 | 40,000 | 0 | 0 | 2 | none |
| space_dock | 200 | 0 | 50 | 50 | 5 (energy 2.5) | shipyard 2 |
| lunar_base | 20,000 | 40,000 | 0 | 0 | 2 | none |
| sensor_phalanx | 20,000 | 40,000 | 20,000 | 0 | 2 | lunar_base 1, computer_technology 8 |
| jump_gate | 2,000,000 | 4,000,000 | 2,000,000 | 0 | 2 | lunar_base 1, shipyard 1, hyperspace_technology 7 |
<!-- end:buildings -->

## 5. Research

- **RES-001** [CODE] Costs, factors and prerequisites are in the table below. An unknown technology is an error.
- **RES-002** [OLD] An account runs one research at a time. Levels apply to all its planets.
- **RES-003** [CODE] Research seconds: `3600 * (metal + crystal) / (1000 * (1 + laboratory level) * s)`, at least 1. The settings `research.time_multiplier` and `research.cost_multiplier` (0.1 to 10) scale time and price.
- **RES-004** [PLAN] Cancel, refund, completion and failure follow BLD-005 to BLD-008.
- **RES-005** [PLAN, NEW] With Intergalactic Research Network level n, the laboratory level in RES-003 is the sum of the researching planet's laboratory and the n highest other laboratories that meet the technology's own laboratory requirement. A laboratory that is being upgraded does not take part.
- **RES-006** [OLD, PLAN] The whole tree of prerequisites is data in the rules crate. The page, the order check and the tooltip must read the same data.
- **RES-007** [NEW] `GET /api/research/costs` answers for every technology, in the order of `GET /api/research`, what `POST /api/research/:tech_id/cost` answers for one: its next level, price and time, or the code and text of the refusal. All come from one look at the planet.

<!-- table:technologies -->
| Technology | Metal | Crystal | Deuterium | Energy | Factor | Requires |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| energy_technology | 0 | 800 | 400 | 0 | 2 | research_lab 1 |
| laser_technology | 200 | 100 | 0 | 0 | 2 | research_lab 1, energy_technology 2 |
| ion_technology | 1,000 | 300 | 100 | 0 | 2 | research_lab 4, energy_technology 4, laser_technology 5 |
| hyperspace_technology | 0 | 4,000 | 2,000 | 0 | 2 | research_lab 7, energy_technology 5, shielding_technology 5 |
| plasma_technology | 2,000 | 4,000 | 1,000 | 0 | 2 | research_lab 4, energy_technology 8, laser_technology 10, ion_technology 5 |
| combustion_drive | 400 | 0 | 600 | 0 | 2 | research_lab 1, energy_technology 1 |
| impulse_drive | 2,000 | 4,000 | 600 | 0 | 2 | research_lab 2, energy_technology 1 |
| hyperspace_drive | 10,000 | 20,000 | 6,000 | 0 | 2 | research_lab 7, hyperspace_technology 3 |
| espionage_technology | 200 | 1,000 | 200 | 0 | 2 | research_lab 3 |
| computer_technology | 0 | 400 | 600 | 0 | 2 | research_lab 1 |
| astrophysics | 4,000 | 8,000 | 4,000 | 0 | 1.75 | research_lab 3, espionage_technology 4, impulse_drive 3 |
| intergalactic_research_network | 240,000 | 400,000 | 160,000 | 0 | 2 | research_lab 10, computer_technology 8, hyperspace_technology 8 |
| graviton_technology | 0 | 0 | 0 | 300,000 | 3 | research_lab 12 |
| weapons_technology | 800 | 200 | 0 | 0 | 2 | research_lab 4 |
| shielding_technology | 200 | 600 | 0 | 0 | 2 | research_lab 6, energy_technology 3 |
| armour_technology | 1,000 | 0 | 0 | 0 | 2 | research_lab 2 |
<!-- end:technologies -->

## 6. Ships, defences and missiles

- **SHP-001** [CODE] Unit values are in the tables below. Every part of the game reads the same table, and an unknown unit is an error.
- **SHP-002** [CODE] Build seconds for one unit: `3600 * (metal + crystal) / (2500 * (1 + shipyard) * 2^nanite * s)`, at least 1.
- **SHP-003** [OLD, PLAN] Ships and defences are ordered in a quantity, paid in full at the start, and delivered one after another. Prerequisites are checked as for buildings.
- **SHP-004** [CODE] A planet or moon holds at most one small and one large shield dome, counting those in the queue. A second is refused.
- **SHP-005** [PLAN] Cancelling an order refunds the units not yet finished. Finished units stay.
- **SHP-006** [CODE] Hull points are a tenth of structure. Solar satellites and excavators fight at their planet and cannot fly. Each active excavator adds 1% to mine output for up to 10 energy at full production. The active count is capped at the sum of mine levels or 25, whichever is smaller.
- **SHP-007** [PLAN] A queued unit must appear on the planet when its time is reached, whether or not the player is online.
- **SHP-008** [NEW] Missiles need a silo. Each level holds 10 slots; an anti-ballistic missile uses one and an interplanetary missile two. Missiles take no part in fleet battles. An interplanetary missile attack hits defences on a planet in the same galaxy, and each anti-ballistic missile stops one incoming missile. The range is 5 systems per level of impulse drive less 1, within the galaxy, and the flight takes 30 s plus 60 s per system, divided by the speeds of the universe and its fleets; all four are settings. The rules that protect a player from an attack fleet protect from missiles too. Damage is the weapon strength with weapons technology against the hull with armour technology; shields and domes do not absorb. The chosen defence is hit first, then the others in the order of the table. Destroyed defences are not rebuilt and leave no debris. Moons cannot be targets. Missiles cannot be recalled: if the target is gone, has a new owner or is in vacation, they are lost without effect.
- **SHP-009** [NEW] One order may contain at most 100,000 units, and a location at most 10 waiting unit orders. Both are settings (`ships.max_units_per_order`, `ships.max_waiting_orders`).

### Costs and strength (generated)

<!-- table:units -->
| Unit | Class | Metal | Crystal | Deuterium | Structure | Shield | Weapon | Cargo | Requires |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| small_cargo | ship | 2,000 | 2,000 | 0 | 4,000 | 10 | 5 | 5,000 | shipyard 2, combustion_drive 2 |
| large_cargo | ship | 6,000 | 6,000 | 0 | 12,000 | 25 | 5 | 25,000 | shipyard 4, combustion_drive 6 |
| light_fighter | ship | 3,000 | 1,000 | 0 | 4,000 | 10 | 50 | 50 | shipyard 1, combustion_drive 1 |
| heavy_fighter | ship | 6,000 | 4,000 | 0 | 10,000 | 25 | 150 | 100 | shipyard 3, armour_technology 2, impulse_drive 2 |
| cruiser | ship | 20,000 | 7,000 | 2,000 | 27,000 | 50 | 400 | 800 | shipyard 5, impulse_drive 4, ion_technology 2 |
| battleship | ship | 45,000 | 15,000 | 0 | 60,000 | 200 | 1,000 | 1,500 | shipyard 7, hyperspace_drive 4 |
| battlecruiser | ship | 30,000 | 40,000 | 15,000 | 70,000 | 400 | 700 | 750 | shipyard 8, hyperspace_technology 5, hyperspace_drive 5, laser_technology 12 |
| bomber | ship | 50,000 | 25,000 | 15,000 | 75,000 | 500 | 1,000 | 500 | shipyard 8, impulse_drive 6, plasma_technology 5 |
| destroyer | ship | 60,000 | 50,000 | 15,000 | 110,000 | 500 | 2,000 | 2,000 | shipyard 9, hyperspace_technology 5, hyperspace_drive 6 |
| deathstar | ship | 5,000,000 | 4,000,000 | 1,000,000 | 9,000,000 | 50,000 | 200,000 | 1,000,000 | shipyard 12, hyperspace_technology 6, hyperspace_drive 6, graviton_technology 1 |
| recycler | ship | 10,000 | 6,000 | 2,000 | 16,000 | 10 | 1 | 20,000 | shipyard 4, combustion_drive 6, shielding_technology 2 |
| espionage_probe | ship | 0 | 1,000 | 0 | 1,000 | 0.01 | 0.01 | 0 | shipyard 3, combustion_drive 3, espionage_technology 2 |
| colony_ship | ship | 10,000 | 20,000 | 10,000 | 30,000 | 100 | 50 | 7,500 | shipyard 4, impulse_drive 3 |
| solar_satellite | ship | 0 | 2,000 | 500 | 2,000 | 1 | 1 | 0 | shipyard 1 |
| salvager | ship | 65,000 | 35,000 | 18,000 | 100,000 | 380 | 1,450 | 12,000 | shipyard 10, hyperspace_drive 6, armour_technology 8 |
| surveyor | ship | 8,000 | 13,000 | 4,000 | 21,000 | 90 | 160 | 6,500 | shipyard 6, impulse_drive 5, astrophysics 3 |
| excavator | ship | 3,500 | 1,500 | 800 | 5,000 | 12 | 2 | 0 | shipyard 4, energy_technology 4, laser_technology 3 |
| rocket_launcher | defence | 2,000 | 0 | 0 | 2,000 | 20 | 80 | 0 | shipyard 1 |
| light_laser | defence | 1,500 | 500 | 0 | 2,000 | 25 | 100 | 0 | shipyard 2, energy_technology 1, laser_technology 3 |
| heavy_laser | defence | 6,000 | 2,000 | 0 | 8,000 | 100 | 250 | 0 | shipyard 4, energy_technology 3, laser_technology 6 |
| gauss_cannon | defence | 20,000 | 15,000 | 2,000 | 35,000 | 200 | 1,100 | 0 | shipyard 6, energy_technology 6, weapons_technology 3, shielding_technology 1 |
| ion_cannon | defence | 5,000 | 3,000 | 0 | 8,000 | 500 | 150 | 0 | shipyard 4, ion_technology 4 |
| plasma_turret | defence | 50,000 | 50,000 | 30,000 | 100,000 | 300 | 3,000 | 0 | shipyard 8, plasma_technology 7 |
| small_shield_dome | defence (max 1) | 10,000 | 10,000 | 0 | 20,000 | 2,000 | 1 | 0 | shipyard 1, shielding_technology 2 |
| large_shield_dome | defence (max 1) | 50,000 | 50,000 | 0 | 100,000 | 10,000 | 1 | 0 | shipyard 6, shielding_technology 6 |
| anti_ballistic_missile | missile | 8,000 | 0 | 2,000 | 8,000 | 1 | 1 | 0 | missile_silo 2 |
| interplanetary_missile | missile | 12,500 | 2,500 | 10,000 | 15,000 | 1 | 12,000 | 0 | missile_silo 4, impulse_drive 1 |
<!-- end:units -->

### Engines (generated)

Base speed rises by 10% per level of combustion drive, 20% per level of impulse drive and 30% per level of hyperspace drive.

<!-- table:engines -->
| Ship | Engine | From level | Base speed | Fuel |
| --- | --- | ---: | ---: | ---: |
| small_cargo | combustion | 0 | 5,000 | 10 |
| small_cargo | impulse | 5 | 10,000 | 20 |
| large_cargo | combustion | 0 | 7,500 | 50 |
| light_fighter | combustion | 0 | 12,500 | 20 |
| heavy_fighter | impulse | 0 | 10,000 | 75 |
| cruiser | impulse | 0 | 15,000 | 300 |
| battleship | hyperspace | 0 | 10,000 | 500 |
| battlecruiser | hyperspace | 0 | 10,000 | 250 |
| bomber | impulse | 0 | 4,000 | 700 |
| bomber | hyperspace | 8 | 5,000 | 700 |
| destroyer | hyperspace | 0 | 5,000 | 1,000 |
| deathstar | hyperspace | 0 | 100 | 1 |
| recycler | combustion | 0 | 2,000 | 300 |
| recycler | impulse | 17 | 4,000 | 600 |
| recycler | hyperspace | 15 | 6,000 | 900 |
| espionage_probe | combustion | 0 | 100,000,000 | 1 |
| colony_ship | impulse | 0 | 2,500 | 1,000 |
| salvager | hyperspace | 0 | 6,500 | 780 |
| surveyor | impulse | 0 | 18,000 | 130 |
<!-- end:engines -->

### Rapid fire (generated)

After hitting a listed target the unit fires again with probability `(n - 1) / n`.

<!-- table:rapidfire -->
| Unit | Target and n |
| --- | --- |
| small_cargo | espionage_probe 5, solar_satellite 5 |
| large_cargo | espionage_probe 5, solar_satellite 5 |
| light_fighter | espionage_probe 5, solar_satellite 5 |
| heavy_fighter | espionage_probe 5, solar_satellite 5, small_cargo 3 |
| cruiser | espionage_probe 5, solar_satellite 5, light_fighter 6, rocket_launcher 10 |
| battleship | espionage_probe 5, solar_satellite 5 |
| battlecruiser | espionage_probe 5, solar_satellite 5, small_cargo 3, large_cargo 3, heavy_fighter 4, cruiser 4, battleship 7 |
| bomber | espionage_probe 5, solar_satellite 5, rocket_launcher 20, light_laser 20, heavy_laser 10, ion_cannon 10 |
| destroyer | espionage_probe 5, solar_satellite 5, light_laser 10, battlecruiser 2 |
| deathstar | espionage_probe 1,250, solar_satellite 1,250, small_cargo 250, large_cargo 250, colony_ship 250, recycler 250, light_fighter 200, heavy_fighter 100, cruiser 33, battleship 30, bomber 25, battlecruiser 15, destroyer 5, rocket_launcher 200, light_laser 200, heavy_laser 100, ion_cannon 100, gauss_cannon 50 |
| recycler | espionage_probe 5, solar_satellite 5 |
| colony_ship | espionage_probe 5, solar_satellite 5 |
| salvager | espionage_probe 5, solar_satellite 5 |
| surveyor | espionage_probe 5, solar_satellite 5 |
<!-- end:rapidfire -->

## 7. Fleets

- **FLT-001** [OLD] Missions: attack, joint attack, joint defence, transport, deploy, espionage, colonise, harvest, expedition, destroy moon. Trade deliveries are created by the marketplace only.
- **FLT-002** [CODE] Allowed targets: attack, espionage, joint missions and transport need a planet or moon; deploy needs the player's own planet or moon; colonise an empty position; harvest a debris field; expedition position 16; destroy moon a moon.
- **FLT-003** [CODE] Espionage requires a probe, colonisation a colony ship, harvesting a recycler or salvager, and moon destruction a deathstar. One Pathfinder (surveyor) increases expedition metal, crystal or deuterium finds by 25% once per expedition, within available cargo and the configured maximum.
- **FLT-004** [CODE] Hostile missions against oneself or an ally are refused. So are those refused by protection (PLN-010), vacation (VAC-004) and blocks set by an admin.
- **FLT-005** [CODE] Distance: other galaxy `20000 * difference`; other system `2700 + 95 * difference`; other position `1000 + 5 * difference`; same position 5.
- **FLT-006** [CODE] A ship uses the fastest engine its owner's research allows. The fleet moves at the speed of its slowest ship. Research levels are read at launch.
- **FLT-007** [D1, CODE] Flight seconds: `(10 + 3500 / p * sqrt(10 * distance / slowest speed)) / (universe speed * fleet multiplier)`, to the nearest second, at least 1. `p` is the chosen speed, 10 to 100 percent in steps of 10. (The step is `NEW`.)
- **FLT-008** [CODE] At speed 1, a small cargo ship flies to the next position in 4,972 s with no drive research, 3,933 s with combustion drive 6, and 2,491 s with impulse drive 5.
- **FLT-009** [CODE] Fuel is `1 + round(sum of count * fuel * fuel multiplier * distance / 35000 * (p * r + 1)^2)`, where p is a fraction and r is `sqrt(slowest speed / own speed)`. It is taken from the origin at launch. Too little deuterium refuses the launch.
- **FLT-010** [CODE, OLD] Cargo space is total capacity minus fuel. A load above it, or above the stock, is refused.
- **FLT-011** [CODE] Hold time: joint defence 1 minute to 48 hours; expedition 0 to 48 hours; other missions none. Holding costs a tenth of the flight fuel figure per hour, rounded down, at least 1.
- **FLT-012** [CODE] Limits: 1 to 1,000,000,000 ships per type and a flight of at most 10 years.
- **FLT-013** [CODE] A player may have 1 + computer technology level fleets in flight, plus those of the Admiral (PRM-004). A location may have at most `fleet.max_active_per_planet` (default 16).
- **FLT-014** [OLD, PLAN] At launch, ships, cargo and fuel leave the origin in one transaction. Two simultaneous launches of the same ships give one fleet.
- **FLT-015** [OLD] A fleet in flight cannot be attacked.
- **FLT-016** [OLD, CODE] The owner can recall a fleet before arrival. It returns in the time it has already flown, with its cargo, and the fuel is not refunded. Recall at or after arrival is refused, also while the arrival still waits to be carried out. A joint-defence fleet can be recalled while it holds, and then takes the full flight time home. Trade fleets cannot be recalled (MKT-005).
- **FLT-017** [PLAN] Each fleet must be resolved once, even with several schedulers. A crash while resolving must end in one complete result.
- **FLT-018** [PLAN] A fleet that keeps failing gets a limited number of attempts with growing pauses, then returns with its ships and cargo and is reported to staff. It must not delay other fleets. There are 5 attempts, with pauses of 30 s, 1, 2 and 4 minutes. One that ended with the death of its worker counts, but if it was the first there is no pause after it. A fleet that is returning, and a delivery that was agreed on, are never given up but tried again every hour. (The numbers and exceptions are `NEW`.)
- **FLT-019** [OLD] Transport unloads all cargo at the target and returns empty. Deploy adds ships and cargo to the target and does not return. If the target is gone or has a new owner at arrival, every fleet returns with its cargo. (The last sentence is `NEW`.)
- **FLT-020** [PLAN] Colonise checks the planet limit and the position on arrival. Six colony ships with room for one planet give one colony. On success one colony ship is used and the rest return; otherwise all return with their cargo. The player is told which happened.
- **FLT-021** [PLAN] Each hostile arrival notifies both sides. An incoming attack is shown to the target from launch, with origin, target and arrival time, but not the ship counts. Sender, mission and cargo are not shown either. Of a joint attack the target sees how many fleets come and from where; missiles are announced without their number, espionage not at all. Allies whose ships hold at the target see the attack too. (All but origin, target and time is `NEW`.)
- **FLT-022** [PLAN] A fleet returning to a planet or moon that no longer exists goes to the parent planet, or to the home planet if that is gone.
- **FLT-023** [OLD] The fleet page lists all own fleets under way with mission, ships, cargo, times and a countdown that follows server time. Finished flights are a second list, in pages. (The second list is `NEW`.)
- **FLT-024** [PLAN] Before launch, the page must show the arrival time, return time, fuel and free cargo from the same server calculation that the launch uses.
- **FLT-025** [PLAN] Send, arrival and return must work through the public HTTP interface alone.
- **FLT-026** [CODE] Universe speed and the fleet multiplier shorten flights. Doubling the speed halves the next flight within one second of rounding and leaves fleets in flight unchanged.
- **FLT-027** [NEW] What happens at one place (a planet with its moon and debris field) happens in the order of its due times; at the same moment missiles come first, then the fleet that was launched first. Different places do not wait for each other. The result is the same with any number of schedulers, and if one is stopped in the middle. An event with a pause after a failed attempt takes its new time.

### Expeditions

- **EXP-001** [D9, NEW] An expedition needs astrophysics level 1. At most `floor(sqrt(astrophysics level))` run at once.
- **EXP-002** [CODE] The fleet flies to position 16, stays for the hold time and returns.
- **EXP-003** [D9, CODE] Outcomes and their weights are an admin-editable table whose weights must add up to 100%. Defaults are 25% empty, 30% metal, 15% crystal, 10% deuterium, 5% Dark Matter (1 to 255), 5% accidental loss of a quarter of one type (minimum one), 6% pirates and 4% aliens. Hostile fleets copy a configurable share of each ship type, rounded up, plus one light fighter. Pirates start at 30% and three fewer combat levels (minimum zero), aliens at 50% and three more. Difficulty scales the percentage by 1, 1.5 or 2 with respective chances of 89%, 10% and 1%, rounding down to a whole percent. Combat uses normal battle rules. Only surviving ships and cargo that still fits return.
- **EXP-004** [NEW] Resources found are limited by free cargo space. Independent caps default to 655,350 metal, 327,675 crystal and 218,450 deuterium. Each find rolls uniformly from one to its cap before the Pathfinder bonus and cargo limits.
- **EXP-005** [PLAN] The result is rolled on the server, stored once, reported in the inbox, and unchanged by a retry.
- **EXP-006** [NEW] Dark Matter found is written to the ledger as earned, not bought (PAY-007).

### Espionage

- **ESP-001** [PLAN] An espionage arrival compares the espionage technology of both sides and the number of probes, and may give the spy a stored report.
- **ESP-002** [CODE] The detail score is `attacker level * sqrt(probes) - defender level`. Resources always show; fleet at 2, defences at 4, buildings at 7, research at 10.
- **ESP-003** [CODE] The chance of counter-espionage is `0.02 * defender level * probes * (1 + 0.05 * (defender level - attacker level))`, limited to 0 to 100%. It is rolled once for the flight; if it occurs, all probes are lost.
- **ESP-004** [CODE] If no probe survives, the spy gets a loss notice and no report.
- **ESP-005** [PLAN] The target is told that a spy came, from which planet, and the chance of counter-espionage, but not what was seen. The spy is not told the chance. (The last sentence is `NEW`.)
- **ESP-006** [PLAN] Only the spy can read the report. Anyone else gets 404. A category that was not revealed must be marked as unknown, never shown as zero.
- **ESP-007** [OLD, PLAN] Espionage launches are limited by SEC-009, and also per target player: at most 10 launches by one player at the same player in any 24 hours, over all planets and moons of the target (`fleet.espionage_launches_per_target`, 0 switches it off). Refusal as in SEC-009. Both limits hold for simultaneous launches.

### Debris

- **DEB-001** [D4, CODE] Destroyed ships leave 30% of their metal and crystal as debris, by default. Defences, missiles and deuterium leave none, nor do ships that a space dock or an Admiral saved. Solar satellites count as ships.
- **DEB-002** [OLD] There is one debris field per position. Later battles add to it.
- **DEB-003** [CODE] Recyclers and salvagers collect debris. Escorts add no harvest capacity. Surviving attacking salvagers can recover 10% of new metal and crystal debris after dock reservations and loot, limited by their remaining cargo space.
- **DEB-004** [PLAN] Several harvests arriving together never collect more than the field holds. A recycler fleet that finds nothing returns and says so.
- **DEB-005** [OLD] The galaxy view shows the size of a field to everyone in the universe.

## 8. Combat

- **CMB-001** [D1, CODE] Combat uses the unit values of section 6. Weapons, shields and hull each rise 10% per level of weapons, shielding and armour technology.
- **CMB-002** [OLD] Combat starts when an attack arrives. With no defending unit the attacker wins at once.
- **CMB-003** [OLD] A battle has at most 6 rounds, a setting (1 to 20). It ends early when a side has no units.
- **CMB-004** [OLD, PLAN] In each round every unit fires at a random enemy unit. Both sides fire at the same time, so a unit destroyed in a round still fires in it. The shots of a round land in random order, whichever fleet or unit type fired them.
- **CMB-005** [OLD, CODE] A shot weaker than 1% of the target's full shield does nothing. Otherwise the shield absorbs it first and the hull takes the rest.
- **CMB-006** [OLD, D2] When the hull is below 70% of its full value after a hit, the unit explodes with probability `1 - hull / full hull`.
- **CMB-007** [OLD, CODE] Rapid fire follows the table in section 6. It can be switched off in the settings.
- **CMB-008** [OLD] Shields are full again each round. Hull damage stays until the battle ends; surviving units are then whole.
- **CMB-009** [OLD] If both sides have units after the last round, the battle is a draw. If both sides are wiped out in the same round, the battle is also a draw: nobody loots, debris is left as usual, and the moon chance follows from that debris.
- **CMB-010** [OLD, CODE] Only a winning attacker loots: at most 50% of each resource on the planet, and never more than free cargo of the surviving ships. If space is short it is shared in proportion to what is available.
- **CMB-011** [OLD, CODE] Each destroyed defence is rebuilt free with 70% probability. The report shows the number rebuilt.
- **CMB-012** [PLAN] For every unit type, losses equal start minus survivors, and no count is ever negative.
- **CMB-013** [PLAN] The same input and seed give the same report. The seed is stored for staff and never shown to players.
- **CMB-014** [PLAN] One deathstar beats 100 light fighters.
- **CMB-015** [PLAN] A battle of a million ships ends well inside the 30-second worker lease.
- **CMB-016** [PLAN] Losses, debris, loot, moon roll, score change, reports and the return flight are saved in one transaction.
- **CMB-017** [OLD] The report shows sides, technology, forces per round, losses, loot, debris, rebuilt defences and the moon result. It arrives in the inbox of every participant.
- **CMB-018** [PLAN] Participants can read the report; a third player gets 404. Sharing with an alliance is an act of a participant. The members see the battle from that side, but the research of nobody except the one who shared it, and only while he is a member. (Sharing is `NEW`.)
- **CMB-019** [OLD, PLAN] A battle viewer replays the report by round. It must have a text equivalent.
- **CMB-020** [PLAN] The simulator accepts several attackers and defenders. Defending ships include those of allies that are holding. It uses the engine, the settings and the premium effects of real battles, and stores nothing; only what the space dock saves is left out. The server chooses the seed. Limits (`NEW`): 10 fleets and 1,000,000 units a side, 10 battles a minute per player, two battles at once per gateway; a third waits up to 5 seconds and is then refused with 503.
- **CMB-021** [PLAN] An unknown unit in a battle is an error that stops the resolution (FLT-018). It is never treated as a unit without strength.

## 9. Joint attack and defence

- **ACS-001** [OLD] A player can open a joint attack from an attack fleet in flight and invite allies. Who may be invited: members of the same alliance and of alliances with a pact. Every refused invitation gets the same answer, which tells nothing about the other player. A group can have 32 invitations. Joining needs a verified email address. (The pact and all after it is `NEW`.)
- **ACS-002** [CODE] A group has 2 to 16 participants, 5 by default, each with one fleet.
- **ACS-003** [OLD, PLAN] All fleets of a group arrive together. The page shows the latest departure that still arrives in time.
- **ACS-004** [PLAN, NEW] A joining fleet may delay the group's arrival by at most 30% of the remaining time. A slower fleet is refused.
- **ACS-005** [PLAN] The battle is one battle with one report that every participant can read.
- **ACS-006** [PLAN] Loot is shared in proportion to free cargo. The shares add up to the total, and each fits its fleet.
- **ACS-007** [PLAN] A participant can recall their fleet. The group continues, and if the opener leaves, the earliest other member leads it.
- **ACS-008** [OLD] Allies can hold ships at a planet or moon for up to 48 hours. Holding ships defend, and their losses belong to their owner. At most 15 such fleets hold at a planet and its moon or are on their way there. (The number is `NEW`.)
- **ACS-009** [PLAN] Protection, vacation and alliance rules apply to each participant. One refused participant does not break the group. The rules are checked again at arrival: whoever may no longer fight flies home. (The last sentence is `NEW`.)
- **ACS-010** [OLD] A moon destruction mission cannot join a group.
- **ACS-011** [OLD, PLAN] An alliance depot supplies deuterium to allied ships holding at the planet: 10,000 an hour per level, taken from the planet with the owner's consent. The owner extends a stay by 1 minute to 48 hours at a time, and by 48 hours in all. The amount per hour is a setting (`fleet.depot_deuterium_per_hour`). (The numbers are `NEW`.)
- **ACS-012** [PLAN] Leaving the alliance cancels open invitations. Fleets already in the group finish the mission.

## 10. Vacation

- **VAC-001** [D8] A player can start vacation, which lasts at least 48 hours. Ending it earlier is refused, with the earliest time shown.
- **VAC-002** [D8] During vacation nothing is produced or consumed on any planet of the player.
- **VAC-003** [D8] Vacation cannot start while the player has fleets or missiles in flight or deliveries under way. The refusal names them.
- **VAC-004** [D8, PLAN] A player in vacation cannot be attacked, spied on or scanned, and cannot launch, build, research or trade. Hostile fleets already on the way to them arrive, find the planet protected, and return.
- **VAC-005** [NEW] Building, research and unit orders, on planets and moons, are paused at the start and continue with the same remaining time at the end. So does the time left for claiming ships from the space dock.
- **VAC-006** [NEW] Vacation is shown in the galaxy view. Inactivity alone never starts a vacation. Players may schedule a start and an optional return. The scheduler retries blocked starts only while the minimum stay is possible. Players can also set a return while already on vacation. A ban by staff puts the account at rest in the same way, without the 48 hours.
