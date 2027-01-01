import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');
const script = read('src/client/social/notifications.js') + '\n' + read('src/client/social/browser_alerts.js');
function fixture(language) {
  const texts = Object.assign({}, ...['social', 'account', 'shell'].map(file =>
    JSON.parse(read('locales/' + language + '/' + file + '.json'))));
  const delivered = [];
  const settings = { enabled: true, allowed: true, previewAllowed: true, showPreview: true,
    minPriority: 1, priorityFloor: 1, cooldownSeconds: 0, minCooldownSeconds: 0 };
  const Notification = { permission: 'granted', requestPermission() {} };
  const worker = { active: true, showNotification: (title, options) => delivered.push({ title, ...options }) };
  const env = {
    language, texts, signedOut: false, Notification, globalThis: { isSecureContext: true, Notification },
    document: { querySelector: () => null }, navigator: { serviceWorker: { getRegistration: async () => worker } },
    captureApi: async () => ({ ok: true, value: settings }), meta: key => key === 'service-worker' ? 'on' : '',
    TRADE_GOODS: ['metal', 'crystal', 'deuterium'], listFormat: new Intl.ListFormat(language),
    numeric: Number, named: key => texts[key], resourceName: key => texts['shell.resource.' + key],
    escapeHtml: text => String(text).replaceAll('<', '&lt;'),
    t: (key, values) => texts[key].replace(/\{(\w+)\}/g, (_, token) => values[token] ?? '')
  };
  const api = new Function(...Object.keys(env), script +
    '\nreturn { noticeText, noticeTitle, noticeAddress, noticeSymbol, noticeContent, noticeType, browserAlerts };')(...Object.values(env));
  return { ...api, texts, delivered, settings };
}

function notice(type, resource) {
  const amount = type === 'storage_full' ? 100 : 91;
  return { id: 45, type, priority: 3, metadata: { event: type, resource, amount,
    percent: amount, capacity: 100, planetName: '<Talos>', planetId: 68 } };
}

for (const language of ['en-US', 'pt-PT', 'de-DE', 'es-ES', 'fr-FR', 'it-IT']) {
  test(language + ' storage notices identify the planet, stock, resource and preference', () => {
    const ui = fixture(language);
    for (const type of ['storage_near_full', 'storage_full']) {
      assert.ok(ui.noticeType(type));
      assert.ok(ui.texts['account.notify.type.' + type]);
      for (const resource of ['metal', 'crystal', 'deuterium']) {
        const item = notice(type, resource);
        assert.ok(ui.noticeTitle(item));
        assert.equal(ui.noticeSymbol(type, item.metadata), resource);
        assert.ok(ui.noticeText(item).includes(ui.texts['shell.resource.' + resource]));
        const html = ui.noticeContent(item);
        assert.ok(html.includes('href="/buildings?planet=68"'));
        assert.ok(html.includes(item.metadata.amount + ' / 100 (' + item.metadata.percent));
        assert.ok(html.includes('&lt;Talos'));
        assert.doesNotMatch(html, /<Talos>|undefined/);
      }
    }
  });
}

test('storage browser previews honor privacy and route to the right planet', async () => {
  const ui = fixture('en-US');
  const item = notice('storage_full', 'crystal');
  await ui.browserAlerts.deliver([item]);
  assert.equal(ui.delivered[0].body, ui.noticeText(item));
  assert.equal(ui.delivered[0].data.address, '/buildings?planet=68');
  ui.settings.previewAllowed = false;
  await ui.browserAlerts.deliver([{ ...item, id: 46 }]);
  assert.equal(ui.delivered[1].body, '');
  assert.equal(ui.delivered[1].title, ui.texts['social.browser.private']);
  item.metadata.planetId = '68&planet=13';
  item.metadata.resource = 'unknown';
  assert.equal(ui.noticeAddress(item), '/buildings');
  assert.equal(ui.noticeSymbol(item.type, item.metadata), 'storage');
});
