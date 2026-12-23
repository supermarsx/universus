// Galaxy, spying, battles, moons, the alliance and a joint attack.
import { sleep } from '../world.mjs';

export const at = (place) => `${place.galaxy}:${place.system}:${place.position}`;
const fleetOf = async (world, name, id) => (await world.ofPerson(name, `SELECT * FROM fleets WHERE id = ${id}`))[0];

/** Waits until a flight is over. */
export const landed = (world, name, id, ms = 90_000) => world.need(`the fleet ${id} of ${name} is home`, async () => (await fleetOf(world, name, id)).terminal_at, Boolean, ms);

/** Waits until a fleet has done what it was sent for. */
export const arrived = (world, name, id, ms = 90_000) => world.need(`the fleet ${id} of ${name} has arrived`, async () => (await fleetOf(world, name, id)).arrival_resolved_at, Boolean, ms);

/** Reads a battle on the page of one of the players. */
async function readBattle(world, page, report, other) {
  await page.open('/reports');
  await page.expect(`!!document.querySelector('a[href*="battle=${report}"]')`, `${page.who} has no report ${report} in the list`);
  await page.click(`a[href*="battle=${report}"]`);
  await page.expect(`location.search.includes('battle=${report}')`, 'the report does not open');
  await page.ready();
  world.check(`${page.who} reads the battle against ${other}`, await page.says(other), await page.text());
}

export default [
  {
    id: 'spy', name: 'Find another player on the map and spy', requirements: ['UNI-003', 'ESP-001'], needs: ['economy'],
    async run(world) {
      const ada = await world.player('Ada');
      const target = await world.planet('Bram');
      await ada.open(`/galaxy?at=${at(target)}`);
      await ada.click(`#system-list [data-slot="${target.position}"]`);
      await ada.expect("document.querySelector('.slot-card')?.innerText.includes('Bram')", 'Bram is not on the map');
      await ada.click('.slot-card a[href*="mission=espionage"]');
      await ada.expect("location.pathname==='/fleet'", 'the way to the fleet page is broken');
      const fleet = await ada.fly({ mission: 'espionage', to: at(target), ships: { espionage_probe: 10 } });
      await arrived(world, 'Ada', fleet.id);
      const reports = await world.ofPerson('Ada', `SELECT * FROM espionage_reports WHERE fleet_id = ${fleet.id}`);
      world.check('one report in the database', reports.length === 1 && String(reports[0].target_owner_id) === world.people.Bram.id, reports);
      await ada.open('/reports?tab=spy');
      await ada.click('#panel-spy .report-list a');
      await ada.expect("location.search.startsWith('?spy=')", 'the spy report does not open');
      world.check('the report is about Bram', await ada.says('Bram'), await ada.text());
      await landed(world, 'Ada', fleet.id);
    }
  },
  {
    id: 'attack', name: 'Attack; both read the report', requirements: ['CMB-017', 'CMB-018', 'CMB-010'], needs: ['spy'],
    async run(world) {
      const ada = await world.player('Ada');
      const bram = await world.player('Bram');
      const target = await world.planet('Bram');
      const before = await world.planet('Ada');
      await bram.open('/fleet');
      const fleet = await ada.fly({ mission: 'attack', to: at(target), ships: { battleship: 300, large_cargo: 20 }, speed: 70 });
      world.check('Bram sees it coming without loading the page', await bram.until("!!document.querySelector('.incoming')", 15_000), await bram.text());
      await arrived(world, 'Ada', fleet.id);
      const reports = await world.ofPerson('Ada', `SELECT * FROM combat_reports WHERE fleet_id = ${fleet.id}`);
      world.check('one battle, won by Ada', reports.length === 1 && reports[0].winner === 'attacker', reports.map(({ id, winner }) => ({ id, winner })));
      await readBattle(world, ada, reports[0].id, 'Bram');
      await readBattle(world, bram, reports[0].id, 'Ada');
      await landed(world, 'Ada', fleet.id);
      const after = await world.planet('Ada');
      const loot = Number(reports[0].loot_metal);
      world.check('the loot is in the stock', loot > 0 && Number(after.metal) - Number(before.metal) >= loot, { loot, before: before.metal, after: after.metal });
      const { result } = await fleetOf(world, 'Ada', fleet.id);
      const lost = Number(reports[0].attacker_losses?.battleship || 0);
      world.check('the ships that were left are home', Number(after.battleship) === Number(before.battleship) - lost, { before: before.battleship, after: after.battleship, lost, result });
    }
  },
  {
    id: 'colony', name: 'Research astrophysics and settle a second planet', requirements: ['RES-002', 'FLT-020'], needs: ['attack'],
    async run(world) {
      const ada = await world.player('Ada');
      const vera = await world.staff('Vera');
      const me = world.people.Ada;
      const home = await world.planet('Ada');
      // Nine researches one after the other; staff make them quick for that.
      await vera.setting('research.time_multiplier', '0.1');
      const research = async (key, level) => {
        for (;;) {
          const now = async () => Number(await world.one(await world.homeOf('Ada'), `SELECT ${key} FROM research WHERE user_id = ${me.id}`));
          const before = await now();
          if (before >= level) return;
          await ada.open('/research');
          await ada.click(`[data-research="${key}"]`);
          await world.need(`${key} reaches level ${before + 1}`, now, (reached) => reached > before, 90_000);
        }
      };
      await research('espionage_technology', 4);
      await research('impulse_drive', 3);
      await research('astrophysics', 1);
      // Four levels more are five fleets at once, which later steps need.
      await research('computer_technology', 4);
      await vera.setting('research.time_multiplier');
      await vera.give('Ada', [['units', home.id, 'planet', { unit: 'colony_ship', count: 1 }]]);
      const taken = (await world.ofPerson('Ada', `SELECT position FROM planets WHERE galaxy = ${home.galaxy} AND system = ${home.system}`)).map(({ position }) => position);
      const free = [8, 7, 9, 6, 10, 5, 11, 4, 12].find((position) => !taken.includes(position));
      const place = { galaxy: home.galaxy, system: home.system, position: free };
      await ada.open(`/galaxy?at=${at(place)}`);
      await ada.click(`#system-list [data-slot="${free}"]`);
      await ada.expect("!!document.querySelector('.slot-card a[href*=\"mission=colonize\"]')", 'the free place offers no colony');
      const fleet = await ada.fly({ mission: 'colonize', to: at(place), ships: { colony_ship: 1 }, kind: 'empty_coordinate' });
      await landed(world, 'Ada', fleet.id);
      const planets = await world.ofPerson('Ada', `SELECT id, position FROM planets WHERE user_id = ${me.id} ORDER BY id`);
      world.check('one new planet at that place', planets.length === 2 && planets[1].position === free, planets);
      await ada.open('/overview');
      world.check('the colony is on the page', await ada.says(at(place)));
    }
  },
  {
    id: 'moons', name: 'Moons appear after battles', requirements: ['MOO-001'], needs: ['colony'],
    async run(world) {
      const ada = await world.player('Ada');
      const bram = await world.player('Bram');
      const vera = await world.staff('Vera');
      const home = await world.planet('Ada');
      const colony = await world.planet('Ada', 1);
      const guard = await ada.fly({ mission: 'deploy', to: at(colony), ships: { battleship: 100 } });
      await landed(world, 'Ada', guard.id);
      const from = await world.planet('Bram');
      await vera.give('Bram', [['units', from.id, 'planet', { unit: 'light_fighter', count: 400 }]]);
      for (const target of [home, colony]) {
        const fleet = await bram.fly({ mission: 'attack', to: at(target), ships: { light_fighter: 200 } });
        await arrived(world, 'Bram', fleet.id);
        const moons = await world.ofPerson('Ada', `SELECT * FROM moons WHERE planet_id = ${target.id} AND destroyed_at IS NULL`);
        const reports = await world.ofPerson('Bram', `SELECT id, debris_metal, debris_crystal, moon_creation FROM combat_reports WHERE fleet_id = ${fleet.id}`);
        world.check(`one moon at ${at(target)}`, moons.length === 1, reports);
        if (target === home) {
          await ada.open('/moons');
          world.check('the moon is on the page', moons[0] && await ada.says(moons[0].name), await ada.text());
        }
      }
    }
  },
  {
    id: 'scan', name: 'Scan and jump', requirements: ['MOO-019', 'MOO-029', 'MOO-031'], needs: ['moons'],
    async run(world) {
      const ada = await world.player('Ada');
      const bram = await world.player('Bram');
      const vera = await world.staff('Vera');
      const [first, second] = await world.ofPerson('Ada', `SELECT * FROM moons WHERE user_id = ${world.people.Ada.id} AND destroyed_at IS NULL ORDER BY id`);
      const from = await world.planet('Bram');
      await vera.give('Ada', [
        // A moon has one place; each level of the lunar base takes one and makes three.
        // Level 16 of the phalanx sees 255 systems far, which is every system.
        ...[1, 4, 9].map((level) => ['building', first.id, 'moon', { building: 'lunar_base', level }]),
        ['building', first.id, 'moon', { building: 'sensor_phalanx', level: 16 }],
        ['building', first.id, 'moon', { building: 'jump_gate', level: 1 }],
        ['building', second.id, 'moon', { building: 'lunar_base', level: 1 }],
        ['building', second.id, 'moon', { building: 'jump_gate', level: 1 }],
        ['units', first.id, 'moon', { unit: 'cruiser', count: 30 }],
        ['resources', first.id, 'moon', { metal: 5000, crystal: 0, deuterium: 200_000 }]
      ]);
      await vera.give('Bram', [['units', from.id, 'planet', { unit: 'large_cargo', count: 60 }]]);
      const cleo = await world.planet('Cleo');
      const trip = await bram.fly({ mission: 'transport', to: at(cleo), ships: { large_cargo: 1 }, speed: 30 });
      await ada.open(`/moons?moon=${first.id}&tab=phalanx&to=${at(from)}`);
      const stock = async (id) => (await world.ofPerson('Ada', `SELECT * FROM moons WHERE id = ${id}`))[0];
      const paid = Number((await stock(first.id)).deuterium);
      await ada.set('#scan-system', from.system);
      await ada.set('#scan-position', from.position);
      await ada.submit('#scan-form');
      world.check('the scan shows the fleet of Bram', await ada.until("!!document.querySelector('.scan-list li')", 8000), await ada.text());
      world.check('the scan is paid once', paid - Number((await stock(first.id)).deuterium) === 5000 && (await world.ofPerson('Ada', `SELECT id FROM phalanx_scans WHERE user_id = ${world.people.Ada.id}`)).length === 1, { paid, now: (await stock(first.id)).deuterium });
      const before = [await stock(first.id), await stock(second.id)];
      await ada.open(`/moons?moon=${first.id}&tab=gate`);
      await ada.set('#gate-target', second.id);
      await ada.set('[data-jump=cruiser]', 12);
      await ada.submit('#gate-form');
      world.check('the page says that they jumped', await ada.until("document.body.innerText.includes('ships have jumped')", 8000), await ada.text());
      const after = [await stock(first.id), await stock(second.id)];
      world.check('12 cruisers are at the other moon, none is lost', Number(before[0].cruiser) - Number(after[0].cruiser) === 12 && Number(after[1].cruiser) - Number(before[1].cruiser) === 12, [before, after].map((pair) => pair.map((moon) => moon.cruiser)));
      world.check('a jump takes no resources along', Number(after[0].metal) === Number(before[0].metal) && Number(after[1].metal) === Number(before[1].metal));
      await landed(world, 'Bram', trip.id, 180_000);
    }
  },
  {
    id: 'alliance', name: 'Found an alliance and let a player in', requirements: ['ALL-001', 'ALL-003'], needs: ['attack'],
    async run(world) {
      const ada = await world.player('Ada');
      const cleo = await world.player('Cleo');
      await ada.open('/alliance/find');
      if (await ada.has('#found-form')) await ada.fill({ '#found-name': 'Lantern Pact', '#found-tag': 'LAMP', '#found-text': 'Light for all' });
      if (await ada.has('#found-form')) await ada.submit('#found-form');
      await ada.expect("!document.querySelector('#found-form')&&document.body.innerText.includes('Lantern Pact')", 'no alliance');
      await cleo.open('/alliance/find');
      await cleo.expect("document.body.innerText.includes('[LAMP] Lantern Pact')", 'Cleo does not find the alliance');
      world.check('the list says how many points it has', /\d points/.test(await cleo.text('.alliance-list')), await cleo.text('.alliance-list'));
      await cleo.press('[LAMP] Lantern Pact', '.alliance-list');
      await cleo.expect("!!document.querySelector('[data-apply]')", 'Cleo cannot apply');
      await cleo.click('[data-apply]');
      if (await cleo.until("!!document.querySelector('dialog[open]')", 3000)) await cleo.submit('dialog[open] form');
      const [row] = await world.need('the application is there', () => world.ofPerson('Cleo', `SELECT alliance_id, status FROM alliance_applications WHERE user_id = ${world.people.Cleo.id}`), (rows) => rows.length === 1);
      await ada.open('/alliance/manage?tab=applications');
      await ada.click('[data-application="accept"]');
      await world.need('both are members', () => world.ofPerson('Ada', `SELECT user_id::text AS id FROM alliance_members WHERE alliance_id = ${row.alliance_id}`), (members) => members.length === 2 && ['Ada', 'Cleo'].every((name) => members.some(({ id }) => id === world.people[name].id)));
      await cleo.open('/alliance');
      world.check('Cleo sees the alliance', await cleo.says('Lantern Pact'));
      world.facts.alliance = row.alliance_id;
      world.usable = true;
    }
  },
  {
    id: 'joint', name: 'Attack together', requirements: ['ACS-003', 'ACS-005', 'ACS-006'], needs: ['alliance'],
    async run(world) {
      const ada = await world.player('Ada');
      const cleo = await world.player('Cleo');
      const target = await world.planet('Bram');
      const before = [await world.planet('Ada'), await world.planet('Cleo')];
      const lead = await ada.fly({ mission: 'attack', to: at(target), ships: { battleship: 50, large_cargo: 10 }, speed: 30 });
      await ada.expect(`!!document.querySelector('[data-together="${lead.id}"]')`, 'the fleet cannot lead others');
      await ada.click(`[data-together="${lead.id}"]`);
      await ada.expect("!!document.querySelector('[data-joint-invite]')", 'no joint attack');
      await ada.click('[data-joint-invite]');
      await ada.set('#invite-name', 'Cleo');
      await ada.submit('dialog[open] form');
      await cleo.open('/fleet');
      await cleo.expect("!!document.querySelector('[data-joint-join]')", 'Cleo is not asked');
      const group = await cleo.js("document.querySelector('[data-joint-join]').dataset.jointJoin");
      const second = await cleo.fly({ join: group, ships: { battleship: 80, large_cargo: 10 } });
      await arrived(world, 'Ada', lead.id, 200_000);
      await arrived(world, 'Cleo', second.id, 30_000);
      const reports = await world.ofPerson('Ada', `SELECT id, winner, loot_metal, fleet_id FROM combat_reports WHERE fleet_id IN (${lead.id}, ${second.id})`);
      world.check('one battle of both', reports.length === 1 && reports[0].winner === 'attacker', reports);
      const forces = await world.ofPerson('Ada', `SELECT user_id::text AS id FROM combat_report_participants WHERE report_id = ${reports[0]?.id}`).catch((error) => [String(error)]);
      world.check('Ada, Cleo and Bram are in the report', ['Ada', 'Cleo', 'Bram'].every((name) => forces.some(({ id }) => id === world.people[name].id)), forces);
      const fleets = [await fleetOf(world, 'Ada', lead.id), await fleetOf(world, 'Cleo', second.id)];
      world.check('the shares are the whole loot', fleets.reduce((sum, fleet) => sum + Number(fleet.cargo_metal), 0) === Number(reports[0]?.loot_metal), { fleets: fleets.map(({ cargo_metal: metal }) => metal), report: reports[0] });
      if (reports[0]) await readBattle(world, cleo, reports[0].id, 'Bram');
      await landed(world, 'Ada', lead.id, 240_000);
      await landed(world, 'Cleo', second.id, 240_000);
      const after = [await world.planet('Ada'), await world.planet('Cleo')];
      world.check('no ship too many or too few', after.every((planet, index) => Number(planet.battleship) <= Number(before[index].battleship) && Number(planet.battleship) >= Number(before[index].battleship) - 20), [before, after].map((pair) => pair.map((planet) => planet.battleship)));
      await sleep(200);
    }
  }
];
