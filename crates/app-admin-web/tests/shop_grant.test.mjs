import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
const lang = locale => ({...JSON.parse(read('locales/' + locale + '/people.json')), ...JSON.parse(read('locales/' + locale + '/configuration.json'))});
const row = { id: 8, username: '<Ada>', universeId: 3, planets: [{ id: 44, name: 'Moonrise', galaxy: 3, system: 2, position: 1 }] };
const catalog = [
  { code: 'officer-commander', active:true, price:1500, category:'officer', durationHours:72, effects:{building_queue:2} },
  { code:'pack-starter', active:true, price:900, category:'resource_pack', effects:{metal:2000} },
  { code:'removed', active:false, price:1, category:'booster' },
  { code:'booster-research', active:true, price:400, durationHours:12, category:'booster', effects:{research_time:5} }
];
const cosmetics = [
  { code:'pilot', active:true, price:300, kind:'avatar', name:'Pilot' },
  { code:'sold-out', active:true, price:100, kind:'avatar', stockRemaining:0 },
  { code:'unpriced', active:true, price:null, kind:'avatar', name:'Reserved' }
];

function setup(permissions = ['payments:refund','payments:read','shop:analytics']) {
  const calls = [];
  const env = {
    texts:{...lang('en-US'), 'name.item.officer_commander':'Commander','shell.resource.metal':'Metal','shell.resource.dark_matter':'Dark Matter'},
    t:(key, vars) => key === 'configuration.hours' ? vars.count + ' hours' : env.texts[key] || key,
    can:key => permissions.includes(key), staffAddress: () => ({searchParams:new URLSearchParams('?shard=beta')}), numeric:Number, pretty:String,
    formatNumber:String, escapeHtml:text => String(text).replaceAll('<','&lt;'), shardOf:({shardId}) => ({'X-Universus-Shard':shardId}),
    staffApi:async (path,options) => { calls.push({path, ...options}); return path.endsWith('settings') ? {items:catalog} : {cosmetics}; }
  };
  const script = read('src/client/people/common.js').split('  const change =')[0] +
    'const change = (path,options) => ({path,...options});\n' + read('src/client/people/gifts.js') +
    'return giveShopItem;})();';
  return { calls, give:new Function(...Object.keys(env), 'return ' + script)(...Object.values(env)) };
}

test('one gift per command with price, effect preview, explicit pack destination and recipient shard', async () => {
  const { give, calls } = setup();
  const offer = await give(row);
  assert.equal(offer.path, '/api/admin/users/8/shop-grant');
  assert.match(offer.target, /&lt;Ada>.* #8/);
  assert.equal(offer.shardId, 'beta');
  assert.deepEqual(calls.map(call => call.headers['X-Universus-Shard']), ['beta','beta']);
  assert.equal(offer.fields[0].options.length, 5);
  const field = {};
  let switchItem;
  const values = {entry:{value:'0', addEventListener:(_,fn) => { switchItem = fn; }},planet:{value:'',closest:() => field}};
  offer.wire({elements:values});
  assert.equal(field.hidden, true);
  assert.match(offer.effect({elements:values}), /Commander.*1500 Dark Matter.*72 hours.*queue 2/);
  assert.deepEqual(offer.body({values}), { code:'officer-commander',cosmetic:false,planetId:null,expectedPrice:1500 });
  values.entry.value = '1';
  switchItem();
  assert.equal(values.planet.disabled, false);
  assert.throws(() => offer.body({values}));
  values.planet.value = '44';
  assert.match(offer.effect({elements:values}), /Metal 2000.*Moonrise \[3:2:1\]/);
  assert.deepEqual(offer.body({values}), { code:'pack-starter',cosmetic:false,planetId:44,expectedPrice:900 });
  values.entry.value = '3';
  switchItem();
  assert.equal(values.planet.value, '');
  assert.equal(field.hidden, true);
  assert.match(offer.effect({elements:values}), /Pilot.*Permanent/);
  assert.deepEqual(offer.body({values}), { code:'pilot',cosmetic:true,planetId:null,expectedPrice:300 });
});

test('gift rights exclude self and restrict each catalogue read', async () => {
  const blocked = setup(['payments:read']);
  assert.equal(await blocked.give(row), null);
  assert.equal(blocked.calls.length, 0);
  const only = setup(['payments:refund','shop:analytics']);
  assert.equal(await only.give({...row,id:0}), null);
  const offer = await only.give(row);
  assert.deepEqual(only.calls.map(item => item.path), ['/api/admin/promotions']);
  assert.equal(offer.fields[0].options.length, 2);
  const shop = setup(['payments:refund','payments:read']);
  assert.equal((await shop.give({...row,planets:[]})).fields[0].options.length, 3);
});

test('review identifies recipient, item and planet in every admin language', () => {
  const script = read('src/client/configuration/commerce.js');
  const review = script.slice(script.indexOf('  function grantKind'),script.indexOf('  function showGiven'));
  const grant = {action:'player.shop_grant', player:{name:'Ada'}, universeId:3, change:{ShopGrant:{user_id:8,code:'pack-starter',cosmetic:false,planet_id:44}}};
  for (const locale of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const texts = lang(locale);
    for (const key of ['title','review','request','waiting','empty','permanent']) assert(texts['people.shop.' + key], locale);
    const { grantKind, grantFor } = new Function('t','wordFor',review + 'return {grantKind,grantFor}')(
      key => texts[key], (prefix,code) => texts[prefix + '.' + code] || code);
    assert(grantKind(grant).includes(texts['configuration.given.action.player.shop_grant']));
    assert.match(grantKind(grant), /pack-starter.*#44/);
    assert.match(grantFor(grant), /Ada.*#8.*#3/);
  }
});

test('stock limits apply only to avatars, count issued copies and round trip null for unlimited', () => {
  const script = read('src/client/configuration/commerce.js');
  const source = script.slice(script.indexOf('  const COSMETIC_KINDS'), script.indexOf('  const readPromotions ='))
    + script.slice(script.indexOf('  const kindOptions ='), script.indexOf('  const codeVariant'));
  const items = [
    {kind:'avatar',code:'pilot',stockLimit:10,stockUsed:8,stockRemaining:2},
    {kind:'theme',code:'spring-dark'},
    {kind:'fleet_beam',code:'fleet-green',style:'fleet-green',price:850}
  ];
  const texts = lang('en-US');
  const env = {
    readPromotions:() => ({cosmetics:items}), changeSomething:options => options, escapeHtml:String,
    loadPanel:(node,load,draw) => draw(load()), wireActions:(node,actions) => {node.actions=actions;},
    can:() => true, section:String, formatNumber:String, dataTable:() => '', icon:() => '',
    statusChip:text => text, t:(key,vars) => (texts[key] || key).replace('{amount}', vars?.amount)
  };
  const {showCosmetics, avatarStock} = new Function(...Object.keys(env),source + 'return {showCosmetics, avatarStock}')(...Object.values(env));
  const target = {};
  showCosmetics(target);
  const edit = target.actions.edit('pilot');
  const limit = form => form.fields.find(f => f.name === 'stockLimit');
  assert.equal(limit(edit).min,8);
  assert.equal(limit(edit).max,1000000000);
  assert.deepEqual(limit(target.actions.create()).onlyIf,['kind','avatar']);
  assert.equal(limit(target.actions.edit('spring-dark')),undefined);
  assert.equal(edit.values.stockLimit,10);
  assert.equal(edit.request({...edit.values,stockLimit:null}).body.stockLimit,null);
  assert.equal(edit.request({...edit.values,stockLimit:20}).body.stockLimit,20);
  assert.match(avatarStock(items[0]),/Remaining 2.*Issued 8 \/ 10/);
  assert.match(avatarStock({...items[0],stockLimit:8,stockRemaining:0}), /Sold out/);
  assert.match(avatarStock({kind:'avatar', stockLimit:null, stockUsed:0}), /Unlimited/);
  assert.equal(avatarStock(items[1]),'–');
  const beam = target.actions.edit('fleet-green');
  assert.equal(beam.fields.find(field => field.name === 'style').fixed, true);
  assert.equal(beam.fields.some(field => field.name === 'target'), false);
  const body = beam.request({style:'fleet-pink',price:650}).body;
  assert.equal(body.kind,'fleet_beam');
  assert.equal(body.style,'fleet-green');
  assert.equal(body.target,null);
  assert.equal(body.price,650);
  for (const locale of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    for (const kind of ['fleet_beam','defense_beam','dome_shield']) assert(lang(locale)['configuration.shop.kind.' + kind], locale);
  }
});
