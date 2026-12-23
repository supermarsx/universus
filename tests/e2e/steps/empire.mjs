// Speeds and settings by staff, then buildings, research, ships and defences.
import { sleep } from '../world.mjs';

const setting = async (world, key) => Object.values(await world.both(`SELECT current_value FROM config_parameters WHERE parameter_key = '${key}'`));

export default [
  {
    id: 'speeds', name: 'Staff make the game fast', requirements: ['SET-003', 'ADM-015'], needs: ['staff'],
    async run(world) {
      const vera = await world.staff('Vera');
      const universe = world.facts.universe;
      const shard = await world.shardOf(universe);
      await vera.show('universes', 'list');
      await vera.change('speed', universe, { speed: '100', fleetSpeedMultiplierMilli: '10' });
      const [row] = await world.rows(shard, `SELECT speed, fleet_speed_multiplier_milli AS fleets FROM universes WHERE id = ${universe}`);
      world.check('the speeds are in the database', Number(row.speed) === 100 && Number(row.fleets) === 10_000, row);
      // The journey plays quicker than a person: every look at the research page asks
      // for the price of each open technology, and each of these counts as a change.
      const settings = {
        'limits.changes_per_minute': '1000', 'fleet.launches_per_hour': '1000',
        'combat.noob_protection_enabled': 'false', 'fleet.espionage_launches_per_minute': '60', 'moon.chance_cap_percent': '100',
        'moon.chance_unit': '1000', 'moon.scan_cooldown_seconds': '1', 'moon.jump_gate_cooldown_seconds': '5'
      };
      for (const [key, value] of Object.entries(settings)) {
        await vera.setting(key, value);
        await world.soon(`${key} is in both databases`, () => setting(world, key), (now) => now.length === 2 && now.every((one) => String(one) === value), 10_000);
      }
      world.check('the audit names who did it', Number(await world.one('shard-1', `SELECT count(*) FROM staff_audit_log WHERE reason <> '' AND actor_user_id =${world.people.Vera.id}`)) >= 7);
    }
  },
  {
    id: 'setting', name: 'Change a setting and take the default back', requirements: ['SET-003', 'SET-004', 'SET-005'], needs: ['speeds'],
    async run(world) {
      const vera = await world.staff('Vera');
      const key = 'marketplace.fee_percent';
      const before = await setting(world, key);
      await vera.setting(key, '7');
      // The second server follows a moment later.
      await world.soon('the new value is in both databases', () => setting(world, key), (now) => now.every((value) => Number(value) === 7), 10_000);
      world.check('the page marks the change', await vera.has(`[data-act=reset][data-id="${key}"]`));
      await vera.setting(key);
      await world.soon('the default is back in both databases', () => setting(world, key), (now) => JSON.stringify(now) === JSON.stringify(before), 10_000);
      world.check('nothing is left to take back', !await vera.has(`[data-act=reset][data-id="${key}"]`));
      const history = await vera.ask('GET', `settings/history?key=${key}&limit=5`);
      world.check('both changes are in the history', history.data?.changes?.length === 2, history.text);
    }
  },
  {
    id: 'gifts', name: 'Staff give resources and ships', requirements: ['ADM-015'], needs: ['speeds', 'friends'],
    async run(world) {
      const vera = await world.staff('Vera');
      const buildings = { metal_storage: 12, crystal_storage: 12, deuterium_tank: 12, solar_plant: 20, robotics_factory: 4, shipyard: 8, research_lab: 6 };
      const fleet = {
        Ada: { espionage_probe: 30, large_cargo: 60, battleship: 300, cruiser: 60, light_fighter: 40, recycler: 20 },
        Bram: { light_fighter: 400, large_cargo: 30, espionage_probe: 10 },
        Cleo: { battleship: 200, large_cargo: 30 },
        Dana: { large_cargo: 20 }
      };
      for (const [name, ships] of Object.entries(fleet)) {
        const planet = await world.planet(name);
        await vera.give(name, [
          ...Object.entries(buildings).map(([building, level]) => ['building', planet.id, 'planet', { building, level }]),
          ['resources', planet.id, 'planet', { metal: 2_000_000, crystal: 2_000_000, deuterium: 2_000_000 }],
          ...Object.entries(ships).map(([unit, count]) => ['units', planet.id, 'planet', { unit, count }])
        ]);
        const after = await world.planet(name);
        world.check(`${name} has all gifts once`, Object.entries({ ...buildings, ...ships }).every(([key, count]) => Number(after[key]) === count) && Number(after.metal) - Number(planet.metal) >= 2_000_000 && Number(after.metal) < 2_200_000, { metal: after.metal, before: planet.metal });
      }
    }
  },
  {
    id: 'economy', name: 'Build, research, order ships and defences', requirements: ['BLD-005', 'RES-002', 'SHP-007', 'RTM-001'], needs: ['gifts'],
    async run(world) {
      const ada = await world.player('Ada');
      const me = world.people.Ada;
      const before = await world.planet('Ada');
      await ada.open('/buildings');
      await ada.click('[data-build="metalMine"]');
      await world.need('the building is in the queue or done', async () => (await world.planet('Ada')).metal_mine > before.metal_mine || (await world.ofPerson('Ada', `SELECT 1 FROM construction_queue WHERE planet_id = ${before.id}`)).length > 0);
      await world.need('the mine is one level higher', async () => (await world.planet('Ada')).metal_mine, (level) => level === before.metal_mine + 1, 60_000);
      const job = await world.ofPerson('Ada', `SELECT * FROM construction_queue WHERE planet_id = ${before.id} ORDER BY id DESC LIMIT 1`);
      world.check('one order, finished', job.length === 1 && job[0].status === 'completed', job);
      for (const key of ['energy_technology', 'combustion_drive']) {
        const level = async () => (await world.ofPerson('Ada', `SELECT ${key} AS level FROM research WHERE user_id = ${me.id}`))[0]?.level ?? 0;
        const old = await level();
        await ada.open('/research');
        await ada.click(`[data-research="${key}"]`);
        await world.need(`${key} is one level higher`, level, (now) => now === old + 1, 90_000);
      }
      for (const [page, unit, count] of [['/shipyard', 'light_fighter', 3], ['/defences', 'rocket_launcher', 4]]) {
        const now = await world.planet('Ada');
        await ada.open(page);
        await ada.set(`#count-${unit}`, count);
        await ada.js(`(document.querySelector('#count-${unit}').form.requestSubmit(),1)`);
        await ada.expect("document.body.innerText.includes(' ordered.')", `${unit} is not ordered`);
        await world.need(`${count} of ${unit} are delivered, no more`, async () => Number((await world.planet('Ada'))[unit]) - Number(now[unit]), (got) => got === count, 90_000);
      }
      await sleep(500);
      const paid = await world.ofPerson('Ada', `SELECT unit_type, quantity, delivered_quantity, status FROM shipyard_queue WHERE planet_id = ${before.id} ORDER BY id`);
      world.check('each order is delivered once', paid.length === 2 && paid.every((row) => row.status === 'completed' && Number(row.quantity) === Number(row.delivered_quantity)), paid);
    }
  }
];
