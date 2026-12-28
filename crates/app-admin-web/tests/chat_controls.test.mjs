import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const source = readFileSync(new URL('../src/client/people/reports.js', import.meta.url), 'utf8');

async function open(allowed) {
  const views = {}, changes = [], form = { elements: { text: { value: '' } }, checkValidity: () => true };
  const list = {};
  const env = {
    registerView: (name, fn) => { views[name] = fn; },
    staffApi: async path => path.endsWith('places')
      ? { universes: [{ id: 8, name: 'Eight', shardId: 'west' }] }
      : { lines: [], rooms: [
        { id: 5, channel: 'global', seconds: 3, throughId: 79 },
        { id: 7, channel: 'help', seconds: 0, throughId: null },
        { id: 9, channel: 'alliance', seconds: 2, throughId: 88 }
      ] },
    can: key => allowed && key === 'content:moderate',
    knowMyself() {}, finish() {}, missingShards: () => '', control: () => '', search: () => '',
    $: key => key === 'form' ? form : list,
    query: () => new URLSearchParams('universe=8'),
    named: (_, name) => name, t: (key, values) => key + JSON.stringify(values || {}),
    say: String, escapeHtml: String, emptyState: String, statusChip: String,
    button: (act, label, options) => act + '-' + options.id,
    wireActions: (_, actions) => { list.actions = actions; },
    pagedList: async (_, page) => { list.html = page.draw(await page.load({})); },
    change: (path, options) => { changes.push({ path, ...options }); }
  };
  const filter = () => ({ read: () => ({ universe: '8' }), wire() {}, html: '' });
  new Function(...Object.keys(env), 'filterBar', source.slice(source.indexOf('  const publicRooms')))(...Object.values(env), filter);
  await views['chat-log']({});
  return { ...list, changes };
}

test('room controls are scoped even with empty search results and clear only the confirmed snapshot', async () => {
  const { html, actions, changes } = await open(true);
  assert.match(html, /slow-5/);
  assert.match(html, /slow-7/);
  assert.match(html, /clear-room-5/);
  assert.doesNotMatch(html, /clear-room-7|slow-9|clear-room-9/);
  const button = { dataset: { id: '5' } };
  await actions.slow(button);
  await actions['clear-room'](button);
  assert.equal(changes[0].path, '/api/admin/universes/8/chat/slow');
  assert.deepEqual(changes[0].body({ values: { seconds: { value: '0' } } }), { channelId: 5, seconds: 0 });
  assert.equal(changes[1].path, '/api/admin/universes/8/chat/clear');
  assert.equal(changes[1].shardId, 'west');
  assert.deepEqual(changes[1].body({}), { channelId: 5, throughId: 79 });
});

test('without content moderation neither render nor issue room actions', async () => {
  const { html, actions, changes } = await open(false);
  assert.doesNotMatch(html, /slow-|clear-room-/);
  await actions.slow({ dataset: { id: '5' } });
  assert.deepEqual(changes, []);
});
