import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = ['auth.js', 'account/sign_in.js', 'account/two_step.js']
  .map(path => readFileSync(new URL('../../src/client/' + path, import.meta.url), 'utf8')).join('\n');
const challenge = { challengeId: 'ref', publicKey: { challenge: 'encoded' } };
const credential = { id: 'key', response: { clientDataJSON: 'data' } };
const assertion = 'webauthn:' + JSON.stringify({ challengeId: 'ref', credential });
const tick = () => new Promise(resolve => setImmediate(resolve));

function setup({ requireReset = false, secure = true, cancel = false, mail = false, hash = '', enrolledApp = true, BroadcastChannel } = {}) {
  const calls = [];
  function node(dataset = {}) {
    return { dataset, isConnected: true, hidden: true, value: '', focus() {}, remove() {},
      addEventListener(type, fn) { this[type] = fn; } };
  }
  const form = node();
  form.replaceWith = result => { form.result = result; };
  form.elements = Object.fromEntries(['password', 'email', 'code', 'backup', 'keyName'].map(name => [name, node()]));
  form.elements.mailCode = node();
  form.elements.current = node();
  form.elements.code.disabled = true;
  form.elements.password.value = 'first';
  const dialog = { ...node(), setAttribute() {}, addEventListener(type, fn) { this.close = fn; } };
  const button = node();
  const toggle = node();
  const remove = node({ removeKey: '0' });
  const nodes = { form, '[data-passkey]': button, '[data-switch-method]': toggle,
    '[data-mail-send]': node(), '[data-transfer]': node(), '[data-login-mail]': form };
  const groups = {
    '[data-step]': [node({ step: 'password' }), node({ step: 'code' })],
    '[data-method]': [node({ method: 'authenticator' }), node({ method: 'backup' }), node({ method: 'mail' })],
    '[data-remove-key]': [remove]
  };
  class Key {
    static parseRequestOptionsFromJSON(options) { return options.challenge + '-get'; }
    static parseCreationOptionsFromJSON(options) { return options.challenge + '-create'; }
    toJSON() { return credential; }
  }
  const navigator = { credentials: {
    async get({ publicKey }) { assert.equal(publicKey, 'encoded-get'); if (cancel) throw Error(); return new Key(); },
    async create({ publicKey }) { assert.equal(publicKey, 'encoded-create'); return new Key(); }
  } };
  const window = { location: { hash, pathname: '/login', search: '' }, history: { replaceState(_, __, path) { window.replaced = path; } } };
  const env = {
    BroadcastChannel, window, statusChip: String, currentPasswordField: String,
    navigator, globalThis: { isSecureContext: secure, PublicKeyCredential: Key, navigator },
    document: { createElement: () => dialog, body: { append() {} } },
    $: selector => nodes[selector] || node(), $$: selector => groups[selector],
    registerView() {}, openDialog() {}, feedback() {}, fieldError() {}, reopenView() {},
    onSubmit: (target, text, run) => { target.submit = run; },
    t: key => key, escapeHtml: text => text.replaceAll('<', '&lt;'), jsonBody: JSON.stringify,
    accountField: field => field.id, FORM_FEEDBACK: '', validateForm: () => true,
    withButtonLock: (target, run) => run(), confirmAction: async () => true,
    async api(endpoint, options) {
      const body = JSON.parse(options.body);
      calls.push([endpoint, body]);
      if (requireReset) throw Object.assign(Error(), { code: 'password_change_required', status: 403 });
      if (endpoint.endsWith('register/options')) return challenge;
      if (endpoint.endsWith('/email-login')) return { emailLogin: body.enabled };
      if (body.code === 'email:send') throw Object.assign(Error(), { code: 'email_login_sent', status: 403 });
      if (!endpoint.includes('passkeys/') && !body.code) {
        throw Object.assign(Error(), { code: 'second_factor_required', answer: { data: { passkey: challenge, emailLogin: mail, enrolledApp } } });
      }
      return { next: '/overview' };
    }
  };
  const ui = new Function(...Object.keys(env), source +
    '\nenterGame = async () => {}; return { wireLogin, loginMailPanel, wireLoginMailSettings, wireProviderCode, confirmPassword, wirePasskeySettings, passkeyPanel };')(...Object.values(env));
  return { ui, form, nodes, window, button, toggle, calls, remove, submit: async () => { form.submit({ preventDefault() {} }); await tick(); } };
}

test('email sign-in sends only by request and requires an explicit submission', async () => {
  for (const enrolledApp of [true, false]) {
    const { ui, form, calls, nodes, toggle, submit } = setup({ mail: true, enrolledApp });
    ui.wireLogin(form);
    await submit();
    assert.equal(calls.length, 1);
    assert.equal(toggle.hidden, !enrolledApp);
    assert.equal(nodes['[data-mail-send]'].hidden, false);
    nodes['[data-mail-send]'].click();
    await tick();
    assert.equal(calls[1][1].code, 'email:send');
    assert.equal(form.elements.mailCode.disabled, false);
    assert.equal(form.elements.code.disabled, true);
    form.elements.mailCode.value = '0123 4567';
    await submit();
    assert.equal(calls[2][1].code, 'email:01234567');
    assert.equal(calls[2][1].password, 'first');
  }
});

test('email link strips its fragment, waits for confirmation and only fills a waiting tab', async () => {
  let receiver;
  class Bridge {
    addEventListener(_, fn) { receiver = fn; }
    postMessage(data) { receiver({ data }); }
    close() {}
  }
  const token = 'a'.repeat(43);
  const tab = setup({ mail: true, enrolledApp: false, BroadcastChannel: Bridge });
  tab.ui.wireLogin(tab.form);
  await tab.submit();
  const link = setup({ hash: '#email-login=' + token, BroadcastChannel: Bridge });
  link.ui.wireLogin(link.form);
  assert.equal(link.window.replaced, '/login');
  assert.equal(tab.form.elements.mailCode.value, '');
  link.nodes['[data-transfer]'].click();
  assert.equal(tab.form.elements.mailCode.value, token);
  assert.equal(tab.calls.length, 1);
  assert.equal(link.calls.length, 0);
  await tab.submit();
  assert.equal(tab.calls[1][1].code, 'email:' + token);
});

test('email login settings require eligibility and include existing app proof when enrolled', async () => {
  const { ui, form, calls } = setup();
  assert.doesNotMatch(ui.loginMailPanel({ emailLoginAllowed: false }, true), /data-login-mail/);
  assert.doesNotMatch(ui.loginMailPanel({ emailLoginAllowed: true }, false), /data-login-mail/);
  const suspended = ui.loginMailPanel({ emailLoginAllowed: false, emailLogin: true }, true);
  assert.match(suspended, /account.off.*login_mail.unavailable.*login_mail.disable/s);
  for (const enrolled of [false, true]) {
    const state = { emailLoginAllowed: true, enrolled, emailLogin: enrolled };
    assert.match(ui.loginMailPanel(state, true), /data-login-mail/);
    ui.wireLoginMailSettings({}, state);
    form.elements.current.value = 'proof';
    form.elements.code.value = '123456';
    await form.submit();
    assert.deepEqual(calls.at(-1), ['/api/auth/second-factor/email-login', {
      enabled: !enrolled, password: 'proof', ...(enrolled ? { code: '123456' } : {})
    }]);
  }
});

test('password and step-up both request a second factor before exposing passkeys', async () => {
  for (const stepUp of [false, true]) {
    const { ui, form, button, submit, calls } = setup();
    const result = stepUp ? ui.confirmPassword() : ui.wireLogin(form);
    assert.ok(button.hidden);
    await submit();
    assert.equal(calls[0][1].code, undefined);
    assert.equal(button.hidden, false);
    button.click();
    await tick();
    assert.equal(calls[1][0], stepUp ? '/api/auth/step-up' : '/api/auth/login');
    assert.equal(calls[1][1].code, assertion);
    assert.equal(calls[1][1].password, 'first');
    if (stepUp) assert.equal(await result, true);
  }
});

test('provider flow only probes for a challenge until a user clicks', async () => {
  const { ui, form, button, calls } = setup();
  ui.wireProviderCode(form);
  await tick();
  assert.deepEqual(calls, [['/api/auth/oauth/second-factor', { code: '' }]]);
  button.click();
  await tick();
  assert.deepEqual(calls[1], ['/api/auth/oauth/second-factor', { code: assertion }]);
});

test('cancellation and unavailable WebAuthn both leave backup codes usable', async () => {
  for (const secure of [true, false]) {
    const { ui, form, button, toggle, calls, submit } = setup({ secure, cancel: true });
    ui.wireLogin(form);
    await submit();
    assert.equal(button.hidden, !secure);
    button.click();
    await tick();
    toggle.click();
    form.elements.backup.value = 'backup';
    await submit();
    assert.equal(calls.length, 2);
    assert.equal(calls[1][1].code, 'backup');
  }
});

test('settings bind attestation to the issued challenge and remove by opaque id', async () => {
  const { ui, form, calls, remove } = setup();
  const key = { name: '<device>', id: 'opaque' };
  const info = { available: true, keys: [key] };
  assert.match(ui.passkeyPanel(info), /&lt;device>/);
  assert.doesNotMatch(ui.passkeyPanel({ ...info, keys: Array(10).fill(key) }), /key-name/);
  ui.wirePasskeySettings({}, info);
  form.elements.keyName.value = '  Phone  ';
  await form.submit();
  await remove.click();
  assert.deepEqual(calls, [
    ['/api/auth/passkeys/register/options', {}],
    ['/api/auth/passkeys/register/finish', { challengeId: 'ref', credential, name: 'Phone' }],
    ['/api/auth/passkeys/remove', { id: 'opaque' }]
  ]);
});

test('required password change clears secrets and links to the public reset request', async () => {
  for (const provider of [false, true]) {
    const { ui, form, calls, submit } = setup({requireReset: true});
    form.elements.code.value = '123456';
    if (provider) {
      ui.wireProviderCode(form);
      await tick();
    } else {
      ui.wireLogin(form);
      await submit();
    }
    assert.equal(calls.length, 1);
    assert.equal(form.elements.password.value, '');
    assert.equal(form.elements.code.value, '');
    assert.match(form.result.innerHTML, /public.login.password_required/);
    assert.match(form.result.innerHTML, /href="\/forgot-password"/);
    assert.doesNotMatch(form.result.innerHTML, /123456|first|token=/);
  }
});
