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
  let mount;
  const env = {
    can: code => permissions.includes(code), apiPrefix: '/ops', t: key => key, clock: { now: () => 202000 },
    wordFor: (prefix, value) => prefix + '.' + value, registerView: (_, view) => { mount = view; },
    perUniverse: (panel, render) => render(panel, { id: 7 }), finish: () => {},
    document: { createElement: () => ({}) }, $: (key, panel) => panel[key], statusChip: String,
    formatDateTime: String, escapeHtml: value => String(value).replaceAll('<', '&lt;').replaceAll('&', '&amp;'),
    actButton: String, section: (heading, html) => heading + html,
    dataTable: ({ rows, columns }) => rows.flatMap(row => columns.map(c => (c.html || c.value)(row))).join(' '),
    staffApi: async (path, options) => { calls.push({ path, ...options }); return { cases }; },
    loadPanel: async (_, load, show, headers) => { calls.push(headers); return show(await load(), 'rev-9', () => {}); },
    wireActions: (target, actions) => { target.actions = actions; }, changeSomething: options => options
  };
  const lines = (common + '\n' + commerce).split('\n').filter(line => /^  const (universeOf|buyer|when|facts) =/.test(line));
  const setup = new Function(...Object.keys(env), lines.join('\n') + '\n' + source + '\nreturn { supportOrder, supportDeadline, supportList, SUPPORT_TOPICS };');
  return { ...setup(...Object.values(env)), calls, mount };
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
    const topics = fixture().SUPPORT_TOPICS;
    for (const key of [...Object.keys(topics), ...Object.values(topics).flat()]) {
      assert.ok(texts['configuration.support.kind.' + key], tag + ' ' + key);
    }
    for (const key of 'category subject title note empty contract acknowledged updated answer required edit save state.open state.reviewing state.resolved state.declined kind.withdrawal kind.refund kind.nonconformity kind.privacy kind.other independent moderator_name related'.split(' ')) {
      assert.ok(texts['configuration.support.' + key], tag + ' ' + key);
    }
  }
});

test('staff can distinguish escalations from suggestions and inspect the submitted reference', async () => {
  const rows = ['moderator_report','resolution_report','appeal','suggestion'].map((category,i) => ({
    ...sample, id:i+1, category, subject:category, moderatorName:i===0?'<name>':'', relatedCaseId:i===1?52:null
  }));
  const panel={};
  await fixture(['privacy:manage'],rows).supportList(panel,{id:7},'');
  assert.match(panel.innerHTML,/configuration.support.related #52/);
  assert.doesNotMatch(panel.innerHTML,/<name>/);
  for (const id of ['1','2','3']) assert.equal(panel.actions.reply(id).text,'configuration.support.independent');
  assert.equal(panel.actions.reply('4').text,'configuration.support.note');
});

test('staff distinguish queued receipts from withdrawals needing manual confirmation', async () => {
  for (const emailQueued of [false, true]) {
    const target = {};
    const view = fixture(['privacy:manage'], [{ ...sample, category: 'withdrawal', emailQueued }]);
    await view.supportList(target, { id: 7 }, 'open');
    assert.ok(target.innerHTML.includes(emailQueued ? 'configuration.support.queued' : 'configuration.support.manual'));
  }
});

test('support topic filters follow the selected category locally, retain scope and include legacy sales', async () => {
  const cases = ['withdrawal', 'refund', 'nonconformity', 'sales', 'privacy', 'abuse', 'other']
    .map((category, i) => ({ ...sample, id: i + 1, category, subject: [null, 'refund', null, 'payment_error', 'access', 'spam', 'account'][i] }));
  const view = fixture(['privacy:manage'], cases);
  const control = () => ({ value: '', addEventListener(event, fn) { this[event] = fn; } });
  const state = control(), category = control(), subject = control();
  let target;
  const panel = { '#support-state': state, '#support-category': category, '#support-subject': subject,
    '[data-cases]': { replaceChildren(node) { target = node; } } };
  await view.mount(panel);
  const visible = () => [...target.innerHTML.matchAll(/<summary>#(\d+)/g)].map(match => Number(match[1]));
  assert.match(panel.innerHTML, /id="support-subject" disabled/);
  category.value = 'sales';
  category.change();
  assert.equal(subject.disabled, false);
  assert.match(subject.innerHTML, /payment_error/);
  assert.doesNotMatch(subject.innerHTML, /spam/);
  assert.deepEqual(visible(), [1, 2, 3, 4]);
  assert.match(target.actions.reply('2').title, /kind.sales.*kind.refund/);
  subject.value = 'payment_error';
  subject.change();
  assert.deepEqual(visible(), [4]);
  assert.equal(target.actions.reply('2'), undefined);
  for (const [group, topic, id] of [['privacy', 'access', 5], ['abuse', 'spam', 6], ['other', 'account', 7]]) {
    category.value = group;
    category.change();
    assert.equal(subject.value, '');
    assert.ok(subject.innerHTML.includes('value="' + topic + '"'));
    subject.value = topic;
    subject.change();
    assert.deepEqual(visible(), [id]);
  }
  assert.equal(view.calls.length, 2);
  state.value = 'open';
  await state.change();
  assert.equal(view.calls[3].path, '/api/admin/support/cases?universeId=7&status=open');
  assert.deepEqual(visible(), [7]);
  category.value = '';
  category.change();
  assert.equal(subject.disabled, true);
  assert.deepEqual(visible(), [1, 2, 3, 4, 5, 6, 7]);
});

test('handover review distinguishes confirmed consent from a subsequent withdrawal', async () => {
  const handover = { ownerId: 95, recipientId: 60, acceptedAt: 42, requestedAt: 32, expiresAt: 300, valid: true };
  const panel = {};
  const view = fixture(['privacy:manage'], [{ ...sample, handover }]);
  await view.supportList(panel, { id: 7 }, 'open');
  assert.match(panel.innerHTML, /configuration.support.consent/);
  assert.match(panel.innerHTML, /#60/);
  Object.assign(handover, { valid: false, revokedAt: 80, revokedBy: 60 });
  await view.supportList(panel, { id: 7 }, 'open');
  assert.match(panel.innerHTML, /configuration.support.withdrawn/);
  assert.doesNotMatch(panel.innerHTML, /configuration.support.consent/);
});
