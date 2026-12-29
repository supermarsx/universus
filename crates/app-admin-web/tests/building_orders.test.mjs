import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../src/client/people/' + path, import.meta.url), 'utf8');
const texts = JSON.parse(readFileSync(new URL('../locales/en-US/people.json', import.meta.url), 'utf8'));
const row = { id: 8, username: 'Ada', planets: [{ id: 4, name: '<Earth>', galaxy: 3, system: 2, position: 1, shipyard: 8 }],
  moons: [{ id: 4, planet_id: 4, name: '<Luna>', shipyard: 2 }],
  orders: [{ orderId: 9, kind: 'building', planetId: 4, moonId: 4, item: 'shipyard', status: 'waiting', targetLevel: 3, durationSeconds: 240 }] };

function load(manage = true, move = false) {
  const env = {
    texts, t: key => texts[key] || key, numeric: n => Number(n) || 0, pretty: String, formatNumber: String,
    formatDuration: seconds => seconds + 's', formatDateTime: String, icon: String, statusChip: String,
    apiPrefix: '/staff', can: permission => (manage && permission === 'game:resources') || (move && permission === 'user:write'),
    escapeHtml: text => String(text).replaceAll('<', '&lt;'), staffAddress: () => ({searchParams:new URLSearchParams('')}),
    dataTable: ({ rows, columns }) => rows.map(item => columns.map(c => c.html(item)).join(' ')).join(' ')
  };
  const script = read('common.js').split('  const change =')[0] + '  const change = (path, options) => ({path, ...options});\n'
    + read('building_orders.js') + read('player.js').split('  function banHistory')[0]
    + '  return {queueBuilding, cancelBuilding, playerOrders, colonyTable, BUILDINGS, SHIPS, DEFENCES, PLANET_TYPES, editPlanet, planetDetail};})();';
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
  const { playerOrders, BUILDINGS, SHIPS, DEFENCES } = load();
  const html = playerOrders(row, false);
  assert.match(html, /shipyard-128.webp/);
  assert.ok(html.includes('[3:2:1]') && html.includes('&lt;Luna>') && html.includes('&lt;Earth>'));
  assert.ok(html.includes('240s') && html.includes('cancel-building'));
  assert.doesNotMatch(load(false).playerOrders(row, false), /data-act/);
  assert.doesNotMatch(playerOrders(row, true), /data-act/);
  const assets = readFileSync(new URL('../src/assets.rs', import.meta.url), 'utf8');
  for (const key of [...BUILDINGS, ...SHIPS, ...DEFENCES]) assert.ok(assets.includes('"' + key + '"'), key);
  for (const [kind, item] of [['research', 'armor_technology'], ['shipyard', 'cruiser'], ['shipyard', 'interplanetary_missile']]) {
    const orders = [{ ...row.orders[0], kind, item }];
    const markup = playerOrders({ ...row, orders, researchOptions: ['armor_technology'] }, false);
    assert.ok(markup.includes('/staff/assets/' + item.replace('armor_', 'armour_') + '-128.webp'), item);
    assert.doesNotMatch(markup, /cancel-building/);
  }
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

test('one planet editor groups only its own moon, inventory, orders and authorized controls', () => {
  const full = load(true, true);
  const target = {...row, planets:[...row.planets,{id:5,name:'Elsewhere'}], moons:[...row.moons,{id:9,planet_id:5,name:'Other'}],
    orders:[...row.orders,{...row.orders[0],planetId:5,moonId:9,orderId:10}]};
  const html = full.planetDetail(target,target.planets[0]);
  assert.match(html,/&lt;Earth>/);
  assert.match(html,/&lt;Luna>/);
  assert.doesNotMatch(html,/Elsewhere|Other|<Earth>|<Luna>|data-act="planet-detail"/);
  for (const action of ['planet-list','planet-metadata','resources','units','building','cancel-building','move']) {
    assert.ok(html.includes('data-act="'+action+'"'),action);
  }
  assert.equal((html.match(/data-act="cancel-building"/g)||[]).length,1);
  assert.equal((full.colonyTable(target,false).match(/data-act="planet-detail"/g)||[]).length,2);
  assert.doesNotMatch(full.colonyTable(target,true), /data-act="planet-detail"/);
  assert.doesNotMatch(load().planetDetail(target,target.planets[0]),/data-act="move"/);
  const moveOnly=load(false,true).planetDetail(target,target.planets[0]);
  assert.match(moveOnly,/data-act="move"/);
  assert.doesNotMatch(moveOnly,/data-act="(?:units|building|planet-metadata|resources|queue-building)"/);
});

test('planet correction posts the actual snapshot and chosen values including negative temperatures', () => {
  const {editPlanet, PLANET_TYPES}=load();
  const site={...row.planets[0],diameter:10600,fields_base:144,temperature_min:-60,temperature:10,planet_type:'ice'};
  const owner={...row,planets:[site],shardId:'west'};
  assert.equal(editPlanet(owner,row.moons[0]),null);
  assert.equal(load(false,true).editPlanet(owner,site),null);
  const change=editPlanet(owner,site);
  assert.equal(change.path,'/api/admin/planets/4/edit');
  assert.equal(change.shardId,'west');
  assert.notEqual(change.reason,false);
  const values=Object.fromEntries(change.fields.map(f=>[f.name,{value:f.value}]));
  Object.assign(values,{name:{value:'   Selene  '},fieldsBase:{value:'150'},temperatureMin:{value:'-75'},planetType:{value:'ice-giant'}});
  const expected={name:'<Earth>',diameter:10600,fieldsBase:144,temperatureMin:-60,temperature:10,planetType:'ice'};
  assert.deepEqual(change.body({values}), {userId:8,expected,metadata:{...expected,name:'Selene',fieldsBase:150,temperatureMin:-75,planetType:'ice-giant'}});
  assert.match(change.effect({elements:values}),/144 → 150/);
  assert.equal(PLANET_TYPES.length,14);
  for(const lang of ['en-US','de-DE','es-ES','it-IT','fr-FR','pt-PT']){
    const labels=JSON.parse(readFileSync(new URL('../locales/'+lang+'/people.json',import.meta.url)));
    for(const key of PLANET_TYPES)assert.ok(labels['people.world.'+key]);
  }
});
