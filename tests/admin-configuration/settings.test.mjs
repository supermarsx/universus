import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from './driver.mjs';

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
      FIELD_TYPES: {}, registerView() {}, texts, language, t:key => texts[key], universeOf:scope => scope,
      can:key => ['game:config', 'game:config:features'].includes(key),
      staffApi: async (_, { headers }) => ({ settings: [{
        key:'gameplay.precise_queue_timing', category:'gameplay', editable:true, dataType:'boolean',
        value:'false', defaultValue:'false', minValue:null, maxValue:null, ...headers
      }, {
        key:'gameplay.queue_interval_ms', category:'gameplay', editable:true, dataType:'number', integer:true,
        value:'25', defaultValue:'25', minValue:10, maxValue:250, inherited:!!headers.universeId, ...headers
      }] })
    };
    const game = new Function(...Object.keys(env), source + '\nreturn {readSettings,settingField,mayChangeSetting};')(...Object.values(env));
    for (const scope of [{}, {universeId:3}]) {
      const { settings:[setting, interval] } = await game.readSettings(scope);
      assert.ok(setting.name && game.mayChangeSetting(setting));
      assert.match(setting.description, /250 ms/);
      assert.doesNotMatch(setting.description, /25 ms/);
      assert.ok(interval.name && interval.description && game.mayChangeSetting(interval));
      const field = game.settingField(interval);
      for (const invalid of ['9','251','10.5','2e1']) assert.ok(field.check(invalid));
      for (const valid of ['10','25','39','250']) assert.equal(field.check(valid), '');
      for (const key of ['queue_current','queue_preview','queue_rate','queue_paused']) assert.ok(texts['configuration.settings.' + key]);
      assert.deepEqual(game.settingField(setting).options.map(([value]) => value), ['true','false']);
    }
  }
});

test('queue presets and custom intervals preview active and inactive checks without changing saved values in Chrome', async context => {
  const chrome = await browser();
  context.after(() => chrome.close());
  const tab = await chrome.tab();
  const common = read('src/client/configuration/common.js').split('  function choose(')[0];
  await tab.js(`(()=>{
    const language='en-US', registerView=()=>{}, texts=${read('locales/en-US/configuration.json')}, escapeHtml=String,
       t=(key,args)=>texts[key]?.replace(/\\{(\\w+)\\}/g,(_,name)=>args[name]),
       $=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
    ${common}
    ${source}
    const toggle={key:'gameplay.precise_queue_timing',name:'Precision',dataType:'boolean',value:'false',defaultValue:'false',minValue:null,maxValue:null};
    const interval={key:'gameplay.queue_interval_ms',name:'Interval',dataType:'number',integer:true,value:'50',defaultValue:'50',minValue:10,maxValue:250,universeId:7,inherited:true};
    window.editor=(numeric,on)=>{
      toggle.value=String(on);
      const setting=numeric?interval:toggle;
      document.body.innerHTML=fieldHtml(settingField(setting),setting.value,'edit');
      wireQueueTiming(document,setting.key,toggle,interval);
      return document.body.textContent;
    };
    window.saved=()=>interval.value;
    window.preview=()=>document.querySelector('[data-queue-preview]').textContent;
    window.change=(value,event='input')=>{const el=$('#edit-value'); el.value=value; el.dispatchEvent(new Event(event));return preview()};
  })()`);
  assert.match(await tab.js('editor(true,false)'), /Global value is 50.*Current target · 250 ms/s);
  assert.deepEqual(await tab.js('[...document.querySelectorAll("[data-interval]")].map(b=>b.dataset.interval)'), ['10','25','50','100','250']);
  assert.match(await tab.js('document.querySelector("[data-interval]").click(),preview()'), /250 ms.*10 ms when enabled/);
  assert.equal(await tab.js('document.querySelector("[aria-pressed=true]").dataset.interval'), '10');
  assert.match(await tab.js('editor(true,true),change(40)'), /40 ms.*28 checks/);
  assert.equal(await tab.js('document.querySelector("[aria-pressed=true]")===null'),true);
  assert.match(await tab.js('change(100)'), /100 ms.*12 checks/);
  assert.match(await tab.js('change(10.5)'), /From 10 to 250/);
  assert.match(await tab.js('editor(false,false),change("true","change")'), /50 ms.*20 checks/);
  assert.equal(await tab.js('saved()'),'50');
});

test('scanner policy shows the active mode and keeps every check editable exactly once', () => {
  const panel = new Function('t', 'escapeHtml', 'FIELD_TYPES', 'registerView', source + '\nreturn screeningPanel;')(
    (key, values) => key + (values ? Object.values(values).join('/') : ''), String, {}, () => {});
  for (const [enabled, observe, mode] of [['false','true','disabled'], ['true','true','monitor'], ['true','false','enforce']]) {
    const seen = [];
    const rows = Object.entries({enabled,observe,threshold:'3',window:'90',hold:'600',files:'true',auth_bots:'false'})
      .map(([name,value]) => ({key:'security.scanner_'+name,value}));
    const html = panel(rows, group => {seen.push(...group); return '';});
    assert.ok(html.includes('guard.' + mode));
    assert.equal(html.includes('3/90/600'), mode === 'enforce');
    assert.deepEqual(seen, rows);
  }
});

test('order times use descriptive choices for global defaults and universe overrides in each locale', async () => {
  for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
    const texts = JSON.parse(read(`locales/${language}/configuration.json`));
    const env = {
      FIELD_TYPES: {}, registerView() {}, texts, language, t:key => texts[key], universeOf:scope => scope,
      can:key => ['game:config', 'game:config:economy'].includes(key),
      staffApi: async (_, { headers }) => ({ settings: [{
        key:'buildings.order_end_time', category:'buildings', editable:true, dataType:'string',
        value:'false', defaultValue:'false', minValue:null, maxValue:null, inherited:!!headers.universeId, ...headers
      }] })
    };
    const game = new Function(...Object.keys(env), source + '\nreturn {readSettings,settingField,settingSummary,mayChangeSetting};')(...Object.values(env));
    for (const scope of [{}, {universeId:3}]) {
      const { settings:[setting] } = await game.readSettings(scope);
      assert.ok(setting.name && setting.description && game.mayChangeSetting(setting));
      const field = game.settingField(setting);
      assert.deepEqual(field.options, [['false',texts['configuration.settings.order_duration']],['total',texts['configuration.settings.order_total']],['both',texts['configuration.settings.order_both']],['true',texts['configuration.settings.order_finish']]]);
      assert.ok(field.options.every(([,label]) => label));
      for (const [value,label] of field.options) assert.equal(game.settingSummary({...setting,value}), label);
    }
  }
});
