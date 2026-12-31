import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL(`../../crates/app-admin-web/${file}`, import.meta.url), 'utf8');
const source = read('src/client/configuration/game.js');
const groups = ['resources', 'buildings', 'acs', 'universe', 'legal', 'custom'];
const categories = groups.map(category => ({ category, displayName: category, settings: 1 }));
const settings = [
  { category: 'resources', name: 'Metal bonus', key: 'resources.metal_multiplier', description: 'Production' },
  { category: 'acs', name: 'D\u00e9fense <b>', key: 'fleet.acs_holding', description: 'Allied ships', value: 'value123' },
  { category: 'legal', name: 'Operator', key: 'legal.operator', secret: true, value: 'secret345' },
  { category: 'absent', name: 'Outside', key: 'missing.key' }
];

function view(language, universe) {
  const texts = JSON.parse(read(`locales/${language}/configuration.json`));
  const controls = new Map();
  const element = selector => {
    if (!controls.has(selector)) controls.set(selector, { addEventListener(name, fn) { this[name] = fn; } });
    return controls.get(selector);
  };
  const location = new URL('https://game.test/settings?tab=acs' + (universe ? '&universe=3' : ''));
  const root = {};
  const helpers = {
    FIELD_TYPES: {},
    registerView() {}, $: element, location, finish() {},
    t: key => { assert.ok(texts[key], key); return texts[key]; },
    escapeHtml: text => String(text).replaceAll('<', '&lt;'),
    staffAddress: () => new URL(location.href), replaceStaffAddress: url => { location.href = url.href; },
    tabbedView: (_, __, tabs, query) => { root.tabs = tabs.map(tab => tab.name); root.query = query; }
  };
  const browse = new Function(...Object.keys(helpers), source + '\nreturn browseSettings;')(...Object.values(helpers));
  browse(root, categories, settings, universe, universe ? { universeId: 3 } : {});
  const search = element('#settings-search');
  const results = element('#settings-results');
  return { root, search, location, picker: element('#settings-group'), find(value) {
    search.value = value;
    search.input();
    return results.innerHTML;
  } };
}

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
  test(`${language} search crosses topics, keeps the universe and never includes values`, () => {
    const { picker, root, find, search, location } = view(language, { id: 3 });
    assert.equal(picker.value, 'conflict');
    assert.deepEqual(root.tabs, ['acs']);
    assert.match(find('defense allied'), /&lt;b>/);
    assert.equal(find('secret345'), '');
    assert.equal(find('value123'), '');
    assert.equal(find('outside'), '');
    assert.match(find('metal.multiplier'), /Metal bonus/);
    search.keydown({ key: 'Enter', preventDefault() {} });
    assert.equal(picker.value, 'growth');
    assert.deepEqual(root.tabs, ['resources', 'buildings']);
    assert.equal(location.searchParams.get('tab'), 'resources');
    assert.equal(location.searchParams.get('universe'), '3');
    assert.deepEqual(root.query, { universe: 3 });
    assert.equal(search.value, '');
  });
}

test('global history and future categories stay accessible', () => {
  const { root, picker } = view('en-US', null);
  picker.value = 'other';
  picker.change();
  assert.deepEqual(root.tabs, ['custom', 'recent']);
  assert.deepEqual(root.query, {});
});

test('precise queue timing is a localized gameplay switch in the platform and universe editors', async () => {
  for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
    const texts = JSON.parse(read(`locales/${language}/configuration.json`));
    const env = {
      FIELD_TYPES: {}, registerView() {}, texts, t:key => texts[key], universeOf:scope => scope,
      can:key => ['game:config', 'game:config:features'].includes(key),
      staffApi: async (_, { headers }) => ({ settings: [{
        key:'gameplay.precise_queue_timing', category:'gameplay', editable:true, dataType:'boolean',
        value:'false', defaultValue:'false', minValue:null, maxValue:null, ...headers
      }] })
    };
    const game = new Function(...Object.keys(env), source + '\nreturn {readSettings,settingField,mayChangeSetting};')(...Object.values(env));
    for (const scope of [{}, {universeId:3}]) {
      const { settings:[setting] } = await game.readSettings(scope);
      assert.ok(setting.name && game.mayChangeSetting(setting));
      assert.match(setting.description, /25 ms.*250 ms/);
      assert.deepEqual(game.settingField(setting).options.map(([value]) => value), ['true','false']);
    }
  }
});
