# Ships

Ships are built on the page Shipyard. You order a number, pay for all of them at once, and get them one after another. If you stop the order, you are paid back for the ones that are not finished.

## What they are for

*All ships*

| Ship | What it is for |
| --- | --- |
| <img src="../../crates/app-web-frontend/static/objects/small_cargo-128.webp" width="48" height="48" alt=""> Small cargo ship | A light freighter for short supply runs. At Impulse Drive level 5 it switches engines, doubling both its base speed and its base fuel consumption. |
| <img src="../../crates/app-web-frontend/static/objects/large_cargo-128.webp" width="48" height="48" alt=""> Large cargo ship | One large cargo ship carries as much as five small ones. Its combustion drive suits bulk shipments, but its light armament leaves valuable cargo exposed without an escort. |
| <img src="../../crates/app-web-frontend/static/objects/light_fighter-128.webp" width="48" height="48" alt=""> Light fighter | A low-cost fighter with a fast combustion drive. You can field a large wing early, but enemy cruisers can fire repeatedly against these light hulls. |
| <img src="../../crates/app-web-frontend/static/objects/heavy_fighter-128.webp" width="48" height="48" alt=""> Heavy fighter | Impulse engines carry guns with three times the base attack of a light fighter. Rapid fire against small cargo ships makes this a useful convoy raider. |
| <img src="../../crates/app-web-frontend/static/objects/cruiser-128.webp" width="48" height="48" alt=""> Cruiser | A fast interceptor with rapid fire against light fighters and rocket launchers. Send it against swarms or to clear the first line of a lightly defended planet. |
| <img src="../../crates/app-web-frontend/static/objects/battleship-128.webp" width="48" height="48" alt=""> Battleship | A hyperspace warship that hits hard with each shot. Its hold is twice the size of a battlecruiser’s, leaving more room for loot on long raids. |
| <img src="../../crates/app-web-frontend/static/objects/battlecruiser-128.webp" width="48" height="48" alt=""> Battlecruiser | An efficient hunter with rapid fire against cruisers, battleships and both cargo ship sizes. It matches a battleship’s base speed on half the base fuel. |
| <img src="../../crates/app-web-frontend/static/objects/bomber-128.webp" width="48" height="48" alt=""> Bomber | A siege ship with rapid fire against rocket launchers, both laser defenses and ion cannons. At Hyperspace Drive level 8 it switches engines for a faster approach. |
| <img src="../../crates/app-web-frontend/static/objects/destroyer-128.webp" width="48" height="48" alt=""> Destroyer | Heavy guns deliver twice the base attack of a battleship and can fire repeatedly against battlecruisers and light lasers. Its slow, fuel-hungry drive makes long trips costly. |
| <img src="../../crates/app-web-frontend/static/objects/deathstar-128.webp" width="48" height="48" alt=""> Deathstar | A slow fortress with immense shields. Only Deathstars can attempt to destroy a moon, and even after winning the battle you risk losing Deathstars in the attempt. |
| <img src="../../crates/app-web-frontend/static/objects/recycler-128.webp" width="48" height="48" alt=""> Recycler | Recovers metal and crystal from debris fields using free cargo space. It switches to impulse drive at level 17 and can use hyperspace drive at level 15 for faster collections. |
| <img src="../../crates/app-web-frontend/static/objects/espionage_probe-128.webp" width="48" height="48" alt=""> Espionage probe | A fast scout with no cargo space. Your espionage level, the target’s level and the number of probes affect detection risk. A successful interception destroys all probes on the mission. |
| <img src="../../crates/app-web-frontend/static/objects/colony_ship-128.webp" width="48" height="48" alt=""> Colony ship | Send it to an empty position within your Astrophysics colony limit. A successful landing consumes one colony ship and leaves the fleet’s cargo as starting supplies. |
| <img src="../../crates/app-web-frontend/static/objects/solar_satellite-128.webp" width="48" height="48" alt=""> Solar satellite | Converts sunlight into energy from a fixed orbit. Hotter planets yield more power per satellite, but the fragile arrays cannot retreat when an attack approaches. |
| <img src="../../crates/app-web-frontend/static/objects/salvager-128.webp" width="48" height="48" alt=""> Reaper | A heavy warship that can also harvest debris fields. After combat, surviving attacking Reapers share up to 10% of the new debris, limited by free cargo space after looting. |
| <img src="../../crates/app-web-frontend/static/objects/surveyor-128.webp" width="48" height="48" alt=""> Pathfinder | One Pathfinder increases metal, crystal or deuterium finds by 25%, limited by free cargo space and the universe cap. Extra Pathfinders add cargo space without stacking the bonus. They do not change the odds of finding resources or meeting pirates or aliens. |
| <img src="../../crates/app-web-frontend/static/objects/excavator-128.webp" width="48" height="48" alt=""> Crawler | A ground-based mining rig that raises mine output by 1% per active Crawler and draws up to 10 energy each. Combined mine levels determine how many can work, up to 25 per planet. |

## What they cost

*Price of one ship and what it needs*

| Ship | Metal | Crystal | Deuterium | Needs |
| --- | ---: | ---: | ---: | --- |
| <img src="../../crates/app-web-frontend/static/objects/small_cargo-128.webp" width="48" height="48" alt=""> Small cargo ship | 2,000 | 2,000 | 0 | Shipyard 2, Combustion drive 2 |
| <img src="../../crates/app-web-frontend/static/objects/large_cargo-128.webp" width="48" height="48" alt=""> Large cargo ship | 6,000 | 6,000 | 0 | Shipyard 4, Combustion drive 6 |
| <img src="../../crates/app-web-frontend/static/objects/light_fighter-128.webp" width="48" height="48" alt=""> Light fighter | 3,000 | 1,000 | 0 | Shipyard 1, Combustion drive 1 |
| <img src="../../crates/app-web-frontend/static/objects/heavy_fighter-128.webp" width="48" height="48" alt=""> Heavy fighter | 6,000 | 4,000 | 0 | Shipyard 3, Armor technology 2, Impulse drive 2 |
| <img src="../../crates/app-web-frontend/static/objects/cruiser-128.webp" width="48" height="48" alt=""> Cruiser | 20,000 | 7,000 | 2,000 | Shipyard 5, Impulse drive 4, Ion technology 2 |
| <img src="../../crates/app-web-frontend/static/objects/battleship-128.webp" width="48" height="48" alt=""> Battleship | 45,000 | 15,000 | 0 | Shipyard 7, Hyperspace drive 4 |
| <img src="../../crates/app-web-frontend/static/objects/battlecruiser-128.webp" width="48" height="48" alt=""> Battlecruiser | 30,000 | 40,000 | 15,000 | Shipyard 8, Hyperspace technology 5, Hyperspace drive 5, Laser technology 12 |
| <img src="../../crates/app-web-frontend/static/objects/bomber-128.webp" width="48" height="48" alt=""> Bomber | 50,000 | 25,000 | 15,000 | Shipyard 8, Impulse drive 6, Plasma technology 5 |
| <img src="../../crates/app-web-frontend/static/objects/destroyer-128.webp" width="48" height="48" alt=""> Destroyer | 60,000 | 50,000 | 15,000 | Shipyard 9, Hyperspace technology 5, Hyperspace drive 6 |
| <img src="../../crates/app-web-frontend/static/objects/deathstar-128.webp" width="48" height="48" alt=""> Deathstar | 5,000,000 | 4,000,000 | 1,000,000 | Shipyard 12, Hyperspace technology 6, Hyperspace drive 6, Graviton technology 1 |
| <img src="../../crates/app-web-frontend/static/objects/recycler-128.webp" width="48" height="48" alt=""> Recycler | 10,000 | 6,000 | 2,000 | Shipyard 4, Combustion drive 6, Shielding technology 2 |
| <img src="../../crates/app-web-frontend/static/objects/espionage_probe-128.webp" width="48" height="48" alt=""> Espionage probe | 0 | 1,000 | 0 | Shipyard 3, Combustion drive 3, Espionage technology 2 |
| <img src="../../crates/app-web-frontend/static/objects/colony_ship-128.webp" width="48" height="48" alt=""> Colony ship | 10,000 | 20,000 | 10,000 | Shipyard 4, Impulse drive 3 |
| <img src="../../crates/app-web-frontend/static/objects/solar_satellite-128.webp" width="48" height="48" alt=""> Solar satellite | 0 | 2,000 | 500 | Shipyard 1 |
| <img src="../../crates/app-web-frontend/static/objects/salvager-128.webp" width="48" height="48" alt=""> Reaper | 65,000 | 35,000 | 18,000 | Shipyard 10, Hyperspace drive 6, Armor technology 8 |
| <img src="../../crates/app-web-frontend/static/objects/surveyor-128.webp" width="48" height="48" alt=""> Pathfinder | 8,000 | 13,000 | 4,000 | Shipyard 6, Impulse drive 5, Astrophysics 3 |
| <img src="../../crates/app-web-frontend/static/objects/excavator-128.webp" width="48" height="48" alt=""> Crawler | 3,500 | 1,500 | 800 | Shipyard 4, Energy technology 4, Laser technology 3 |

One order can hold up to 10,000,000\* units, and up to 10\* orders can wait at one place.

## How strong they are

These are the values without research. Each level of Weapons technology, Shielding technology and Armor technology adds 10 percent to weapons, shields and hull. The table includes the [defenses](defences.md), so that you can compare. How the values work together is told in [Battles](battles.md).

*Strength without research*

| Unit | Hull | Shield | Weapons | Hold |
| --- | ---: | ---: | ---: | ---: |
| <img src="../../crates/app-web-frontend/static/objects/small_cargo-128.webp" width="48" height="48" alt=""> Small cargo ship | 400 | 10 | 5 | 5,000 |
| <img src="../../crates/app-web-frontend/static/objects/large_cargo-128.webp" width="48" height="48" alt=""> Large cargo ship | 1,200 | 25 | 5 | 25,000 |
| <img src="../../crates/app-web-frontend/static/objects/light_fighter-128.webp" width="48" height="48" alt=""> Light fighter | 400 | 10 | 50 | 50 |
| <img src="../../crates/app-web-frontend/static/objects/heavy_fighter-128.webp" width="48" height="48" alt=""> Heavy fighter | 1,000 | 25 | 150 | 100 |
| <img src="../../crates/app-web-frontend/static/objects/cruiser-128.webp" width="48" height="48" alt=""> Cruiser | 2,700 | 50 | 400 | 800 |
| <img src="../../crates/app-web-frontend/static/objects/battleship-128.webp" width="48" height="48" alt=""> Battleship | 6,000 | 200 | 1,000 | 1,500 |
| <img src="../../crates/app-web-frontend/static/objects/battlecruiser-128.webp" width="48" height="48" alt=""> Battlecruiser | 7,000 | 400 | 700 | 750 |
| <img src="../../crates/app-web-frontend/static/objects/bomber-128.webp" width="48" height="48" alt=""> Bomber | 7,500 | 500 | 1,000 | 500 |
| <img src="../../crates/app-web-frontend/static/objects/destroyer-128.webp" width="48" height="48" alt=""> Destroyer | 11,000 | 500 | 2,000 | 2,000 |
| <img src="../../crates/app-web-frontend/static/objects/deathstar-128.webp" width="48" height="48" alt=""> Deathstar | 900,000 | 50,000 | 200,000 | 1,000,000 |
| <img src="../../crates/app-web-frontend/static/objects/recycler-128.webp" width="48" height="48" alt=""> Recycler | 1,600 | 10 | 1 | 20,000 |
| <img src="../../crates/app-web-frontend/static/objects/espionage_probe-128.webp" width="48" height="48" alt=""> Espionage probe | 100 | 0.01 | 0.01 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/colony_ship-128.webp" width="48" height="48" alt=""> Colony ship | 3,000 | 100 | 50 | 7,500 |
| <img src="../../crates/app-web-frontend/static/objects/solar_satellite-128.webp" width="48" height="48" alt=""> Solar satellite | 200 | 1 | 1 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/salvager-128.webp" width="48" height="48" alt=""> Reaper | 10,000 | 380 | 1,450 | 12,000 |
| <img src="../../crates/app-web-frontend/static/objects/surveyor-128.webp" width="48" height="48" alt=""> Pathfinder | 2,100 | 90 | 160 | 6,500 |
| <img src="../../crates/app-web-frontend/static/objects/excavator-128.webp" width="48" height="48" alt=""> Crawler | 500 | 12 | 2 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/rocket_launcher-128.webp" width="48" height="48" alt=""> Rocket launcher | 200 | 20 | 80 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/light_laser-128.webp" width="48" height="48" alt=""> Light laser | 200 | 25 | 100 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/heavy_laser-128.webp" width="48" height="48" alt=""> Heavy laser | 800 | 100 | 250 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/gauss_cannon-128.webp" width="48" height="48" alt=""> Gauss cannon | 3,500 | 200 | 1,100 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/ion_cannon-128.webp" width="48" height="48" alt=""> Ion cannon | 800 | 500 | 150 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/plasma_turret-128.webp" width="48" height="48" alt=""> Plasma turret | 10,000 | 300 | 3,000 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/small_shield_dome-128.webp" width="48" height="48" alt=""> Small shield dome | 2,000 | 2,000 | 1 | 0 |
| <img src="../../crates/app-web-frontend/static/objects/large_shield_dome-128.webp" width="48" height="48" alt=""> Large shield dome | 10,000 | 10,000 | 1 | 0 |

## How fast they are

*Engines*

| Ship | Engine | From level | Speed | Fuel |
| --- | --- | ---: | ---: | ---: |
| <img src="../../crates/app-web-frontend/static/objects/small_cargo-128.webp" width="48" height="48" alt=""> Small cargo ship | Combustion drive | 0 | 5,000 | 10 |
| <img src="../../crates/app-web-frontend/static/objects/small_cargo-128.webp" width="48" height="48" alt=""> Small cargo ship | Impulse drive | 5 | 10,000 | 20 |
| <img src="../../crates/app-web-frontend/static/objects/large_cargo-128.webp" width="48" height="48" alt=""> Large cargo ship | Combustion drive | 0 | 7,500 | 50 |
| <img src="../../crates/app-web-frontend/static/objects/light_fighter-128.webp" width="48" height="48" alt=""> Light fighter | Combustion drive | 0 | 12,500 | 20 |
| <img src="../../crates/app-web-frontend/static/objects/heavy_fighter-128.webp" width="48" height="48" alt=""> Heavy fighter | Impulse drive | 0 | 10,000 | 75 |
| <img src="../../crates/app-web-frontend/static/objects/cruiser-128.webp" width="48" height="48" alt=""> Cruiser | Impulse drive | 0 | 15,000 | 300 |
| <img src="../../crates/app-web-frontend/static/objects/battleship-128.webp" width="48" height="48" alt=""> Battleship | Hyperspace drive | 0 | 10,000 | 500 |
| <img src="../../crates/app-web-frontend/static/objects/battlecruiser-128.webp" width="48" height="48" alt=""> Battlecruiser | Hyperspace drive | 0 | 10,000 | 250 |
| <img src="../../crates/app-web-frontend/static/objects/bomber-128.webp" width="48" height="48" alt=""> Bomber | Impulse drive | 0 | 4,000 | 700 |
| <img src="../../crates/app-web-frontend/static/objects/bomber-128.webp" width="48" height="48" alt=""> Bomber | Hyperspace drive | 8 | 5,000 | 700 |
| <img src="../../crates/app-web-frontend/static/objects/destroyer-128.webp" width="48" height="48" alt=""> Destroyer | Hyperspace drive | 0 | 5,000 | 1,000 |
| <img src="../../crates/app-web-frontend/static/objects/deathstar-128.webp" width="48" height="48" alt=""> Deathstar | Hyperspace drive | 0 | 100 | 1 |
| <img src="../../crates/app-web-frontend/static/objects/recycler-128.webp" width="48" height="48" alt=""> Recycler | Combustion drive | 0 | 2,000 | 300 |
| <img src="../../crates/app-web-frontend/static/objects/recycler-128.webp" width="48" height="48" alt=""> Recycler | Impulse drive | 17 | 4,000 | 600 |
| <img src="../../crates/app-web-frontend/static/objects/recycler-128.webp" width="48" height="48" alt=""> Recycler | Hyperspace drive | 15 | 6,000 | 900 |
| <img src="../../crates/app-web-frontend/static/objects/espionage_probe-128.webp" width="48" height="48" alt=""> Espionage probe | Combustion drive | 0 | 100,000,000 | 1 |
| <img src="../../crates/app-web-frontend/static/objects/colony_ship-128.webp" width="48" height="48" alt=""> Colony ship | Impulse drive | 0 | 2,500 | 1,000 |
| <img src="../../crates/app-web-frontend/static/objects/salvager-128.webp" width="48" height="48" alt=""> Reaper | Hyperspace drive | 0 | 6,500 | 780 |
| <img src="../../crates/app-web-frontend/static/objects/surveyor-128.webp" width="48" height="48" alt=""> Pathfinder | Impulse drive | 0 | 18,000 | 130 |

Each level of the right drive makes the ship faster: 10% for each level of Combustion drive, 20% for Impulse drive and 30% for Hyperspace drive. Some ships change to a better engine by themselves once your research has the level in the table. They then burn more fuel. How long a flight takes is in [Fleets and missions](fleets.md#how-long-a-flight-takes).

## Which to build first

- To carry things: Small cargo ship, later Large cargo ship, which carries five times as much and needs less fuel for it.
- To look: Espionage probe.
- To collect debris: Recycler or Reaper.
- To fight early: Light fighter in numbers. Then Cruiser, which is made to shoot them down.

\* A setting of your universe. This is the usual value; the operator can change it.

[All chapters](README.md)
