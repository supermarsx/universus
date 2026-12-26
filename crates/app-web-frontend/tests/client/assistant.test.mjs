// What the page for apps that ask for access shows and sends
// (src/client/account/assistant.js). Run by tests/assistant.rs, or with
// `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/account/${name}.js`, import.meta.url), 'utf8');
// The question who it is belongs to all pages of the account.
const [identity] = /  async function withIdentity[^]*?\n  }\n/.exec(read('sign_in'));
const source = `${identity}${read('assistant')}`;

test('stdio setup references an environment secret and presets do not preserve write access', () => {
  const group = value => ({
    scope: Object.assign(new EventTarget(), { value, checked: true }),
    tools: [new EventTarget(), new EventTarget()]
  });
  const groups = [group('empire:read'), group('fleet:write')];
  const preset = Object.assign(new EventTarget(), { dataset: { preset: 'empire:read' } });
  const { assistantBridge, wireTokenChoices } = new Function('registerView', '$', '$$',
    read('tokens') + '\nreturn { assistantBridge, wireTokenChoices };')(
    () => {}, (_, g) => g.scope, (selector, g) => selector === '[data-preset]' ? [preset] : g.tools ?? groups
  );
  const url = 'https://game.example/mcp';
  const { args } = JSON.parse(assistantBridge(url)).mcpServers.universus;
  assert.ok(args.includes(url));
  assert.ok(args.includes('http-only'));
  assert.equal(args.at(-1), 'Authorization:${UNIVERSUS_AUTH}');
  wireTokenChoices({});
  preset.dispatchEvent(new Event('click'));
  assert.ok(groups[0].tools.every(t => t.checked));
  assert.ok(!groups[1].scope.checked && groups[1].tools.every(t => !t.checked));
  groups[0].tools[0].checked = false;
  groups[0].tools[0].dispatchEvent(new Event('change'));
  assert.ok(!groups[0].scope.checked && groups[0].scope.indeterminate);
});

const ASKED = {
  client: { name: '<b>App</b>', publishedBy: null }, returnsTo: 'app.example', local: false,
  scopes: [{ scope: 'empire:read', description: 'Planets' }, { scope: 'messages:read', description: 'Messages' }],
  cancelUrl: 'https://app.example/back?error=access_denied'
};

/** Opens the page. `approve` is called for each consent that is sent. */
async function open({ request = 'client_id=x', asked = ASKED, approve = () => ({ redirectUrl: 'https://app.example/back?code=1' }), links, proof = true } = {}) {
  const seen = { sent: [], left: [], feedback: '', proofs: 0, provider: null };
  const listeners = {};
  const boxes = () => asked.scopes.map(({ scope }) => ({ value: scope, checked: !seen.unticked?.includes(scope) }));
  const node = (name) => ({ addEventListener: (type, listener) => { listeners[`${name}:${type}`] = listener; } });
  const root = { dataset: { request }, innerHTML: '' };
  const helpers = {
    $: (selector) => node(selector),
    $$: () => boxes(),
    t: (key, values) => `${key}${values ? JSON.stringify(values) : ''}`,
    escapeHtml: (value) => String(value).replaceAll('<', '&lt;'),
    jsonBody: (value) => value,
    loading() {}, finish() {}, registerView() {},
    failure: (_, error) => { seen.failure = error.message; },
    feedback: (_, text) => { seen.feedback = text; },
    submitForm: (_, __, task) => { seen.done = task().catch((error) => { seen.feedback = error.message; }); },
    confirmPassword: async () => { seen.proofs += 1; return proof; },
    confirmAction: async () => true,
    openProvider: async (...values) => { seen.provider = values; },
    assistantScope: (_, description) => description,
    api: async (path, { body } = {}) => {
      if (path === '/api/mcp/oauth/check') { assert.deepEqual(body, { request }); return asked; }
      if (path === '/api/auth/oauth/links') return links;
      seen.sent.push(body);
      return approve(seen.sent.length);
    },
    location: new URL('https://game.example/assistants/connect'),
    document: { addEventListener() {} },
    window: { location: { pathname: '/assistants/connect', assign: (url) => seen.left.push(url) } }
  };
  await new Function(...Object.keys(helpers), `${read('../destinations')}\n${source}\nreturn loadAssistant;`)(...Object.values(helpers))(root);
  seen.html = root.innerHTML;
  seen.allow = async () => { listeners['form:submit']({ preventDefault() {} }); await seen.done; };
  seen.refuse = () => listeners['[data-cancel]:click']();
  return seen;
}

const stepUp = (times) => (attempt) => {
  if (attempt <= times) throw Object.assign(new Error('proof'), { code: 'step_up_required' });
  return { redirectUrl: 'https://app.example/back?code=2' };
};

test('the player sees who asks, where the answer goes and that data leaves', async () => {
  const seen = await open();
  for (const shown of ['&lt;b>App', 'app.example', 'assistant.unverified', 'assistant.data_leaves', 'Planets', 'Messages']) {
    assert.ok(seen.html.includes(shown), shown);
  }
  assert.ok(!seen.html.includes('<b>App'));
  assert.ok(!seen.html.includes('assistant.local'));
  assert.deepEqual(seen.left, [], 'nothing leaves by itself');
  const local = await open({ asked: { ...ASKED, local: true } });
  assert.ok(local.html.includes('assistant.local'));
});

test('only what is ticked is allowed', async () => {
  const seen = await open();
  seen.unticked = ['messages:read'];
  await seen.allow();
  assert.deepEqual(seen.sent, [{ request: 'client_id=x', clientName: '<b>App</b>', scopes: ['empire:read'] }]);
  assert.deepEqual(seen.left, ['https://app.example/back?code=1']);
  const none = await open();
  none.unticked = ['messages:read', 'empire:read'];
  await none.allow();
  assert.deepEqual([none.sent, none.feedback], [[], 'assistant.choose']);
});

test('what lets the app act is asked apart and never ticked beforehand', async () => {
  const both = { ...ASKED, scopes: [{ ...ASKED.scopes[0], writes: false }, { scope: 'fleet:write', description: 'Send fleets', writes: true }] };
  const { html } = await open({ asked: both });
  assert.match(html, /value="empire:read" checked>/);
  assert.match(html, /value="fleet:write">/);
  assert.ok(html.indexOf('assistant.write_warning') < html.indexOf('value="fleet:write"'));
  assert.ok(!(await open()).html.includes('assistant.write_warning'), 'nothing to warn about');
});

test('refusing goes back without asking the API', async () => {
  const seen = await open();
  await seen.refuse();
  assert.deepEqual([seen.sent, seen.left], [[], [ASKED.cancelUrl]]);
});

test('an old sign-in is confirmed first', async () => {
  const seen = await open({ approve: stepUp(1), links: { linked: [], hasPassword: true } });
  await seen.allow();
  assert.deepEqual([seen.proofs, seen.sent.length, seen.left.length], [1, 2, 1]);
  const stopped = await open({ approve: stepUp(1), links: { linked: [], hasPassword: true }, proof: false });
  await stopped.allow();
  assert.deepEqual([stopped.sent.length, stopped.left.length], [1, 0]);
  const provider = await open({ approve: stepUp(1), links: { linked: [{ id: 'p', label: 'P', available: true }], hasPassword: false } });
  await provider.allow();
  assert.deepEqual(provider.provider, ['/api/auth/oauth/confirm', 'p', '/assistants/connect']);
  assert.deepEqual(provider.left, []);
});

test('nothing but a web address is opened', async () => {
  const seen = await open({ approve: () => ({ redirectUrl: 'javascript:alert(1)' }) });
  await seen.allow();
  assert.deepEqual([seen.left, seen.feedback], [[], 'assistant.invalid']);
});

test('a request that cannot be answered allows nothing', async () => {
  const broken = await open({ asked: { problem: 'invalid_scope', returnsTo: 'app.example', cancelUrl: 'https://app.example/back?error=invalid_scope' } });
  assert.ok(broken.html.includes('assistant.invalid') && !broken.html.includes('<form'));
  assert.deepEqual(broken.left, []);
  const none = await open({ request: '' });
  assert.ok(none.html.includes('assistant.nothing'));
});
