// What the sign-up form of src/client/auth.js makes of the API's refusals. The
// codes are those of `RegistrationRefusal` in app-api-gateway. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/auth.js', import.meta.url), 'utf8');

/** Sends the form once; `refusal` is the code of the answer. */
async function signUp(refusal, universes) {
  const select = {
    options: [],
    selectedOptions: [],
    set innerHTML(html) {
      this.options = [...html.matchAll(/value="(\d+)"/g)].map(([, value]) => ({
        value, remove: () => { this.options = this.options.filter((item) => item.value !== value); this.selectedOptions = this.options.slice(0, 1); }
      }));
      this.selectedOptions = this.options.slice(0, 1);
    },
    get value() { return this.selectedOptions[0]?.value ?? ''; }
  };
  const field = { hidden: true };
  let submit;
  const form = {
    dataset: {},
    elements: { accept_terms: { checked: true }, confirm_age: { checked: true }, username: { value: 'Raider' }, email: { value: 'r@example.test' }, password: { value: 'Str0ng-Password' }, password_confirm: { value: 'Str0ng-Password' }, universe: select },
    addEventListener: (_, listener) => { submit = listener; }
  };
  const seen = { lists: 0, sent: null, feedback: null, result: null };
  const helpers = {
    $: (selector) => (selector === '[data-universe]' ? field : { dataset: {} }),
    $$: () => [],
    t: (key) => key,
    escapeHtml: String,
    numeric: Number,
    localText: () => '',
    language: 'pt-PT',
    jsonBody: (value) => value,
    validateForm: () => true,
    fieldError: () => {},
    feedback: (_, text) => { seen.feedback = text; },
    withButtonLock: (_, task) => { seen.done = task(); return seen.done; },
    captureApi: async () => { seen.lists += 1; return { ok: true, value: universes }; },
    api: async (path, { body } = {}) => {
      if (path === '/api/auth/options') return { providers: [], terms: { version: 'v3', minimumAge: 16, termsUrl: '/terms', privacyUrl: '/privacy-policy' } }; seen.sent = body; throw Object.assign(new Error('from the API'), { status: 409, code: refusal }); },
    document: { createElement: () => ({ setAttribute() {}, focus() {} }) },
    window: globalThis,
    // Node.js has BroadcastChannel, and an open one keeps it running.
    globalThis: {}
  };
  form.replaceWith = (result) => { seen.result = result.innerHTML; };
  new Function(...Object.keys(helpers), `${source}\nreturn wireRegister;`)(...Object.values(helpers))(form);
  submit({ preventDefault() {} });
  await seen.done;
  return { ...seen, field, offered: select.options.map((item) => item.value) };
}

const universe = (id) => ({ id, name: `U${id}`, speed: 1, playerCount: 0, registrationOpen: true });

test('a taken name leaves the choice of universe alone', async () => {
  const seen = await signUp('account_exists', [universe(1), universe(2)]);
  assert.equal(seen.feedback, 'public.register.taken');
  assert.deepEqual(seen.offered, ['1', '2']);
  assert.equal(seen.sent.universeId, 1);
  assert.equal(seen.sent.language, 'pt-PT', 'the first mail speaks the language of the page');
  // Two boxes, and what the page showed beside them.
  const { acceptTerms, confirmAge, termsVersion, minimumAge } = seen.sent;
  assert.deepEqual([acceptTerms, confirmAge, termsVersion, minimumAge], [true, true, 'v3', 16]);
});

test('a universe that takes nobody is named as the reason and not offered again', async () => {
  for (const [code, text] of [
    ['registration_closed', 'universe_closed'], ['universe_unknown', 'universe_closed'],
    ['universe_full', 'universe_full'], ['universe_maintenance', 'universe_maintenance']
  ]) {
    const seen = await signUp(code, [universe(1), universe(2)]);
    assert.equal(seen.feedback, `public.register.${text}`);
    assert.deepEqual(seen.offered, ['2']);
    assert.equal(seen.field.hidden, false);
    assert.equal(seen.lists, 1, 'the list is not read again');
  }
});

test('without another universe the form ends', async () => {
  for (const [code, text] of [
    ['no_universe_open', 'closed'], ['registration_closed', 'closed'],
    ['universe_full', 'closed'], ['universe_maintenance', 'maintenance']
  ]) {
    const seen = await signUp(code, [universe(1)]);
    assert.match(seen.result, new RegExp(`public\\.register\\.${text}<`));
  }
});

test('any other refusal is shown as the API words it', async () => {
  const seen = await signUp('request_failed', [universe(1)]);
  assert.equal(seen.feedback, 'from the API');
});
