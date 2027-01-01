// What a page says in time: that the session is about to end (A11-012, on both
// sites), and that an attack is coming (A11-008).
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8');
const part = (path, pattern) => read(path).match(pattern)?.[0] ?? assert.fail(`${path}: ${pattern}`);
const run = (scope, source, result) => new Function(...Object.keys(scope), `${source}\nreturn ${result};`)(...Object.values(scope));

const START = Date.parse('2026-12-23T12:00:00Z');
const WATCH = part('app-web-frontend/src/client/components.js', /const SESSION_WARNING[\s\S]*?\n {2}\}\n(?=\n {2}\/\*\* I18-007)/);
const CLOCK = part('app-web-frontend/src/client/components.js', /function startServerClock[\s\S]*?\n {2}\}\n/);

/** A page whose timers run by hand. `shown` has the notices that are open. */
function page() {
  const state = { now: START, shown: [], said: 0 };
  let beat = () => {};
  const scope = {
    serverNow: () => state.now,
    language: 'en-GB',
    document: { addEventListener() {} },
    window: { setInterval: (task) => { beat = task; return 1; }, clearInterval() { beat = () => {}; } },
    signedOutHandlers: new Set(),
    t: (key, values) => `${key} ${JSON.stringify(values ?? {})}`,
    numeric: (value) => Number(value) || 0,
    notify: (notice) => {
      state.shown.push(notice);
      state.said += 1;
      return () => { state.shown = state.shown.filter((other) => other !== notice); };
    }
  };
  const wait = (seconds) => { for (let past = 0; past < seconds; past += 5) { state.now += 5000; beat(); } };
  return { state, scope, wait };
}

test('the end of a session is told once, two minutes before', () => {
  const { state, scope, wait } = page();
  const action = { label: 'on', run() {} };
  let end = START + 600_000;
  run(scope, WATCH, 'watchSession')(() => end, action);
  wait(475);
  assert.equal(state.said, 0);
  wait(5);
  assert.equal(state.said, 1);
  assert.equal(state.shown[0].action, action);
  assert.ok(end - state.now >= 115_000, 'two minutes are left, less the time between two looks');
  wait(30);
  assert.equal(state.said, 1, 'it is not repeated');
  // Going on takes the warning away, and the next end is told again.
  end += 600_000;
  wait(5);
  assert.deepEqual(state.shown, []);
  wait(600);
  assert.equal(state.said, 2);
});

test('the time of the server is shown in UTC and goes on (I18-007)', () => {
  const { state, scope } = page();
  const node = {};
  let beat;
  scope.window.setInterval = (task, _, argument) => { beat = () => task(argument); };
  run({ ...scope, $: () => null, $$: () => [node] }, CLOCK, 'startServerClock')();
  assert.equal(node.textContent, '12:00:00 UTC');
  state.now += 61_000;
  beat();
  assert.equal(node.textContent, '12:01:01 UTC');
});

test('a page that does not know the end says nothing', () => {
  const { state, scope, wait } = page();
  run(scope, WATCH, 'watchSession')(() => 0);
  wait(600);
  assert.equal(state.said, 0);
});

test('the admin session counts from its last use, but not past its fixed end', () => {
  const { state, scope } = page();
  const times = part('app-admin-web/src/client/session.js', /const USE_NOTED[\s\S]*?\n {2}\}\)\(\);/);
  const meta = (name) => ({ 'session-idle': '900', 'session-ends': '1500' })[name];
  const session = run({ ...scope, meta, SESSION_WARNING: 120_000 }, times, 'sessionTimes');
  // The server may have noted the last use 15 seconds earlier.
  assert.equal(session.end(), START + 885_000);
  assert.equal(session.isLast(), false);
  state.now += 700_000;
  session.used();
  assert.equal(session.end(), START + 1_500_000);
  state.now = START + 1_400_000;
  session.used();
  assert.equal(session.end(), START + 1_500_000);
  assert.equal(session.isLast(), true);
  session.learn(900, 28_800);
  assert.equal(session.isLast(), false);
  assert.equal(session.end(), state.now + 885_000);
});

test('the admin footer counts down locally, handles activity and stops at sign-out', () => {
  const { state, scope, wait } = page();
  const source = part('app-admin-web/src/client/session.js', /const USE_NOTED[\s\S]*?\n {2}startSessionClock\(\);/);
  const bottom = { offsetHeight: 103 };
  const clock = { hidden: true, closest: () => bottom, classList: { toggle: (_, value) => { clock.ending = value; } } };
  const time = { closest: () => clock };
  const meta = (name) => ({ 'session-idle': '900', 'session-ends': '1500' })[name];
  scope.document.documentElement = { style: { setProperty: (name, value) => { state[name] = value; } } };
  scope.document.removeEventListener = () => {};
  class ResizeObserver { observe() {} disconnect() { state.disconnected = true; } }
  const session = run({ ...scope, meta, $: () => time, ResizeObserver, SESSION_WARNING: 120_000 }, source, 'sessionTimes');
  assert.equal(clock.hidden, false);
  assert.equal(state['--admin-bottom'], '103px');
  assert.equal(time.textContent, '00:14:45');
  assert.equal(time.dateTime, 'PT885S');
  wait(770);
  assert.equal(time.textContent, '00:01:55');
  assert.ok(clock.ending);
  session.used();
  wait(5);
  assert.equal(time.textContent, '00:12:05', 'the absolute end wins after activity');
  assert.equal(clock.ending, false);
  wait(730);
  assert.equal(time.textContent, '00:00:00');
  session.learn(9000, 3606);
  wait(5);
  assert.equal(time.textContent, '01:00:01', 'a renewed session');
  scope.signedOutHandlers.forEach((handler) => handler());
  wait(5);
  assert.equal(time.textContent, '01:00:01');
  assert.ok(clock.hidden && state.disconnected);
});

test('an attack is announced at once and once, whatever the preferences say', async () => {
  const source = part('app-web-frontend/src/client/social/notifications.js', /const noticeAlerts = [\s\S]*?\n {2}\}\)\(\);/);
  const said = [];
  let hear;
  let list = [];
  const attack = (id, event = 'incoming_attack') => ({ id, type: 'under_attack', priority: 5, createdAt: START / 1000, metadata: { event } });
  const scope = {
    captureApi: async (path) => (path.includes('preferences') ? { ok: false } : { ok: true, value: list }),
    numeric: (value) => Number(value) || 0,
    unixOf: Number,
    serverNow: () => START + 5000,
    id: String,
    t: (key) => key,
    notify: (notice) => said.push(notice),
    noticeAddress: () => '/overview',
    noticeTitle: (notice) => notice.metadata.event,
    noticeText: () => '[1:2:3] to [1:2:4]',
    window: { clearTimeout() {}, setTimeout: (task) => { scope.done = task(); }, location: { pathname: '/shop' } },
    // The page is looked at, which is when a browser alert would not be shown.
    document: { visibilityState: 'visible' },
    signedOutHandlers: new Set(),
    realtime: { on: (handler) => { hear = handler; } },
    playTone() {}
  };
  run(scope, source, 'noticeAlerts').start();
  const news = async (notices) => {
    list = notices;
    hear({ data: { eventType: 'notification.created' } });
    await scope.done;
  };
  await news([attack(1), { ...attack(2), metadata: { event: 'building_complete' } }]);
  assert.deepEqual(said.map(({ tone, title, text }) => [tone, title, text]), [['danger', 'incoming_attack', '[1:2:3] to [1:2:4]']]);
  await news([attack(1), attack(3, 'incoming_missiles')]);
  assert.deepEqual(said.map(({ title }) => title), ['incoming_attack', 'incoming_missiles']);
});

test('only trusted active input renews staff idle time, throttled and bounded by fixed expiry', async () => {
  const { state, scope } = page();
  const source = part('app-admin-web/src/client/session.js', /const USE_NOTED[\s\S]*?\n {2}watchStaffInput\(\);/);
  const meta = name => ({ 'session-idle': '300', 'session-ends': '480' })[name];
  const handlers = new Map();
  scope.document.addEventListener = (name, callback) => handlers.set(name, callback);
  scope.document.removeEventListener = name => handlers.delete(name);
  const calls = [];
  const api = path => {
    const request = Promise.withResolvers();
    calls.push({ path, request });
    return request.promise;
  };
  const session = run({ ...scope, meta, api, signedOut: false, STEP_CODES: new Set(), $: () => null, SESSION_WARNING: 120000 }, source, 'sessionTimes');
  const input = (type, options = {}) => handlers.get(type)({ type, isTrusted: true, ...options });
  state.now += 29000;
  await input('pointerdown');
  state.now += 1000;
  await input('pointermove');
  await input('keydown', { repeat: true });
  await input('keydown', { isTrusted: false });
  scope.document.hidden = true;
  await input('wheel');
  scope.document.hidden = false;
  assert.equal(calls.length, 0);
  const first = input('pointermove', { movementX: 1 });
  await input('keydown');
  assert.equal(calls.length, 1);
  assert.equal(calls[0].path, '/api/admin/session');
  assert.equal(session.end(), START + 285000);
  calls[0].request.resolve({ open: true, idleSeconds: 300, endsInSeconds: 480 });
  await first;
  assert.equal(session.end(), START + 315000);
  state.now += 30000;
  const next = input('keydown');
  calls[1].request.reject(Error('offline'));
  await next;
  await input('pointerdown');
  assert.equal(calls.length, 2);
  assert.equal(session.end(), START + 315000);
  state.now += 150000;
  const third = input('wheel');
  calls[2].request.resolve({ open: true, idleSeconds: 300, endsInSeconds: 900 });
  await third;
  assert.equal(session.end(), START + 480000);
  state.now += 300000;
  await input('keydown');
  assert.equal(calls.length, 3);
  scope.signedOutHandlers.forEach(stop => stop());
  assert.equal(handlers.size, 0);
});
