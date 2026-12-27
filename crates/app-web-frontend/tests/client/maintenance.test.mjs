import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');
const core = read('src/client/core.js');
const visits = read('src/client/visits.js');
const updates = visits.slice(visits.indexOf('  const playerUpdates ='), visits.indexOf('  /** The view that is shown:'));
const texts = JSON.parse(read('locales/en-US/shell.json'));
const step = () => new Promise(resolve => setImmediate(resolve));

function game(responses, player = true) {
  const timers = new Map(), calls = [], notices = [], replacements = [];
  const window = Object.assign(new EventTarget(), {
    location: { pathname: '/overview', assign() {} },
    setTimeout(run, delay) { timers.set(run, delay); return run; },
    clearTimeout(run) { timers.delete(run); }
  });
  const document = Object.assign(new EventTarget(), {
    querySelector: () => null, cookie: '', documentElement: { lang: 'en-US' },
    body: { classList: { contains: cls => player && cls === 'app' } }
  });
  const fetch = async (url, init) => {
    calls.push([url.replace('/game-api',''), init.method || 'GET']);
    const [status, payload, headers] = responses.shift();
    return new Response(typeof payload === 'string' ? payload : JSON.stringify(payload), {
      status, headers: { 'Content-Type': 'application/json', ...headers }
    });
  };
  const env = {
    globalThis: { universusText: texts }, document, window, fetch,
    showUniverseShut: ({ code }) => replacements.push(code),
    localText: notice => notice?.['en-US'] || '',
    notify: config => { notices.push(config); return () => { config.removed = true; }; }
  };
  const api = new Function(...Object.keys(env), 'return ' + core + '\nconst UNIVERSE_SHUT={universe_maintenance:1,universe_closed:1};\n' +
    updates + '\nreturn {api, leaveSession};})();')(...Object.values(env));
  return { ...api, calls, notices, timers, replacements,
    async advance(expected) {
      await step();
      assert.equal(timers.size, 1);
      const [[run, delay]] = timers;
      assert.equal(delay, expected);
      timers.delete(run);
      await run();
      await step();
    }
  };
}

test('one visible update, one retry at a time, no page replacement for a temporary outage', async () => {
  const gamePage = game([
    [503, { code:'universe_maintenance', notice: { 'en-US':'Upgrading orbital charts' } }, { 'Retry-After':'5' }],
    [502, '<html>gateway</html>'],
    [503, {}, { 'X-Universus-Update':'1' }],
    [200, { data: 'planet' }], [200, { data: 'fleet' }]
  ]);
  const all = Promise.all([gamePage.api('/api/planets'), gamePage.api('/api/fleet')]);
  await gamePage.advance(5000);
  assert.equal(gamePage.calls.length, 3);
  assert.equal(gamePage.notices.length, 1);
  assert.equal(gamePage.notices[0].title, texts['shell.update.title']);
  assert.match(gamePage.notices[0].text, /orbital charts/);
  assert.deepEqual(gamePage.replacements, []);
  await gamePage.advance(6000);
  assert.deepEqual(await all, ['planet', 'fleet']);
  assert.equal(gamePage.notices[0].removed, true);
  assert.equal(gamePage.timers.size, 0);
});

test('failed actions remain failures and only a safe read checks for recovery', async () => {
  const state = game([[502, {}, { 'X-Universus-Update':'1' }], [200, {data: []}]]);
  await assert.rejects(state.api('/api/planets/1/build', { method:'POST', body:'{}' }),
    { status: 502, message: texts['shell.update.unconfirmed'] });
  assert.equal(state.notices[0].title, texts['shell.update.title']);
  await state.advance(3000);
  assert.deepEqual(state.calls, [['/api/planets/1/build','POST'], ['/api/planets','GET']]);
});

test('sign-out cancels retry and settles pending reads without showing new data', async () => {
  const state = game([[502, {}]]);
  const rejected = assert.rejects(state.api('/api/fleet'), { status: 502 });
  await step();
  assert.equal(state.notices[0].title, texts['shell.update.interrupted']);
  state.leaveSession('/login');
  await rejected;
  assert.equal(state.timers.size, 0);
  assert.equal(state.calls.length, 1);
});

test('closed universes, public pages, status checks and specific refusals stay distinct', async () => {
  const state = game([[403, {code:'universe_closed'}], [503, {}], [503, {code:'provider_unavailable'}]]);
  await assert.rejects(state.api('/api/fleet'), {status:403});
  assert.deepEqual(state.replacements, ['universe_closed']);
  await assert.rejects(state.api('/api/status'), {status:503});
  await assert.rejects(state.api('/api/payments'), {code:'provider_unavailable'});
  assert.equal(state.notices.length, 0);
  const outside = game([[503, {}]], false);
  await assert.rejects(outside.api('/api/universes'), {status:503});
  assert.equal(outside.notices.length, 0);
});
