# Battles

A battle begins when an attack arrives. Nobody has to be online, and nobody can step in any more. What counts is what is there at that moment. If nothing defends the planet, the attacker wins at once.

## One round

1. Every unit fires once at an enemy chosen by chance. Both sides fire at the same time, so what is destroyed in a round has still fired in it.
2. The shield takes the shot first. What it cannot hold damages the hull.
3. A shot that is weaker than a hundredth of the shield bounces off. That is why very small ships do nothing against very large ones.
4. When a hull is badly damaged it can explode. The more damage, the more likely.
5. Then all shields are full again. Damage to the hull stays until the end.

There are at most 6\* rounds. The battle ends earlier when one side has nothing left. After it, whatever survived is whole again.

## Rapid fire

When rapid fire is enabled, each shot can earn another shot in the same round. The unit just targeted determines the chance. For example, a Cruiser has ×6 against a Light fighter. That gives a five in six chance (83.33%) of firing again. Each extra shot picks a fresh target. Six shots is the average against a force made entirely of Light fighters.

Open a ship or defence to see **Rapid fire against** for its targets and **Rapid fire from** for its attackers. The percentage is the chance of another shot. The table below lists the Universus multipliers.

*Who has rapid fire against whom*

| Unit | Targets and rapid-fire multipliers |
| --- | --- |
| Small cargo ship | Espionage probe 5, Solar satellite 5 |
| Large cargo ship | Espionage probe 5, Solar satellite 5 |
| Light fighter | Espionage probe 5, Solar satellite 5 |
| Heavy fighter | Espionage probe 5, Solar satellite 5, Small cargo ship 3 |
| Cruiser | Espionage probe 5, Solar satellite 5, Light fighter 6, Rocket launcher 10 |
| Battleship | Espionage probe 5, Solar satellite 5 |
| Battlecruiser | Espionage probe 5, Solar satellite 5, Small cargo ship 3, Large cargo ship 3, Heavy fighter 4, Cruiser 4, Battleship 7 |
| Bomber | Espionage probe 5, Solar satellite 5, Rocket launcher 20, Light laser 20, Heavy laser 10, Ion cannon 10 |
| Destroyer | Espionage probe 5, Solar satellite 5, Light laser 10, Battlecruiser 2 |
| Deathstar | Espionage probe 1,250, Solar satellite 1,250, Small cargo ship 250, Large cargo ship 250, Colony ship 250, Recycler 250, Reaper 8, Pathfinder 60, Crawler 300, Light fighter 200, Heavy fighter 100, Cruiser 33, Battleship 30, Bomber 25, Battlecruiser 15, Destroyer 5, Rocket launcher 200, Light laser 200, Heavy laser 100, Ion cannon 100, Gauss cannon 50 |
| Recycler | Espionage probe 5, Solar satellite 5 |
| Colony ship | Espionage probe 5, Solar satellite 5 |
| Reaper | Espionage probe 5, Solar satellite 5 |
| Pathfinder | Espionage probe 5, Solar satellite 5 |

## An example

An attacker sends twelve cruisers and four large cargo ships to a planet with sixty light fighters, twenty rocket launchers and ten light lasers. Both have level three in all three combat technologies. The game fights this battle like that:

*The battle round by round*

| Round | Attackers | Their shots | Attackers lost | Defenders | Their shots | Defenders lost |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 16 | 35 | 2 | 90 | 90 | 25 |
| 2 | 14 | 42 | 0 | 65 | 65 | 31 |
| 3 | 14 | 49 | 3 | 34 | 34 | 26 |
| 4 | 11 | 24 | 0 | 8 | 8 | 8 |

Rounds fought: 4. This is what is left:

*Losses of both sides*

| Unit | Side | Before | Lost | Rebuilt | Left |
| --- | --- | ---: | ---: | ---: | ---: |
| Large cargo ship | Attacker | 4 | 3 | 0 | 1 |
| Cruiser | Attacker | 12 | 2 | 0 | 10 |
| Light fighter | Defender | 60 | 60 | 0 | 0 |
| Rocket launcher | Defender | 20 | 20 | 13 | 13 |
| Light laser | Defender | 10 | 10 | 8 | 8 |

The attacker wins because the Cruiser has rapid fire against both of the units that the defender has most of. The numbers on paper were on the side of the defender.

Chance plays a part, so the same battle can end a little differently.

## Loot

Only an attacker who wins takes something: at most 50%\* of each resource on the planet, and never more than the surviving ships can carry. In the example that is 20,917 metal, 9,295 crystal and 2,788 deuterium.

So take cargo ships with you, and keep them out of harm by bringing enough warships.

## Debris

Of each destroyed ship, 30%\* of the metal and crystal stay as a debris field. Defenses leave nothing. In the example 71,400 metal and 27,600 crystal float in space. Ships of the kind Recycler collect it with the mission Recycle; here it takes 5. Anybody can do it, so be quick.

A very large debris field can become a [moon](moons.md).

## A draw

If both sides still have units after the last round, or if both lose everything at the same time, it is a draw. Nobody takes loot, the debris stays, and the attacker flies home with what is left.

## Try it first

Use **Simulator** to compare plans before committing ships or changing production. Switching tabs keeps the fleets you entered.

- **Combat** can import a spy report or combine your fleets. Open **Compare strategies** below the form to compare your attack with a smaller fleet, a fleet without cargo ships and an extra weapons level. Each plan gets one random battle. Rerun close calls before deciding.
- **Expedition planner** accepts hypothetical ship counts. It estimates the flight, expected rewards and losses using the selected colony and its research. Averages describe many trips. A single expedition may return empty.
- **Flight plan** checks a fleet you have stationed against a destination at 50%, 80% and 100% speed. Compare travel time, fuel and available cargo space. This never launches the fleet.
- **Production** compares current and proposed output over a chosen period. Its totals assume constant hourly production and ignore storage limits. Save actual changes from Buildings.

The Simulator fights a battle without risk, with the real rules of your universe. Fill in your ships and what your [probes](espionage.md) have seen, and press Fight. Do it several times: if you win only sometimes, you do not have enough. A side can have up to 10 fleets and 1,000,000 units.

## The report

Everybody who took part finds a report under Reports. You can replay it round by round, and share it with your alliance.

\* A setting of your universe. This is the usual value; the operator can change it.

[All chapters](README.md)
