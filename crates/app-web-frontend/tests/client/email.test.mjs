// The page of the email address: until when it has to be confirmed. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/account/${name}.js`, import.meta.url), 'utf8');
const source = `${read('fields')}${read('contact')}`;

async function open(conditions) {
  const calls = [];
  const form = { addEventListener: (type, listener) => { form[type] = listener; } };
  const root = { innerHTML: '' };
  const helpers = {
    $: (selector) => (selector === '[data-resend]' && root.innerHTML.includes('data-resend') ? form : null),
    t: (key, values) => `${key}${values ? ` ${JSON.stringify(values)}` : ''}`,
    escapeHtml: String,
    formatDateTime: (value) => new Date(value).toISOString(),
    api: async (path, { method } = {}) => { calls.push(`${method ?? 'GET'} ${path}`); return { ...conditions, email: 'a@example.test', hasPassword: false }; },
    loading() {}, validateForm: () => true, fieldError() {},
    submitForm: (_, progress, task) => task(),
    feedback: (_, text) => { form.said = text; },
    finish: () => {},
    failure: (_, error) => { throw error; },
    registerView: () => {}
  };
  const load = new Function(...Object.keys(helpers), `${source}\nreturn loadEmail;`)(...Object.values(helpers));
  await load(root);
  return { root, form, calls };
}

test('an unconfirmed address shows the date and sends a new link', async () => {
  const { root, form, calls } = await open({ verificationDueAtUnix: 1_800_000_000 });
  assert.match(root.innerHTML, /account\.email\.due .*2027-01-15T08:00:00/);
  await form.submit({ preventDefault() {} });
  assert.deepEqual(calls, ['GET /api/account/profile', 'GET /api/auth/conditions', 'GET /api/auth/oauth/links', 'POST /api/auth/email/verification']);
  assert.equal(form.said, 'public.email.resent');
});

test('a confirmed address needs nothing', async () => {
  const { root } = await open({ verificationDueAtUnix: null });
  assert.match(root.innerHTML, /account\.email\.confirmed/);
  assert.doesNotMatch(root.innerHTML, /data-resend/);
});
