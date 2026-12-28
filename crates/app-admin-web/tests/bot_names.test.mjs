import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL(path, import.meta.url), 'utf8');
const game = read('../src/client/configuration/game.js');
const botHandles = JSON.parse(read('../../platform-db/src/admin/bot_handles.json'));
const script = game.slice(game.indexOf('  const botNames ='), game.indexOf('  // Account ids are local'));
const { botCreation, botPairProblem, botEditNames, botNameFields, botConfiguration, botRoll, botPair } =
  new Function('FIELD_TYPES', 'botHandles', 't', 'escapeHtml', script +
    'return { botCreation, botPairProblem, botEditNames, botNameFields, botConfiguration, botRoll, botPair };')({}, botHandles, String, String);

test('creation sends exact names with random slots preserved in pairs', () => {
  const names = [{ username:'8-bit_2', planetName:'' }, { username:'', planetName:'Lua Nova' }, { username:'Zen', planetName:'九天' }];
  assert.equal(botPairProblem(names), '');
  assert.deepEqual(botCreation({ count:3, showBadge:false, names }), {
    count:3, showBadge:false, exactUsernames:true, usernames:['8-bit_2', '', 'Zen'], planetNames:['', 'Lua Nova', '九天']
  });
  const problem = (username, planetName='') => botPairProblem([...names, { username, planetName }]);
  assert.equal(problem('', ''), '');
  assert.equal(problem('a'.repeat(32), '星'.repeat(32)), '');
  for (const invalid of ['ab', 'zEN', 'admin', 'abc [BOT]', 'a'.repeat(33)]) assert.match(problem(invalid), /names_error/);
  for (const invalid of ['x\ny', '星'.repeat(33)]) assert.match(problem('', invalid), /world_error/);
  assert.match(botPair(3), /data-bot-roll="bot-homeworld-3"/);
});

test('edit strips only the trailing badge, labels coordinates and sends changed names only', () => {
  const bot = { username:'Vega [BOT]', worlds:[
    { id:12, name:'Solis', galaxy:1, system:2, position:5 },
    { id:5, name:'Selene', galaxy:2, system:19, position:9 }
  ] };
  const names = botEditNames(bot);
  assert.deepEqual(names, { username:'Vega', planet_12:'Solis', planet_5:'Selene' });
  assert.match(botNameFields(bot)[2].label, /\[2:19:9\]/);
  assert.deepEqual(botConfiguration({ ...names, difficulty:7 }, bot), { difficulty:7 });
  assert.deepEqual(botConfiguration({ ...names, username:null, planet_5:null }, bot), { username:'', planetNames:[{ id:5, name:'' }] });
  assert.deepEqual(botConfiguration({ ...names, username:'Dune', planet_12:'Orion' }, bot), { username:'Dune', planetNames:[{ id:12, name:'Orion' }] });
});

test('dice replace one or all names and do not duplicate any current suggestion', () => {
  const fields = Array.from({length:100}, (_, i) => ({ dataset:{botName:i % 2 ? 'world' : 'username'}, value:'' }));
  fields[1].value = 'My Planet';
  botRoll(fields, field => !field.value);
  const old = fields.map(field => field.value);
  assert.equal(old[1], 'My Planet');
  assert.equal(new Set(old).size, 100);
  botRoll(fields, field => field === fields[2]);
  assert.notEqual(fields[2].value, old[2]);
  assert.equal(fields[1].value, 'My Planet');
  botRoll(fields, () => true);
  assert.notEqual(fields[1].value, 'My Planet');
  assert.equal(new Set(fields.map(field => field.value)).size, 100);
});

test('all admin locales explain exact names, random fields and login collisions', () => {
  for (const lang of ['en-US','de-DE','es-ES','pt-PT','fr-FR','it-IT']) {
    const texts = JSON.parse(read('../locales/' + lang + '/configuration.json'));
    for (const key of ['username','usernames','planet_names','username_taken']) assert.ok(texts['shell.error.' + key]);
    for (const key of ['names','names_hint','names_error','username','homeworld','world','randomize','roll_all','world_error','edit_hint']) assert.ok(texts['configuration.bots.' + key]);
  }
});
