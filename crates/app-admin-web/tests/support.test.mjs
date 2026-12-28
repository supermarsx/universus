import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const common = read('src/client/configuration/common.js');
const commerce = read('src/client/configuration/commerce.js');
const source = read('src/client/configuration/support.js');
const sample = { id: 33, username: '<player>', universeId: 7, userId: 95, orderId: 56, status: 'open',
  submittedAt: 10, dueAt: 200, updatedAt: 50, category: 'refund', contract: '<terms>', fullName: '<name>',
  confirmationEmail: '<email>', details: '<script>', response: '<confidential>' };

function fixture(permissions = ['privacy:manage'], cases = [sample]) {
  const calls = [];
  const env = {
    can: code => permissions.includes(code), apiPrefix: '/ops', t: key => key, clock: { now: () => 202000 },
    wordFor: (prefix, value) => prefix + '.' + value, registerView: () => {}, statusChip: String,
    formatDateTime: String, escapeHtml: value => String(value).replaceAll('<', '&lt;').replaceAll('&', '&amp;'),
    actButton: String, section: (heading, html) => heading + html,
    dataTable: ({ rows, columns }) => rows.flatMap(row => columns.map(c => (c.html || c.value)(row))).join(' '),
    staffApi: async (path, options) => { calls.push({ path, ...options }); return { cases }; },
    loadPanel: async (_, load, show, headers) => { calls.push(headers); return show(await load(), 'rev-9', () => {}); },
    wireActions: (target, actions) => { target.actions = actions; }, changeSomething: options => options
  };
  const lines = (common + '\n' + commerce).split('\n').filter(line => /^  const (universeOf|buyer|when|facts) =/.test(line));
  const setup = new Function(...Object.keys(env), lines.join('\n') + '\n' + source + '\nreturn { supportOrder, supportDeadline, supportList };');
  return { ...setup(...Object.values(env)), calls };
}

test('support requires privacy management, validates scope and never links unauthorized payments', async () => {
  const forbidden = fixture(['payments:read']);
  await forbidden.supportList({}, { id: 7 }, '');
  assert.deepEqual(forbidden.calls, []);
  const wrong = fixture(['privacy:manage'], [{ ...sample, universeId: 8 }]);
  await assert.rejects(wrong.supportList({}, { id: 7 }, ''), /unavailable/);
  const target = {};
  const view = fixture();
  await view.supportList(target, { id: 7 }, 'open');
  const headers = { 'X-Universus-Universe': '7' };
  assert.deepEqual(view.calls, [headers, { path: '/api/admin/support/cases?universeId=7&status=open', headers }]);
  assert.doesNotMatch(target.innerHTML, /<script>|<player>|<name>|<terms>|<email>|<confidential>|href=/);
  assert.match(target.innerHTML, /privacy.overdue/);
  assert.doesNotMatch(view.supportDeadline({ ...sample, status: 'resolved' }), /overdue/);
  assert.equal(view.supportDeadline({ ...sample, dueAt: null }), '–');
  const payment = fixture(['privacy:manage', 'payments:read']);
  assert.match(payment.supportOrder(sample), /\/ops\/payments\?tab=orders&amp;order=56&amp;universe=7/);
  assert.equal(payment.supportOrder({ ...sample, orderId: null }), '');
});

test('closing a case requires a visible answer and only requests a scoped support change', async () => {
  const target = {};
  await fixture().supportList(target, { id: 7 }, '');
  const editor = target.actions.reply('33');
  assert.equal(editor.command, true);
  assert.equal(editor.seen, 'rev-9');
  assert.deepEqual(editor.shard, { 'X-Universus-Universe': '7' });
  assert.equal(editor.fields[1].max, 2000);
  for (const status of ['resolved', 'declined']) {
    assert.throws(() => editor.request({ status, response: '  ' }));
    assert.deepEqual(editor.request({ status, response: ' Replied ' }), {
      path: '/api/admin/support/cases/33', body: { universeId: 7, status, response: 'Replied' }
    });
  }
  for (const status of ['open', 'reviewing']) assert.equal(editor.request({ status, response: null }).body.response, '');
});

test('support copy is available in all admin languages', () => {
  for (const tag of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT']) {
    const texts = JSON.parse(read('locales/' + tag + '/configuration.json'));
    for (const key of 'title note empty contract acknowledged updated answer required edit save state.open state.reviewing state.resolved state.declined kind.withdrawal kind.refund kind.nonconformity kind.privacy kind.other'.split(' ')) {
      assert.ok(texts['configuration.support.' + key], tag + ' ' + key);
    }
  }
});

test('staff distinguish queued receipts from withdrawals needing manual confirmation', async () => {
  for (const emailQueued of [false, true]) {
    const target = {};
    const view = fixture(['privacy:manage'], [{ ...sample, category: 'withdrawal', emailQueued }]);
    await view.supportList(target, { id: 7 }, 'open');
    assert.ok(target.innerHTML.includes(emailQueued ? 'configuration.support.queued' : 'configuration.support.manual'));
  }
});
