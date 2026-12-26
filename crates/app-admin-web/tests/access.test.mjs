import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['people', 'configuration'].map(name => JSON.parse(read('locales/en-US/' + name + '.json'))));
const t = (key, args = {}) => {
  const text = texts[key];
  return (typeof text === 'string' ? text : text.other).replace(/\{(\w+)\}/g, (_, key) => args[key]);
};
const script = read('src/client/people/approvals.js') + '\n' + read('src/client/configuration/access.js');
function load(overrides = {}) {
  const env = {
    texts, t, registerView() {}, pretty: String, statusChip: String, language: 'en-US',
    escapeHtml: value => String(value).replaceAll('<', '&lt;'),
    wordFor: (prefix, name) => texts[prefix + '.' + name] || name, ...overrides
  };
  return new Function(...Object.keys(env), script + '\nreturn {approvalNext, approvalScope, approvalRight, roleRights, filterRights};')(...Object.values(env));
}

test('the request status and scoped server decision control the next step', () => {
  const { approvalNext, approvalScope, approvalRight } = load();
  const row = { status: 'waiting', permission: 'user:read', universeId: 31 };
  assert.equal(approvalScope(row), 'Universe 31');
  assert.equal(approvalScope({}), 'Everywhere');
  assert.match(approvalRight(row), /See players.*user:read/);
  assert.equal(approvalNext(row), t('access.other'));
  assert.equal(approvalNext({ ...row, own: true }), t('approvals.own'));
  row.mayApprove = true;
  assert.equal(approvalNext(row), t('access.decide'));
  assert.equal(approvalNext({ ...row, own: true }), t('access.self'));
  assert.equal(approvalNext({ ...row, previewError: 'permission_denied' }), t('access.blocked'));
  assert.equal(approvalNext({ ...row, targetAnswers: false }), t('access.blocked'));
  assert.equal(approvalNext({ ...row, status: 'done' }), '');
});

test('the grant and role previews distinguish wildcard permissions from ordinary roles', () => {
  const { roleRights } = load();
  assert.equal(roleRights(null), '');
  assert.equal(roleRights({ permissions: ['*'] }), t('configuration.staff.every_right'));
  const html = roleRights({ permissions: ['user:read', '<new>'] });
  assert.match(html, /See players<code>user:read/);
  assert.doesNotMatch(html, /<new>/);
});

test('searching permissions keeps checked rows selected and counts hidden choices', () => {
  const events = {};
  const on = (name, callback) => { events[name] = callback; };
  const search = { value: '', addEventListener: on };
  const status = {};
  const rows = [{ textContent: 'See players (user:read)', checked: true }, { textContent: 'Ban (user:ban)' }];
  const list = { insertAdjacentHTML() {}, addEventListener: on };
  const { filterRights } = load({
    $: key => key.includes('check-list') ? list : key.includes('total') ? status : search,
    $$: key => key === 'input:checked' ? rows.filter(row => row.checked) : rows
  });
  filterRights({});
  search.value = ' USER:BAN ';
  events.input();
  assert.deepEqual(rows.map(row => row.hidden), [true, false]);
  assert.equal(status.textContent, '1 shown · 1 selected');
  rows[1].checked = true;
  events.change();
  assert.equal(status.textContent, '1 shown · 2 selected');
  search.value = '';
  events.input();
  assert.equal(status.textContent, '2 shown · 2 selected');
});
