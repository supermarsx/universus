import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../src/client/configuration/game.js', import.meta.url), 'utf8');
const slice = (a, b) => source.slice(source.indexOf(a), source.indexOf(b));
const script = 'let showPlayerBot;\n' +
  slice('  const PERSONALITIES', '  const botNames =') +
  slice('  const botNameText', '  function botPair(') +
  slice('  const manageableBot', '  function botAction(') +
  slice('  function botRowActions', '  async function showBotTurns') +
  'return showPlayerBot;';
const row = { id: 8, isBot: true, shardId: 'west', universeId: 7 };
const bot = { ...row, state: 'active', username: 'Moon [BOT]', personality: 'miner',
  difficulty: 4, activeFromHour: 3, activeHours: 9, actionsPerHour: 5,
  worlds: [{ id: 17, name: 'Origin', galaxy: 3, system: 1, position: 2 }] };

async function open({ player = row, found = bot, manage = true, edit = true } = {}) {
  const reads = [];
  const target = { isConnected: true, replaceChildren() { this.innerHTML = ''; } };
  const env = {
    t: String, statusChip: String, formatNumber: String, escapeHtml: String, facts: String,
    can: permission => permission === 'bot:manage' ? manage : permission === 'bot:config' && edit,
    loadPanel: async (_, read, draw) => draw(await read(), 'revision'),
    staffApi: async (path, options) => { reads.push({ path, ...options }); return { bots: [found] }; },
    shardOf: b => ({ shard: b.shardId }), universeOf: b => ({ universe: b.universeId }),
    actions: (...buttons) => buttons.filter(Boolean).join(' '), actButton: id => id,
    section: (title, body, options) => options.action,
    wireActions: (_, actions) => { target.actions = actions; },
    changeSomething: options => options, planBots() {}
  };
  const show = new Function(...Object.keys(env), script)(...Object.values(env));
  await show(target, player, () => {});
  return { ...target, reads };
}

test('a player sheet edits bot and colony names with the same scoped editor as the roster', async () => {
  const { reads, innerHTML, actions } = await open();
  assert.equal(innerHTML, 'turns edit pause remove');
  assert.deepEqual(reads[0], { path: '/api/admin/bots?universeId=7&limit=1&after=7', headers: { shard: 'west' } });
  const edit = actions.edit();
  assert.equal(edit.values.username, 'Moon');
  assert.equal(edit.values.planet_17, 'Origin');
  assert.deepEqual(edit.shard, { shard: 'west' });
  const patch = edit.request({ ...edit.values, username: 'Luna', planet_17: 'Apollo' });
  assert.equal(patch.path, '/api/admin/bots/8');
  assert.equal(patch.method, 'PATCH');
  assert.equal(patch.body.username, 'Luna');
  assert.equal(patch.body.capabilities.spy, true);
  assert.equal(patch.body.capabilities.shop, false);
  assert.equal(patch.body.capabilities.daily_shop_budget, 0);
  assert.equal(edit.request({ ...edit.values, attack:false }).body.capabilities.attack, false);
  assert.deepEqual(patch.body.planetNames, [{ id: 17, name: 'Apollo' }]);
  assert.equal(actions.pause().request().path, '/api/admin/bots/8/pause');
  assert.equal(actions.remove().danger, true);
});

test('earned badges and owned avatars default on without daily claims or spending and can be disabled independently', async () => {
  const keys = ['daily', 'badges', 'avatar'];
  const edit = (await open()).actions.edit();
  for (const key of keys) {
    assert.equal(edit.values[key], key !== 'daily');
    const field = edit.fields.find(field => field.name === key);
    assert.equal(field.type, 'check');
    assert.equal(field.label, 'configuration.bots.allow_' + key);
    for (const locale of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT']) {
      const strings = JSON.parse(readFileSync(new URL('../locales/' + locale + '/configuration.json', import.meta.url)));
      assert.ok(strings[field.label]?.trim(), locale + ' ' + key);
    }
    const body = edit.request({ ...edit.values, [key]: !edit.values[key] }).body;
    assert.equal(body[key], undefined);
    for (const other of keys) assert.equal(body.capabilities[other], key === other ? !edit.values[other] : edit.values[other]);
    assert.equal(body.capabilities.shop, false);
    const changed = (await open({ found: { ...bot, capabilities: body.capabilities } })).actions.edit();
    assert.equal(changed.values[key], !edit.values[key]);
    assert.equal(changed.request({ ...changed.values, [key]: edit.values[key] }).body.capabilities[key], edit.values[key]);
  }
});

test('the bot sheet respects permissions, lifecycle and the exact account and universe', async () => {
  assert.equal((await open({ manage: false })).reads.length, 0);
  assert.equal((await open({ player: { ...row, isBot: false } })).reads.length, 0);
  for (const change of [{ id: 9 }, { universeId: 8 }]) {
    assert.equal((await open({ found: { ...bot, ...change } })).actions, undefined);
  }
  assert.equal((await open({ found: { ...bot, state: 'paused' }, edit: false })).innerHTML, 'turns resume remove');
  assert.equal((await open({ found: { ...bot, state: 'removing' } })).innerHTML, 'turns');
});
