// Too little energy: what the pages say about the figures of the server.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['shell', 'gameplay', 'forecast'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const STOCKS = ['metal', 'crystal', 'deuterium'];

const t = (key, values = {}) => {
  assert.ok(key in texts, key);
  return texts[key].replace(/\{(\w+)\}/g, (_, name) => {
    assert.ok(name in values, `${key}: ${name}`);
    return String(values[name]);
  });
};
const escapeHtml = (value) => String(value ?? '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;').replaceAll("'", '&#39;');

function script(given = {}) {
  const known = {
    t, STOCKS, escapeHtml, icon: (name) => `<i ${name}></i>`, numeric: (value) => Number(value) || 0, formatDuration: (seconds) => `${seconds}s`,
    amountsText: (amounts) => Object.entries(amounts).map(([name, amount]) => `${amount} ${name}`).join(' and '),
    signed: (value) => `${value >= 0 ? '+' : '−'}${Math.abs(value)}`, id: encodeURIComponent, ruleKey: (key) => key,
    RESOURCE_LABELS: Object.fromEntries(STOCKS.map((name) => [name, () => name])), costList: (cost) => `<b>${cost.metal}</b>`,
    unitName: (key) => texts[`gameplay.unit.${key}`], buildingName: (key) => texts[`gameplay.building.${key}`], outlooks: new Map(), ...given
  };
  const names = ['shortageOf', 'shortageIn', 'energyStrip', 'energyWays', 'energyLines', 'energyMark'];
  return new Function(...Object.keys(known), `${read('src/client/gameplay/energy.js')}\nreturn { ${names.join(', ')} };`)(...Object.values(known));
}

const resources = (more = {}) => ({ energy: { net: -40 }, productionFactor: 0.68, lostToEnergy: { metal: 1240, crystal: 610, deuterium: 0 }, onVacation: false, ...more });
const plain = (html) => html.replaceAll(/<[^>]*>/g, ' ').replaceAll(/\s+/g, ' ').trim();

test('a shortage names the share and the loss (ECO-013)', () => {
  const { shortageOf, energyStrip } = script();
  const short = shortageOf(resources());
  assert.deepEqual(short, { percent: 68, lost: { metal: 1240, crystal: 610 } });
  const words = plain(energyStrip(short, ''));
  assert.match(words, /mines work at 68%/);
  assert.match(words, /You lose 1240 metal and 610 crystal an hour/);
  assert.ok(energyStrip(short, '').includes('href="/help/resources#shortage"'));
});

test('nothing is said without a shortage, in vacation, or by a gateway that does not tell', () => {
  const { shortageOf, energyStrip } = script();
  for (const more of [{ energy: { net: 0 }, productionFactor: 1 }, { onVacation: true }, { productionFactor: undefined }]) assert.equal(shortageOf(resources(more)), null);
  assert.equal(energyStrip(null, ''), '');
  // Never "100 %" beside a loss.
  assert.equal(shortageOf(resources({ productionFactor: 0.998 })).percent, 99);
});

const outlook = (more = {}) => ({
  net: 20, productionFactor: 1, ways: [],
  mines: [{ building: 'metal_mine', perHour: 1200.4, fullPerHour: 1200.4, energy: 345 }],
  nextLevels: [
    { building: 'metal_mine', level: 13, net: -120, productionFactor: 0.91, gain: 40.2, fullGain: 310.1, outputFalls: false },
    { building: 'solar_plant', level: 9, net: -5, productionFactor: 0.99, gain: null, fullGain: null, outputFalls: false }
  ],
  ...more
});

test('before a mine is built its card says what it does to energy (ECO-015)', () => {
  const { energyLines } = script();
  const words = plain(energyLines('metal_mine', outlook()));
  assert.match(words, /Energy falls to −120: all mines work at 91% afterwards\. metal: \+40 an hour instead of \+310\./);
  assert.ok(!energyLines('metal_mine', outlook()).includes('is-falling'));
  const worse = outlook();
  worse.nextLevels[0] = { ...worse.nextLevels[0], gain: -30, outputFalls: true };
  assert.match(energyLines('metal_mine', worse), /is-falling/);
  assert.match(plain(energyLines('metal_mine', worse)), /−30 an hour.*less than now/);
  worse.nextLevels[0] = { ...worse.nextLevels[0], net: 0 };
  assert.ok(!energyLines('metal_mine', worse).includes('order-reason'));
  // More energy is never warned about, and a moon has none of it.
  assert.equal(energyLines('solar_plant', outlook()), '');
  assert.equal(energyLines('metal_mine', null), '');
});

test('a mine shows its real and its full output (ECO-014)', () => {
  const { energyLines, shortageIn } = script();
  assert.match(plain(energyLines('metal_mine', outlook())), /1200 an hour\. Uses 345 energy/);
  const short = outlook({ net: -10, productionFactor: 0.5, mines: [{ building: 'metal_mine', perHour: 600.2, fullPerHour: 1200.4, energy: 345 }] });
  assert.match(plain(energyLines('metal_mine', short)), /600 an hour instead of 1200: −600/);
  assert.deepEqual(shortageIn(short), { percent: 50, lost: { metal: 600 } });
});

test('every way out has its price, its time and a link, and none is invented (ECO-016)', () => {
  const { energyWays } = script();
  const way = { level: null, count: null, ordered: false, metal: 500, crystal: 200, deuterium: 0, seconds: 90 };
  const html = energyWays([
    { ...way, item: 'solar_plant', level: 9 }, { ...way, item: 'solar_satellite', count: 4 }, { ...way, item: 'fusion_reactor', level: 3, ordered: true }
  ], {});
  assert.match(html, /href="\/buildings\?for=solar_plant"/);
  assert.match(html, /href="\/shipyard\?for=solar_satellite"/);
  assert.match(plain(html), /Solar plant to level 9 500 Duration 90s/);
  assert.match(plain(html), /4 × Solar satellite/);
  assert.match(plain(html), /Fusion reactor to level 3 Already in the queue$/);
  assert.equal(plain(energyWays([], {})), texts['forecast.short.no_way']);
});

test('a planet is marked only when its figures are known (ECO-017)', () => {
  const outlooks = new Map([['7', { short: { percent: 50, lost: {} } }], ['8', { short: null }]]);
  const { energyMark } = script({ outlooks });
  assert.match(plain(energyMark({ id: 7 })), /Too little energy/);
  assert.equal(energyMark({ id: 8 }), '');
  assert.equal(energyMark({ id: 9 }), '');
});
