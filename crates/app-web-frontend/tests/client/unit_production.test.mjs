import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../../src/client/gameplay/shipyard.js', import.meta.url), 'utf8');
const render = new Function('icon','t','escapeHtml','formatNumber','tipText',
  readFileSync(new URL('../../src/client/gameplay/buildings.js', import.meta.url), 'utf8').match(/function forecastBadge[^]*?\n  }/)[0] +
  source.slice(source.indexOf('function unitProduction'), source.indexOf('async function loadUnits')) + '\nreturn unitProduction;'
)(String,String,String,String,() => '');

test('cargo capacity replaces attack in the three card stats only for cargo ships', () => {
  const details = readFileSync(new URL('../../src/client/gameplay/details.js', import.meta.url), 'utf8');
  const summary = new Function('statLabel', 'statNumber',
    details.slice(details.indexOf('const combatFields'), details.indexOf('const statIcons')) +
    source.slice(source.indexOf('function unitSummary'), source.indexOf('function unitProduction')) + 'return unitSummary;'
  )((field, key) => key, value => value.toLocaleString('en-US'));
  const stats = { cargo: 37500, attack: 5, shield: 10, structure: 12000 };
  for (const key of ['small_cargo', 'large_cargo']) {
    const html = summary(key, stats);
    assert.deepEqual(html.match(/spec\.\w+/g), ['spec.cargo', 'spec.shield', 'spec.integrity']);
    assert.match(html, /<dd>37,500<\/dd>/);
    assert.doesNotMatch(summary(key, {...stats, cargo: null}), /spec.attack/);
  }
  assert.deepEqual(summary('light_fighter', stats).match(/spec\.\w+/g), ['spec.attack', 'spec.shield', 'spec.integrity']);
});

test('planet-specific output is shown only for the corresponding unit', () => {
  const planet = {temperatureMin:44, temperatureMax:84, satelliteOutput:37, crawlerCapacity:5, crawlerBonus:1, crawlerEnergy:10};
  const output = render('solar_satellite', planet, 1);
  assert.match(output, /gameplay.expected_energy/);
  assert.match(output, /data-yield-total>\+37</);
  assert.doesNotMatch(output, /°C/);
  planet.crawlerProgression = Array.from({length:6}, (_,active) => ({
    active, bonus:active, power:active * 7.5, netEnergy:30 - Math.ceil(active * 7.5),
    metal:active === 5 ? 982 : 1000, crystal:500, deuterium:200
  }));
  const working = render('excavator', planet, 4);
  assert.match(working, /4 → 5 \/ 5/);
  assert.match(working, /5 \/ 5/);
  assert.match(working, /37.5/);
  assert.match(working, /is-deficit[^<]*<span[^>]*>gameplay.levels.metalPerHour<\/span><span>1000 → 982/);
  assert.match(working, /0 → -8/);
  const full = render('excavator', planet, 100);
  assert.match(full, /5 \/ 5/);
  assert.match(full, /crawler_idle/);
  assert.doesNotMatch(full, /100%/);
  assert.equal(render('light_fighter', planet, 1), '');
});

test('the next unit and cumulative end of the yard are separate countdowns', () => {
  const shared = readFileSync(new URL('../../src/client/gameplay/shared.js', import.meta.url), 'utf8');
  const timing = new Function('isRunning','numeric','t','escapeHtml','serverNow','formatDuration',
    shared.slice(shared.indexOf('function shipyardTiming'), shared.indexOf('const unitQueueItem')) + 'return shipyardTiming;'
  )(o => o.status === 'queued', Number, String, String, () => 1000, String);
  const batch = {status:'queued', count:110, delivered:10, nextUnitInSeconds:3, completesInSeconds:498};
  const html = timing([batch, {status:'waiting', completesInSeconds:600}]);
  assert.match(html, /data-ends="4000" data-unit-period="5000" data-batch-end="499000"/);
  assert.match(html, /data-ends="601000"/);
  assert.equal(timing([{...batch, status:'paused'}]), '');
  assert.equal(timing([{...batch, delivered:109}]), '');
});

test('shipyard and moon totals use the original cumulative tail and bulk duration once', () => {
  const shared = readFileSync(new URL('../../src/client/gameplay/shared.js', import.meta.url), 'utf8');
  const bulk = readFileSync(new URL('../../src/client/gameplay/bulk.js', import.meta.url), 'utf8');
  let now = 10000;
  let enabled = false;
  const { unitQueueUntil, unitTotals, bulkPlan } = new Function(
    'serverNow', 'showOrderEndTime', 'shortMoment', 't', 'escapeHtml', 'icon', 'costList', 'formatDuration', 'numeric', 'unitBlock', 'STOCKS', 'tipText',
    `const orderDurationMode = 'both';` + shared.slice(shared.indexOf('function orderFinishText'), shared.indexOf('function orderCard')) +
    shared.slice(shared.indexOf('function unitQueueUntil'), shared.indexOf('function unitCard')) +
    bulk.slice(0, bulk.indexOf('function bulkTable')) + 'return {unitQueueUntil, unitTotals, bulkPlan};'
  )(() => now, () => enabled, seconds => String(seconds * 1000),
    String, String, String, () => '', String, Number, () => '', ['metal'], () => '');
  const until = unitQueueUntil([{ completesInSeconds: 30 }, { completesInSeconds: 75 }]);
  assert.equal(until, 85000);
  assert.equal(unitQueueUntil([{ finishesInSeconds: 35 }]), 45000);
  assert.equal(unitQueueUntil([]), 0);
  const plan = bulkPlan([
    { option: { shipType: 'rocketLauncher', metal: 1, buildTimeSeconds: 15 }, quantity: 3 },
    { option: { shipType: 'lightLaser', metal: 1, buildTimeSeconds: 20 }, quantity: 2 }
  ], { metal: 100 }, 2);
  const render = () => unitTotals(plan.total, plan.seconds, null, until);
  assert.match(render(), /gameplay.total_duration/);
  assert.match(render(), /gameplay.queue_delay <strong>75</);
  assert.match(render(), /gameplay.with_queue <strong>160</);
  assert.doesNotMatch(unitTotals(plan.total, plan.seconds, null, 0), /data-queue-tail/);
  assert.doesNotMatch(render(), /gameplay.finish_time/);
  enabled = true;
  assert.doesNotMatch(unitTotals(plan.total, plan.seconds, null, unitQueueUntil([{status:'paused', completesInSeconds:20}])), /gameplay.finish_time/);
  now += 5000;
  assert.match(render(), /aria-description="gameplay.total_duration · 85"/);
  assert.doesNotMatch(render(), />gameplay.total_duration</);
  assert.match(render(), /data-finish-seconds="85" data-finish-until="85000">170000</);
  assert.match(render(), /gameplay.with_queue <strong>155</);
  now = 90000;
  assert.doesNotMatch(render(), /data-queue-tail/);
  assert.match(render(), />175000</);
});
