// Per-planet output controls. Run with node --test tests/client/production.test.mjs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (file) => readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'shell', 'forecast'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const parts = ['shared', 'fleet', 'overview'].map((name) => read(`src/client/gameplay/${name}.js`)).join('\n');
const lock = read('src/client/core.js').match(/async function withButtonLock\([\s\S]*?\n {2}\}/)[0];
const values = { metalMine: 0, crystalMine: 10, deuteriumSynthesizer: 20, solarPlant: 70, fusionReactor: 80, solarSatellite: 100 };
const planet = { id: 45, name: 'Terra', buildings: { metalMine: 2, crystalMine: 3, deuteriumSynthesizer: 1, solarPlant: 1, fusionReactor: 1 }, ships: { solarSatellite: 2 } };
const path = '/api/planets/45/production-settings';

function page({ staff = false, readError, saveError, preview, colony = planet } = {}) {
  const events = [];
  let submit, change;
  const controls = {};
  const dialog = { setAttribute() {}, addEventListener() {}, close() { this.open = false; } };
  const button = { dataset: {}, setAttribute() {}, removeAttribute() {} };
  const fields = {};
  const form = {
    elements: Object.fromEntries(Object.entries(values).map(([name, value]) => [name, { value: String(value) }])),
    addEventListener(type, handler) {
      if (type === 'change') change = handler;
      if (type === 'submit') submit = () => handler({ preventDefault() {} });
    }
  };
  const given = {
    texts, language: 'en-US', numeric: Number, pretty: String, escapeHtml: String, icon: String, signed: String,
    meta: () => staff, RESOURCE_LABELS: { metal: String, crystal: String, deuterium: String }, STOCKS: [],
    thingLink: String, shortNumber: String, jsonBody: JSON.stringify,
    t: (key, values = {}) => texts[key].replace(/\{(\w+)\}/g, (_, name) => String(values[name])),
    document: { createElement: () => dialog, addEventListener() {}, body: { append() {} } },
    $: (selector) => selector === '[data-balance]' && !dialog.innerHTML.includes('data-balance') ? null : selector === 'form' ? form : selector === 'fieldset' ? fields :
      controls[selector] ??= { ...button, addEventListener(type, fn) { this[type] = fn; } },
    captureApi: async (url, options) => {
      if (url.endsWith('/production-preview')) {
        const { autoBalance, ...settings } = JSON.parse(options.body);
        if (preview) return preview(autoBalance, settings);
        if (autoBalance) settings.crystalMine = 60;
        return { ok: true, value: { settings, energy: { net: 5, demand: 5, supply: 10 }, productionPerHour: { metal: 4, crystal: 3, deuterium: 2 } } };
      }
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
    shell: { refresh: () => events.push('refresh') }, loadBuildings: () => events.push('buildings updated')
  };
  const { openProduction, productionForm, productionPanel, builtOutputs } = new Function(...Object.keys(given),
    `${parts}\n${lock}\nreturn { openProduction, productionForm, productionPanel, builtOutputs };`)(...Object.values(given));
  for (const key of Object.keys(form.elements)) if (!builtOutputs(colony).includes(key)) delete form.elements[key];
  const panel = (vacation) => productionPanel({ productionPerHour: {}, productionBreakdown: {}, storageCap: {}, energy: {} }, vacation, colony);
  const opener = { isConnected: true, closest: () => ({ isConnected: true, dataset: { view: 'buildings' } }) };
  return { dialog, events, fields, controls, form, change: () => change(), panel, productionForm, submit: () => submit(), open: () => openProduction(colony, opener) };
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

test('only existing producers are editable and every preview and save retains dormant percentages', async () => {
  const colony = { ...planet, buildings: { crystalMine: 2, metalMine: 0, solarPlant: 1 }, ships: { solarSatellite: 0 } };
  const previews = [];
  const { dialog, open, controls, form, submit, events } = page({ colony, preview: async (autoBalance, values) => {
    previews.push({ ...values });
    const settings = autoBalance ? { ...values, crystalMine: 60, metalMine: 100 } : values;
    return { ok: true, value: { settings, energy: { net: 5, demand: 5, supply: 10 }, productionPerHour: { metal: 4, crystal: 3, deuterium: 2 } } };
  } });
  await open();
  assert.deepEqual([...dialog.innerHTML.matchAll(/<select name="(\w+)"/g)].map(m => m[1]), ['crystalMine', 'solarPlant']);
  controls['[data-full]'].click();
  assert.equal(form.elements.crystalMine.value, '100');
  controls['[data-reset]'].click();
  controls['[data-balance]'].click();
  await new Promise(setImmediate);
  assert.equal(form.elements.crystalMine.value, '60');
  assert.deepEqual(previews.at(-1), { ...values, crystalMine: 60 });
  for (const snapshot of previews) {
    assert.equal(snapshot.metalMine, 0);
    assert.equal(snapshot.fusionReactor, 80);
    assert.equal(snapshot.deuteriumSynthesizer, 20);
  }
  submit();
  await new Promise(setImmediate);
  const { commandId, ...order } = events[1];
  assert.deepEqual(order, { url: path, method: 'POST', ...values, crystalMine: 60 });
});

test('satellites without mines do not offer auto balance and an empty planet has no adjuster', async () => {
  const empty = { ...planet, buildings: { metalStorage: 4 }, ships: {} };
  const none = page({ colony: empty });
  assert.doesNotMatch(none.panel(false), /adjust-production/);
  await none.open();
  assert.deepEqual(none.events, []);
  const solar = page({ colony: { ...empty, ships: { solarSatellite: 1 } } });
  await solar.open();
  assert.match(solar.dialog.innerHTML, /name="solarSatellite"/);
  assert.doesNotMatch(solar.dialog.innerHTML, /data-balance|name="metalMine"/);
  solar.form.elements.solarSatellite.value = '30';
  solar.submit();
  await new Promise(setImmediate);
  assert.equal(solar.events[1].solarSatellite, 30);
  assert.equal(solar.events[1].metalMine, 0);
});

test('building production controls distinguish zero, vacation and non-producing facilities', () => {
  const source = read('src/client/gameplay/buildings.js');
  const control = new Function('language', 't', 'escapeHtml', 'icon', 'tipText',
    'const document = { addEventListener() {} };' + parts + '\n' + source + '\nreturn buildingOutput;')('en-US', key => texts[key], String, String, () => '');
  const render = (key, paused = false) => control(key, key, { values, paused, visible: Object.keys(values) });
  assert.equal(control('metal_mine', 'Metal', { values, visible: ['solarPlant'] }), '');
  assert.match(render('metal_mine'), /data-output="metalMine".*Adjust production · 0%/);
  assert.match(render('deuterium_synthesizer'), /data-output="deuteriumSynthesizer".*20%/);
  assert.match(render('solar_plant', true), /70%.* disabled/);
  assert.match(render('fusion_reactor'), /80%/);
  assert.match(render('crystal_mine'), /10%/);
  assert.equal(render('metal_storage'), '');
  assert.equal(render('research_lab'), '');
});

test('balance previews changes without saving, full and reset restore the exact percentages', async () => {
  const { open, events, controls, form } = page();
  await open();
  controls['[data-balance]'].click();
  await new Promise(setImmediate);
  assert.equal(form.elements.crystalMine.value, '60');
  assert.match(controls['[data-estimate]'].innerHTML, /Spare energy/);
  controls['[data-full]'].click();
  assert.equal(form.elements.metalMine.value, '100');
  controls['[data-reset]'].click();
  assert.equal(form.elements.metalMine.value, '0');
  assert.equal(form.elements.crystalMine.value, '10');
  assert.equal(events.length, 1);
});

test('a late balance cannot overwrite manual edits and preview failures allow manual saving', async () => {
  let finish;
  const { open, controls, form, change, submit, events } = page({
    preview: auto => auto ? new Promise(resolve => { finish = resolve; }) : { ok: false }
  });
  await open();
  assert.match(controls['[data-result]'].textContent, /unavailable/);
  controls['[data-balance]'].click();
  submit();
  assert.equal(events.length, 1);
  form.elements.metalMine.value = '40';
  change();
  finish({ ok: true, value: { settings: values } });
  await new Promise(setImmediate);
  submit();
  await new Promise(setImmediate);
  assert.equal(events[1].metalMine, 40);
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
  assert.deepEqual(events.slice(2), ['Production settings saved for Terra.', 'refresh', 'buildings updated']);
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
