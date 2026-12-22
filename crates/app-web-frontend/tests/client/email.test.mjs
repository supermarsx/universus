// The page of the email address: until when it has to be confirmed. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/account/email.js', import.meta.url), 'utf8');

async function open(conditions) {
  const calls = [];
  const form = { addEventListener: (_, listener) => { form.submit = listener; } };
  const root = { innerHTML: '' };
  const helpers = {
    $: () => (root.innerHTML.includes('<form') ? form : null),
    t: (key, values) => `${key}${values ? ` ${JSON.stringify(values)}` : ''}`,
    escapeHtml: String,
    formatDateTime: (value) => new Date(value).toISOString(),
    api: async (path, { method } = {}) => { calls.push(`${method ?? 'GET'} ${path}`); return conditions; },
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
  assert.deepEqual(calls, ['GET /api/auth/conditions', 'POST /api/auth/email/verification']);
  assert.equal(form.said, 'public.email.resent');
});

test('a confirmed address needs nothing', async () => {
  const { root } = await open({ verificationDueAtUnix: null });
  assert.match(root.innerHTML, /account\.email\.confirmed/);
  assert.doesNotMatch(root.innerHTML, /<form/);
});
