import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../src/client/people/' + path, import.meta.url), 'utf8');
const texts = JSON.parse(readFileSync(new URL('../locales/en-US/people.json', import.meta.url), 'utf8'));
const row = { id: 8, username: 'Ada', planets: [{ id: 4, name: '<Earth>', galaxy: 3, system: 2, position: 1, shipyard: 8 }],
  moons: [{ id: 4, planet_id: 4, name: '<Luna>', shipyard: 2 }],
  orders: [{ orderId: 9, kind: 'building', planetId: 4, moonId: 4, item: 'shipyard', status: 'waiting', targetLevel: 3, durationSeconds: 240 }] };

function load(manage = true) {
  const env = {
    texts, t: key => texts[key] || key, numeric: n => Number(n) || 0, pretty: String, formatNumber: String,
    formatDuration: seconds => seconds + 's', formatDateTime: String, icon: String, statusChip: String,
    apiPrefix: '/staff', can: permission => manage && permission === 'game:resources',
    escapeHtml: text => String(text).replaceAll('<', '&lt;'), window: { location: { search: '' } },
    dataTable: ({ rows, columns }) => rows.map(item => columns.map(c => c.html(item)).join(' ')).join(' ')
  };
  const script = read('common.js').split('  const change =')[0] + '  const change = (path, options) => ({path, ...options});\n'
    + read('building_orders.js') + read('player.js').split('  function banHistory')[0]
    + '  return {queueBuilding, cancelBuilding, playerOrders, colonyTable, BUILDINGS};})();';
  return new Function(...Object.keys(env), 'return ' + script)(...Object.values(env));
}

test('next level and cancellation scope distinguish a moon from the parent with the same id', () => {
  const { queueBuilding, cancelBuilding } = load();
  const values = { building: { value: 'shipyard' } };
  const moon = queueBuilding(row, row.moons[0], 'moon');
  assert.equal(moon.path, '/api/admin/users/8/buildings/queue');
  assert.deepEqual(moon.body({ values }), { moonId: 4, building: 'shipyard', level: 4 });
  assert.deepEqual(queueBuilding(row, row.planets[0], 'planet').body({ values }), { planetId: 4, building: 'shipyard', level: 9 });
  assert.deepEqual(cancelBuilding(row, row.orders[0]).body(), { moonId: 4, orderId: 9 });
});

test('orders show coordinates, thumbnails, queue duration and escaped names, with actions restricted', () => {
  const { playerOrders, colonyTable, BUILDINGS } = load();
  const html = playerOrders(row, false);
  assert.match(html, /shipyard-128.webp/);
  assert.ok(html.includes('[3:2:1]') && html.includes('&lt;Luna>') && html.includes('&lt;Earth>'));
  assert.ok(html.includes('240s') && html.includes('cancel-building'));
  assert.doesNotMatch(load(false).playerOrders(row, false), /data-act/);
  assert.doesNotMatch(playerOrders(row, true), /data-act/);
  const assets = readFileSync(new URL('../src/assets.rs', import.meta.url), 'utf8');
  for (const key of BUILDINGS) assert.ok(assets.includes('objects/' + key + '-128.webp'));
});

test('colony inventory pairs moons with their planet and keeps action scopes and privileges', () => {
  const sites = { planets: [...row.planets, { id: 8, name: 'Mars' }], moons: row.moons };
  const { colonyTable } = load();
  const table = colonyTable(sites, false);
  assert.match(table, /&lt;Earth>[\s\S]*&lt;Luna>[\s\S]*Mars/);
  assert.equal(table.match(/data-act="queue-building"/g).length, 3);
  assert.match(table, /data-act="queue-building" data-id="4" data-value="moon"/);
  assert.match(table, /data-act="queue-building" data-id="4" data-value="planet"/);
  assert.match(table, /shipyard<\/span> <strong>2<\/strong>/);
  assert.match(table, /shipyard<\/span> <strong>8<\/strong>/);
  assert.doesNotMatch(table, /data-act="move"/);
  assert.doesNotMatch(colonyTable(sites, true), /data-act="queue-building"/);
  assert.doesNotMatch(load(false).colonyTable(sites, false), /data-act=/);
  assert.match(colonyTable({ planets: [], moons: row.moons }, false), /&lt;Luna>/);
});
