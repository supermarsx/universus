import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const source = name => read('src/client/people/' + name + '.js');
const site = { id: 8, name:'Luna', shipyard:5, small_cargo:2 };
const self = { id:7, username:'Ada', canSelfGrant:true, roles:['superadmin'], shardId:'alpha',
  researchOptions:['laser'], research:{ laser:3 }, canViewGame:true, canVerifyEmail:true, personal:{ email:'test' } };
const permissions = ['resources','units','research','building','gift','shop-grant','dark-matter','refresh-presence'];
const actions = Object.fromEntries([...permissions,'queue-building','cancel-building','warn','mute','ban','unmute','unban','move','view','verify-email','recall','refund','role'].map(k => [k, true]));
const sent = values => ({ values:Object.fromEntries(Object.entries(values).map(([k,value]) => [k,{value}])) });

function fixture(can = () => true) {
  const calls = [];
  const env = {
    can, window:{location:{search:'?shard=alpha'}}, apiPrefix:'/staff', t:String, escapeHtml:String, formatNumber:String,
    pretty:String, numeric:n=>Number(n)||0, shardOf:({shardId})=>({shardId}), RESOURCE_LABELS:{ metal:String, crystal:String, deuterium:String },
    staffApi: async path => { calls.push(path); return { items:[{active:true,code:'pack',category:'officer',price:5}], cosmetics:[] }; },
    texts:{}
  };
  const script = source('common').split('  const change =')[0] +
    'ownId = 7; const change = (path,options) => ({path,...options});\n' +
    source('gifts') + source('player').split('  function movePlanet(')[0] +
    'return {mayGrantSelf,playerActions,playerActionHandlers,colonyActions,changeResources,changeResearch,changeBuilding,changeUnits,playerValue,giveShopItem,giveSomething};})();';
  return { calls, ...new Function(...Object.keys(env), 'return ' + script)(...Object.values(env)) };
}

test('self-grants require explicit local authorization and exact role even with wildcard access', async () => {
  const app = fixture();
  for (const change of [{canSelfGrant:false},{canSelfGrant:undefined},{roles:['*']},{roles:['game_master']},{shardId:'beta'}]) {
    const row = {...self,...change};
    assert.equal(app.mayGrantSelf(row), false);
    assert.equal(app.playerActions(row), '');
    assert.deepEqual(Object.keys(app.playerActionHandlers(row, actions)), ['refresh-presence']);
    assert.equal(app.changeUnits(row,site,'planet'), null);
    assert.equal(await app.giveShopItem(row), null);
    assert.equal(await app.giveSomething(row), null);
  }
  assert.deepEqual(app.calls, []);
  assert.deepEqual(Object.keys(app.playerActionHandlers(self,actions)).sort(), [...permissions].sort());
  assert.deepEqual(Object.keys(fixture(() => false).playerActionHandlers(self,actions)), ['refresh-presence']);
  const html = app.playerActions(self) + app.colonyActions({site, moon:false},true);
  for (const key of ['resources','units','building','gift','shop-grant','dark-matter']) assert.ok(html.includes('data-act="' + key + '"'));
  assert.doesNotMatch(html, /data-act="(?:warn|mute|ban|view|verify-email|move|queue-building)"/);
  assert.equal((await app.giveShopItem(self)).path, '/api/admin/users/7/shop-grant');
  assert.deepEqual(app.playerActionHandlers({...self,id:9}, actions), actions);
});

test('positive self grants only, including mixed resource fields and dynamic level minima', () => {
  const app = fixture();
  const resources = app.changeResources(self,site,'planet');
  assert.throws(() => resources.body(sent({metal:1,crystal:-1,deuterium:0})));
  assert.throws(() => resources.body(sent({metal:0,crystal:0,deuterium:0})));
  assert.deepEqual(resources.body(sent({metal:1,crystal:0,deuterium:2})), {planetId:8,metal:1,crystal:0,deuterium:2});
  const units = app.changeUnits(self,site,'moon');
  assert.throws(() => units.body(sent({unit:'small_cargo',count:-3})));
  assert.deepEqual(units.body(sent({unit:'small_cargo',count:3})),{moonId:8,units:{small_cargo:3}});
  const dm = app.playerValue(self,'dark-matter',{ fields:[{type:'number',name:'amount'}],body:()=>1 });
  assert.throws(() => dm.body(sent({amount:-1})));
  assert.equal(dm.body(sent({amount:20})), 1);
  const research = app.changeResearch(self);
  const form = sent({technology:'laser',level:4}).values;
  form.technology.addEventListener = () => {};
  research.wire({ elements:form });
  assert.equal(form.level.min,'4');
  assert.throws(() => research.body(sent({technology:'laser',level:3})));
  assert.deepEqual(research.body(sent({technology:'laser',level:4})),{technology:'laser',expectedLevel:3,level:4});
  const build = app.changeBuilding(self,site,'moon');
  assert.throws(() => build.body(sent({building:'shipyard',level:4})));
  assert.equal(build.body(sent({building:'shipyard',level:6})).level,6);
  assert.equal(app.changeBuilding({...self,id:6},site,'moon').body(sent({building:'shipyard',level:1})).level,1);
});

test('all admin languages explain self-grant scope and review', () => {
  for (const lang of ['en-US','de-DE','es-ES','pt-PT','fr-FR','it-IT']) {
    const texts = JSON.parse(read('locales/' + lang + '/people.json'));
    for (const key of ['grants','stock','positive','level','research']) assert.ok(texts['people.own.' + key]);
  }
});
