// The challenge after repeated failures, in src/client/auth.js. The API checks
// the same with SHA-256 in app-api-gateway/src/challenge.rs.

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/auth.js', import.meta.url), 'utf8');

function load(names, helpers = {}) {
  const all = { t: (key) => key, feedback: () => {}, jsonBody: (value) => structuredClone(value), window: globalThis, globalThis: {}, ...helpers };
  return new Function(...Object.keys(all), `${source}\nreturn { ${names} };`)(...Object.values(all));
}

test('hashes are those of SHA-256 for every length around a block', () => {
  const { shaWithPrefix } = load('shaWithPrefix');
  for (let length = 0; length < 200; length += 1) {
    const prefix = 'ab3-_.:'.repeat(30).slice(0, length);
    for (const ending of ['', '7', '1234567', '12345678901234567890']) {
      const words = Array.from(shaWithPrefix(prefix)(ending)).map((word) => (word >>> 0).toString(16).padStart(8, '0')).join('');
      assert.equal(words, createHash('sha256').update(prefix + ending).digest('hex'), `${length} ${ending}`);
    }
  }
});

test('the hardest challenge is solved in bearable time', async () => {
  const { solveChallenge } = load('solveChallenge');
  const token = `login.20.1700000000.${'x'.repeat(43)}.${'a'.repeat(64)}`;
  const { nonce } = await solveChallenge({ token, difficulty: 20 });
  const digest = createHash('sha256').update(`${token}:${nonce}`).digest();
  assert.equal(digest.readUInt32BE(0) >>> 12, 0);
});

test('a form is sent again with the answer, and an endless challenge ends', async () => {
  const sent = [];
  const required = (token) => Object.assign(new Error('challenge'), { code: 'challenge_required', challenge: { token, difficulty: 4, captcha: null } });
  const { postForm } = load('postForm', {
    api: async (_, { body }) => {
      sent.push(body);
      if (sent.length < 3) throw required(`t${sent.length}`);
      return 'in';
    }
  });
  assert.equal(await postForm({}, '/x', { email: 'e' }), 'in');
  assert.deepEqual(sent.map(({ challenge }) => challenge?.token), [undefined, 't1', 't2']);

  const endless = load('postForm', { api: async () => { throw required('t'); } });
  await assert.rejects(endless.postForm({}, '/x', {}), /public.challenge.failed/);
});

test('nothing is loaded from another company before the player agrees', async () => {
  const loaded = [];
  const listeners = {};
  const button = { addEventListener: (_, listener) => { listeners.click = listener; } };
  const page = {
    createElement: () => ({ addEventListener() {}, remove() {}, set src(address) { loaded.push(address); } }),
    head: { append() {} }
  };
  const { offerExternalCheck } = load('offerExternalCheck', { document: page, $: () => button, escapeHtml: String, language: 'en-US' });
  offerExternalCheck({ append() {} }, { captcha: { siteKey: 'k' }, form: 'login' });
  assert.deepEqual(loaded, []);
  listeners.click();
  assert.deepEqual(loaded, ['https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit']);
});
