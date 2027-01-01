import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const source = read('src/client/account/search.js');
const sections = ['settings', 'notifications', 'appearance', 'security', '2fa', 'password', 'email', 'phone', 'assistants', 'privacy'];

for (const language of readdirSync(new URL('../../locales/', import.meta.url)).filter(name => name.includes('-'))) {
  test('search indexes translated controls for all ten tabs in ' + language, () => {
    const texts = Object.assign({}, ...['account', 'public', 'shell', 'commerce'].map(area => JSON.parse(read('locales/' + language + '/' + area + '.json'))));
    const t = key => {
      assert.equal(typeof texts[key], 'string', key);
      return texts[key];
    };
    const { settingsIndex, settingsMatches } = new Function('t', 'texts', source + '\nreturn { settingsIndex, settingsMatches };')(t, texts);
    const tabs = new Map(sections.map(name => ['/account/' + name, t('page.account.' + name)]));
    const rows = settingsIndex(tabs);
    assert.deepEqual(new Set(rows.map(item => item.path)), new Set(tabs.keys()));
    assert.equal(new Set(rows.map(item => item.path + '?' + item.key)).size, rows.length);
    assert.equal(settingsMatches(rows, t('account.look.motion'))[0].selector, '#look-motion');
    assert.equal(settingsMatches(rows, t('account.passkey.title'))[0].selector, '[data-passkeys] h2');
    assert.equal(settingsMatches(rows, 'DM')[0].key, 'dm');
    assert.equal(settingsMatches(rows, 'autoscroll')[0].key, 'chat_scroll');
    assert.equal(settingsMatches(rows, '2FA')[0].path, '/account/2fa');
    assert.equal(settingsMatches(rows, t('account.notify.type.under_attack'))[0].key, 'notice-under_attack');
    assert.equal(settingsMatches(rows, t('account.look.badge_style'))[0].selector, '#look-badge-style');
    for (const style of ['role', 'group', 'staff']) t('account.look.badge_style.' + style);
    t('account.look.badge_preview');
    for (const key of ['order_time', 'order_time.duration', 'order_time.finish']) {
      assert.ok(settingsMatches(rows, t('account.look.' + key)).some(row => row.selector === '#look-order_time'));
    }
    for (const key of ['order_time_hint', 'order_time.inherit', 'order_time_effective']) t('account.look.' + key);
    const words = t('account.language.title').normalize('NFD').replace(/\p{M}/gu, '').toUpperCase();
    assert.equal(settingsMatches(rows, words)[0].selector, '#language');
    assert.equal(settingsMatches(rows, t('account.look.daytime.night')).some(row => row.key === 'daytime'), true);
    assert.deepEqual(settingsMatches(rows, ' '), []);
    assert.deepEqual(settingsMatches(rows, 'qqqxyz567'), []);
    for (const key of ['label', 'none', 'count', 'delete', 'unavailable']) t('account.search.' + key);
  });
}
