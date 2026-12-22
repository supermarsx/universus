// The privacy page asks who it is when the last proof is old (IDN-022,
// src/client/account/privacy.js with withIdentity of sign_in.js). Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/account/${name}`, import.meta.url), 'utf8');
const source = `${read('sign_in.js')}\n${read('privacy.js')}`;
const WITH_PASSWORD = { linked: [], offered: [], hasPassword: true };
const AT_PROVIDER = { linked: [{ id: 'p', label: 'P', available: true }], offered: [], hasPassword: false };

/** Opens the page. The first `old` sensitive requests are refused. */
async function open({ links = WITH_PASSWORD, old = 1, confirmed = true } = {}) {
  const seen = { sent: [], proofs: 0, asked: 0, provider: null, feedback: '', failure: '' };
  let done;
  const listening = (properties) => ({ ...properties, addEventListener: (_, listener) => { properties.listener = listener; } });
  const forms = Object.fromEntries(['export', 'erasure'].map((kind) => {
    const properties = { dataset: { privacyRequest: kind }, elements: kind === 'erasure' ? { confirmation: { value: 'ERASE MY ACCOUNT' } } : {} };
    return [kind, { properties, node: listening(properties) }];
  }));
  const refuse = () => { if (old-- > 0) throw Object.assign(new Error('Confirm your password'), { code: 'step_up_required' }); };
  const downloads = { dataset: { privacyDownload: '7' }, closest: () => null };
  const helpers = {
    $: () => null,
    $$: (selector) => ({
      '[data-privacy-request]': Object.values(forms).map(({ node }) => node),
      '.privacy-download-button': [listening(downloads)]
    })[selector] || [],
    t: (key) => key, texts: {}, escapeHtml: String, pretty: String, formatNumber: String, apiPrefix: '',
    jsonBody: (value) => value,
    loading() {}, finish() {}, registerView() {}, restartView() {}, notify() {}, validateForm: () => true, submitForm() {},
    failure: (_, error) => { seen.failure = error.message; },
    feedback: (_, text) => { seen.feedback = text; },
    withButtonLock: (_, task) => { done = task(); },
    confirmAction: async () => { seen.asked += 1; return confirmed; },
    openProvider: async (...values) => { seen.provider = values; },
    fetch: async () => { seen.sent.push('download'); return { ok: false, status: 410, headers: new Map() }; },
    window: { location: { pathname: '/account/privacy', search: '' } },
    api: async (path, { method = 'GET', body } = {}) => {
      if (path === '/api/auth/oauth/links') return links;
      if (path === '/api/privacy/consents') return { consents: [], currentPolicyVersion: '1' };
      if (method === 'GET') return [];
      refuse();
      seen.sent.push(body || path);
      return { token: 'grant' };
    }
  };
  const root = { dataset: {}, innerHTML: '' };
  // The dialog itself is not part of this test, only that it is opened.
  const load = new Function(...Object.keys(helpers), 'proof', `${source}\nconfirmPassword = proof;\nreturn loadPrivacy;`);
  await load(...Object.values(helpers), async () => { seen.proofs += 1; return confirmed; })(root);
  assert.equal(seen.failure, '');
  seen.html = root.innerHTML;
  seen.elements = forms.erasure.properties.elements;
  seen.request = async (kind) => { forms[kind].properties.listener({ preventDefault() {} }); await done; };
  seen.download = async () => { downloads.listener(); await done; };
  return seen;
}

test('an export goes on after the password is confirmed', async () => {
  const seen = await open();
  await seen.request('export');
  assert.deepEqual([seen.proofs, seen.sent.length, seen.sent[0].requestType], [1, 1, 'export']);
  const recent = await open({ old: 0 });
  await recent.request('export');
  assert.deepEqual([recent.proofs, recent.sent.length], [0, 1]);
});

test('nothing is sent and nothing is an error when the player stops', async () => {
  const seen = await open({ confirmed: false });
  await seen.request('export');
  assert.deepEqual([seen.proofs, seen.sent, seen.feedback], [1, [], '']);
});

test('without a password the provider confirms, and the player comes back here', async () => {
  const seen = await open({ links: AT_PROVIDER });
  await seen.request('erasure');
  assert.deepEqual([seen.proofs, seen.asked, seen.sent], [0, 1, []]);
  assert.deepEqual(seen.provider, ['/api/auth/oauth/confirm', 'p', '/account/privacy']);
});

test('only an account with a password is asked for it in the erasure form', async () => {
  const seen = await open({ old: 0 });
  assert.ok(seen.html.includes('name="password"'));
  seen.elements.password = { value: 'secret' };
  await seen.request('erasure');
  assert.equal(seen.sent[0].password, 'secret');
  const provider = await open({ links: AT_PROVIDER, old: 0 });
  assert.ok(!provider.html.includes('name="password"'));
  await provider.request('erasure');
  assert.ok(!('password' in provider.sent[0]));
});

test('a download asks too', async () => {
  const seen = await open();
  await seen.download();
  assert.deepEqual([seen.proofs, seen.sent], [1, ['/api/privacy/requests/7/delivery', 'download']]);
});
