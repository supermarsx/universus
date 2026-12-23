// The command ids of fleet and missile orders in src/client/gameplay/fleet.js:
// the same order keeps its id until the server has answered it.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/gameplay/fleet.js', import.meta.url), 'utf8');
const [part] = source.match(/const commands = \(\(\) => \{[\s\S]*?\n {2}\}\)\(\);/);
const load = () => new Function(`${part} return commands;`)();
const refused = (status) => Object.assign(new Error('refused'), { status });
const order = { mission: 'attack', ships: { cruiser: 3 } };

test('an order without an answer is sent again with the same id', () => {
  const commands = load();
  const first = commands.idFor(order);
  assert.match(first, /^[0-9a-f]{32}$/);
  for (const error of [new Error('no network'), refused(503), refused(500), refused(408), refused(429)]) {
    commands.settled(error);
    assert.equal(commands.idFor({ ...order }), first);
  }
});

test('an answered order gets a new id the next time', () => {
  const commands = load();
  const first = commands.idFor(order);
  commands.settled();
  const second = commands.idFor(order);
  assert.notEqual(second, first);
  commands.settled(refused(409));
  assert.notEqual(commands.idFor(order), second);
});

test('an order for a building goes out with one id until it is answered', async () => {
  const [once] = source.match(/async function sendOnce\([\s\S]*?\n {2}\}/);
  const sent = [];
  let failure = refused(503);
  const send = async (path, body) => {
    sent.push({ path, ...body });
    if (failure) throw failure;
    return { queued: true };
  };
  const sendOnce = new Function('send', `${part} ${once} return sendOnce;`)(send);
  const build = (seen) => sendOnce('/api/planets/1/build', { buildingType: 'metalMine' }, seen);
  await assert.rejects(build('level 5'), /refused/);
  failure = null;
  assert.deepEqual(await build('level 5'), { queued: true });
  await build('level 6');
  const [first, again, next] = sent.map((order) => order.commandId);
  assert.match(first, /^[0-9a-f]{32}$/);
  assert.equal(again, first);
  assert.notEqual(next, first);
  assert.deepEqual(sent[0], { path: '/api/planets/1/build', buildingType: 'metalMine', commandId: first });
});

test('no page gives an order without an id', () => {
  const pages = ['buildings', 'research', 'shipyard', 'missiles', 'moons', 'overview'];
  for (const page of pages) {
    const text = readFileSync(new URL(`../../src/client/gameplay/${page}.js`, import.meta.url), 'utf8');
    const orders = text.match(/\bsend\((`\$\{at\}\/(build|units)`|'\/api\/(research\/start|shipyard\/build)'|path, \{(?!.*commandId)).*/g);
    assert.equal(orders, null, `${page}: ${orders}`);
  }
});

test('another order gets another id', () => {
  const commands = load();
  assert.notEqual(commands.idFor(order), commands.idFor({ ...order, ships: { cruiser: 4 } }));
});
