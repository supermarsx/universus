import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = file => readFileSync(new URL('../src/client/' + file, import.meta.url), 'utf8');
const session = read('session.js');
const steps = read('steps.js');
const script = session.slice(session.indexOf('  const typedCode'), session.indexOf('  function submitForm')) + steps;

function setup() {
  const node = () => ({
    dataset: {}, value: '', isConnected: true, validity: { valid: true },
    focus() {}, select() {}, addEventListener(name, fn) { this[name] = fn; }
  });
  const buttons = Object.fromEntries(['#code-hint', '[data-passkey]', '[data-start-over]', '[data-mail-send]', 'button[type="submit"]'].map(k => [k, node()]));
  const panels = ['password', 'code', 'mail'].map(step => ({ dataset: { step }, hidden: step !== 'password' }));
  const fields = Object.fromEntries(['email', 'password', 'code', 'mailCode'].map(name => [name, node()]));
  const form = Object.assign(node(), { elements: fields });
  fields.code.disabled = fields.mailCode.disabled = true;
  fields.email.value = 'staff@example.test';
  fields.password.value = 'password';
  const requests = [];
  let pending, channel, finished = 0;
  const fail = code => { throw Object.assign(new Error(code), { code, answer: {data: { passkey: { challengeId: 'id', publicKey: {} } }} }); };
  const env = {
    window: { addEventListener() {}, location: { reload() { finished++; } } },
    navigator: { userAgent: '' }, t: String, jsonBody: JSON.stringify,
    BroadcastChannel: class {
      constructor(name) { assert.equal(name, 'universus.login.mail'); channel = this; }
      addEventListener(_, fn) { this.receive = fn; }
      close() { channel = null; }
    },
    $: selector => buttons[selector], $$: () => panels,
    feedback() {}, fieldError() {}, fieldProblem: () => '', focusFirst() {},
    validateForm: () => true, supportsPasskeys: () => true,
    submitForm: (_, __, task) => { pending = task(); },
    browserPasskey: async ({challengeId}) => ({challengeId, credential:{id:'credential'}}),
    api: async (path, req) => {
      const body = JSON.parse(req.body);
      requests.push({path,body});
      if (body.staffLink === 'send') fail('email_login_sent');
      if (!body.code) fail('second_factor_required');
    },
    captureApi: async path => { assert.equal(path, '/api/admin/session'); }
  };
  const app = new Function(...Object.keys(env), script + '\nreturn {wireSignIn, wireProof, mailProof};')(...Object.values(env));
  return {
    ...app, fields, form, requests, channel: () => channel, finished: () => finished,
    click: selector => { buttons[selector].click(); return pending; },
    submit: () => { form.submit({preventDefault(){}}); return pending; }
  };
}

test('staff mail requires deliberate transfer, then an independent second factor', async () => {
  const app = setup();
  app.wireSignIn(app.form);
  assert.equal(app.channel(), undefined);
  await app.click('[data-mail-send]');
  assert.equal(app.requests[0].body.password, '');
  const token = 'A'.repeat(43);
  app.channel().receive({data:{token:'short'}});
  assert.equal(app.fields.mailCode.value, '');
  app.channel().receive({data:{token}});
  assert.equal(app.requests.length, 1);
  await app.submit();
  assert.equal(app.channel(), null);
  assert.equal(app.finished(), 0);
  assert.equal(app.fields.mailCode.value, '');
  app.fields.code.value = 'backup-code';
  await app.submit();
  assert.equal(app.requests.length, 2);
  await app.click('[data-passkey]');
  assert.equal(app.requests[2].body.staffLink, token);
  assert.equal(app.requests[2].body.password, '');
  assert.match(app.requests[2].body.code, /^webauthn:/);
  assert.equal(app.finished(), 1);
  assert.equal(app.mailProof('https://game.example/login#email-login=' + token), token);
  assert.equal(app.mailProof('1234 5678'), '12345678');
  assert.equal(app.mailProof('https://game.example/?email-login=' + token), '');
});

test('password and authenticator sign-in keeps the existing activation path', async () => {
  const app = setup();
  app.wireSignIn(app.form);
  await app.submit();
  assert.equal(app.finished(), 0);
  app.fields.code.value = '123 456';
  await app.submit();
  assert.equal(app.requests[1].body.code, '123456');
  assert.equal(app.requests[1].body.password, 'password');
  assert.equal(app.finished(), 1);
});

test('passkey step-up asks for options with password then submits the assertion', async () => {
  const app = setup();
  let done = false;
  app.wireProof(app.form, () => { done = true; });
  await app.click('[data-passkey]');
  assert.equal(done, true);
  assert.deepEqual(app.requests.map(r => r.path), ['/api/auth/step-up', '/api/auth/step-up']);
  assert.deepEqual(app.requests[0].body, {password:'password'});
  assert.deepEqual(app.requests[1].body, {password:'password', code:'webauthn:{"challengeId":"id","credential":{"id":"credential"}}'});
});

const passkeySource = read('../../../app-web-frontend/src/client/auth.js');
const sharedPasskey = passkeySource.slice(passkeySource.indexOf('  function supportsPasskeys('), passkeySource.indexOf('  // Share the submit lock'));
function ceremony({ fail, parse, serialize } = {}) {
  const calls = [];
  class PublicKeyCredential {
    static parseCreationOptionsFromJSON(value) {
      if (parse) throw new Error('private challenge');
      return value;
    }
    static parseRequestOptionsFromJSON(value) { return value; }
    toJSON() {
      if (serialize) throw new Error('private credential');
      return {id:'opaque'};
    }
  }
  async function handle({publicKey}) {
    calls.push(publicKey);
    if (fail) throw Object.assign(new Error('private browser text'), {name:fail});
    return new PublicKeyCredential();
  }
  const navigator = {credentials:{create:handle,get:handle}};
  const browser = {navigator,isSecureContext:true,PublicKeyCredential,location:{hostname:'staff.example.test'}};
  const use = new Function('globalThis','navigator','t', sharedPasskey + '\nreturn browserPasskey;')(browser,navigator,String);
  return {calls,use};
}

test('admin RP mismatch stops before the authenticator and the exact options survive on the correct host', async () => {
  for (const enrol of [true,false]) {
    const {calls,use} = ceremony();
    const options = host => ({challengeId:'id',publicKey:enrol
      ? {rp:{id:host},authenticatorSelection:{userVerification:'required'},extensions:{credProps:true}}
      : {rpId:host,userVerification:'required'}});
    await assert.rejects(use(options('other.example.test'),enrol), {message:'public.passkey.origin'});
    assert.equal(calls.length,0);
    const valid = options('staff.example.test');
    assert.deepEqual(await use(valid,enrol),{challengeId:'id',credential:{id:'opaque'}});
    assert.deepEqual(calls,[valid.publicKey]);
  }
});

test('passkey error messages preserve browser ambiguity and never reveal provider or challenge details', async () => {
  const options = {challengeId:'id',publicKey:{rp:{id:'staff.example.test'}}};
  const keys = new Set(['unavailable','origin']);
  for (const [problem, message] of [
    [{parse:true},'options'], [{serialize:true},'failed'], [{fail:'InvalidStateError'},'duplicate'],
    [{fail:'SecurityError'},'blocked'], [{fail:'NotSupportedError'},'device'], [{fail:'NotAllowedError'},'not_allowed'],
    [{fail:'AbortError'},'cancelled'], [{fail:'TimeoutError'},'cancelled'], [{fail:'PrivateProvider'},'failed']
  ]) {
    keys.add(message);
    const {use} = ceremony(problem);
    await assert.rejects(use(options,true),{message:'public.passkey.' + message});
  }
  for (const locale of ['de-DE','en-US','es-ES','fr-FR','it-IT','pt-PT']) {
    const texts = JSON.parse(read('../../../app-web-frontend/locales/' + locale + '/public.json'));
    for (const key of keys) assert(texts['public.passkey.' + key], locale + ' ' + key);
    assert.notEqual(texts['public.passkey.cancelled'],texts['public.passkey.not_allowed']);
  }
});
