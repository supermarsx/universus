// The privacy page asks who it is when the last proof is old (IDN-022,
// src/client/account/privacy.js with withIdentity of sign_in.js). Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/account/${name}`, import.meta.url), 'utf8');
const source = `${read('fields.js')}\n${read('sign_in.js')}\n${read('privacy.js')}`;
const WITH_PASSWORD = { linked: [], offered: [], hasPassword: true };
const AT_PROVIDER = { linked: [{ id: 'p', label: 'P', available: true }], offered: [], hasPassword: false };

/** Opens the page. The first `old` sensitive requests are refused. */
async function open({ links = WITH_PASSWORD, old = 1, confirmed = true, gone = false } = {}) {
  const seen = { sent: [], saved: [], proofs: 0, asked: 0, provider: null, feedback: '', failure: '' };
  let done;
  const listening = (node) => ({ ...node, addEventListener: (type, listener) => { node[type] = listener; } });
  const forms = Object.fromEntries(['export', 'erasure'].map((kind) => {
    const node = { dataset: { kind }, elements: {} };
    return [kind, { node, form: listening(node) }];
  }));
  const refuse = () => { if (old-- > 0) throw Object.assign(new Error('Confirm your password'), { code: 'step_up_required' }); };
  const downloads = { dataset: { download: '7' }, closest: () => null };
  const helpers = {
    $: (selector) => (selector === 'table' ? { classList: { add() {} } } : null),
    $$: (selector) => ({
      'form[data-kind]': Object.values(forms).map(({ form }) => form),
      '[data-download]': [listening(downloads)]
    })[selector] || [],
    t: (key, values) => (values?.days ? `${key} ${values.days}` : key),texts: {}, escapeHtml: String, numeric: Number, pretty: String, formatDateTime: String, apiPrefix: '',
    requestError: (status) => new Error(`${status}`),
    dataTable: () => '', emptyState: String, statusChip: String, adConsentControl() {},
    jsonBody: (value) => value,
    loading() {}, finish() {}, registerView() {}, restartView: () => true, notify() {}, validateForm: () => true,
    submitForm: (form, _, task) => { done = task().catch((error) => { seen.feedback = error.message; }); },
    failure: (_, error) => { seen.failure = error.message; },
    feedback: (_, text) => { seen.feedback = text; },
    withButtonLock: (_, task) => { done = task(); },
    confirmAction: async () => { seen.asked += 1; return confirmed; },
    openProvider: async (...values) => { seen.provider = values; },
    fetch: async (path) => {
      seen.sent.push(path);
      return gone ? { ok: false, status: 410, headers: new Map(), json: async () => ({}) } : { ok: true, headers: new Map(), blob: async () => path };
    },
    URL: { createObjectURL: String, revokeObjectURL() {} },
    document: { body: { append() {} }, createElement: () => ({ click() { seen.saved.push(this.download); }, remove() {} }) },
    window: { setTimeout() {}, location: { pathname: '/account/privacy', search: '', hash: '' } },
    api: async (path, { method = 'GET', body } = {}) => {
      if (path === '/api/auth/oauth/links') return links;
      if (path === '/api/privacy/consents') return { consents: [], currentPolicyVersion: '1' };
      if (path === '/api/privacy/restriction') return { active: false, events: [] };
      if (method === 'GET') return [];
      refuse();
      seen.sent.push(body || path);
      return { token: 'grant', parts: [1, 2] };
    }
  };
  const shell = { dataset: { backupDays: '45' } };
  const root = { isConnected: true, closest: () => shell, innerHTML: '' };
  // The dialog itself is not part of this test, only that it is opened.
  const load = new Function(...Object.keys(helpers), 'proof', `${source}\nconfirmPassword = proof;\nreturn loadPrivacy;`);
  await load(...Object.values(helpers), async () => { seen.proofs += 1; return confirmed; })(root);
  assert.equal(seen.failure, '');
  seen.html = root.innerHTML;
  seen.elements = forms.erasure.node.elements;
  seen.request = async (kind) => { forms[kind].node.submit({ preventDefault() {} }); await done; };
  seen.download = async () => { downloads.click(); await done; };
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

test('whoever erases an account reads how long the backups keep it (RET-010)', async () => {
  const { html } = await open();
  const panel = html.slice(html.indexOf('data-kind="erasure"'));
  assert.ok(panel.slice(0, panel.indexOf('</form>')).includes('account.privacy.backups 45'));
});

test('nothing is sent and nothing is an error when the player stops', async () => {
  const seen = await open({ confirmed: false });
  await seen.request('export');
  assert.deepEqual([seen.proofs, seen.sent, seen.feedback], [1, [], '']);
});

test('without a password the provider confirms, and the player comes back here', async () => {
  const seen = await open({ links: AT_PROVIDER });
  await seen.request('erasure');
  assert.deepEqual([seen.proofs, seen.asked, seen.sent], [0, 2, []]);
  assert.deepEqual(seen.provider, ['/api/auth/oauth/confirm', 'p', '/account/privacy']);
});

test('only an account with a password is asked for it in the erasure form', async () => {
  const seen = await open({ old: 0 });
  assert.ok(seen.html.includes('id="erase-password"'));
  seen.elements.current = { value: 'secret' };
  await seen.request('erasure');
  assert.equal(seen.sent[0].password, 'secret');
  const provider = await open({ links: AT_PROVIDER, old: 0 });
  assert.ok(!provider.html.includes('id="erase-password"'));
  await provider.request('erasure');
  assert.equal(provider.sent[0].password, undefined);
});

test('a download asks too, and fetches every file of the export', async () => {
  const path = '/api/privacy/requests/7';
  const seen = await open();
  await seen.download();
  assert.deepEqual([seen.proofs, seen.sent], [1, [`${path}/delivery`, `${path}/download?part=1`, `${path}/download?part=2`]]);
  assert.equal(new Set(seen.saved).size, 2);
  const refused = await open({ old: 0, gone: true });
  await refused.download();
  assert.deepEqual([refused.saved, refused.feedback], [[], '410']);
});
