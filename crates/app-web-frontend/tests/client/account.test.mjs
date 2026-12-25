// The parts of the account pages that must not go wrong unseen: proof of
// identity, downloads and appeals. Run by tests/client.rs, or with
// `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/account/${name}.js`, import.meta.url), 'utf8');
const failWith = (code, message = code) => Object.assign(new Error(message), { code });

function make(files, wanted, helpers) {
  const all = { registerView() {}, t: (key) => key, texts: {}, escapeHtml: String, numeric: Number, jsonBody: (value) => value, ...helpers };
  return new Function(...Object.keys(all), `${files.map(read).join('')}\nreturn { ${wanted} };`)(...Object.values(all));
}

test('a change is repeated after a fresh proof, and only then', async () => {
  const setUp = (links, api = {}) => {
    const seen = { proofs: 0, provider: null, tries: 0 };
    const { withIdentity } = make(['sign_in'], 'withIdentity', {
      api: async (path) => { if (path === '/api/auth/step-up') seen.proofs += 1; return links; },
      confirmAction: async () => true,
      openProvider: async (...values) => { seen.provider = values; },
      document: { createElement: () => { throw new Error('asked for the password'); } },
      ...api
    });
    return { seen, withIdentity };
  };
  const stale = async () => { throw failWith('step_up_required'); };

  const { withIdentity } = setUp({ linked: [], hasPassword: true });
  assert.equal(await withIdentity(async () => 7, '/x'), 7);
  await assert.rejects(withIdentity(async () => { throw failWith('other'); }, '/x'), /other/);
  await assert.rejects(withIdentity(stale, '/x'), /asked for the password/);

  // Without a password a linked provider that is still offered confirms it.
  const provider = setUp({ hasPassword: false, linked: [{ id: 'old', available: false }, { id: 'authentik', label: 'A', available: true }] });
  assert.equal(await provider.withIdentity(stale, '/account/privacy'), null);
  assert.deepEqual(provider.seen.provider, ['/api/auth/oauth/confirm', 'authentik', '/account/privacy']);
  await assert.rejects(setUp({ hasPassword: false, linked: [] }).withIdentity(stale, '/x'), /password_not_set/);
});

test('a refused download is a readable error and saves nothing', async () => {
  const saved = [];
  const download = (response, grant = { token: 'secret', parts: [1] }) => make(['privacy'], 'privacyDownload', {
    api: async () => grant,
    withIdentity: (change) => (grant ? change() : null),
    apiPrefix: '/game-api',
    navigator: { onLine: true },
    requestError: (status, code, text) => failWith(code, `${status} ${code} ${text}`),
    saveFile: (blob, name) => saved.push([blob, name]),
    fetch: async (url, { headers, method }) => {
      assert.equal(url, '/game-api/api/privacy/requests/5/download?part=1');
      assert.equal(method, 'POST');
      assert.equal(headers['x-privacy-delivery-token'], 'secret');
      if (!response) throw new TypeError('failed to fetch');
      return response;
    }
  }).privacyDownload('5');
  const answer = (status, body, headers = {}) => new Response(body, { status, headers });

  await assert.rejects(download(answer(503, '{"code":"privacy_delivery_unavailable","error":"no"}')), /503 privacy_delivery_unavailable no/);
  await assert.rejects(download(answer(502, '<html>')), /502 undefined/);
  await assert.rejects(download(null), /0 unreachable/);
  assert.equal(await download(null, null), false);
  assert.deepEqual(saved, []);

  assert.equal(await download(answer(200, '{}', { 'content-disposition': 'attachment; filename="mine.json"' })), true);
  assert.equal(await download(answer(200, '{}', { 'content-disposition': 'attachment; filename="../x"' })), true);
  assert.deepEqual(saved.map(([, name]) => name), ['mine.json', 'universus-data-export-5-1.json']);
});

test('the token to appeal is never written into the page', async () => {
  const state = { setAttribute() {}, focus() {}, innerHTML: '' };
  const sent = [];
  let submit;
  const form = { elements: { text: { value: ' It was my brother. ' } }, addEventListener: (type, listener) => { if (type === 'submit') submit = listener; } };
  let done;
  const { showAppeal } = make(['fields', 'appeal'], 'showAppeal', {
    $: (selector) => (selector === 'form' && state.innerHTML.includes('<form') ? form : null),
    banText: ({ reason }) => reason,
    formatDateTime: String,
    validateForm: () => true,
    submitForm: (_, __, task) => { done = task(); },
    api: async (path, { body }) => { sent.push([path, body]); return { appeal: { status: 'open', filedAtUnix: 5, decisionReason: null } }; },
    document: { createElement: () => state }
  });
  showAppeal({ replaceWith() {} }, { appealToken: '1.2.3.seal', appeal: null, reason: 'Two accounts' });
  assert.ok(state.innerHTML.includes('Two accounts') && state.innerHTML.includes('public.appeal.checks'));
  assert.ok(!state.innerHTML.includes('seal'));
  submit({ preventDefault() {} });
  await done;
  assert.deepEqual(sent, [['/api/appeals', { token: '1.2.3.seal', text: 'It was my brother.' }]]);
  assert.ok(state.innerHTML.includes('public.appeal.open') && !state.innerHTML.includes('seal'));
});

test('appearance offers planet time and fixed lighting beside motion and saves lighting in this browser', async () => {
  const root = {};
  const changes = [];
  let change;
  let light = 'night';
  const select = { dataset: { choice: 'daytime' }, value: light, addEventListener(_, run) { change = run; } };
  const element = { elements: { css: {} }, addEventListener() {} };
  const { loadAppearance } = make(['look'], 'loadAppearance', {
    daytime: { choice: () => light, choose(value) { changes.push(value); light = value; } },
    api: async (path, request) => {
      assert.equal(request, undefined, 'no account write for picture lighting');
      return path.endsWith('preferences') ? { themes: [], motion: 'reduced' } : { removed: [], customCss: '' };
    },
    window: { matchMedia: () => element }, $: () => element, $$: (selector) => selector === '[data-choice]' ? [select] : [],
    asksMotion: () => false, loading() {}, finish() {}, switchRow: () => '', FORM_FEEDBACK: '', onSubmit() {},
    notify: ({ tone }) => assert.equal(tone, 'good')
  });
  await loadAppearance(root);
  assert.match(root.innerHTML, /id="look-motion".*value="reduced" selected.*id="look-daytime" data-choice="daytime" aria-describedby="look-daytime-text"/);
  const options = root.innerHTML.match(/<select id="look-daytime"[^>]*>(.*?)<\/select>/)[1];
  assert.deepEqual([...options.matchAll(/value="(\w+)"/g)].map(([, value]) => value), ['auto', 'day', 'night']);
  assert.match(options, /value="night" selected/);
  await change();
  select.value = 'day';
  await change();
  await change();
  assert.deepEqual(changes, ['day']);
});
