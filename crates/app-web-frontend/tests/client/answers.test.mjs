// The answers of the API that a tab keeps (src/client/answers.js, UIX-018 and
// UIX-019). Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/answers.js', import.meta.url), 'utf8');

/** A tab with a server that answers what `server` holds. */
function tab(server) {
  const world = { now: 0, asked: [], signedOutHandlers: new Set(), server, state: { signedOut: false } };
  const helpers = {
    KEPT_REFUSALS: [400, 404, 409, 422],
    performance: { now: () => world.now },
    signedOutHandlers: world.signedOutHandlers,
    structuredClone,
    readAnswer: ({ ok, status }, payload) => {
      if (ok) return payload.data;
      throw Object.assign(new Error('refused'), { status });
    },
    request: async (path, options, heard) => {
      world.asked.push(path);
      const asked = world.now;
      const found = world.server[path];
      if (found instanceof Error) throw found;
      const text = JSON.stringify({ data: found ?? null });
      const status = found === undefined ? 404 : 200;
      heard(text, status, asked);
      return helpers.readAnswer({ ok: status === 200, status }, JSON.parse(text));
    }
  };
  const code = `let signedOut = false;\nlet answers;\n${source}\nreturn { answers, signOut() { signedOut = true; signedOutHandlers.forEach((run) => run()); } };`;
  return { world, ...new Function(...Object.keys(helpers), code)(...Object.values(helpers)) };
}

test('orders and individual spy reports are reauthorized even within the fresh window', async () => {
  for (const path of ['/api/alliance/operations', '/api/reports/espionage/7']) {
    const { world, answers } = tab({ [path]: { orders: 'Only our side' } });
    let pass = answers.begin();
    assert.equal((await answers.read(path)).orders, 'Only our side');
    answers.end(pass);
    delete world.server[path];
    pass = answers.begin();
    await assert.rejects(answers.read(path), { status: 404 });
    answers.end(pass);
    assert.deepEqual(world.asked, [path, path]);
  }
});

test('a page seen before is drawn from memory, and asked for again at once', async () => {
  const { world, answers } = tab({ '/api/planets': [{ metal: 5 }] });
  let pass = answers.begin();
  assert.deepEqual(await answers.read('/api/planets'), [{ metal: 5 }]);
  answers.end(pass);
  assert.equal(pass.renewals.size, 0, 'it came just now');

  world.now += 60000;
  world.server['/api/planets'] = [{ metal: 9 }];
  pass = answers.begin();
  assert.deepEqual(await answers.read('/api/planets'), [{ metal: 5 }], 'the old one, without waiting');
  answers.end(pass);
  assert.equal(pass.oldest, 60000);
  const [renewed] = await Promise.all(pass.renewals.values());
  assert.deepEqual(renewed, { path: '/api/planets', isChanged: true });

  pass = answers.begin([renewed.path]);
  assert.deepEqual(await answers.read('/api/planets'), [{ metal: 9 }]);
  answers.end(pass);
  assert.equal(pass.renewals.size, 0);
  assert.equal(world.asked.length, 2);
});

test('whoever is not drawing a page gets nothing old', async () => {
  const { world, answers } = tab({ '/api/fleet': 1 });
  await answers.read('/api/fleet');
  world.server['/api/fleet'] = 2;
  world.now += 10;
  assert.equal(await answers.read('/api/fleet'), 2);
  world.server['/api/fleet'] = 3;
  world.now += 60000;
  const pass = answers.begin();
  assert.equal(await answers.read('/api/fleet', true), 3, 'nor who asks for a fresh one while a page is drawn');
  answers.end(pass);
});

test('an order or an event makes every kept answer old', async () => {
  const { answers } = tab({ '/api/fleet': 1 });
  await answers.read('/api/fleet');
  answers.changed();
  const pass = answers.begin();
  await answers.read('/api/fleet');
  answers.end(pass);
  assert.equal(pass.renewals.size, 1);
});

test('the seconds that are left count on from the moment of the answer', async () => {
  const { world, answers } = tab({ '/api/queue': { finishesInSeconds: 100, etaSeconds: 30, durationSeconds: 100, level: 3 } });
  await answers.read('/api/queue');
  world.now += 40000;
  const pass = answers.begin();
  assert.deepEqual(await answers.read('/api/queue'), { finishesInSeconds: 60, etaSeconds: 0, durationSeconds: 100, level: 3 });
  answers.end(pass);
});

test('nothing about signing in, consents, tokens or payments is kept', async () => {
  const paths = ['/api/auth/sessions', '/api/privacy/requests?limit=50', '/api/mcp/tokens', '/api/payments/orders', '/api/funding', '/api/support/cases', '/api/account/phone'];
  const { world, answers } = tab(Object.fromEntries(paths.map((path) => [path, 1])));
  for (const path of paths) {
    await answers.read(path);
    assert.ok(!answers.has(path), path);
  }
  answers.ahead(paths);
  assert.equal(world.asked.length, paths.length);
});

test('after the session nothing is left, not even an answer that was on its way', async () => {
  const { answers, signOut } = tab({ '/api/planets': 1, '/api/fleet': 2 });
  await answers.read('/api/planets');
  const late = answers.read('/api/fleet');
  signOut();
  await late;
  assert.ok(!answers.has('/api/planets') && !answers.has('/api/fleet'));
});

test('the same question at the same time is asked once, and nobody shares an object', async () => {
  const { world, answers } = tab({ '/api/planets': [{ id: 1 }] });
  const [one, two] = await Promise.all([answers.read('/api/planets'), answers.read('/api/planets')]);
  assert.equal(world.asked.length, 1);
  one[0].id = 2;
  assert.equal(two[0].id, 1);
});

test('answers of the document serve the shell once and the page', async () => {
  const { world, answers } = tab({ '/api/planets': 'new' });
  answers.fromDocument({ '/api/planets': '{"data":"first"}' });
  world.now = 2000;
  assert.equal(await answers.read('/api/planets', true), 'first');
  const pass = answers.begin();
  assert.equal(await answers.read('/api/planets'), 'first');
  answers.end(pass);
  assert.equal(world.asked.length, 0);
  assert.equal(await answers.read('/api/planets', true), 'new');
});

test('no answer is an answer too', async () => {
  const { world, answers } = tab({});
  await assert.rejects(answers.read('/api/alliance'), { status: 404 });
  world.now += 60000;
  const pass = answers.begin();
  await assert.rejects(answers.read('/api/alliance'), { status: 404 });
  answers.end(pass);
  assert.deepEqual(await pass.renewals.get('/api/alliance'), { path: '/api/alliance', isChanged: false });
});
