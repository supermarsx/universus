import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = name => readFileSync(new URL('../src/client/' + name + '.js', import.meta.url), 'utf8');
const session = source('session');

test('only marked maintenance responses set staff update status and recovery clears it', async () => {
  const document = Object.assign(new EventTarget(), {documentElement: {dataset: {}}});
  const status = {hidden: true};
  let socket, reply;
  const env = {
    document, window: {WebSocket: true}, location: {href:'https://example.test'},
    signedOut: false, signedOutHandlers: new Set(), page: null, apiPrefix: '/staff',
    serverNow: () => 1, sessionTimes: {end: () => 2}, setTimeout: () => 1,
    WebSocket: class { constructor() { socket = this; } send() {} },
    $: key => key === '.admin-updating' && status,
    fetch: async path => { assert.equal(path, '/staff/alive'); return reply; }
  };
  const check = new Function(...Object.keys(env),
    session.slice(session.indexOf('  let staffLinkGeneration'), session.indexOf('  const addressTimer')) +
    source('live') + '\nstartStaffSocket(); return checkAddress;')(...Object.values(env));
  socket.onclose();
  reply = new Response(null, {status: 503});
  await check();
  assert.equal(status.hidden, true);
  assert.equal(document.documentElement.dataset.live, 'offline');
  reply = new Response(null, {status: 503, headers: {'X-Universus-Update':'1'}});
  await check();
  assert.equal(status.hidden, false);
  assert.equal(document.documentElement.dataset.live, 'updating');
  socket.onclose();
  assert.equal(document.documentElement.dataset.live, 'updating');
  const late = check();
  socket.onopen();
  await late;
  assert.equal(document.documentElement.dataset.live, 'connected');
  assert.equal(status.hidden, true);
  document.dispatchEvent(new Event('universus:updating'));
  assert.equal(status.hidden, false);
  reply = new Response(null, {status: 200});
  await check();
  assert.equal(status.hidden, true);
});
