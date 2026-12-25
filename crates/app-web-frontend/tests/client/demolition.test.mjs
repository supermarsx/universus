// The same building cards serve planets and moons, including when a full
// location offers no upgrades. Run with node --test tests/client/demolition.test.mjs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'refusals'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const parts = ['shared', 'fleet', 'buildings', 'moons'].map((part) => read(`src/client/gameplay/${part}.js`)).join('\n');
const lock = read('src/client/core.js').match(/async function withButtonLock\([\s\S]*?\n {2}\}/)[0];
const tips = read('src/client/tooltip.js').match(/^  const (?:tipText|refusal) = .*$/gm).join('\n');

function page({ at = '/api/planets/9', buildingType = 'metalMine', confirm = true, busy = false, error } = {}) {
  const events = [];
  let click;
  const button = {
    dataset: { demolish: buildingType, from: '2' },
    getAttribute(key) { return this[key]; }, setAttribute(key, value) { this[key] = value; }, removeAttribute(key) { delete this[key]; },
    addEventListener(_, handler) { click = handler; }, 'aria-disabled': busy ? 'true' : null
  };
  const given = {
    document: { addEventListener() {} }, language: 'en-US', numeric: Number, pretty: String, texts, escapeHtml: String, icon: String,
    t: (key, values = {}) => texts[key].replace(/\{(\w+)\}/g, (_, name) => String(values[name])),
    art: { html: () => '' }, thingLink: String, energyLines: () => '', costList: () => '',
    $$: (selector) => selector === '[data-demolish]' ? [button] : [],
    confirmAction: async (options) => { events.push(options); return confirm; },
    jsonBody: JSON.stringify,
    api: async (path, { method, body }) => { events.push({ path, method, ...JSON.parse(body) }); if (error) throw error; return { buildingType, level: 1 }; },
    notify: (notice) => events.push(notice), shell: { refresh: () => events.push('refresh') }
  };
  const { buildingCard, wireDemolition } = new Function(...Object.keys(given), `${parts}\n${lock}\n${tips}\nreturn { buildingCard, wireDemolition };`)(...Object.values(given));
  wireDemolition({ isConnected: true }, at, { name: 'Terra' }, () => events.push('reload'));
  const card = (extra, busy) => buildingCard({ buildingType, currentLevel: 2, nextLevel: 3, demolitionEnabled: true, ...extra }, null, { busy });
  return { card, click, events };
}

test('only built levels with demolition enabled offer removal, even when no upgrade fits', () => {
  const { card } = page();
  assert.doesNotMatch(card({ currentLevel: 0 }), /data-demolish/);
  assert.doesNotMatch(card({ demolitionEnabled: false }), /data-demolish/);
  assert.doesNotMatch(card({ demolitionEnabled: undefined }), /data-demolish/);
  assert.match(card({}), /data-demolish="metalMine".*aria-haspopup="dialog".*Metal mine · 2 → 1/);
  assert.match(card({ quote: {} }), /data-build="metalMine".*data-demolish="metalMine"/);
});

test('server or local work blocks activation and explains why', async () => {
  const { card, click, events } = page({ busy: true });
  for (const html of [card({ demolitionBusy: true }), card({}, true)]) {
    assert.match(html, /data-demolish=.*aria-disabled="true".*data-tip="Wait until/);
  }
  await click();
  assert.deepEqual(events, []);
});

test('declining a warning does not send an order', async () => {
  const { click, events } = page({ confirm: false });
  await click();
  assert.equal(events.length, 1);
  assert.equal(events[0].danger, true);
  assert.match(events[0].title, /Metal mine on Terra from level 2 to 1/);
  assert.match(events[0].text, /immediately.*cannot undo.*recover any resources/);
});

test('confirming twice during one request removes just one level on the selected body', async () => {
  for (const [at, buildingType] of [['/api/planets/9', 'metalMine'], ['/api/moons/5', 'lunarBase']]) {
    const { click, events } = page({ at, buildingType });
    await Promise.all([click(), click()]);
    const { commandId, ...order } = events[1];
    assert.match(commandId, /^[0-9a-f]{32}$/);
    assert.deepEqual(order, { path: at + '/demolish', method: 'POST', buildingType, expectedLevel: 2 });
    assert.match(events[2].text, /is now level 1/);
    assert.deepEqual(events.slice(3), ['refresh', 'reload']);
  }
});

test('a refusal is reported and the level and field counts are reloaded', async () => {
  const { click, events } = page({ error: new Error(texts['refusals.demolition_fields']) });
  await click();
  assert.deepEqual(events.slice(2), [{ tone: 'danger', id: 'order', text: texts['refusals.demolition_fields'] }, 'refresh', 'reload']);
});
