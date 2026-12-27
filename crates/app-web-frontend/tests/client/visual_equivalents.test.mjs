// A11-010. Exercise the real renderers with the graphical layers disabled.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8').replaceAll('\r\n', '\n');
const texts = Object.assign({}, ...['gameplay', 'shell', 'social'].map(file => JSON.parse(read('locales/en-US/' + file + '.json'))));
const t = (key, values = {}) => {
  const pattern = texts[key];
  assert.ok(pattern, key);
  return (typeof pattern === 'string' ? pattern : pattern[values.count === 1 ? 'one' : 'other'])
    .replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
};

function setup(extra = {}) {
  const nodes = {};
  const $ = key => nodes[key] ??= {
    dataset: {}, value: '1', events: {}, attrs: {},
    addEventListener(type, cb) { this.events[type] = cb; },
    setAttribute(name, value) { this.attrs[name] = value; },
    focus() { this.focused = true; }, click() { this.clicked = true; }
  };
  const ctx = {
    $, $$: () => [], language: 'en-US', t, texts, pretty: String,
    formatNumber: String, formatCompact: number => Math.round(number / 1000) + 'k',
    numeric: value => Number(value) || 0, icon: () => '', globe: () => '', worldTip: () => '',
    playerName: String, panelHead: String, tipText: () => '', emptyState: String,
    escapeHtml: value => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;'),
    window: { history: { replaceState() {} }, clearInterval() {} }, ...extra
  };
  const components = read('src/client/components.js');
  const src = [
    components.slice(components.indexOf('const RESOURCE_LABELS'), components.indexOf('  /**\n   * One order')),
    components.match(/function dataTable\([\s\S]*?\n  \}/)[0],
    ...['gameplay/shared', 'gameplay/galaxy', 'gameplay/reports', 'social/leaderboard'].map(file => read('src/client/' + file + '.js'))
  ].join('\n');
  return new Function(...Object.keys(ctx), src + `
    systemCanvas = starCanvas = () => ({ draw(){}, select(){}, resize(){}, stop(){} });
    return { $, galaxyPage, wireReplay, lossTable, rankHistory };
  `)(...Object.values(ctx));
}

test('the galaxy offers a system for every star and a row for every orbit, with the same actions', async () => {
  let tab;
  const { $, galaxyPage } = setup({
    wireTabs: (_, change) => { tab = value => change({ dataset: { tab: value } }); },
    api: async path => ({
      galaxy: 1, system: Number(path.split('/').at(-1)), positions: 2, star: { letter: 'G', kelvin: 5900 },
      slots: [{ position: 2, planetName: 'Haven', occupant: 'Tessa', isOwn: true, moon: { name: 'Luna' }, debrisMetal: 812, debrisCrystal: 12 }]
    })
  });
  $('#galaxy-controls').elements = { galaxy: {}, system: {} };
  const root = Object.assign(new EventTarget(), { isConnected: true });
  const page = galaxyPage(root, {
    planets: [{ galaxy: 1, system: 2, name: '<Haven>' }, { galaxy: 2, system: 2, name: 'Elsewhere' }],
    moons: [], galaxies: [{ galaxy: 1, systems: 3, stars: 'MGR' }], rules: {}, here: { galaxy: 1, system: 2 }
  });
  await page.open();
  const table = $('#system-list').innerHTML;
  assert.match(table, /<caption>All positions of system \[1:2\]<\/caption>/);
  assert.match(table, /Show position 1[\s\S]*Free[\s\S]*Show position 2[\s\S]*Haven[\s\S]*with the moon Luna[\s\S]*Tessa/);
  assert.match(table, /Metal<\/span>812[\s\S]*Crystal<\/span>12/);
  assert.match(table, /aria-label="Recycle \[1:2:2\]"/);
  assert.match(table, /mission=expedition&to=1:2:3/);
  tab('stars');
  const select = $('#star-system');
  assert.equal(select.value, '2');
  assert.match(select.innerHTML, /\[1:1\].*red dwarf.*\[1:2\].*yellow star.*You.*&lt;Haven>.*\[1:3\].*red giant/);
  assert.doesNotMatch(select.innerHTML, /Elsewhere|<Haven>/);
  select.value = '3';
  await $('#star-choice').events.click();
  assert.match($('#system-list').innerHTML, /All positions of system \[1:3\]/);
  assert.ok($('#tab-system').focused && $('#tab-system').clicked);
});

test('each combat replay step describes both forces, individual counts, losses and the final survivors', () => {
  const { $, wireReplay, lossTable } = setup();
  const attacker = { forces: { cruiser: 9 }, losses: { cruiser: 4 } };
  const defender = { forces: { rocketLauncher: 7 }, losses: { rocketLauncher: 7 } };
  const rounds = [{ attackers: { forces: [attacker.forces] }, defenders: { forces: [defender.forces] } }];
  wireReplay({}, { attacker, defender, rounds }, {});
  const range = $('#round-range');
  const round = $('#round');
  assert.equal(range.attrs['aria-valuetext'], 'Round 1 of 1');
  assert.match(round.innerHTML, /Attackers.*9 units.*Cruiser.*<strong>9<\/strong>.*4 will fall.*Defenders.*7 units.*Rocket launcher.*7 will fall/);
  assert.equal((round.innerHTML.match(/<progress[^>]*aria-hidden="true"/g) || []).length, 4);
  range.value = '2';
  range.events.input();
  assert.equal(range.attrs['aria-valuetext'], 'After the battle');
  assert.match(round.innerHTML, /Attackers.*5 units.*Cruiser.*<strong>5<\/strong>.*Defenders.*0 units.*Rocket launcher.*<strong>0<\/strong>/);
  assert.match(lossTable(defender, { rocketLauncher: 3 }), /<caption>Forces and losses.*Before.*Lost.*Rebuilt.*Rocket launcher.*>7<.*>7<.*>3</);
});

test('the leaderboard chart offers all points and ranks as exact numbers without pointer interaction', () => {
  const { rankHistory } = setup();
  const target = {};
  rankHistory(target, [
    { day: '2026-03-01', scores: { total: 0 }, ranks: {} },
    { day: '2026-03-02', scores: { total: 19023 }, ranks: { total: 20 } },
    { day: '2026-03-03', scores: { total: 19024 }, ranks: { total: 12 } }
  ], 'total', 'players');
  const table = target.innerHTML.split('<details')[1];
  assert.match(table, /<summary>Show the numbers<\/summary>.*<caption>Total points by day<\/caption>/s);
  assert.match(table, /Mar 3, 2026.*>19024<.*>12<.*Mar 2, 2026.*>19023<.*>20<.*Mar 1, 2026.*>0<.*>\u2013</s);
  assert.equal((table.match(/scope="row"/g) || []).length, 3);
});

test('the open system follows colonization, removal and reconnect without overwriting navigation', async () => {
  let slots = [], timer, ms, news, resume, defer = false;
  const galaxies = [{ galaxy: 1, systems: 3, stars: 'MGR' }];
  const { $, galaxyPage } = setup({
    wireTabs() {}, worldName: () => '', navigator: { onLine: true },
    document: { addEventListener() {}, removeEventListener() {} },
    window: { history: { replaceState() {} }, setTimeout(fn, time) { timer = fn; ms = time; }, clearTimeout() { timer = null; }, addEventListener() {}, removeEventListener() {} },
    realtime: { on(fn) { news = fn; return () => { news = null; }; } },
    api: async (path, opts) => {
      if (path === '/api/galaxy') return galaxies;
      if (opts?.fresh && defer) await new Promise(resolve => { resume = resolve; });
      return { galaxy: 1, system: Number(path.split('/').at(-1)), positions: 2,
        star: { letter: 'G', kelvin: 5900, orbits: [1, 2] }, slots };
    }
  });
  const here = { galaxy: 1, system: 2, position: 1 };
  const fields = $('#galaxy-controls').elements = { galaxy: {}, system: {} };
  const page = galaxyPage(Object.assign(new EventTarget(), { isConnected: true }), { planets: [], moons: [], galaxies, rules: {}, here });
  await page.open();
  page.watch();
  assert.equal(ms, 5000);
  fields.system.value = '3';
  slots = [{ position: 1, planetName: 'Haven', occupant: 'Tessa', isOwn: true }];
  await timer();
  assert.match($('#slot-choice').innerHTML, /Haven/);
  assert.match($('#system-list').innerHTML, /Tessa/);
  assert.equal(fields.system.value, '3');
  slots = [];
  news({ type: 'resync' });
  assert.equal(ms, 200);
  await timer();
  assert.match($('#slot-choice').innerHTML, /Free/);
  assert.doesNotMatch($('#system-list').innerHTML, /Tessa/);
  defer = true;
  const late = timer();
  here.system = 3;
  await page.open();
  resume();
  await late;
  assert.match($('#system-list').innerHTML, /1:3/);
  page.stop();
  assert.equal(timer, null);
  assert.equal(news, null);
});
