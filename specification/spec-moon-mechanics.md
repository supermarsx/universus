# Moon mechanics

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). The test of each requirement is in [requirement-tests.md](requirement-tests.md). Formulas and defaults match `crates/game-moon`. All values named as settings can be changed in admin (SET-001). Rules changed from the earlier text are listed in [spec-history.md](spec-history.md#4-moon-rules-changed).

A moon belongs to one planet and shares its coordinates. It produces nothing, has few fields, hides fleet movements from phalanx scans, and can hold a sensor phalanx and a jump gate.

## 1. Creation

- **MOO-001** [OLD, CODE] After a battle at a planet, the chance of a moon is `floor((debris metal + debris crystal) / 100,000)` percent, at most 20%. Deuterium does not count.
- **MOO-002** [OLD] Each battle makes one roll from its own debris, even if older debris is still there. The debris stays whatever the result.
- **MOO-003** [PLAN] The roll is part of the battle transaction and is stored with it, so a retry gives the same result.
- **MOO-004** [OLD, CODE] The diameter is `2000 + 250 * chance`, plus or minus up to 200 km, limited to 2,000 to 12,000 km. Example: 2,000,000 debris gives a chance of 20% and a diameter from 6,800 to 7,200 km.
- **MOO-005** [OLD] A planet has at most one moon. If it has one, no roll is made. After a moon is destroyed, later battles can create a new one.
- **MOO-006** [OLD] The moon belongs to the planet's owner and follows the planet if the owner changes or the account is deleted. It uses no colony slot.
- **MOO-007** [OLD] A moon is not shown before it exists. Afterwards the galaxy view shows an icon with its diameter.
- **MOO-008** [OLD] Both sides are told in the battle report whether a moon was created.

## 2. Fields and buildings

- **MOO-009** [OLD, CODE] A moon starts with 1 field. Each Lunar Base level adds 3 and uses 1, so 2 net. The maximum level is 10. Every building level uses one field, and a full moon refuses further building.
- **MOO-010** [NEW] Until Lunar Base level 1 is finished, only a Lunar Base may be ordered; one in the queue is not enough. Without this rule, another building could take the only field and block the moon for good.
- **MOO-011** [D5, CODE] Lunar Base level 1 costs 20,000 metal and 40,000 crystal and no deuterium. Costs double per level.
- **MOO-012** [OLD, CODE] Buildings allowed on a moon: Lunar Base, sensor phalanx, jump gate, shipyard, robotics factory and nanite factory. All others are refused. Costs and prerequisites are in the [building table](spec-game-rules.md#4-buildings).
- **MOO-013** [OLD] Moon buildings have their own levels and their own queues, separate from the planet's.
- **MOO-014** [OLD] Robotics and nanite factories on the moon shorten building on the moon only.
- **MOO-015** [OLD] A moon shipyard builds all ships and defences except missiles and solar satellites. (The satellite rule is `NEW`.)
- **MOO-016** [D10] A missile silo cannot be built on a moon.
- **MOO-017** [OLD] A moon has no mines, power plants or storage, and no energy balance. Resources can be landed on it and stay until used. (No storage limit is `NEW`.)
- **MOO-018** [PLAN] Another player's moon, its buildings and its queues answer 404 on every owner route.

## 3. Sensor phalanx

- **MOO-019** [OLD, CODE] A phalanx at level L reaches `L^2 - 1` systems on each side in its own galaxy. Level 1 covers its own system only, level 3 reaches 8.
- **MOO-020** [OLD, CODE] A scan costs 5,000 deuterium from the moon where the phalanx stands. Too little deuterium refuses the scan.
- **MOO-021** [OLD, CODE] A moon can scan once every 3 seconds. An optional limit per moon and day (in UTC) is a setting, off by default (`moon.daily_scan_limit`).
- **MOO-022** [OLD, CODE] A scan shows only movements whose origin and destination are both planets. Any leg that starts or ends at a moon is left out, including returns, deployments, harvests and joint attacks. So are legs to a debris field, an empty position or the expedition target.
- **MOO-023** [OLD] For each movement it shows mission, origin, destination, arrival and return time and speed. It never shows ships or cargo.
- **MOO-024** [OLD] Shown times may differ from the true time by up to one second, at random. The page says so.
- **MOO-025** [OLD] After a recall, the next scan shows the return.
- **MOO-026** [OLD, D8] A phalanx does not work while its owner is in vacation, and a target in vacation cannot be scanned.
- **MOO-027** [OLD, PLAN] A refused scan (range, cooldown, stock) charges nothing. Each successful scan is logged, and the owner can see the last 20. (20 is `NEW`.)
- **MOO-028** [NEW] The scanned player is not told.

## 4. Jump gate

- **MOO-029** [OLD, CODE] A jump moves ships at once between two moons of the same owner that both have a gate.
- **MOO-030** [OLD, CODE] After a jump, both gates need 3,600 seconds. A gate that is not ready refuses and shows the remaining time.
- **MOO-031** [OLD, CODE] Only ships that can fly are moved, in any number and without fuel. Resources stay on the origin moon, and the page says so before the jump.
- **MOO-032** [OLD] Ships arrive without orders.
- **MOO-033** [PLAN] Two simultaneous jumps with the same gate give one jump. Ships that are not there cannot be moved.
- **MOO-034** [NEW] A jump is refused while the owner is in vacation.
- **MOO-035** [PLAN] Moon, galaxy and fleet pages show the new positions at once.

## 5. Destroying a moon

- **MOO-036** [OLD, PLAN] A moon is attacked with the fleet mission "destroy moon", which needs at least one deathstar. There is no separate direct route.
- **MOO-037** [OLD, CODE] The flight takes at least 30 minutes one way, whatever the speed. The mission cannot be a joint attack.
- **MOO-038** [OLD, NEW] A player may launch one destroy mission per target moon every 60 minutes (`moon.destroy_launch_pause_seconds`, 0 switches it off). A launch counts even if it is recalled, a refused one does not. The refusal says how long to wait.
- **MOO-039** [NEW] On arrival the fleet first fights the units on the moon under section 8 of the [game rules](spec-game-rules.md#8-combat). Only if the attacker wins is the attempt made, with the surviving deathstars.
- **MOO-040** [CODE] With no surviving deathstar there is no attempt.
- **MOO-041** [D6, CODE] The chance of destruction is `(100 - sqrt(d)) * sqrt(n)` percent, limited to 0 to 100, for n deathstars and diameter d in km. A setting can scale it.
- **MOO-042** [PLAN] 10,000 simulated attempts must come within 2 percentage points of the formula.
- **MOO-043** [D6, CODE] If the attempt fails, each deathstar is lost with a chance of `sqrt(d) / 2` percent. If it succeeds, none is lost. Loss is rolled per ship.
- **MOO-044** [OLD] If the moon is destroyed, its buildings, defences, stationed ships, stock and queues are lost, and its gate and phalanx stop working. The planet is untouched.
- **MOO-045** [OLD, PLAN] Both sides get a report with the chance, the result and the losses. The page shows the chance and the risk before launch.
- **MOO-046** [D7] Fleets that would return to the destroyed moon return to its planet at the same time as before.
- **MOO-047** [NEW] Fleets of others on their way to the destroyed moon continue to the planet if their mission allows a planet, and return otherwise.
- **MOO-048** [PLAN] The attempt is resolved once. Losses lower the score of the owner (RNK-002).

<!-- table:destroy -->
| Diameter (km) | Deathstars | Chance to destroy | Loss per deathstar on failure |
| ---: | ---: | ---: | ---: |
| 4,000 | 1 | 36.75% | 31.62% |
| 5,000 | 5 | 65.49% | 35.36% |
| 7,000 | 1 | 16.33% | 41.83% |
| 7,000 | 10 | 51.65% | 41.83% |
| 12,000 | 4 | 0.00% | 54.77% |
<!-- end:destroy -->

## 6. Settings

`moon chance unit` 100,000; `chance limit` 20; `base diameter` 2,000; `diameter per percent` 250; `diameter variation` 200; `diameter bounds` 2,000 and 12,000; `base fields` 1; `fields per Lunar Base` 3; `highest Lunar Base` 10; `scan cost` 5,000; `scan cooldown` 3 s; `daily scan limit` off; `gate cooldown` 3,600 s; `destroy factor` 1.0; `loss factor` 1.0; `shortest destroy flight` 1,800 s; `destroy launch pause` 3,600 s.

## 7. Variants that are not part of the game

The earlier text offered these as ideas. None is adopted: moon terraformer, missile silo on moons, small moon mines ("Outpost"), a scan blocker ("Interdict"), gates shared by an alliance, and a tonnage limit per jump.
