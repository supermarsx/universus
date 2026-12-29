import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL(`../../crates/app-admin-web/${file}`, import.meta.url), 'utf8');
const source = 'const FIELD_TYPES = {};\n' + read('src/client/configuration/game.js') + '\n' +
  read('src/client/configuration/player_events.js');
const rows = [
  { id: 3, name: 'First', state: 'online', registrationOpen: true, speed: 3, launchAt: null },
  { id: 8, name: 'Second <b>', state: 'maintenance', speed: 1, shardId: 'west' },
  { id: 9, name: 'Merged', state: 'closed', mergedInto: 3 }
];

test('notice picker searches one universe and shard and adds player IDs only once', async t => {
  const b = await browser();
  t.after(() => b.close());
  const p = await b.tab();
  await p.js(`(() => {
    const $ = (selector, root) => root.querySelector(selector);
    const registerView = () => {}, t = key => key, can = permission => permission === 'user:read';
    const escapeHtml = String, shardOf = row => row.shardId, fieldError = () => {};
    const staffApi = async (path, { headers }) => {
      window.sent = [path, headers];
      return { players: [
        { id: 11, universeId: 8, username: 'June <b>' },
        { id: 21, universeId: 3, username: 'June' },
        { id: 22, universeId: 8, username: 'June', isBot: true }
      ] };
    };
    ${source}
    document.body.innerHTML = '<dialog open><textarea id="edit-playerIds">9</textarea></dialog>';
    wireNoticeSearch(document.querySelector('dialog'), { id: 8, shardId: 'west' });
    document.querySelector('#notice-search').value = 'June';
    document.querySelector('[data-find-player]').click();
  })()`);
  assert.deepEqual(await p.js('window.sent'), ['/api/admin/users?universeId=8&search=June&bot=false&limit=10', 'west']);
  assert.equal(await p.js('document.querySelectorAll("[data-players] button").length'), 1);
  assert.equal(await p.js('document.querySelector("[data-players] button").textContent'), '+ June <b> · #11');
  await p.js('document.querySelector("[data-players] button").click()');
  await p.js('document.querySelector("[data-players] button").click()');
  assert.equal(await p.js('document.querySelector("#edit-playerIds").value'), '9, 11');
});

function render(search, language = 'en-US', viewName = 'universes', overrides = {}) {
  const texts = { ...JSON.parse(read(`locales/${language}/configuration.json`)), ...JSON.parse(read(`locales/${language}/people.json`)) };
  const root = {};
  const panel = {};
  const helpers = {
    apiPrefix: '/staff', staffAddress: () => ({searchParams:new URLSearchParams(search)}), language,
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
    shardOf: row => row.shardId, changeSomething: options => options,
    ...overrides
  };
  new Function(...Object.keys(helpers), source)(...Object.values(helpers));
  root.view(root);
  root.panel = panel;
  return root;
}

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
  test(`${language} notices directory excludes merged worlds and scopes public announcements`, () => {
    const list = render('', language, 'player-notices');
    assert.match(list.innerHTML, /staff\/player-notices\?universe=8/);
    assert.doesNotMatch(list.innerHTML, /universe=9|Second <b>/);
    const unknown = render('?universe=9', language, 'player-notices');
    assert.match(unknown.innerHTML, /role="alert"/);
    assert.doesNotMatch(unknown.innerHTML, /action:/);
    const world = render('?universe=8', language, 'player-notices');
    assert.match(world.innerHTML, /action:announce:8/);
    assert.equal(world.actions.announce('3'), undefined);
    assert.equal(world.actions.publish('3'), undefined);
    const change = world.actions.announce('8');
    assert.equal(change.shard, 'west');
    assert.deepEqual(change.request({text:{}}), {path:'/api/admin/universes/8',method:'PATCH',body:{change:'announcement',text:{}}});
    const editor = render('?id=8', language);
    assert.match(editor.innerHTML, /player-notices\?universe=8/);
    assert.doesNotMatch(editor.innerHTML, /action:(publish|announce)/);
  });
  test(`${language} private notices use a deliberate audience and the selected universe only`, () => {
    const text = { 'en-US': 'Reserved <script>', 'fr-FR': 'Réservé <i>' };
    const notice = { id: 17, text, playerIds: [9,20], mode: 'fixed', createdAt: 123 };
    const setup = notices => render('?universe=8', language, 'player-notices', {
      loadPanel: (_, read, show) => show([{ ...rows[1], notices }])
    });
    const page = setup([notice]);
    assert.match(page.innerHTML, /action:withdraw:8:17/);
    assert.match(page.innerHTML, /action:publish:8/);
    assert.match(page.innerHTML, /9, 20/);
    assert.doesNotMatch(page.innerHTML, /<script>|<i>/);
    const editor = page.actions.publish('8');
    assert.equal(editor.shard, 'west');
    assert.equal(editor.values.audience, undefined);
    assert.equal(editor.fields.find(f => f.name === 'text').type, 'texts');
    assert.equal(editor.fields.find(f => f.name === 'mode').options.length, 3);
    for (const mode of ['feed', 'dismissible', 'fixed']) {
      const request = editor.request({ text, mode, audience: 'ids', playerIds: '9, 20' });
      assert.deepEqual(request, { path: '/api/admin/universes/8', method: 'PATCH',
        body: { change: 'publish', text, mode, playerIds: [9,20] } });
      assert.deepEqual(editor.request({ text, mode, audience: 'all', playerIds: '9' }).body.playerIds, []);
      for (const playerIds of ['', '9 9', '0', '-1', '12345678910', Array.from({length:101},(_,i)=>i+1).join(',')]) {
        assert.throws(() => editor.request({ text, mode, audience: 'ids', playerIds }));
      }
    }
    assert.throws(() => editor.request({ text, mode: 'feed' }));
    assert.equal(page.actions.withdraw('8:2'), undefined);
    const withdrawal = page.actions.withdraw('8:17');
    assert.equal(withdrawal.shard, 'west');
    assert.deepEqual(withdrawal.request(), { path: '/api/admin/universes/8', method: 'PATCH', body: { change: 'withdraw', noticeId: 17 } });
    const full = setup(Array(20).fill(notice));
    assert.doesNotMatch(full.innerHTML, /action:publish/);
    assert.equal(full.actions.publish('8'), undefined);
  });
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
  test(`${language} a seasonal universe publishes a future ladder on its own shard after review`, async () => {
    const world = { ...rows[1], players: 0, paidBoosts: 'no_packs' };
    const future = Math.floor(Date.now() / 1000) + 3600;
    const ladder = { id: 20, state: 'scheduled', name: 'Spring <b>', category: 'total', basis: 'score',
      startsAtUnix: future, endsAtUnix: future + 3600, rewards: [{ toRank: 3, darkMatter: 50, cosmetic: 'x<i>' }] };
    const setup = (changes = {}, permitted = true) => render('?id=8', language, 'universes', {
      can: () => permitted, scoreName: String, loadPanel: (_, read, show) => show([{ ...world, ...changes }]),
      staffApi: async (route, options) => {
        assert.equal(route, '/api/admin/seasons/8');
        assert.equal(options.headers, 'west');
        return { seasons: [ladder, { ...ladder, id: 21, state: 'cancelled' },
          { ...ladder, id: 22, startsAtUnix: 1 }, { ...ladder, id: 23, final: true }] };
      }
    });
    const page = setup();
    assert.match(page.innerHTML, /action:season:8/);
    assert.match(page.innerHTML, /\/staff\/seasons\?universe=8/);
    assert.match(page.innerHTML, /\/settings\?universe=8&amp;tab=gameplay/);
    const change = await page.actions.season('8');
    assert.equal(change.shard, 'west');
    assert.deepEqual(change.fields[0].options.map(([id]) => id), [20]);
    assert.deepEqual([change.values.price, change.fields[1].min, change.fields[1].max], [0,0,50000]);
    const values = { ladderId: 20, price: 250 };
    assert.doesNotMatch(change.preview(values), /<b>|<i>/);
    assert.match(change.preview(values), /Spring &lt;b>/);
    assert.deepEqual(change.request(values), { path: '/api/admin/universes/8', method: 'PATCH', body: { change: 'season', ...values } });
    const linked = setup({ season: { ...ladder, price: 0, ended: true } });
    assert.doesNotMatch(linked.innerHTML, /action:(season|speed|seed):8/);
    assert.equal(linked.actions.access('8').fields[0].fixed, true);
    for (const blocked of [setup({ players: 1 }), setup({ state: 'closed' }), setup({}, false)]) {
      assert.doesNotMatch(blocked.innerHTML, /action:season:/);
      assert.equal(await blocked.actions.season('8'), undefined);
    }
    const texts = JSON.parse(read(`locales/${language}/configuration.json`));
    const field = new Function('registerView', 't', 'texts', source + '\nreturn settingField;')(() => {}, key => texts[key], texts);
    const options = field({ key: 'gameplay.paid_boosts', value: 'none', defaultValue: 'all', minValue: null, maxValue: null }).options;
    assert.deepEqual(options.map(([value]) => value), ['none', 'officers', 'boosters', 'no_packs', 'all']);
    assert.ok(options.every(([, label]) => label));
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
