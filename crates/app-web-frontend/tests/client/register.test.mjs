// What the sign-up form of src/client/auth.js makes of the API's refusals. The
// codes are those of `RegistrationRefusal` in app-api-gateway. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/auth.js', import.meta.url), 'utf8');

test('new passwords use the gateway byte bounds, Unicode case and ASCII digits', () => {
  const { passwordProblem, passwordStrength } = new Function('globalThis', 't',
    `${source}\nreturn { passwordProblem, passwordStrength };`)({}, key => key);
  assert.equal(passwordProblem('Ää1abc'), ''); // six characters, eight bytes
  assert.equal(passwordProblem('Ää1ab'), 'public.password.length');
  assert.equal(passwordProblem('Aa1' + 'é'.repeat(510) + 'b'), '');
  assert.equal(passwordProblem('Aa1' + 'é'.repeat(511)), 'public.password.length');
  assert.equal(passwordProblem('Ⅳabcdef1'), ''); // Uppercase, outside Unicode Lu
  assert.equal(passwordProblem('Abcdefg١'), 'public.password.digit');
  assert.equal(passwordProblem('abcdefg1'), 'public.password.upper');
  assert.equal(passwordProblem('ABCDEFG1'), 'public.password.lower');
  assert.equal(passwordStrength(''), 'empty');
  for (const password of ['Password123456', 'Abcdefg1Abcdefg1']) {
    assert.equal(passwordStrength(password), 'weak');
    assert.equal(passwordProblem(password), '', 'an estimate never blocks a valid password');
  }
  assert.equal(passwordStrength('Kite7-olive'), 'fair');
  assert.equal(passwordStrength('Kite7-olive-Cloud-325'), 'strong');
});

test('the password checklist updates locally and announces only changed states in each language', () => {
  for (const language of ['en-US', 'pt-PT', 'fr-FR', 'es-ES', 'it-IT', 'de-DE']) {
    const texts = JSON.parse(readFileSync(new URL(`../../locales/${language}/public.json`, import.meta.url)));
    const t = key => { assert.ok(texts[key], language + key); return texts[key]; };
    const events = {};
    let writes = 0, content;
    const password = { value: '', addEventListener(name, fn) { events[name] = fn; } };
    const hint = {
      classList: { add() {} }, setAttribute(name, value) { this[name] = value; },
      set innerHTML(html) { writes += 1; content = html; }
    };
    const wire = new Function('globalThis', 't', 'escapeHtml', '$', 'fetch',
      `${source}\nreturn wirePasswordHints;`)({}, t, String, () => hint, () => assert.fail('sent a password'));
    wire({ elements: { password } });
    assert.equal(hint['aria-live'], 'polite');
    assert.equal(content.match(/data-met="false"/g).length, 4);
    password.value = 'Kite7-olive-Cloud-325';
    events.input();
    assert.equal(content.match(/data-met="true"/g).length, 4);
    assert.match(content, /data-strength="strong"/);
    assert.ok(!content.includes(password.value));
    events.change();
    assert.equal(writes, 2);
  }
});

/** Sends the form once; `refusal` is the code of the answer. */
async function signUp(refusal, universes, cleared) {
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
  const seen = { lists: 0, sent: null, feedback: null, result: null, notice: {}, approval: {}, button: {}, details: {} };
  const helpers = {
    $: (selector) => ({
      '[data-universe]': field, '[data-world-rules]': seen.details, '[data-signup-announcement]': seen.notice,
      '[data-approval]': seen.approval, 'button[type="submit"]': seen.button
    }[selector] || { dataset: {} }),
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
      if (path === '/api/auth/options') return { providers: [], terms: { version: 'v3', minimumAge: 16, termsUrl: '/terms', privacyUrl: '/privacy-policy' } };
      seen.sent = body;
      if (typeof refusal === 'object') return refusal;
      throw Object.assign(new Error('from the API'), { status: 409, code: refusal });
    },
    document: { createElement: () => ({ setAttribute() {}, focus() {} }) },
    window: globalThis,
    // Node.js has BroadcastChannel, and an open one keeps it running.
    globalThis: {}
  };
  form.replaceWith = (result) => { seen.result = result.innerHTML; };
  new Function(...Object.keys(helpers), `${source}\nreturn wireRegister;`)(...Object.values(helpers))(form);
  submit({ preventDefault() {} });
  if (cleared) {
    form.elements[cleared].checked = false;
    form.elements[cleared].focus = () => { seen.focused = cleared; };
  }
  await seen.done;
  return { ...seen, field, offered: select.options.map((item) => item.value) };
}

const universe = (id) => ({ id, name: `U${id}`, speed: 1, playerCount: 0, registrationOpen: true });

test('signup explains only published settings in all languages and never embeds server markup', () => {
  const projection = readFileSync(new URL('../../../platform-db/src/universes.rs', import.meta.url), 'utf8')
    .split('const REGISTRATION_RULES:')[1].split('];')[0];
  const keys = [...projection.matchAll(/"([a-z_.]+)"/g)].map(match => match[1]);
  assert.ok(keys.length > 50);
  for (const language of ['en-US', 'pt-PT', 'fr-FR', 'es-ES', 'it-IT', 'de-DE']) {
    const texts = JSON.parse(readFileSync(new URL(`../../locales/${language}/public.json`, import.meta.url)));
    const render = new Function('globalThis', 't', 'language', 'escapeHtml', `${source}\nreturn registrationRules;`)(
      {}, key => { assert.ok(texts[key], language + key); return texts[key]; }, language, s => String(s).replaceAll('<', '&lt;'));
    const rules = Object.fromEntries(keys.map(key => [key, 1]));
    rules['combat.rapid_fire_enabled'] = false;
    rules['vacation.enabled'] = false;
    rules['combat.loot_percentage'] = 0.35;
    rules['admin.private'] = 'never disclose this';
    rules['fleet.expedition_outcomes'] = {aliens:4, pirates:6, metal:90};
    rules['gameplay.multiplier_schedule'] = [
      {key:'research.time_multiplier', by:'military', at:5, value:2},
      {key:'research.time_multiplier', by:'military', at:3, value:4},
      {key:'admin.private', by:'days', at:2, value:9}
    ];
    const html = render({ ...universe(1), name:'<img>', fleetFactor:1.75, invitationOnly:true, rules });
    assert.equal(html.match(/<dt>/g).length, keys.length + 7);
    assert.ok(html.includes(texts['public.rules.odds_aliens']));
    assert.ok(html.includes(texts['public.rules.axis_military']));
    assert.ok(html.indexOf('≥ 3 → 4×') < html.indexOf('≥ 5 → 2×'));
    assert.doesNotMatch(html, /9×/);
    assert.ok(html.includes(`<dt>${texts['public.rules.vacation']}</dt><dd>${texts['public.rules.disabled']}</dd>`));
    assert.match(html, /35%/);
    assert.doesNotMatch(html, /never disclose|<img>/);
  }
});

test('a pending registration shows the notice as text and never promises a reservation', async () => {
  const world = { ...universe(2), signupAnnouncement: '<b>Review</b>', approvalRequired: true, showSelectorWhenSingle: false };
  const seen = await signUp({ approvalPending: true, preregistered: true }, [world]);
  assert.equal(seen.field.hidden, true);
  assert.equal(seen.notice.textContent, world.signupAnnouncement);
  assert.equal(seen.approval.textContent, 'public.register.review');
  assert.equal(seen.button.textContent, 'public.register.request');
  assert.match(seen.result, /public\.register\.requested/);
  assert.doesNotMatch(seen.result, /reserved/);
  const switched = await signUp('registration_closed', [world, universe(3)]);
  assert.equal(switched.approval.hidden, true);
  assert.match(switched.details.innerHTML, /U3/);
  assert.doesNotMatch(switched.details.innerHTML, /Review/);
  assert.equal(switched.notice.hidden, true);
  assert.equal(switched.button.textContent, 'public.register.submit');
});

test('one open universe is visible unless its administrator hides the selector', async () => {
  const single = { ...universe(2), showSelectorWhenSingle: false };
  assert.equal((await signUp('account_exists', [universe(1)])).field.hidden, false);
  const hidden = await signUp('account_exists', [single]);
  assert.equal(hidden.field.hidden, true);
  assert.equal(hidden.details.hidden, false);
  assert.match(hidden.details.innerHTML, /U2/);
  assert.equal(hidden.sent.universeId, 2);
  assert.equal((await signUp('account_exists', [single, universe(1)])).field.hidden, false);
});

test('clearing either required confirmation during registration prevents the request', async () => {
  for (const box of ['accept_terms', 'confirm_age']) {
    const seen = await signUp('unexpected', [universe(1)], box);
    assert.equal(seen.sent, null);
    assert.equal(seen.focused, box);
  }
});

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
