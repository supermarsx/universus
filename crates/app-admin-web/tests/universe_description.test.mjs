import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const game = readFileSync(new URL('../src/client/configuration/game.js', import.meta.url), 'utf8');
const source = game.slice(game.indexOf('  const universeNameField'), game.indexOf('  // A merge has its own checks'));

test('universe creation, preview and edits carry only the public text on the selected shard', () => {
  const row = { id: 8, name: 'Argo', description: '<b>Plain</b>\nUniverse', state: 'online', shardId: 'west' };
  const env = {
    dataTable: () => '',
    readUniverses: () => [row], loadPanel: (_, read, draw) => draw(read(), 3, () => {}),
    wireActions: (target, actions) => { target.actions = actions; },
    t: key => key, apiPrefix: '', language: 'en-US', NEXT_STATES: {online: []},
    formatNumber: String, fromUnits: String, can: () => false, canManagePlayerEvents: () => false,
    escapeHtml: text => String(text).replaceAll('<', '&lt;').replaceAll('>', '&gt;'),
    actButton: key => '[' + key + ']', facts: () => '', universeState: String,
    accessFields: () => [], boostPolicyLabel: String, invitationList: () => '',
    section: (name, html, options) => html + (options?.action || ''),
    changeSomething: options => options, shardOf: universe => universe.shardId
  };
  const { universeCreation, showUniverses } = Function(...Object.keys(env),
    source + '\nreturn { universeCreation, showUniverses };')(...Object.values(env));
  const options = universeCreation([{shardId:'west'}], () => {});
  assert.equal(options.fields.find(field => field.name === 'description').max, 1000);
  assert.deepEqual(options.request({name:'New',description:null,seed:null}).body, {name:'New'});
  assert.equal(options.request({name:'New',description:'Welcome',seed:null}).body.description, 'Welcome');
  const target = {};
  showUniverses(target, '8');
  assert.match(target.innerHTML, /&lt;b&gt;Plain/);
  assert.match(target.innerHTML, /\[description\]/);
  const edit = target.actions.description('8');
  assert.equal(edit.command, true);
  assert.equal(edit.shard, 'west');
  assert.equal(edit.values.description, row.description);
  assert.deepEqual(edit.request({description:null}), {
    path:'/api/admin/universes/8', method:'PATCH', body:{change:'description',description:''}
  });
  assert.equal(edit.request({description:'Next'}).body.description, 'Next');
  row.mergedInto = 1;
  showUniverses(target, '8');
  assert.doesNotMatch(target.innerHTML, /\[description\]/);
});
