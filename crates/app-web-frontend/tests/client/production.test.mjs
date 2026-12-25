// Per-planet output controls. Run with node --test tests/client/production.test.mjs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (file) => readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'shell', 'forecast'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const parts = ['shared', 'fleet', 'overview'].map((name) => read(`src/client/gameplay/${name}.js`)).join('\n');
const lock = read('src/client/core.js').match(/async function withButtonLock\([\s\S]*?\n {2}\}/)[0];
const values = { metalMine: 0, crystalMine: 10, deuteriumSynthesizer: 20, solarPlant: 70, fusionReactor: 80, solarSatellite: 100 };
const planet = { id: 45, name: 'Terra' };
const path = '/api/planets/45/production-settings';

function page({ staff = false, readError, saveError } = {}) {
  const events = [];
  let submit;
  const dialog = { setAttribute() {}, addEventListener() {}, close() { this.open = false; } };
  const button = { dataset: {}, setAttribute() {}, removeAttribute() {} };
  const fields = {};
  const form = {
    elements: Object.fromEntries(Object.entries(values).map(([name, value]) => [name, { value: String(value) }])),
    addEventListener(_, handler) { submit = () => handler({ preventDefault() {} }); }
  };
  const given = {
    texts, language: 'en-US', numeric: Number, pretty: String, escapeHtml: String, icon: String, signed: String,
    meta: () => staff, RESOURCE_LABELS: { metal: String, crystal: String, deuterium: String }, STOCKS: [],
    thingLink: String, shortNumber: String, jsonBody: JSON.stringify,
    t: (key, values = {}) => texts[key].replace(/\{(\w+)\}/g, (_, name) => String(values[name])),
    document: { createElement: () => dialog, addEventListener() {}, body: { append() {} } },
    $: (selector) => selector === 'form' ? form : selector === 'fieldset' ? fields : button,
    captureApi: async (url, options) => {
      events.push({ url, options });
      return readError ? { ok: false, error: readError } : { ok: true, value: values };
    },
    api: async (url, { method, body }) => {
      events.push({ url, method, ...JSON.parse(body) });
      if (saveError) throw new Error(saveError);
      return values;
    },
    openDialog: () => { dialog.open = true; }, notify: ({ text }) => events.push(text),
    feedback: (_, text) => { if (text) events.push(text); },
    shell: { refresh: () => events.push('refresh') }, reloadView: () => events.push('reload')
  };
  const { openProduction, productionForm, productionPanel } = new Function(...Object.keys(given),
    `${parts}\n${lock}\nreturn { openProduction, productionForm, productionPanel };`)(...Object.values(given));
  const panel = (vacation) => productionPanel({ productionPerHour: {}, productionBreakdown: {}, storageCap: {}, energy: {} }, vacation);
  return { dialog, events, fields, panel, productionForm, submit: () => submit(), open: () => openProduction(planet, { isConnected: true }) };
}

test('each output offers exactly 0–100% by tens and keeps zero distinct from a missing value', async () => {
  const { events, dialog, productionForm, open } = page();
  await open();
  assert.deepEqual(events, [{ url: path, options: { fresh: true } }]);
  assert.match(dialog.innerHTML, /Solar satellite/);
  const selects = [...dialog.innerHTML.matchAll(/<select name="(\w+)".*?>(.*?)<\/select>/g)];
  assert.deepEqual(selects.map(([, key]) => key), Object.keys(values));
  for (const [, key, options] of selects) {
    assert.deepEqual([...options.matchAll(/value="(\d+)"/g)].map(([, n]) => Number(n)), [100, 90, 80, 70, 60, 50, 40, 30, 20, 10, 0]);
    assert.ok(options.includes(`value="${values[key]}" selected`));
  }
  assert.equal(productionForm(planet, {}).match(/value="100" selected/g).length, 6);
});

test('building production controls distinguish zero, vacation and non-producing facilities', () => {
  const source = read('src/client/gameplay/buildings.js');
  const control = new Function('language', 't', 'escapeHtml', 'icon',
    'const document = { addEventListener() {} };' + parts + '\n' + source + '\nreturn buildingOutput;')('en-US', key => texts[key], String, String);
  const render = (key, paused = false) => control(key, key, { values, paused });
  assert.match(render('metal_mine'), /data-output="metalMine".*Adjust production · 0%/);
  assert.match(render('deuterium_synthesizer'), /data-output="deuteriumSynthesizer".*20%/);
  assert.match(render('solar_plant', true), /70%.* disabled/);
  assert.match(render('fusion_reactor'), /80%/);
  assert.match(render('crystal_mine'), /10%/);
  assert.equal(render('metal_storage'), '');
  assert.equal(render('research_lab'), '');
});

test('one save sends all six numeric values and refreshes the overview and resource bar', async () => {
  const { events, dialog, open, submit } = page();
  await open();
  submit();
  submit();
  await new Promise(setImmediate);
  const { commandId, ...order } = events[1];
  assert.match(commandId, /^[0-9a-f]{32}$/);
  assert.deepEqual(order, { url: path, method: 'POST', ...values });
  assert.equal(dialog.open, false);
  assert.deepEqual(events.slice(2), ['Production settings saved for Terra.', 'refresh', 'reload']);
});

test('staff and vacation restrictions, failed reads and refused saves never post defaults', async () => {
  assert.doesNotMatch(page({ staff: true }).panel(false), /adjust-production/);
  assert.match(page().panel(true), /id="adjust-production"[^>]* disabled/);
  const denied = page({ readError: 'Not available' });
  await denied.open();
  assert.equal(denied.events.at(-1), 'Not available');
  assert.ok(!denied.dialog.open);
  const refused = page({ saveError: 'On vacation' });
  await refused.open();
  refused.submit();
  await new Promise(setImmediate);
  assert.equal(refused.events.at(-1), 'On vacation');
  assert.ok(refused.dialog.open);
  assert.ok(!refused.fields.disabled);
});
