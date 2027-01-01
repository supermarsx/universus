import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../src/client/configuration/' + file, import.meta.url), 'utf8');
const game = read('game.js'), shared = read('common.js');
const script = shared.slice(shared.indexOf('  const shardOf'), shared.indexOf('  const universeOf'))
  + game.slice(game.indexOf('  const PERSONALITIES'), game.indexOf('  const BOT_TONES'))
  + game.slice(game.indexOf('  function botPeriod('), game.indexOf('  function botStagger('))
  + game.slice(game.indexOf('  const botKey'), game.indexOf("  registerView('bots'"))
  + 'return { botMatches, botSelection, botKey, botIdentity, botAction, botBatchPlan, submitBotBatch };';
function load(options = {}) {
  const env = {
    apiPrefix: '/staff', escapeHtml: v => String(v).replaceAll('&', '&amp;').replaceAll('<', '&lt;'),
    tipText: label => ` data-tip="${label.replaceAll('<', '&lt;')}"`,
    t: key => key, formatNumber: String, can: () => true, jsonBody: JSON.stringify,
    readRevision: async shard => 'rev-' + shard['X-Universus-Shard'],
    $: (selector, list) => list[selector], $$: (_, list) => list.boxes, ...options
  };
  return new Function(...Object.keys(env), script)(...Object.values(env));
}
const one = { id: 8, username: '<Ada>', shardId: 'west', universeId: 1, state: 'active', showBadge: true };
const two = { ...one, universeId: 2, shardId: 'east', state: 'paused' };
const three = { ...two, id: 10, username: 'C' };
const roster = (...items) => new Map(items.map(item => [load().botKey(item), item]));

test('bot row actions use a named icon and tooltip without a visible text label', () => {
  for (const act of ['create','inspect','turns','edit','pause','resume','remove']) {
    const html = load().botAction(act, 'west:8', act, one.username);
    assert.ok(html.includes(`aria-label="${act} · &lt;Ada>"`));
    assert.ok(html.includes(`data-tip="${act} · &lt;Ada>"`));
    assert.match(html, /<path d="M/);
    assert.equal(html.replace(/^<button[\s\S]*?<svg/, '<svg').replace(/<[^>]*>/g, '').trim(), '');
  }
});

test('select page preserves other shards even for identical ids, and clear removes hidden selections', () => {
  const { botSelection, botIdentity } = load();
  const selected = new Map();
  const input = i => ({ dataset: { botIndex: i }, focus() {}, addEventListener(name, act) { this[name] = act; } });
  function page(rows) {
    const all = input(), boxes = rows.map((row, i) => input(i));
    const list = { boxes, '[data-bot-page]': all, '[data-bot-count]': {}, '[data-bot-tools]': {},
      '[data-act="batch-pause"]': {}, '[data-act="batch-resume"]': {} };
    return { all, boxes, clear: botSelection(list, rows, selected) };
  }
  const first = page([one]);
  first.all.checked = true;
  first.all.change();
  const next = page([two, three]);
  assert.equal(next.boxes[0].checked, false);
  next.boxes[0].checked = true;
  next.boxes[0].change();
  assert.equal(next.all.indeterminate, true);
  assert.deepEqual([...selected.values()], [one, two]);
  assert.ok(page([one]).all.checked);
  next.clear();
  assert.equal(selected.size, 0);
  assert.match(botIdentity(one), /href="\/staff\/players\?id=8&amp;shard=west"/);
  assert.doesNotMatch(load({ can: () => false }).botIdentity(one), /<a |<Ada>/);
});

test('batch settings send only entered fields, keep failed targets, and check each shard revision', async () => {
  const writes = [];
  const selected = roster(one, two, three);
  const { botBatchPlan, submitBotBatch } = load({
    askFields: async () => ({ activeFromHour: 0, showBadge: false, difficulty: null }),
    staffApi: async (path, { method, headers, body }) => {
      if (!method) return { bots: [path.endsWith('after=9') ? { ...three, showBadge: false } :
        headers['X-Universus-Shard'] === 'west' ? one : two] };
      writes.push({ path, method, headers, body: JSON.parse(body) });
      if (headers['X-Universus-Shard'] === 'west') throw new Error('denied');
      return {};
    }
  });
  const plan = await botBatchPlan('edit', selected);
  const failures = await submitBotBatch(plan, 'reviewed', selected, () => {});
  assert.deepEqual(failures.map(f => f.message), ['denied', 'configuration.conflict.title']);
  assert.deepEqual([...selected.values()], [one, three]);
  assert.deepEqual(writes.map(r => r.headers['X-Universus-Seen-Revision']), ['rev-west', 'rev-east']);
  assert.notEqual(writes[0].body.commandId, writes[1].body.commandId);
  for (const { method, path, body } of writes) {
    assert.equal(method, 'PATCH');
    assert.equal(path, '/api/admin/bots/8');
    assert.deepEqual(body, { activeFromHour: 0, showBadge: false, reason: 'reviewed', commandId: body.commandId });
  }
});

test('only eligible state transitions, no batch removal, no editing without config permission', async () => {
  const selected = roster(one, two, { ...three, state: 'removing' });
  const { botBatchPlan } = load({ can: () => false });
  assert.deepEqual((await botBatchPlan('pause', selected)).bots, [one]);
  assert.deepEqual((await botBatchPlan('resume', selected)).bots, [two]);
  assert.equal(await botBatchPlan('edit', selected), undefined);
  assert.equal(await botBatchPlan('remove', selected), undefined);
});

test('batch schedule previews the exact UTC range saved on each shard and skips stale changes', async () => {
  const found = [one,two,three].map(bot => ({ ...bot, activeFromHour: 0, activeHours:24 }));
  const selected = roster(...found);
  const writes = [];
  const { botBatchPlan, submitBotBatch } = load({
    askFields: async ({ fields,values }) => {
      assert.deepEqual(fields.map(field => field.name), ['activeFromHour','activeHours']);
      assert.deepEqual(values, { activeFromHour:0, activeHours:8 });
      return { activeFromHour:22, activeHours:5 };
    },
    staffApi: async (path, { method, headers, body }) => {
      const shard = headers['X-Universus-Shard'];
      if (!method) return { bots: [path.endsWith('after=9') ? { ...found[2], activeHours:6 } :
        shard === 'west' ? found[0] : found[1]] };
      assert.equal(method,'PATCH');
      const sent = JSON.parse(body);
      assert.equal(sent.reason,'UTC plan');
      writes.push([shard,sent.activeFromHour,sent.activeHours]);
      return {};
    }
  });
  assert.equal(await load({can:()=>false}).botBatchPlan('schedule',selected),undefined);
  const plan = await botBatchPlan('schedule',selected);
  assert.deepEqual(plan.bots.map((bot,i) => plan.describe(bot,i)[1]), [
    '22:00 – 03:00 UTC','06:00 – 11:00 UTC','14:00 – 19:00 UTC'
  ]);
  const failures = await submitBotBatch(plan,'UTC plan',selected,()=>{});
  assert.deepEqual(writes, [['west',22,5],['east',6,5]]);
  assert.equal(failures[0].bot.id,10);
  assert.deepEqual([...selected.values()],[found[2]]);
});

test('each admin locale explains the timeline and distribution controls', () => {
  for (const locale of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const words = JSON.parse(readFileSync(new URL('../locales/' + locale + '/configuration.json',import.meta.url),'utf8'));
    for (const key of ['drag','spread','spread_hint','batch.schedule','batch.schedule_hint']) {
      assert.ok(words['configuration.bots.' + key], locale + '/' + key);
    }
  }
});

test('bot page refinements match exact IDs, planets, coordinates and overnight activity', () => {
  const { botMatches } = load();
  const bot = { ...one, personality: 'miner', failures: 2, activeFromHour: 22, activeHours: 4,
    worlds: [{ name: 'Talos', galaxy: 2, system: 146, position: 8 }] };
  for (const term of [' #8 ', 'adA', 'TALOS', '2:146:8', '']) {
    assert.ok(botMatches(bot, { term, personality: 'miner', failures: true, hour: '0' }));
  }
  for (const condition of [{ term: '#80' }, { term: '2:146:88' }, { personality: 'trader' }, { hour: '2' }]) {
    assert.equal(botMatches(bot, { term: '', ...condition }), false);
  }
  assert.equal(botMatches({ ...bot, failures: 0 }, { term: '', failures: true }), false);
});

test('select visible bots respects refinements and clearing filters preserves previous picks', () => {
  const input = (dataset = {}) => ({ dataset, focus() {}, addEventListener(name, act) { this[name] = act; } });
  const all = input(), reset = input(), term = { ...input({ sift: 'term' }), type: 'search', value: '' };
  const boxes = [input({ botIndex: 0 }), input({ botIndex: 1 })], rows = [{}, {}];
  const list = { '[data-bot-page]': all, '[data-bot-count]': {}, '[data-bot-tools]': {},
    '[data-act="batch-pause"]': {}, '[data-act="batch-resume"]': {}, '[data-reset-sift]': reset,
    '[data-bot-index]': boxes, 'tbody tr': rows, '[data-sift]': [term], '[data-matches]': {} };
  const selected = roster(two);
  const { botSelection } = load({ $$: (selector, root) => root[selector] });
  botSelection(list, [one, three], selected, { term: '' });
  term.value = 'Ada';
  term.input();
  assert.deepEqual(rows.map(row => row.hidden), [false, true]);
  all.checked = true;
  all.change();
  assert.deepEqual([...selected.values()], [two, one]);
  reset.click();
  assert.deepEqual(rows.map(row => row.hidden), [false, false]);
  assert.ok(all.indeterminate);
  assert.deepEqual([...selected.values()], [two, one]);
});
