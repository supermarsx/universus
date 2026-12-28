// The live connection of src/client/realtime.js against a fake browser and
// clock. Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/realtime.js', import.meta.url), 'utf8');

function browser(t) {
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'] });
  t.mock.method(Math, 'random', () => 1);
  const window = new EventTarget();
  Object.assign(window, {
    location: { protocol: 'https:', host: 'universus.test' },
    setTimeout, clearTimeout, setInterval, clearInterval
  });
  const document = new EventTarget();
  document.visibilityState = 'visible';
  const navigator = { onLine: true };
  const sockets = [];
  class WebSocket {
    static OPEN = 1;
    readyState = 1;
    sent = [];
    closed = false;
    constructor(url) { this.url = url; sockets.push(this); }
    send(text) { this.sent.push(JSON.parse(text)); }
    close() { this.closed = true; }
    frame(value) { this.onmessage({ data: JSON.stringify(value) }); }
  }
  const signedOutHandlers = new Set();
  const calls = [];
  const captureApi = async (path) => { calls.push(path); return { ok: true }; };
  const realtime = new Function('window', 'document', 'navigator', 'WebSocket', 'signedOutHandlers', 'captureApi', `${source}\nreturn realtime;`)(window, document, navigator, WebSocket, signedOutHandlers, captureApi);
  const states = [];
  const events = [];
  realtime.onState(({ state }) => states.push(state));
  realtime.on((event) => events.push(event));
  return { t, window, document, navigator, sockets, signedOutHandlers, calls, realtime, states, events, last: () => sockets.at(-1), tick: (ms) => t.mock.timers.tick(ms) };
}

test('connects to its own site and becomes live when the server is ready', (t) => {
  const b = browser(t);
  b.realtime.start();
  assert.equal(b.last().url, 'wss://universus.test/ws');
  b.last().frame({ type: 'ready' });
  assert.deepEqual(b.states, ['connecting', 'live']);
});

test('waits longer after each failure, up to a minute', (t) => {
  const b = browser(t);
  b.realtime.start();
  const waits = [];
  for (let failure = 0; failure < 9; failure += 1) {
    const before = b.sockets.length;
    b.last().onclose({ code: 1006 });
    let waited = 0;
    while (b.sockets.length === before) { b.tick(500); waited += 500; }
    waits.push(waited);
  }
  assert.deepEqual(waits, [1000, 2000, 4000, 8000, 16000, 32000, 60000, 60000, 60000]);
  // Looks now and then whether the session is over, which a socket cannot tell.
  assert.deepEqual(b.calls, Array(3).fill('/api/auth/session'));
});

test('only the updater marker changes reconnecting and retries stay updating until ready', async (t) => {
  const b = browser(t);
  const checks = [];
  b.window.fetch = async (path, init) => {
    checks.push([path, init.credentials, init.cache]);
    return new Response(null, {status: 503, headers: {'X-Universus-Update': '1'}});
  };
  b.realtime.start();
  b.last().frame({ type: 'ready' });
  b.last().onclose({ code: 1006 });
  await Promise.resolve();
  assert.equal(b.states.at(-1), 'updating');
  b.tick(1000);
  assert.equal(b.states.at(-1), 'updating');
  b.last().onclose({ code: 1006 });
  assert.deepEqual(checks, [['/ready', 'omit', 'no-store']]);
  b.tick(2000);
  b.last().frame({ type: 'ready' });
  assert.equal(b.states.at(-1), 'live');
});

test('generic failures stay reconnecting, API signals count and old probes cannot undo recovery', async (t) => {
  const b = browser(t);
  b.window.fetch = async () => new Response(null, {status: 503});
  b.realtime.start();
  b.last().onclose({ code: 1006 });
  await Promise.resolve();
  assert.equal(b.states.at(-1), 'reconnecting');
  b.document.dispatchEvent(new Event('universus:updating'));
  assert.equal(b.states.at(-1), 'updating');
  b.tick(1000);
  b.last().frame({ type: 'ready' });
  b.tick(20000);
  let resolve;
  b.window.fetch = () => new Promise(done => { resolve = done; });
  b.last().onclose({ code: 1006 });
  b.tick(1000);
  b.last().frame({ type: 'ready' });
  resolve(new Response(null, {status: 503, headers: {'X-Universus-Update': '1'}}));
  await Promise.resolve();
  assert.equal(b.states.at(-1), 'live');
  b.last().onclose({ code: 1006 });
  assert.equal(b.states.at(-1), 'reconnecting');
});

test('finds out why the server ended the connection', (t) => {
  const b = browser(t);
  b.realtime.start();
  b.last().frame({ type: 'ready' });
  b.last().onclose({ code: 1008 });
  // A game route: it also refuses an account that has to verify its address.
  assert.deepEqual(b.calls, ['/api/users/me']);
});

test('asks everyone to load again after a gap, but not at a quick first connection', (t) => {
  const b = browser(t);
  b.realtime.start();
  b.last().frame({ type: 'ready' });
  assert.deepEqual(b.events, []);
  b.last().onclose({ code: 1006 });
  assert.equal(b.states.at(-1), 'reconnecting');
  b.tick(1000);
  b.last().frame({ type: 'ready' });
  assert.deepEqual(b.events, [{ type: 'resync' }]);
  assert.equal(b.states.at(-1), 'live');
});

test('asks everyone to load again if the first connection came late', (t) => {
  const b = browser(t);
  b.realtime.start();
  // The pages have read their state by now, and nobody heard what came after.
  b.tick(1500);
  b.last().frame({ type: 'ready' });
  assert.deepEqual(b.events, [{ type: 'resync' }]);
});

test('asks everyone to load again if the first attempts failed', (t) => {
  const b = browser(t);
  b.realtime.start();
  b.last().onclose({ code: 1006 });
  b.tick(1000);
  b.last().frame({ type: 'ready' });
  assert.deepEqual(b.events, [{ type: 'resync' }]);
});

test('notices a dead connection by the missing answer to a ping', (t) => {
  const b = browser(t);
  b.realtime.start();
  const first = b.last();
  first.frame({ type: 'ready' });
  b.tick(25000);
  assert.equal(first.sent[0].type, 'ping');
  first.frame({ type: 'pong' });
  b.tick(10000);
  assert.equal(b.states.at(-1), 'live');
  b.tick(15000);
  b.tick(10000);
  assert.equal(first.closed, true);
  assert.equal(b.states.at(-1), 'reconnecting');
});

test('shows that the browser is offline and returns at once when it is not', (t) => {
  const b = browser(t);
  b.realtime.start();
  b.last().frame({ type: 'ready' });
  b.navigator.onLine = false;
  b.window.dispatchEvent(new Event('offline'));
  assert.equal(b.states.at(-1), 'offline');
  b.tick(600000);
  assert.equal(b.sockets.length, 1);
  b.navigator.onLine = true;
  b.window.dispatchEvent(new Event('online'));
  assert.equal(b.sockets.length, 2);
});

test('stays closed after a logout, whatever happens next', (t) => {
  for (const during of ['live', 'waiting']) {
    const b = browser({ mock: t.mock });
    b.realtime.start();
    b.last().frame({ type: 'ready' });
    if (during === 'waiting') b.last().onclose({ code: 1006 });
    b.signedOutHandlers.forEach((stop) => stop());
    assert.equal(b.last().closed, true);
    assert.equal(b.states.at(-1), 'stopped');
    b.window.dispatchEvent(new Event('online'));
    b.document.dispatchEvent(new Event('visibilitychange'));
    b.realtime.retryNow();
    b.tick(600000);
    assert.equal(b.sockets.length, 1, during);
    t.mock.reset();
    t.mock.timers.reset();
  }
});

test('hands on an event once', (t) => {
  const b = browser(t);
  b.realtime.start();
  b.last().frame({ type: 'ready' });
  const event = { type: 'event', event_id: 'a', channel: 'player:1', event: '{"kind":"build"}' };
  b.last().frame(event);
  b.last().frame(event);
  assert.equal(b.events.length, 1);
  assert.deepEqual(b.events[0].data, { kind: 'build' });
});
