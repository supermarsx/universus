import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/gameplay/buildings.js', import.meta.url), 'utf8');
const env = {
  numeric: Number, escapeHtml: String, icon: String, buildingName: String, ruleKey: String,
  t: (key, values) => values ? 'Level ' + values.level : key,
  formatNumber: value => value.toLocaleString('en-US'),
  signed: value => '+' + value.toLocaleString('en-US'),
  formatCompact: value => value / 1000 + 'K',
  tipCard: ({ rows }) => ' data-test="' + rows.map(row => row.join(' ')).join('/') + '"',
  orderCard: card => card.forecasts, levelChip: String, priceOf: String, aboutBuilding: String,
  serverNow: () => 0, orderTip: () => '', formatDuration: String, energyLines: () => ''
};
const card = new Function(...Object.keys(env), source + '\nreturn buildingCard;')(...Object.values(env));
const item = {
  currentLevel: 0, nextLevel: 1, quote: { timeSeconds: 30 },
  levels: [10000, 20000, 40000, 123000].map((storage, level) => ({ level, effects: { storage }, seconds: 10, cost: {} })).reverse()
};

test('all storage cards use level zero capacity and expose the exact improvement', () => {
  for (const [buildingType, resource] of [['metal_storage', 'metal'], ['crystal_storage', 'crystal'], ['deuterium_tank', 'deuterium']]) {
    const html = card({ ...item, buildingType });
    assert.ok(html.includes('>' + resource + '<span>10K → 20K'));
    assert.match(html, /aria-label="[^"]*Level 0 10,000 · Level 1 20,000 · gameplay.levels.storage \+10,000"/);
    assert.ok(html.includes('data-test="Level 0 10,000/Level 1 20,000/gameplay.levels.storage +10,000 total"'));
  }
});

test('queued and immediate forecasts use their respective adjacent levels and ignore missing effects', () => {
  const store = { ...item, buildingType: 'metal_storage', nextLevel: 3 };
  const show = queued => card(store, null, { plan: { queued, compare: true, until: 60000 } });
  assert.match(show(true), /40K → 123K/);
  assert.match(show(true), /\+83,000/);
  assert.match(show(false), /10K → 20K/);
  assert.equal(card({ ...store, levels: [] }), '');
  assert.equal(card({ ...store, nextLevel: 4 }), '');
  assert.equal(card({ ...store, buildingType: 'robotics_factory' }), '');
});
