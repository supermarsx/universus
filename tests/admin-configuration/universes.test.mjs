import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL(`../../crates/app-admin-web/${file}`, import.meta.url), 'utf8');
const source = read('src/client/configuration/game.js');
const rows = [
  { id: 3, name: 'First', state: 'online', registrationOpen: true, speed: 3, launchAt: null },
  { id: 8, name: 'Second <b>', state: 'maintenance', speed: 1, shardId: 'west' },
  { id: 9, name: 'Merged', state: 'closed', mergedInto: 3 }
];

function render(search, language = 'en-US', viewName = 'universes') {
  const texts = { ...JSON.parse(read(`locales/${language}/configuration.json`)), ...JSON.parse(read(`locales/${language}/people.json`)) };
  const root = {};
  const panel = {};
  const helpers = {
    apiPrefix: '/staff', location: { search }, language,
    t: key => { assert.ok(texts[key], key); return texts[key]; },
    registerView: (name, view) => { if (name === viewName) root.view = view; },
    tabbedView: (root, title, tabs) => tabs[0].load(root),
    loadPanel: (target, read, show) => show(target === panel ? {
      announcement: 'Welcome <i>', approvalRequired: true, launchAt: null, preregistrationOpen: false, registrationOpen: true,
      requests: [{ id: 45, status: 'pending', username: 'June', createdAt: 123 }, { id: 47, status: 'approved', username: 'Sam', createdAt: 456 }]
    } : rows),
    $: () => panel, actions: (...buttons) => buttons.join(''), formatDateTime: String,
    escapeHtml: value => String(value).replaceAll('<', '&lt;'),
    tipWord: String, statusChip: String, tipText: String, fromUnits: String, formatNumber: String,
    facts: entries => entries.join(''), section: (name, body, options = {}) => name + body + (options.action || ''),
    dataTable: ({ rows, columns }) => rows.flatMap(row => columns.map(column => (column.html || column.value)(row))).join(''),
    actButton: (action, id) => `action:${action}:${id}`, showValue: String, can: () => true,
    wireActions: (target, actions) => { target.actions = actions; },
    shardOf: row => row.shardId, changeSomething: options => options
  };
  new Function(...Object.keys(helpers), source)(...Object.values(helpers));
  root.view(root);
  root.panel = panel;
  return root;
}

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
  test(`${language} new universes default to closed registration and omit an automatic seed`, () => {
    const texts = JSON.parse(read(`locales/${language}/configuration.json`));
    const make = new Function('registerView', 't', 'suggestedShard', 'shardOf', 'escapeHtml',
      `${source}\nreturn universeCreation;`)(() => {}, key => { assert.ok(texts[key], key); return texts[key]; },
      () => 'east', row => row.shardId, String);
    const wizard = make([{ shardId: 'west', takesUniverses: false }, { shardId: 'east', takesUniverses: true }]);
    assert.deepEqual(wizard.values, { registrationOpen: false, speed: 1, shardId: 'east' });
    assert.deepEqual(wizard.fields.find(field => field.name === 'shardId').options.map(([id]) => id), ['east']);
    assert.deepEqual(wizard.request({ ...wizard.values, name: 'Atlas', seed: null }), {
      path: '/api/admin/universes', on: 'east', body: { name: 'Atlas', speed: 1, registrationOpen: false }
    });
    const single = make([{ shardId: 'east', takesUniverses: true }]);
    assert.deepEqual(single.request({ ...single.values, name: 'Atlas', seed: 0 }), {
      path: '/api/admin/universes', body: { name: 'Atlas', speed: 1, seed: 0, registrationOpen: false }
    });
  });
  test(`${language} registration review targets pending accounts on the chosen world's server`, () => {
    const { panel } = render('?universe=8', language, 'registrations');
    assert.match(panel.innerHTML, /action:approve:45/);
    assert.doesNotMatch(panel.innerHTML, /action:approve:47|<i>/);
    for (const action of ['approve', 'reject']) {
      const decision = panel.actions[action]('45');
      assert.equal(decision.shard, 'west');
      assert.deepEqual(decision.request(), { path: '/api/admin/universes/8/registrations', method: 'POST', body: { action, userId: 45 } });
      assert.equal(panel.actions[action]('47'), undefined);
    }
    const edit = panel.actions['registration-settings']();
    assert.equal(edit.fields.find(field => field.name === 'preregistrationOpen').fixed, true);
    assert.equal(edit.request({ ...edit.values, announcement: null }).body.announcement, '');
    assert.equal(render('?universe=9', language, 'registrations').panel.actions, undefined);
  });
  test(`${language} universe list and direct editor stay separate`, () => {
    const list = render('?tab=list', language);
    assert.match(list.innerHTML, /href="\/staff\/universes\?id=8"/);
    assert.doesNotMatch(list.innerHTML, /action:rename|<b>/);
    const page = render('?id=8', language);
    assert.match(page.innerHTML, /action:rename:8/);
    assert.match(page.innerHTML, /\/staff\/registrations\?universe=8/);
    assert.doesNotMatch(page.innerHTML, /action:rename:3|action:rename:9/);
    const rename = page.actions.rename('8');
    assert.equal(rename.shard, 'west');
    assert.ok(rename.fields[0].check('ab'));
    assert.deepEqual(rename.request({ name: 'Atlas' }), {
      path: '/api/admin/universes/8', method: 'PATCH', body: { change: 'rename', name: 'Atlas' }
    });
    for (const id of ['9', '', 'missing']) assert.doesNotMatch(render(`?id=${id}`, language).innerHTML, /action:|data-act="create"/);
  });
}
