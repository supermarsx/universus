# Defenses and missiles

Defenses are built by the shipyard, on the page Defenses. They cannot fly. In return they are cheaper than ships of the same strength, and most of what is destroyed comes back.

## What they are for

*All defenses and missiles*

| Defense | What it is for |
| --- | --- |
| <img src="../../crates/app-web-frontend/static/objects/rocket_launcher-128.webp" width="48" height="48" alt=""> Rocket launcher | The launcher costs only metal, so you can field a large battery while saving crystal for other projects. Cruisers can fire repeatedly at launchers and quickly thin their ranks. |
| <img src="../../crates/app-web-frontend/static/objects/light_laser-128.webp" width="48" height="48" alt=""> Light laser | A little crystal buys more firepower and a stronger shield than a rocket launcher. The casing is just as fragile, so deploy several to spread incoming fire. |
| <img src="../../crates/app-web-frontend/static/objects/heavy_laser-128.webp" width="48" height="48" alt=""> Heavy laser | The heavy laser packs more punch into a single shot than its lighter counterpart. Its tougher housing can survive hits that would destroy a light laser. |
| <img src="../../crates/app-web-frontend/static/objects/gauss_cannon-128.webp" width="48" height="48" alt=""> Gauss cannon | A single hit can break through shields that shrug off lighter fire. The cannon takes deuterium to build, but much less than a plasma turret. |
| <img src="../../crates/app-web-frontend/static/objects/ion_cannon-128.webp" width="48" height="48" alt=""> Ion cannon | The ion cannon trades firepower for protection. It hits less hard than a heavy laser but can absorb more fire before its armor takes damage. |
| <img src="../../crates/app-web-frontend/static/objects/plasma_turret-128.webp" width="48" height="48" alt=""> Plasma turret | This turret delivers the heaviest single shot of any fixed gun. Pair it with cheaper batteries to spread enemy fire and protect your investment in deuterium. |
| <img src="../../crates/app-web-frontend/static/objects/small_shield_dome-128.webp" width="48" height="48" alt=""> Small shield dome | The dome absorbs shots directed at it and deals very little damage in return. You can build one per planet, so keep guns alongside it to fight off raiders. |
| <img src="../../crates/app-web-frontend/static/objects/large_shield_dome-128.webp" width="48" height="48" alt=""> Large shield dome | The large dome can absorb much heavier hits than the small one. You can field one of each on the same planet, but incoming interplanetary missiles still need interceptors. |
| <img src="../../crates/app-web-frontend/static/objects/anti_ballistic_missile-128.webp" width="48" height="48" alt=""> Interceptor missile | Each interceptor automatically destroys one incoming interplanetary missile and is consumed in the process. Keep a reserve in this planet’s silo to stop a whole salvo. |
| <img src="../../crates/app-web-frontend/static/objects/interplanetary_missile-128.webp" width="48" height="48" alt=""> Interplanetary missile | Each missile takes two silo slots and strikes planetary defenses within range. Missiles that get through bypass shields and damage your chosen defense type first. |

## What they cost

*Price of one unit and what it needs*

| Defense | Metal | Crystal | Deuterium | Needs |
| --- | ---: | ---: | ---: | --- |
| <img src="../../crates/app-web-frontend/static/objects/rocket_launcher-128.webp" width="48" height="48" alt=""> Rocket launcher | 2,000 | 0 | 0 | Shipyard 1 |
| <img src="../../crates/app-web-frontend/static/objects/light_laser-128.webp" width="48" height="48" alt=""> Light laser | 1,500 | 500 | 0 | Shipyard 2, Energy technology 1, Laser technology 3 |
| <img src="../../crates/app-web-frontend/static/objects/heavy_laser-128.webp" width="48" height="48" alt=""> Heavy laser | 6,000 | 2,000 | 0 | Shipyard 4, Energy technology 3, Laser technology 6 |
| <img src="../../crates/app-web-frontend/static/objects/gauss_cannon-128.webp" width="48" height="48" alt=""> Gauss cannon | 20,000 | 15,000 | 2,000 | Shipyard 6, Energy technology 6, Weapons technology 3, Shielding technology 1 |
| <img src="../../crates/app-web-frontend/static/objects/ion_cannon-128.webp" width="48" height="48" alt=""> Ion cannon | 5,000 | 3,000 | 0 | Shipyard 4, Ion technology 4 |
| <img src="../../crates/app-web-frontend/static/objects/plasma_turret-128.webp" width="48" height="48" alt=""> Plasma turret | 50,000 | 50,000 | 30,000 | Shipyard 8, Plasma technology 7 |
| <img src="../../crates/app-web-frontend/static/objects/small_shield_dome-128.webp" width="48" height="48" alt=""> Small shield dome | 10,000 | 10,000 | 0 | Shipyard 1, Shielding technology 2 |
| <img src="../../crates/app-web-frontend/static/objects/large_shield_dome-128.webp" width="48" height="48" alt=""> Large shield dome | 50,000 | 50,000 | 0 | Shipyard 6, Shielding technology 6 |
| <img src="../../crates/app-web-frontend/static/objects/anti_ballistic_missile-128.webp" width="48" height="48" alt=""> Interceptor missile | 8,000 | 0 | 2,000 | Missile silo 2 |
| <img src="../../crates/app-web-frontend/static/objects/interplanetary_missile-128.webp" width="48" height="48" alt=""> Interplanetary missile | 12,500 | 2,500 | 10,000 | Missile silo 4, Impulse drive 1 |

A planet can hold one Small shield dome and one Large shield dome.

## How to defend well

No defense is safe against everybody. It is good when an attack costs more than it brings.

- Mix them. Many cheap ones take the shots, few strong ones do the damage.
- After a battle each destroyed defense is rebuilt with a chance of 70%\*, free of charge.
- Destroyed defenses leave no debris, so nobody attacks to collect it.
- Spend your resources before you leave. The best defense is an empty storage.
- Move ships away before an attack lands. A fleet in flight cannot be attacked.

How strong each one is stands in the [table of strengths](ships.md#how-strong-they-are).

## Missiles

Missiles are kept in a Missile silo and launched on the page Missiles. An Interplanetary missile hits defenses only, never ships, buildings or resources, and shields do not help against it. Destroyed defenses are not rebuilt.

- Each silo level has 10 slots. An Interceptor missile uses one, an Interplanetary missile two.
- An Interceptor missile needs silo level 2, an Interplanetary missile level 4.
- Each Interceptor missile stops one missile, by itself.
- The range is 5\* systems for each level of Impulse drive, less 1\*, in your own galaxy.
- The flight takes 30 s\* and 1 min\* more for each system.
- You choose what to aim at. When all of that is destroyed, the rest hits the other defenses.
- Missiles cannot be called back, and they cannot hit moons.

\* A setting of your universe. This is the usual value; the operator can change it.

[All chapters](README.md)
