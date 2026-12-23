// The people the accessibility tests look over the shoulder of: somebody who
// has everything the game knows, with long names and huge numbers, and
// somebody who has just signed up. Everything that has a route is made through
// it; the rest is written into the disposable database.
import { randomUUID } from 'node:crypto';
import { RUN as NEW_RUN, call, codeIn, enter, one, register, signIn, sleep, slug, sql, staffCommand, ADMIN, GAME, PASSWORD, emailOf } from '../admin-configuration/driver.mjs';

/** `RUN` of an earlier run on the same stack uses its people again. */
export const RUN = process.env.RUN || NEW_RUN;
export const RICH = `Commander_Longname_${RUN}`;
export const EMPTY = `New${RUN}`;
export const RIVAL = `Rival${RUN}`;
export const FRIEND = `Friend${RUN}`;
/** Somebody new in every process: a second factor is set up only once. */
export const STAFF = `Boss${NEW_RUN}`;

/** A request that has to work, or the pages would show less than they claim. */
async function must(token, method, path, body) {
  const answer = await call(method, path, { token, body });
  if (answer.status >= 300) throw Error(`${method} ${path}: ${answer.status} ${answer.text.slice(0, 400)}`);
  return answer.body?.data;
}
const order = (body) => ({ commandId: randomUUID(), ...body });

const FLEET_YARD = `robotics_factory = 10, shipyard = 12, research_lab = 10, missile_silo = 6, space_dock = 3, nanite_factory = 2, alliance_depot = 4,
  metal_storage = 9, crystal_storage = 9, deuterium_tank = 9, metal_mine = 22, crystal_mine = 18, deuterium_synthesizer = 14, solar_plant = 22, fusion_reactor = 3, terraformer = 12`;

export async function makeWorld() {
  const ids = {};
  for (const name of [RICH, EMPTY, RIVAL, FRIEND]) ids[name] = await register(name);
  const [rich, rival, friend] = [ids[RICH], ids[RIVAL], ids[FRIEND]];
  const home = Number(await one(`SELECT MIN(id) FROM planets WHERE user_id = ${rich}`));

  await sql(`UPDATE universes SET fleet_speed_multiplier_milli = 1000 WHERE id = 1`);
  await sql(`UPDATE planets SET name = 'New Carthage upon the Sea', metal = 987654321012, crystal = 654321098765, deuterium = 321098765432, last_resource_update = now(), ${FLEET_YARD},
    small_cargo = 1250000, large_cargo = 9876543, light_fighter = 12345678, heavy_fighter = 60, cruiser = 80000, battleship = 30, recycler = 2000, espionage_probe = 25000, colony_ship = 2, deathstar = 2, solar_satellite = 15,
    rocket_launcher = 12000000, light_laser = 60, gauss_cannon = 8, small_shield_dome = 1, anti_ballistic_missile = 6, interplanetary_missile = 9 WHERE id = ${home}`);
  await sql(`UPDATE planets SET metal = 8000000, crystal = 8000000, deuterium = 8000000, last_resource_update = now(), ${FLEET_YARD}, small_cargo = 500, large_cargo = 500, light_fighter = 900, espionage_probe = 50 WHERE user_id IN (${rival}, ${friend})`);
  await sql(`INSERT INTO research (user_id) VALUES (${rich}), (${rival}), (${friend}) ON CONFLICT DO NOTHING`);
  await sql(`UPDATE research SET energy_technology = 18, laser_technology = 12, ion_technology = 8, hyperspace_technology = 9, combustion_drive = 16, impulse_drive = 14, hyperspace_drive = 12,
    espionage_technology = 14, computer_technology = 16, astrophysics = 14, weapons_technology = 17, shielding_technology = 16, armor_technology = 17 WHERE user_id IN (${rich}, ${rival}, ${friend})`);
  await sql(`UPDATE users SET created_at = now() - interval '90 days' WHERE id IN (${rich}, ${rival}, ${friend})`);
  await sql(`INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind) SELECT 1, id, 1234567, 0, 'staff_adjustment' FROM users WHERE id = ${rich}`);

  // Neighbours in the system, more colonies, moons and debris.
  await sql(`UPDATE planets p SET galaxy = h.galaxy, system = h.system, position = (SELECT MIN(n) FROM generate_series(3, 12) n WHERE n NOT IN (SELECT position FROM planets q WHERE q.galaxy = h.galaxy AND q.system = h.system))
    FROM planets h WHERE h.id = ${home} AND p.user_id = ${rival}`);
  await sql(`UPDATE planets p SET galaxy = h.galaxy, system = h.system, position = (SELECT MAX(n) FROM generate_series(3, 13) n WHERE n NOT IN (SELECT position FROM planets q WHERE q.galaxy = h.galaxy AND q.system = h.system))
    FROM planets h WHERE h.id = ${home} AND p.user_id = ${friend}`);
  for (const [index, name] of ['Harrow', 'Llanfairpwllgwyngyll', 'سفينة النور', 'Outpost 4'].entries()) {
    await sql(`INSERT INTO planets (user_id, universe_id, name, galaxy, system, position, metal, crystal, deuterium, visual_seed)
      SELECT user_id, universe_id, '${name}', galaxy, 1 + (system + ${(index + 1) * 37}) % 400, ${5 + index}, 500000, 400000, 300000, ${4242 + index} FROM planets WHERE id = ${home} ON CONFLICT DO NOTHING`);
  }
  await sql(`INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields, metal, crystal, deuterium, lunar_base, sensor_phalanx, jump_gate, moon_shipyard, moon_robotics_factory, small_cargo, light_fighter, cruiser, recycler)
    SELECT id, user_id, universe_id, 'Pale Sister', 7200, 12, 900000, 700000, 600000, 4, 6, 1, 1, 1, 10, 50, 20, 5 FROM planets WHERE id = ${home}`);
  await sql(`INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields, jump_gate) SELECT id, user_id, universe_id, 'Far Lantern', 5100, 5, 1 FROM planets WHERE user_id = ${rich} AND name = 'Harrow'`);

  const token = { rich: await signIn(RICH), rival: await signIn(RIVAL), friend: await signIn(FRIEND) };
  const at = (await sql(`SELECT p.galaxy, p.system, p.position FROM planets p WHERE p.user_id IN (${rival}, ${friend}) ORDER BY p.user_id`)).map((row) => row.map(Number));
  const target = ([galaxy, system, position]) => ({ targetKind: 'planet', targetGalaxy: galaxy, targetSystem: system, targetPosition: position });

  const alliance = await must(token.rich, 'POST', '/api/alliances', { name: `The Quiet Orbit Society ${RUN}`, tag: `Q${RUN}`.slice(0, 5).toUpperCase(), description: 'We fly.\nWe trade, and we come when somebody calls.', planetId: home });
  await must(token.rich, 'POST', '/api/alliance/invitations', { username: FRIEND });
  const [invitation] = await must(token.friend, 'GET', '/api/alliance/my-invitations');
  await must(token.friend, 'POST', `/api/alliance/my-invitations/${invitation.id}/accept`);

  await must(token.rival, 'POST', '/api/messages/send', order({ to: RICH, subject: 'A subject that goes on for longer than anybody would like to read on a phone', body: `Averyveryverylongwordwithoutanyspacesinitatallsoitmustbreaksomewhere\n\nمرحبا\n\nRegards` }));
  await must(token.friend, 'POST', '/api/messages/send', order({ to: RICH, subject: 'Trade', body: 'Metal for crystal?' }));
  const channels = await must(token.rich, 'GET', '/api/chat/channels');
  for (const channel of (channels.channels || channels).slice(0, 3)) {
    for (const [who, text] of [[token.friend, 'Is anybody awake?'], [token.rich, 'Always. Averyveryverylongwordwithoutanyspacesinitatallsoitmustbreaksomewhere.']]) {
      await call('POST', `/api/chat/channels/${channel.id}/lines`, { token: who, body: order({ text }) });
    }
  }
  const fly = (who, planet, body) => must(who, 'POST', '/api/fleet/send', order({ originPlanetId: String(planet), speedPercent: 10, ...body }));
  await fly(token.rich, home, { mission: 'attack', ...target(at[0]), ships: [{ shipType: 'lightFighter', count: 1234567 }, { shipType: 'cruiser', count: 20 }] });
  await fly(token.rich, home, { mission: 'transport', ...target(at[1]), ships: [{ shipType: 'largeCargo', count: 400000 }], cargo: { metal: 9876543210 } });
  const rivalHome = await one(`SELECT MIN(id) FROM planets WHERE user_id = ${rival}`);
  const here = (await sql(`SELECT galaxy, system, position FROM planets WHERE id = ${home}`))[0].map(Number);
  // Weak attackers and strong targets are protected from each other.
  await sql(`INSERT INTO player_scores (user_id, total_score) SELECT id, 100000 FROM users WHERE id IN (${rich}, ${rival}, ${friend}) ON CONFLICT DO NOTHING`).catch(() => {});
  await call('POST', '/api/fleet/send', { token: token.rival, body: order({ originPlanetId: rivalHome, speedPercent: 10, mission: 'attack', ...target(here), ships: [{ shipType: 'lightFighter', count: 100 }] }) });
  // One flight that ends in a battle, and one that spies.
  for (const [mission, ships] of [['attack', [{ shipType: 'cruiser', count: 900 }, { shipType: 'lightFighter', count: 4000 }]], ['espionage', [{ shipType: 'espionageProbe', count: 9 }]]]) {
    await fly(token.rich, home, { mission, ...target(at[0]), ships, speedPercent: 100 });
    await sql(`UPDATE fleets SET phase_due_at = departed_at WHERE id = (SELECT MAX(id) FROM fleets WHERE user_id = ${rich})`);
  }
  for (let i = 0; i < 100 && Number(await one(`SELECT COUNT(*) FROM combat_reports`)) < 1; i += 1) await sleep(300);

  await must(token.rich, 'POST', `/api/planets/${home}/build`, { buildingType: 'robotics_factory' });
  await must(token.rich, 'POST', '/api/research/start', { technologyType: 'plasma_technology' });
  await must(token.rich, 'POST', '/api/shipyard/build', { planetId: home, shipType: 'light_fighter', quantity: 500 });
  const friendHome = await one(`SELECT MIN(id) FROM planets WHERE user_id = ${friend}`);
  await must(token.friend, 'POST', '/api/marketplace/listings', order({ planetId: Number(friendHome), offered: { resource: 'metal', amount: 100000 }, wanted: { resource: 'crystal', amount: 50000 }, ships: { large_cargo: 20, small_cargo: 0 } }));
  return { ids, home, target: at };
}

/** What `makeWorld` made in the run whose name is in `RUN`. */
export async function sameWorld() {
  const ids = {};
  for (const name of [RICH, EMPTY, RIVAL, FRIEND]) ids[name] = Number(await one(`SELECT id FROM users WHERE username = '${name}'`));
  const home = Number(await one(`SELECT MIN(id) FROM planets WHERE user_id = ${ids[RICH]}`));
  const target = (await sql(`SELECT galaxy, system, position FROM planets WHERE user_id IN (${ids[RIVAL]}, ${ids[FRIEND]}) ORDER BY user_id`)).map((row) => row.map(Number));
  return { ids, home, target };
}

export async function makeStaff(page, name = STAFF) {
  await register(name);
  const base = `${ADMIN}/${await slug()}`;
  const secret = await enter(page, base, name, codeIn(await staffCommand('superadmin', name)));
  return { base, secret };
}

/** Signs in on the page of the game itself. */
export async function comeIn(page, name) {
  await sql('DELETE FROM auth_login_throttles');
  for (let turn = 1; ; turn += 1) {
    await page.go(`${GAME}/login`);
    await page.until("!document.querySelector('#login-form button[type=submit]').disabled");
    await page.fill({ '#email': emailOf(name), '#password': PASSWORD });
    await page.key('Enter');
    if (await page.until("location.pathname!=='/login'")) break;
    // The gateway checks only so many passwords at once, and asks the rest to
    // come again. Several walks that start together meet that.
    const answer = await page.text();
    if (turn === 4 || !answer.includes('Try again in a moment')) throw Error(answer);
    await new Promise((resolve) => setTimeout(resolve, 1000 * turn));
  }
  await page.ready();
}
