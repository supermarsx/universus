// Spying from the galaxy, and the battle simulator. Run by tests/client.rs, or
// with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'shell', 'social'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));

function page(files, wanted) {
  const t = (key, values = {}) => {
    assert.ok(key in texts, key);
    const text = typeof texts[key] === 'string' ? texts[key] : texts[key].other;
    return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
  };
  const known = {
    document: { addEventListener: () => {} }, window: {}, t, texts, language: 'en-US', meta: () => '',
    numeric: (value) => Number(value) || 0, escapeHtml: (value) => String(value).replaceAll('<', '&lt;'),
    amountsText: amounts => Object.entries(amounts).map(([name, value]) => value + ' ' + name).join(', '),
    pretty: String, formatNumber: String, icon: (name) => `<i ${name}></i>`
  };
  // The real one, if its file is there.
  if (files.some((path) => path.endsWith('components.js'))) delete known.icon;
  return new Function(...Object.keys(known), `${files.map(read).join('\n')}
    return { ${wanted} };`)(...Object.values(known));
}
const fleet = () => page(['src/client/gameplay/shared.js', 'src/client/gameplay/fleet.js'], 'shipsToStart, missingShips');

test('a link to spy brings the usual probes, or as many as there are', () => {
  const { shipsToStart } = fleet();
  assert.deepEqual(shipsToStart('espionage', { espionage_probe: 40, cruiser: 9 }), { espionage_probe: 5 });
  assert.deepEqual(shipsToStart('espionage', { espionage_probe: 2 }), { espionage_probe: 2 });
  assert.deepEqual(shipsToStart('espionage', { cruiser: 9 }), {});
  assert.deepEqual(shipsToStart('attack', { espionage_probe: 40, cruiser: 9 }), {});
});

test('galaxy spy links distinguish planet and moon and keep protected slots out', () => {
  const { placeActions, parsePlace, shipsToStart } = page(
    ['src/client/gameplay/shared.js', 'src/client/gameplay/fleet.js', 'src/client/gameplay/galaxy.js'],
    'placeActions, parsePlace, shipsToStart'
  );
  const at = { galaxy: 3, system: 77, position: 6 };
  const slot = { occupant: 'Rival', moon: {} };
  const spy = (item, friendly = false) => placeActions(item, at, friendly).filter(({ path }) => path.includes('mission=espionage'));
  const actions = spy(slot);
  assert.deepEqual(actions.map(({ label }) => label), ['Spy', 'Spy · Moon']);
  assert.notEqual(actions[0].symbol, actions[1].symbol);
  for (const [i, kind] of ['planet', 'moon'].entries()) {
    const url = new URL(actions[i].path, 'https://example.test');
    assert.equal(url.pathname, '/fleet');
    assert.deepEqual(parsePlace(url.searchParams.get('to')), at);
    assert.equal(url.searchParams.get('kind'), kind);
    assert.deepEqual(shipsToStart(url.searchParams.get('mission'), { espionage_probe: 5 }), { espionage_probe: 5 });
  }
  assert.equal(spy({ ...slot, moon: null }).length, 1);
  assert.deepEqual(spy({ ...slot, isOwn: true }), []);
  assert.deepEqual(spy({ ...slot, isVacation: true }), []);
  assert.deepEqual(spy(slot, true), []);
});

test('the form says which ship is missing', () => {
  const { missingShips } = fleet();
  assert.equal(missingShips('espionage', {}, { cruiser: 9 }), 'This mission needs: Espionage probe. There are none here.');
  assert.equal(missingShips('espionage', {}, { espionage_probe: 9 }), 'Choose at least one ship.');
  assert.equal(missingShips('espionage', { cruiser: 1 }, { espionage_probe: 9, cruiser: 1 }), 'This mission needs: Espionage probe.');
  assert.equal(missingShips('espionage', { espionage_probe: 1 }, { espionage_probe: 9 }), '');
  assert.equal(missingShips('attack', {}, {}), 'Choose at least one ship.');
  assert.equal(missingShips('acs_join', { cruiser: 1 }, { cruiser: 1 }), '');
});

test('recycle links target only debris and the fleet log retains the actual haul after landing', () => {
  const { placeActions, parsePlace, linkedMission, MISSIONS, flightResult } = page(
    ['src/client/gameplay/shared.js', 'src/client/gameplay/fleet.js', 'src/client/gameplay/galaxy.js'],
    'placeActions, parsePlace, linkedMission, MISSIONS, flightResult'
  );
  const at = { galaxy: 3, system: 77, position: 6 };
  const links = slot => placeActions(slot, at).filter(action => action.label === 'Recycle');
  assert.deepEqual(links({ debrisMetal: 0 }), []);
  for (const slot of [{ debrisDeuterium: 8 }, { isOwn: true, debrisMetal: 1 }, { occupant: 'Rival', isVacation: true, debrisCrystal: 9 }]) {
    const [action] = links(slot);
    const query = new URL(action.path, 'https://example.test').searchParams;
    assert.deepEqual(parsePlace(query.get('to')), at);
    assert.equal(query.get('kind'), 'debris');
    assert.equal(linkedMission(query.get('mission')), 'harvest');
  }
  assert.deepEqual(MISSIONS[linkedMission('recycle')].kinds, ['debris']);
  const result = { mission: 'harvest', collected: { metal: 12, crystal: 0, deuterium: 4 } };
  assert.equal(flightResult(result), 'Debris collected · 12 metal, 4 deuterium');
  assert.equal(flightResult({ ...result, returned: true }), flightResult(result));
  assert.equal(flightResult({ mission: 'harvest', collected: { metal: 0, crystal: 0, deuterium: 0 } }), 'Debris collected · 0');
});

test('salvagers collect alone or with recyclers and excavators stay at home', () => {
  const { missingShips } = fleet();
  assert.equal(missingShips('harvest', { salvager: 1 }, { salvager: 1 }), '');
  assert.equal(missingShips('harvest', { recycler: 1 }, { salvager: 1, recycler: 1 }), '');
  assert.match(missingShips('harvest', { surveyor: 1 }, { surveyor: 1, salvager: 1 }), /Reaper/);
  const { unitsFor } = page(['src/client/gameplay/shared.js', 'src/client/gameplay/simulator.js'], 'unitsFor');
  for (const key of ['salvager', 'surveyor']) assert.ok(unitsFor('attackers', 0).includes(key));
  assert.ok(unitsFor('defenders', 0).includes('excavator'));
  assert.ok(!unitsFor('attackers', 0).includes('excavator'));
  assert.ok(!unitsFor('defenders', 1).includes('excavator'));
});

test('the simulator puts units only where they can be', () => {
  const { fleetOf, simulationProblem } = page(
    ['src/client/gameplay/shared.js', 'src/client/gameplay/simulator.js'], 'fleetOf, simulationProblem'
  );
  const units = { cruiser: 3, heavyLaser: 7, solarSatellite: 2, small_cargo: 0 };
  const levels = { weapons_technology: 4, shielding_technology: 3, armour_technology: 2 };
  assert.deepEqual(fleetOf(units, levels, 'attackers', 0), {
    units: { cruiser: 3 }, weapons: 4, shielding: 3, armour: 2, admiral: false, engineer: false
  });
  assert.deepEqual(fleetOf(units, levels, 'defenders', 1).units, { cruiser: 3 });
  assert.deepEqual(fleetOf(units, levels, 'defenders', 0).units, { cruiser: 3, heavy_laser: 7, solar_satellite: 2 });

  const none = { units: {} };
  const some = { units: { cruiser: 1 } };
  assert.equal(simulationProblem({ attackers: [none], defenders: [some] }), 'Enter at least one ship of an attacker.');
  assert.equal(simulationProblem({ attackers: [some], defenders: [none, none] }), 'Enter at least one unit at the target.');
  assert.equal(simulationProblem({ attackers: [none, some], defenders: [none, some] }), '');
});

test('the simulator shows its form and what came out', () => {
  const { simulatedFleet, simulationResult, emptyFleet } = page(
    ['src/client/components.js', 'src/client/gameplay/shared.js', 'src/client/gameplay/simulator_images.js', 'src/client/gameplay/simulator.js'],
    'simulatedFleet, simulationResult, emptyFleet'
  );
  const target = simulatedFleet({ ...emptyFleet(), units: { heavy_laser: 7 }, engineer: true }, 'defenders', 0, 2);
  assert.match(target, /id="defenders-0-heavy_laser"[^>]* value="7" data-unit="heavy_laser">/);
  assert.match(target, /data-officer="engineer" checked>/);
  assert.ok(!target.includes('data-remove'));
  const ally = simulatedFleet(emptyFleet(), 'defenders', 1, 2);
  assert.ok(ally.includes('data-remove') && !ally.includes('heavy_laser') && !ally.includes('data-officer="engineer"'));

  const none = { metal: 0, crystal: 0, deuterium: 0 };
  const shown = simulationResult({
    winner: 'attacker', rounds: 4, loot: { ...none, metal: 1234 }, debris: { metal: 0, crystal: 0 }, moonChancePercent: 3,
    attackers: [{ units: { cruiser: { start: 9, survived: 8, lost: 1, rebuilt: 0 } }, loot: { ...none, metal: 1234 } }],
    defenders: [{ units: { heavy_laser: { start: 7, survived: 0, lost: 7, rebuilt: 5 } }, loot: none }]
  });
  for (const text of ['The attackers win', 'After 4 rounds', '1234', '3%', 'Attacker 1', 'Target', 'Heavy laser', 'Rebuilt']) {
    assert.ok(shown.includes(text), text);
  }
});

test('combined fleet shares round once, never duplicate a source or move fixed defences', () => {
  const { simulationSelection, simulationProblem } = page(
    ['src/client/gameplay/shared.js', 'src/client/gameplay/simulator.js'], 'simulationSelection, simulationProblem'
  );
  const first = { id: 'planet:1', kind: 'planet', units: { cruiser: 3, heavyLaser: 10 }, levels: { weapons_technology: 4 } };
  const second = { id: 'moon:1', kind: 'moon', units: { cruiser: 1, solarSatellite: 4 } };
  const combined = simulationSelection([first, second, first], 50, 'defenders', 0);
  assert.deepEqual(combined.units, { cruiser: 2 });
  assert.equal(combined.weapons, 4);
  assert.deepEqual(simulationSelection([first], 50, 'defenders', 0).units, { cruiser: 1, heavy_laser: 5 });
  assert.deepEqual(simulationSelection([first], 100, 'attackers', 0).units, { cruiser: 3 });
  assert.match(simulationProblem({ attackers: [combined, { units: { cruiser: 999999 } }], defenders: [combined] }), /1,000,000/);
});

test('strategies preserve each attacking fleet and skip empty, duplicate or capped plans', () => {
  const { strategyPlans } = page(['shared','simulator_strategy','simulator'].map(file=>'src/client/gameplay/'+file+'.js'), 'strategyPlans');
  const current = {
    attackers:[{units:{battleship:1},weapons:1000,admiral:true}],
    defenders:[{units:{rocket_launcher:12},engineer:true}], stock:{metal:1000},protection:true
  };
  assert.equal(strategyPlans(current).length,1);
  current.attackers[0].weapons=10;
  current.attackers.push({units:{large_cargo:20,heavy_fighter:8},weapons:3,armour:7});
  const snapshot=structuredClone(current);
  const plans=strategyPlans(current);
  assert.equal(plans.length,4);
  assert.deepEqual(plans[1].battle.attackers[1].units,{large_cargo:15,heavy_fighter:6});
  assert.deepEqual(plans[2].battle.attackers[1].units,{heavy_fighter:8});
  assert.deepEqual(plans[3].battle.attackers.map(row=>row.weapons),[11,4]);
  for(const {battle} of plans){
    assert.deepEqual(battle.defenders,current.defenders);
    assert.deepEqual(battle.stock,current.stock);
    assert.equal(battle.protection,true);
    assert.equal(battle.attackers[0].admiral,true);
    assert.equal(battle.attackers[1].armour,7);
  }
  assert.deepEqual(current,snapshot);
});
