# Buildings

You build on the page Buildings. A building exists once on a planet and rises one level at a time.

## What they do

*All buildings*

| Building | What it is for |
| --- | --- |
| <img src="../../crates/app-web-frontend/static/objects/metal_mine-128.webp" width="48" height="48" alt=""> Metal mine | The mine supplies metal for buildings, ships and defenses. Each upgrade raises both output and power demand, so check your energy surplus before adding another level. |
| <img src="../../crates/app-web-frontend/static/objects/crystal_mine-128.webp" width="48" height="48" alt=""> Crystal mine | Crystal goes into research, ships and advanced facilities. If your power supply is tight, you can give this mine more of it by reducing production at another mine. |
| <img src="../../crates/app-web-frontend/static/objects/deuterium_synthesizer-128.webp" width="48" height="48" alt=""> Deuterium synthesizer | The synthesizer produces fuel for fleets and fusion reactors. At the same level and power setting, a colder planet yields more deuterium than a warmer one. |
| <img src="../../crates/app-web-frontend/static/objects/solar_plant-128.webp" width="48" height="48" alt=""> Solar plant | Solar panels power your mines without consuming fuel. If an energy shortage is slowing extraction across the planet, expanding the plant can raise output at several mines at once. |
| <img src="../../crates/app-web-frontend/static/objects/fusion_reactor-128.webp" width="48" height="48" alt=""> Fusion reactor | The reactor burns deuterium to generate power, and advances in energy technology increase its output. Lower its operating rate when you need to reserve fuel for a fleet launch. |
| <img src="../../crates/app-web-frontend/static/objects/metal_storage-128.webp" width="48" height="48" alt=""> Metal storage | A larger store lets you accumulate metal for expensive construction projects. Once it fills up, the mine adds no more metal until you spend some, ship it out or expand storage. |
| <img src="../../crates/app-web-frontend/static/objects/crystal_storage-128.webp" width="48" height="48" alt=""> Crystal storage | The warehouse sets how much crystal can accumulate from local production. Expand it before a long absence so the mine can keep adding to your research reserves. |
| <img src="../../crates/app-web-frontend/static/objects/deuterium_tank-128.webp" width="48" height="48" alt=""> Deuterium tank | The tank stores locally produced deuterium for fleet launches and fusion power. Increase its capacity if it regularly fills up between missions and leaves the synthesizer with nowhere to store fuel. |
| <img src="../../crates/app-web-frontend/static/objects/robotics_factory-128.webp" width="48" height="48" alt=""> Robotics factory | Construction robots shorten building projects on this planet or moon. Upgrade the factory early to save time on later projects and meet the requirements for a shipyard. |
| <img src="../../crates/app-web-frontend/static/objects/shipyard-128.webp" width="48" height="48" alt=""> Shipyard | The shipyard builds ships and defensive installations at this location. Higher levels shorten production times and unlock more designs once you have researched the necessary technologies. |
| <img src="../../crates/app-web-frontend/static/objects/research_lab-128.webp" width="48" height="48" alt=""> Research laboratory | An upgraded lab shortens research time and gives you access to more technologies. The Intergalactic Research Network lets suitable labs on other planets contribute to the same project. |
| <img src="../../crates/app-web-frontend/static/objects/nanite_factory-128.webp" width="48" height="48" alt=""> Nanite factory | Nanites speed up local construction and shipyard production. Their effect combines with that of the robotics factory and shipyard, making upgrades especially useful for large building projects and long production runs. |
| <img src="../../crates/app-web-frontend/static/objects/terraformer-128.webp" width="48" height="48" alt=""> Terraformer | The terraformer creates new building fields even when the planet has no free space left. Check your available energy before starting work, as each expansion needs more power. |
| <img src="../../crates/app-web-frontend/static/objects/missile_silo-128.webp" width="48" height="48" alt=""> Missile silo | Interceptors and interplanetary missiles share the same silo. Each interplanetary missile takes more space than an interceptor, and missiles already in the production queue reserve their slots. |
| <img src="../../crates/app-web-frontend/static/objects/alliance_depot-128.webp" width="48" height="48" alt=""> Alliance depot | Use the depot to supply allied fleets defending this planet with deuterium from your own reserves, extending their stay. Each upgrade raises the amount you can supply per hour. |
| <img src="../../crates/app-web-frontend/static/objects/space_dock-128.webp" width="48" height="48" alt=""> Space dock | The dock salvages some of your ships lost defending this planet. Upgrades improve recovery up to a limit, but you must reclaim the ships before the wrecks expire. |
| <img src="../../crates/app-web-frontend/static/objects/lunar_base-128.webp" width="48" height="48" alt=""> Lunar base | The base creates building fields on the moon and makes other lunar facilities possible. Expand it as space runs low to leave room for a sensor phalanx or jump gate. |
| <img src="../../crates/app-web-frontend/static/objects/sensor_phalanx-128.webp" width="48" height="48" alt=""> Sensor phalanx | Scan a planet in range to see flights between planets. Upgrades extend coverage to more systems in the same galaxy, but flights to or from a moon remain hidden. |
| <img src="../../crates/app-web-frontend/static/objects/jump_gate-128.webp" width="48" height="48" alt=""> Jump gate | Move ships instantly between two of your moons equipped with jump gates. Resources stay behind, and both gates must recharge before either can be used again. |

The last three stand on [moons](moons.md) only.

## What they cost

The table shows level one. For most buildings each further level costs one and a half times to twice as much as the one before. The game always shows the price of the next level. Energy in the price must be there, but is not used up.

*Price of level one and what it needs*

| Building | Metal | Crystal | Deuterium | Energy | Needs |
| --- | ---: | ---: | ---: | ---: | --- |
| <img src="../../crates/app-web-frontend/static/objects/metal_mine-128.webp" width="48" height="48" alt=""> Metal mine | 60 | 15 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/crystal_mine-128.webp" width="48" height="48" alt=""> Crystal mine | 48 | 24 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/deuterium_synthesizer-128.webp" width="48" height="48" alt=""> Deuterium synthesizer | 225 | 75 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/solar_plant-128.webp" width="48" height="48" alt=""> Solar plant | 75 | 30 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/fusion_reactor-128.webp" width="48" height="48" alt=""> Fusion reactor | 900 | 360 | 180 | 0 | Deuterium synthesizer 5, Energy technology 3 |
| <img src="../../crates/app-web-frontend/static/objects/metal_storage-128.webp" width="48" height="48" alt=""> Metal storage | 1,000 | 0 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/crystal_storage-128.webp" width="48" height="48" alt=""> Crystal storage | 1,000 | 500 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/deuterium_tank-128.webp" width="48" height="48" alt=""> Deuterium tank | 1,000 | 1,000 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/robotics_factory-128.webp" width="48" height="48" alt=""> Robotics factory | 400 | 120 | 200 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/shipyard-128.webp" width="48" height="48" alt=""> Shipyard | 400 | 200 | 100 | 0 | Robotics factory 2 |
| <img src="../../crates/app-web-frontend/static/objects/research_lab-128.webp" width="48" height="48" alt=""> Research laboratory | 200 | 400 | 200 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/nanite_factory-128.webp" width="48" height="48" alt=""> Nanite factory | 1,000,000 | 500,000 | 100,000 | 0 | Robotics factory 10, Computer technology 10 |
| <img src="../../crates/app-web-frontend/static/objects/terraformer-128.webp" width="48" height="48" alt=""> Terraformer | 0 | 50,000 | 100,000 | 1,000 | Nanite factory 1, Energy technology 12 |
| <img src="../../crates/app-web-frontend/static/objects/missile_silo-128.webp" width="48" height="48" alt=""> Missile silo | 20,000 | 20,000 | 1,000 | 0 | Shipyard 1 |
| <img src="../../crates/app-web-frontend/static/objects/alliance_depot-128.webp" width="48" height="48" alt=""> Alliance depot | 20,000 | 40,000 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/space_dock-128.webp" width="48" height="48" alt=""> Space dock | 200 | 0 | 50 | 50 | Shipyard 2 |
| <img src="../../crates/app-web-frontend/static/objects/lunar_base-128.webp" width="48" height="48" alt=""> Lunar base | 20,000 | 40,000 | 0 | 0 | nothing |
| <img src="../../crates/app-web-frontend/static/objects/sensor_phalanx-128.webp" width="48" height="48" alt=""> Sensor phalanx | 20,000 | 40,000 | 20,000 | 0 | Lunar base 1, Computer technology 8 |
| <img src="../../crates/app-web-frontend/static/objects/jump_gate-128.webp" width="48" height="48" alt=""> Jump gate | 2,000,000 | 4,000,000 | 2,000,000 | 0 | Lunar base 1, Shipyard 1, Hyperspace technology 7 |

## The queue

- One building at a time is built on a planet. A moon has a queue of its own.
- Up to 5\* orders fit in the list, the running one included.
- The running order is paid at once. A waiting one is paid when it starts. If something is missing then, it is dropped, costs nothing, and you are told.
- You can stop a running order and get everything back. Higher levels of the same building that wait behind it are dropped too.
- While the Shipyard or the Research laboratory is being upgraded, it takes no orders. While it works, it cannot be upgraded.

## How long it takes

The time follows from the metal and crystal of the price. Each level of the Robotics factory makes building faster, and each level of the Nanite factory halves the time. Both also work for the moon they stand on, but only there.

## Fields

Every level of every building uses one field. Your home planet has 163. How many a colony has depends on its [position](colonies.md#where-to-settle). When all are used, only a Terraformer helps: each level adds 5 fields and uses one of them.

> Think before you fill a planet. A building cannot be torn down.

## Two that are easily overlooked

- The Space dock saves part of the ships that you lose when you are attacked at home: 25 percent, and a little more with every level, up to 50 percent. Collect them on the page Overview within 72 hours.
- The Missile silo holds [missiles](defences.md#missiles), 10 slots for each level.

\* A setting of your universe. This is the usual value; the operator can change it.

[All chapters](README.md)
