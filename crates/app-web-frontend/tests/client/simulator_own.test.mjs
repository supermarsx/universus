import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');
const source = ['shared', 'fleet', 'simulator', 'simulator_own'].map(name => read('src/client/gameplay/' + name + '.js')).join('\n');
const levels = { weapons_technology: 8, shielding_technology: 4, armour_technology: 5 };
const here = { id: 7, name: 'Atlas', galaxy: 1, system: 2, position: 3 };
const flight = { fleetId: '7', origin: '[1:2:3]', destination: '[1:2:8]', status: 'outbound', mission: 'attack', units: { light_fighter: 6 } };

function fixture({ moons = [], fleets = [], locale = 'en-US' } = {}) {
  const calls = [];
  const texts = JSON.parse(read('locales/' + locale + '/gameplay.json'));
  async function api(path) {
    calls.push(path);
    const result = { '/api/moons': moons, '/api/fleet': fleets }[path];
    if (result instanceof Error) throw result;
    return result;
  }
  const env = {
    api, texts, colony: { current: here }, language: locale, numeric: value => Number(value) || 0,
    t: key => texts[key], pretty: String, meta: () => '', document: { addEventListener() {} }, window: {}
  };
  const collect = new Function(...Object.keys(env), source + '\nreturn simulatorOwnSources;')(...Object.values(env));
  return { calls, collect };
}

test('one inventory per owned site or active fleet, even when IDs and coordinates coincide', async () => {
  const planet = { ...here, ships: { smallCargo: 3, solarSatellite: 8, excavator: 2 }, defences: { rocketLauncher: 1, interplanetaryMissile: 8 } };
  const moon = { ...here, ships: { surveyor: 4 }, defences: { largeShieldDome: 1 } };
  const { collect, calls } = fixture({
    moons: [moon, { ...moon, id: '7' }],
    fleets: [
      flight, { ...flight, fleetId: 7 },
      { ...flight, fleetId: '8', status: 'holding', mission: 'acs_defend', units: { salvager: 2 } },
      { ...flight, fleetId: '9', status: 'returning', units: { cruiser: 1, rocket_launcher: 4 }, ships: { cruiser: 23 } },
      ...['returned', 'destroyed', 'completed'].map(status => ({ ...flight, fleetId: status, status }))
    ]
  });
  const result = await collect([planet, planet, { ...here, id: 8, name: 'Empty' }], levels, '8');
  assert.deepEqual(calls, ['/api/moons', '/api/fleet']);
  assert.deepEqual(result.unavailable, []);
  assert.deepEqual(result.map(item => item.id), ['planet:7', 'planet:8', 'moon:7', 'fleet:7', 'fleet:8', 'fleet:9']);
  assert.deepEqual(result.filter(item => item.current).map(item => item.id), ['planet:8']);
  assert.deepEqual(result.map(item => item.units), [
    { small_cargo: 3, solar_satellite: 8, excavator: 2, rocket_launcher: 1 }, {},
    { surveyor: 4, large_shield_dome: 1 }, { light_fighter: 6 }, { salvager: 2 }, { cruiser: 1 }
  ]);
  assert.equal(result[2].label, 'Moon · Atlas [1:2:3]');
  assert.equal(result[5].label, 'Attack #9 · Returning · [1:2:8] → [1:2:3]');
  for (const item of result) assert.deepEqual(item.levels, levels);
  result[3].units.light_fighter = 0;
  result[0].levels.weapons_technology = 0;
  assert.equal(flight.units.light_fighter, 6);
  assert.equal(result[1].levels.weapons_technology, 8);
});

test('unavailable lists are reported independently and never replace the selected colony', async () => {
  const failed = new Error('offline');
  for (const [moons, fleets, missing, ids] of [
    [[here], failed, ['fleet'], ['planet:7', 'moon:7']],
    [failed, [flight], ['moon'], ['planet:7', 'fleet:7']],
    [failed, failed, ['moon', 'fleet'], ['planet:7']]
  ]) {
    const result = await fixture({ moons, fleets }).collect([here], levels);
    assert.deepEqual(result.unavailable, missing);
    assert.deepEqual(result.map(item => item.id), ids);
    assert.equal(result[0].current, true);
  }
});

test('site, mission and direction labels follow the active language', async () => {
  const result = await fixture({ locale: 'de-DE', fleets: [flight], moons: [here] }).collect([here], levels);
  assert.match(result[1].label, /^Mond · Atlas/);
  assert.match(result[2].label, /^Angriff #7 · /);
});
