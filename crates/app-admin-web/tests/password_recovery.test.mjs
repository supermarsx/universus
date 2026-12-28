import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../src/client/people/' + file, import.meta.url), 'utf8');
const common = read('common.js');
const player = read('player.js');
const target = { id: 17, username: 'Ada', canManagePassword: true, personal: { email: 'ada@example.test', emailVerified: true } };

function setup() {
  const calls = [];
  const env = {
    ownId: 3, say: String, t: String, player: String, escapeHtml: text => String(text).replaceAll('<', '&lt;'),
    act: options => {
      assert.equal(options.tone, 'danger');
      assert.notEqual(options.reason, false);
      assert(options.effect);
      assert(!options.target.includes('<img'));
      return options.send({ commandId: 'ref', reason: 'player request' });
    },
    jsonBody: JSON.stringify,
    rowApi: (path, req) => { calls.push([path, req.method, JSON.parse(req.body)]); return { ok: true }; }
  };
  const ui = new Function(...Object.keys(env), [
    common.slice(common.indexOf('  const button ='), common.indexOf('  /** Any JSON')),
    common.slice(common.indexOf('  const change ='), common.indexOf('  const done =')),
    player.slice(player.indexOf('  function passwordOptions('), player.indexOf('  function personalOf(')),
    'return {passwordRecovery, recoverPassword};'
  ].join('\n'))(...Object.values(env));
  return { ...ui, calls };
}

test('recovery requires explicit access to a verified player other than the operator', async () => {
  const {passwordRecovery, recoverPassword, calls} = setup();
  for (const patch of [
    {id: '3'}, {canManagePassword: false}, {personal: null},
    {personal: {...target.personal, isBot:true}}, {personal: {...target.personal, emailVerified:false}},
    {personal: {...target.personal, email:''}}
  ]) {
    const row = {...target, ...patch};
    assert.equal(passwordRecovery(row), '');
    await recoverPassword(row, 'send', assert.fail);
  }
  assert.equal(calls.length, 0);
});

test('send, require and clear confirm the displayed email without accepting passwords or showing tokens', async () => {
  const {passwordRecovery, recoverPassword, calls} = setup();
  for (const required of [false, true]) {
    const row = {...target, personal:{...target.personal, passwordChangeRequired:required, email:'<img>@example.test'}};
    const html = passwordRecovery(row);
    assert.doesNotMatch(html, /<input|<a |token=|<img/);
    await recoverPassword(row, required ? 'require' : 'clear', assert.fail);
    await recoverPassword(row, 'unknown', assert.fail);
    for (const mode of ['send', required ? 'clear' : 'require']) {
      assert(html.includes('data-value="' + mode + '"'));
      await recoverPassword(row, mode, (result, message) => { assert(result.ok); assert(message); });
      assert.deepEqual(calls.shift(), ['/api/admin/users/17/password-recovery', 'POST',
        {commandId:'ref', reason:'player request', expectedEmail:row.personal.email, mode}]);
    }
  }
  assert.equal(calls.length, 0);
});
