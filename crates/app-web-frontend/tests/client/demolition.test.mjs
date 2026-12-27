// The same building cards serve planets and moons, including when a full
// location offers no upgrades. Run with node --test tests/client/demolition.test.mjs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'refusals', 'forecast', 'tooltips'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const parts = ['shared', 'fleet', 'buildings', 'moons'].map((part) => read(`src/client/gameplay/${part}.js`)).join('\n');
const lock = read('src/client/core.js').match(/async function withButtonLock\([\s\S]*?\n {2}\}/)[0];
const tips = read('src/client/tooltip.js').match(/^  const (?:tipText|refusal) = .*$/gm).join('\n');

function page({ at = '/api/planets/9', buildingType = 'metalMine', confirm = true, busy = false, energy = null, error } = {}) {
  const events = [];
  let click;
  const button = {
    dataset: { demolish: buildingType, from: '2', seconds: '83' },
    getAttribute(key) { return this[key]; }, setAttribute(key, value) { this[key] = value; }, removeAttribute(key) { delete this[key]; },
    addEventListener(_, handler) { click = handler; }, 'aria-disabled': busy ? 'true' : null
  };
  const given = {
    document: { addEventListener() {} }, language: 'en-US', numeric: Number, pretty: String, texts, escapeHtml: String, icon: String,
    t: (key, values = {}) => texts[key].replace(/\{(\w+)\}/g, (_, name) => String(values[name])),
    MINE_OF: { metal_mine: 'metal' }, RESOURCE_LABELS: { metal: () => 'Metal', energy: () => 'Energy' },
    formatNumber: String, signed: n => n > 0 ? '+' + n : String(n), tipWord: html => html, orderTip: () => '',
    formatDuration: (seconds) => seconds + 's', art: { html: () => '' }, thingLink: String, energyLines: () => '', costList: () => '',
    $$: (selector) => selector === '[data-demolish]' ? [button] : [],
    confirmAction: async (options) => { events.push(options); return confirm; },
    jsonBody: JSON.stringify,
    api: async (path, { method, body }) => { events.push({ path, method, ...JSON.parse(body) }); if (error) throw error; return { buildingType, level: 1, queueId: 7, isDemolition: true, finishesInSeconds: 81 }; },
    notify: (notice) => events.push(notice), shell: { refresh: () => events.push('refresh') }
  };
  const { buildingCard, wireDemolition, buildingQueueItem } = new Function(...Object.keys(given), `${parts}\n${lock}\n${tips}\nreturn { buildingCard, wireDemolition, buildingQueueItem };`)(...Object.values(given));
  wireDemolition({ isConnected: true }, at, { name: 'Terra' }, () => events.push('reload'));
  const card = (extra, busy, demolishing, nodes) => buildingCard({ buildingType, currentLevel: 2, nextLevel: 3, demolitionEnabled: true, demolitionSeconds: 83, ...extra }, null, { busy, demolishing, energy, nodes });
  return { card, click, events, buildingQueueItem };
}

test('forecasts sit beside the timer with named tooltips and a signed deficit', () => {
  const { card } = page({ energy: {
    net: 1, mines: [{ building: 'metal_mine', perHour: 637 }],
    nextLevels: [{ building: 'metal_mine', gain: 50, net: -46 }]
  } });
  const result = card({ quote: { timeSeconds: 30 } });
  assert.match(result, /order-line with-forecasts.*order-time.*30s.*forecast-badge.*637 → 687.*forecast-badge is-deficit.*\+1 → -46/);
  assert.match(result, /data-tip="Metal an hour now · 637 → 687"/);
  assert.match(result, /data-tip="Energy · \+1 → -46"/);
  assert.doesNotMatch(card({}), /forecast-badge/);
  assert.doesNotMatch(page().card({ quote: { timeSeconds: 30 } }), /forecast-badge/);
});

test('only built levels with demolition enabled offer removal, even when no upgrade fits', () => {
  const { card } = page();
  assert.doesNotMatch(card({ currentLevel: 0 }), /data-demolish/);
  assert.doesNotMatch(card({ demolitionEnabled: false }), /data-demolish/);
  assert.doesNotMatch(card({ demolitionEnabled: undefined }), /data-demolish/);
  assert.doesNotMatch(card({ demolitionSeconds: undefined }), /data-demolish/, 'old instant endpoint');
  assert.match(card({}), /class="building-actions".*disabled>Locked.*data-demolish=/);
  assert.match(card({}), /data-demolish="metalMine".*aria-haspopup="dialog".*Metal mine · 2 → 1 · 83s.*>demolish<\/button>/);
  assert.match(card({ quote: {} }), /data-build="metalMine".*data-demolish="metalMine"/);
});

test('local and linked facility locks stay focusable and clear when the catalogue refreshes', () => {
  for (const [buildingType, hint] of [['researchLab', 'The laboratory is busy.'], ['shipyard', 'Shipyard is in use']]) {
    const { card } = page({ buildingType });
    const upgrade = item => card({ quote: { timeSeconds: 30 }, demolitionBusy: true, ...item })
      .match(/<button[^>]+data-build="[^"]+"[^>]*>/)[0];
    const locked = upgrade({ upgradeBusy: true });
    assert.match(locked, /data-queue-busy aria-disabled="true" data-tip-refused/);
    assert.ok(locked.includes(hint), locked);
    const noQuote = card({ upgradeBusy: true, demolitionEnabled: false });
    assert.ok(noQuote.includes(hint));
    assert.doesNotMatch(noQuote, /data-build=/);
    assert.doesNotMatch(locked, / disabled[ >]/);
    assert.doesNotMatch(upgrade({ upgradeBusy: false }), /aria-disabled|data-queue-busy/);
    assert.doesNotMatch(upgrade({}), /aria-disabled|data-queue-busy/);
  }
  assert.doesNotMatch(page().card({ quote: {}, demolitionBusy: true }), /data-build="metalMine" data-queue-busy/);
});

test('tree precedes level in the header while build and demolition stay in the footer', () => {
  const html = page().card({ quote: {} }, false, false, new Map([['metal_mine', { requirements: [] }]]));
  assert.match(html, /class="order-head".*data-building-tree.*class="level-chip".*class="order-about".*class="order-pay".*class="order-action building-tools".*data-build="metalMine".*data-demolish=/s);
  assert.equal(html.split('data-build=').length, 2);
});

test('server or local work blocks activation and explains why', async () => {
  const { card, click, events } = page({ busy: true });
  for (const html of [card({ demolitionBusy: true }), card({}, true)]) {
    assert.match(html, /data-demolish=.*aria-disabled="true".*data-tip="Wait until/);
  }
  for (const currentLevel of [0, 1]) {
    assert.match(card({ currentLevel, quote: {} }, true, true), /data-build="metalMine" data-queue-busy aria-disabled="true"/);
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
  assert.match(events[0].text, /83s.*cancel.*permanently.*no resources returned/);
});

test('confirming twice during one request queues just one level on the selected body', async () => {
  for (const [at, buildingType] of [['/api/planets/9', 'metalMine'], ['/api/moons/5', 'lunarBase']]) {
    const { click, events } = page({ at, buildingType });
    await Promise.all([click(), click()]);
    const { commandId, ...order } = events[1];
    assert.match(commandId, /^[0-9a-f]{32}$/);
    assert.deepEqual(order, { path: at + '/demolish', method: 'POST', buildingType, expectedLevel: 2 });
    assert.match(events[2].text, /will drop to level 1 in 81s/);
    assert.deepEqual(events.slice(3), ['refresh', 'reload']);
  }
});

test('a refusal is reported and the level and field counts are reloaded', async () => {
  const { click, events } = page({ error: new Error(texts['refusals.demolition_fields']) });
  await click();
  assert.deepEqual(events.slice(2), [{ tone: 'danger', id: 'order', text: texts['refusals.demolition_fields'] }, 'refresh', 'reload']);
});

test('planet and moon demolition queues show the remaining level and allow cancellation', () => {
  const { buildingQueueItem } = page();
  const common = { status: 'queued', isDemolition: true, finishesInSeconds: 47, levelTarget: 0 };
  for (const order of [{ queueId: '23', buildingType: 'metalMine' }, { orderId: '23', itemType: 'lunarBase' }]) {
    const row = buildingQueueItem({ ...common, ...order });
    assert.match(row.title, /Reducing (Metal mine|Lunar base) to level 0/);
    assert.match(row.detail, /keep the current level/);
    assert.match(row.action, /data-cancel="23" data-cancel-demolition/);
    assert.equal(row.remaining, 47);
    const upgrade = buildingQueueItem({ ...common, ...order, isDemolition: false, status: 'waiting' });
    assert.doesNotMatch(upgrade.action, /data-cancel-demolition/);
    assert.equal(upgrade.remaining, null);
  }
});
