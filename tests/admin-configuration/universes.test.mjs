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

function render(search, language = 'en-US') {
  const texts = JSON.parse(read(`locales/${language}/configuration.json`));
  const root = {};
  const helpers = {
    apiPrefix: '/staff', location: { search }, language,
    t: key => { assert.ok(texts[key], key); return texts[key]; },
    registerView: (name, view) => { if (name === 'universes') root.view = view; },
    tabbedView: (root, title, tabs) => tabs[0].load(root),
    loadPanel: (target, read, show) => show(rows),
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
  return root;
}

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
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
