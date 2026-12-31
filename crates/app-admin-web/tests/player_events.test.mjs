import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const scripts = ['common', 'player_events', 'seasons', 'game'].map(name => read('src/client/configuration/' + name + '.js'));
const universe = { id: 5, name: 'Fifth' };
const now = Date.UTC(2029, 0, 1) / 1000;
const sample = { id: 88, universeId: 5, title: '<title>', message: '<script>', startsAt: now, endsAt: now + 60, playerIds: [9], claims: 7, rewardDm: 40 };

function setup(permissions = ['game:events', 'admin:manage'], events = [sample]) {
  const calls = [];
  const clock = { now: () => now * 1000 };
  const env = {
    apiPrefix: '/staff', can: key => permissions.includes(key), clock, formatDuration: String, formatNumber: String,
    t: key => key, escapeHtml: text => String(text).replaceAll('<', '&lt;'), FIELD_TYPES: {}, SEASON_TONES: {},
    section: (heading, table) => heading + table, actions: (...args) => args.join(' '), actButton: String, statusChip: String,
    dataTable: ({ rows, columns }) => rows.flatMap(row => columns.map(c => (c.html || c.value)(row))).join(' '),
    staffApi: async (path, options) => { calls.push({ path, ...options }); return { events }; },
    loadPanel: async (target, read, show) => show(await read(), 'revision-5', () => {}),
    wireActions: (target, actions) => { target.actions = actions; }, changeSomething: options => options
  };
  const universeOf = scripts[0].split('\n').find(line => line.includes('const universeOf ='));
  const load = new Function(...Object.keys(env), universeOf + '\n' + scripts[1] + '\nreturn {playerEventIds, playerEventEditor, showPlayerEvents, playerEventState};');
  return { ...load(...Object.values(env)), clock, calls, utc: env.FIELD_TYPES.eventUtc };
}

test('explicit audience, UTC scheduling, maximum duration and scoped player IDs', () => {
  const { playerEventEditor, playerEventIds, utc } = setup();
  const editor = playerEventEditor(universe);
  const checkDate = editor.fields.find(field => field.name === 'startsAt').check;
  const startsAt = utc.read({}, { value: '2029-01-02T09:30' });
  assert.equal(startsAt, Date.UTC(2029, 0, 2, 9, 30) / 1000);
  assert.equal(checkDate(startsAt), '');
  assert.ok(checkDate(now - 1) && checkDate(now + 366 * 86400));
  const values = { title: 'New', message: 'Hello', when: 'later', startsAt, duration: 'custom', minutes: 43200, rewardDm: 1000, audience: 'ids', playerIds: '1, 2\n345' };
  const { body, path } = editor.request(values);
  assert.equal(path, '/api/admin/events');
  assert.deepEqual(body, { enabled: true, title: 'New', message: 'Hello', universeId: 5, startsAt, endsAt: startsAt + 30 * 86400, rewardDm: 1000, playerIds: [1, 2, 345] });
  for (const bad of ['', ' ', '0', '-1', '1e3', '2,2', '1.2', '2147483648', '3,x', Array.from({ length: 101 }, (_, i) => i + 1).join(',')]) {
    assert.equal(playerEventIds(bad), null);
    assert.throws(() => editor.request({ ...values, playerIds: bad }));
  }
});

test('immediate events use server time and preserve times across retries', () => {
  const { playerEventEditor, clock } = setup();
  const editor = playerEventEditor(universe);
  const values = { ...editor.values, title: 'New', message: 'Hello', audience: 'all', playerIds: '54', duration: 60 };
  assert.throws(() => editor.request({ ...values, audience: null }));
  const body = editor.request(values).body;
  assert.equal(body.startsAt, now);
  assert.equal(body.endsAt, now + 3600);
  assert.deepEqual(body.playerIds, []);
  clock.now = () => (now + 5) * 1000;
  assert.deepEqual(editor.request(values).body, body);
  editor.preview(values);
  assert.equal(editor.request(values).body.startsAt, now + 5);
});

test('both permissions are required and mismatched universes fail closed', async () => {
  for (const permissions of [[], ['game:events'], ['admin:manage']]) {
    const { showPlayerEvents, calls } = setup(permissions);
    await showPlayerEvents({}, universe);
    assert.equal(calls.length, 0);
  }
  await assert.rejects(setup(undefined, [{ ...sample, universeId: 8 }]).showPlayerEvents({}, universe));
});

test('statuses, claim counts, escaped copy and cancellation use the selected universe', async () => {
  const { showPlayerEvents, playerEventState, calls } = setup();
  assert.equal(playerEventState(sample, now - 1), 'scheduled');
  assert.equal(playerEventState(sample, now), 'running');
  assert.equal(playerEventState(sample, now + 60), 'closed');
  assert.equal(playerEventState({ ...sample, cancelled: true }), 'cancelled');
  const target = {};
  await showPlayerEvents(target, universe);
  assert.deepEqual(calls, [{ path: '/api/admin/events?universeId=5', headers: { 'X-Universus-Universe': '5' } }]);
  assert.match(target.innerHTML, /&lt;script>/);
  assert.match(target.innerHTML, /40 7 toggle-event cancel-event/);
  const cancel = target.actions['cancel-event']('88');
  assert.equal(cancel.command, true);
  assert.equal(cancel.danger, true);
  assert.deepEqual(cancel.shard, calls[0].headers);
  assert.deepEqual(cancel.request(), { path: '/api/admin/events/88/cancel', body: { universeId: 5 } });
});

test('all event labels are available in all admin languages and scripts share a scope', () => {
  new Function(scripts.join('\n'));
  const keys = new Set(scripts.join('\n').match(/configuration\.timed\.[a-z_]+/g));
  for (const language of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT']) {
    const locale = JSON.parse(read('locales/' + language + '/configuration.json'));
    for (const key of keys) assert.ok(locale[key], language + ' ' + key);
  }
});

test('disabled events keep their audience and schedule and can be activated until expiry', async () => {
  const event = { ...sample, enabled: false };
  const { playerEventState, playerEventEditor, showPlayerEvents, clock } = setup(undefined, [event]);
  assert.equal(playerEventState(event), 'disabled');
  const draft = playerEventEditor(universe).request({ ...event, audience: 'ids', playerIds: '9', duration: 60 });
  assert.equal(draft.body.enabled, false);
  assert.deepEqual(draft.body.playerIds, [9]);
  const target = {};
  await showPlayerEvents(target, universe);
  assert.deepEqual(target.actions['toggle-event']('88').request(),
    { path: '/api/admin/events/88/enabled', body: { universeId: 5, enabled: true } });
  clock.now = () => event.endsAt * 1000;
  assert.equal(playerEventState(event), 'closed');
  assert.equal(target.actions['toggle-event']('88'), undefined);
});

test('advance feed announcements use UTC, are optional, and must precede the start', () => {
  const { playerEventEditor, utc } = setup();
  const values = { title: 'Preview', message: 'Hello', when: 'later', startsAt: now + 3600, duration: 60, audience: 'all', rewardDm: 0 };
  const editor = playerEventEditor(universe);
  const field = editor.fields.find(f => f.name === 'announceAt');
  assert.equal(field.optional, true);
  assert.equal(utc.read(field, { value: '' }), null);
  const announceAt = utc.read(field, { value: '2029-01-01T00:30' });
  assert.equal(announceAt, now + 1800);
  for (const bad of [now - 1, now + 3600, now + 3601, NaN]) {
    assert.throws(() => editor.request({ ...values, announceAt: bad }));
  }
  assert.equal(editor.request({ ...values, announceAt }).body.announceAt, announceAt);
  const immediate = playerEventEditor(universe).request({ ...values, when: 'now', announceAt });
  assert.equal(immediate.body.announceAt, undefined);
});

test('open-ended presets keep conditions and remain available to activate, disable or cancel', async () => {
  const condition = { metric:'research', min:0, max:1000000000000, players:3, latch:true };
  const draft = { ...sample, endsAt:null, condition, conditionMet:false, enabled:false };
  const { playerEventState, playerEventEditor, showPlayerEvents, clock } = setup(undefined,[draft]);
  const values = { ...draft, duration:'open', audience:'all', when:'now' };
  const editor = playerEventEditor(universe);
  assert.match(editor.preview(values), /configuration.timed.no_end/);
  const { body } = editor.request(values);
  assert.deepEqual(body.condition, condition);
  assert.equal(body.endsAt, null);
  assert.equal(body.enabled,false);
  clock.now = () => (now + 999999) * 1000;
  assert.equal(playerEventState(draft),'disabled');
  assert.equal(playerEventState({ ...draft, enabled:true }),'waiting');
  assert.equal(playerEventState({ ...draft, enabled:true, conditionMet:true }),'running');
  const target = {};
  await showPlayerEvents(target, universe);
  assert.match(target.innerHTML,/configuration.timed.no_end/);
  assert.match(target.innerHTML,/configuration.timed.players ≥ 3/);
  assert.match(target.innerHTML,/configuration.timed.latch/);
  assert.equal(target.actions['toggle-event']('88').request().body.enabled,true);
  assert.equal(target.actions['cancel-event']('88').danger,true);
});

test('event requirements accept zero and inclusive limits, reject inverted ranges or misplaced counts', () => {
  const { playerEventEditor } = setup();
  const request = condition => playerEventEditor(universe).request({ ...sample, duration:15, audience:'all', condition }).body.condition;
  for (const metric of ['total','economy','research','military']) {
    const condition = { metric, min:8, max:8, players:1000000000 };
    assert.deepEqual(request(condition),condition);
  }
  for (const condition of [{metric:'utcHour',min:0,max:23},{metric:'population',max:0,latch:true}]) {
    assert.deepEqual(request(condition),condition);
  }
  for (const condition of [
    {metric:'other',min:0}, {metric:'total'}, {metric:'population',min:1,players:1}, {metric:'utcHour',min:24},
    {metric:'utcHour',max:-1}, {metric:'military',min:2,max:1}, {metric:'economy',min:1.2},
    {metric:'total',max:1000000000001}, {metric:'total',min:0,players:0}, {metric:'total',max:1,players:1000000001}
  ]) assert.throws(() => request(condition));
});

test('group conditions require 2–8 complete leaves and a single shared latch', () => {
  const { playerEventEditor } = setup();
  const leaf = { metric:'utcHour', min:13, max:17, latch:false };
  const draft = { ...sample, audience:'all', duration:'until', endsAt:now + 30*86400 };
  const save = extra => playerEventEditor(universe).request({ ...draft, ...extra }).body;
  for (const mode of ['any','all']) {
    const condition = { mode, conditions: [leaf, {metric:'military',players:2,min:100}], latch:true };
    assert.deepEqual(save({ condition }).condition, condition);
    assert.equal(save({ condition }).endsAt, draft.endsAt);
    for (const group of [[leaf], Array(9).fill(leaf), [leaf,{...leaf,latch:true}], [leaf,condition], [leaf,null], [leaf,{}]]) {
      assert.throws(() => save({ condition:{mode,conditions:group} }));
    }
  }
  assert.throws(() => save({ condition:{mode:'other',conditions:[leaf,leaf]} }));
  for (const endsAt of [now,now - 1,draft.endsAt+1,null]) assert.throws(() => save({ endsAt }));
});

test('direct event authoring never substitutes a stale, missing or merged universe', async () => {
  const calls = [];
  const env = {
    FIELD_TYPES:{}, can:()=>true, staffAddress:()=>({ searchParams:new URLSearchParams('tab=new-event&universe=55') }),
    registerView:(name, handler)=>{ if (name==='seasons') env.view=handler; }, t:String, escapeHtml:String,
    finish(){}, section:String, universeOf:row=>row,
    loadPanel:async (root,read,show)=>show(await read()),
    staffApi:async path=>{ calls.push(path); return { universes:[{id:5},{id:55,mergedInto:5}] }; }
  };
  const show = new Function(...Object.keys(env), scripts[1] + scripts[2] + ';return showNewPlayerEvent')(...Object.values(env));
  for (const missing of [null,'','0','-1']) await show({},missing);
  assert.deepEqual(calls,[]);
  await assert.rejects(env.view({}), /configuration.settings.unavailable/);
  assert.deepEqual(calls,['/api/admin/places']);
});
