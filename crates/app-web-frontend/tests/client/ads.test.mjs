// What a player reads before they answer about ads of other companies
// (src/client/ads.js). Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = JSON.parse(read('locales/en-US/ads.json'));
const control = read('src/client/ads.js').match(/^  async function adConsentControl\(target\) \{[\s\S]*?^  \}$/m)[0];

/** The page part for these companies. */
async function shown(networks) {
  const helpers = {
    t: (key, values = {}) => texts[key].replace(/\{(\w+)\}/g, (_, name) => values[name]),
    escapeHtml: String, formatDateTime: String, $: () => ({}), $$: () => [],
    failure: (_, error) => { throw error; },
    api: async () => ({ thirdPartyEnabled: true, adFree: false, status: 'none', adultAge: 18, version: 1, networks })
  };
  const target = {};
  await new Function(...Object.keys(helpers), `${control}\nreturn adConsentControl;`)(...Object.values(helpers))(target);
  return target.innerHTML;
}

test('the companies are named, or the page says that there are none', async () => {
  const some = await shown([{ name: 'Adco', hosts: ['ads.example.test'], privacyUrl: 'https://example.test/privacy' }]);
  assert.ok(some.includes('<h3>Companies</h3>') && some.includes('Adco (ads.example.test)'));
  assert.ok(!some.includes(texts['ads.consent.no_companies']));

  const none = await shown([]);
  assert.ok(none.includes(texts['ads.consent.no_companies']));
  assert.ok(!none.includes('<h3>') && !none.includes('companies below'));
});

function cookieSettings({ player = false, staff = false, blocked = false } = {}) {
  const language = new EventTarget();
  const forget = new EventTarget();
  const opener = new EventTarget();
  const dialog = Object.assign(new EventTarget(), {
    setAttribute(key, value) { this[key] = value; },
    close() { this.dispatchEvent(new Event('close')); },
    remove() { this.removed = true; }
  });
  const result = { focus() { this.focused = true; } };
  const menu = {};
  const consent = {}, privacy = {}, mounted = [];
  const inventory = Object.fromEntries(['inventory', 'rescan', 'cookie-search', 'cookie-source', 'cookie-kind', 'cookie-total', 'cookie-list']
    .map(name => [name, Object.assign(new EventTarget(), { value: '' })]));
  const nodes = {
    ...Object.fromEntries(Object.entries(inventory).map(([name, node]) => ['[data-' + name + ']', node])),
    '[data-cookie-settings]': opener, '.languages details': menu,
    '#resource-bar': player ? {} : null, '[data-cookie-language]': language,
    '[data-cookie-result]': result, '[data-cookie-ads]': consent,
    '#ads [data-ad-consent]': privacy, 'button[aria-current]': result
  };
  const document = Object.assign(new EventTarget(), {
    createElement(tag) { assert.equal(tag, 'dialog'); return dialog; },
    body: { append(node) { assert.equal(node, dialog); } }
  });
  const cookies = new Map([['__Host-universus_motion', 'still'], ['universus_session_mark', '01234']]);
  Object.defineProperty(document, 'cookie', {
    get: () => Array.from(cookies, ([key, value]) => key + '=' + value).join('; '),
    set(line) {
      assert.match(line, /^__Host-universus_motion=; Path=\/; SameSite=Lax; Max-Age=0; Secure$/);
      if (!blocked) cookies.delete('__Host-universus_motion');
    }
  });
  const labels = Object.assign({}, ...['account', 'shell', 'gameplay', 'public'].map(area => JSON.parse(read('locales/en-US/' + area + '.json'))));
  const helpers = {
    window: { location: { protocol: 'https:' },
      sessionStorage: { length: 2, key: index => ['universus.colony', '<script>'][index], getItem: () => assert.fail('storage value read') },
      get localStorage() { throw Error('blocked'); }
    }, document, meta: () => staff ? 'staff' : '',
    $: key => key === '[data-forget-motion]' ? (dialog.innerHTML.includes(key.slice(1, -1)) ? forget : null) : nodes[key],
    icon: String, escapeHtml: value => value.replaceAll('<', '&lt;').replaceAll('>', '&gt;'), t: (key, vars = {}) => { assert.ok(labels[key], key); return labels[key].replace(/\{(\w+)\}/g, (_, name) => vars[name]); },
    accountMotion: () => player ? 'reduced' : '',
    openDialog: node => { node.shown = true; },
    ...(player ? { adConsentControl: target => mounted.push(target) } : {})
  };
  new Function(...Object.keys(helpers), read('src/client/motion_choice.js') + read('src/client/cookie_settings.js'))(...Object.values(helpers));
  opener.dispatchEvent(new Event('click'));
  assert.ok(dialog.shown);
  assert.equal(dialog['aria-labelledby'], 'cookie-settings-title');
  assert.match(dialog.innerHTML, /href="\/privacy-policy"/);
  assert.match(dialog.innerHTML, /href="\/impressum"/);
  return { inventory, document, dialog, cookies, menu, language, forget, result, consent, privacy, mounted };
}

test('cookie settings remove only a saved motion preference and open the language selector without losing the session', () => {
  const guest = cookieSettings();
  assert.doesNotMatch(guest.dialog.innerHTML, /data-cookie-ads|\/account\//);
  guest.forget.dispatchEvent(new Event('click'));
  assert.deepEqual([...guest.cookies.keys()], ['universus_session_mark']);
  assert.ok(guest.forget.hidden && guest.result.focused);
  assert.match(guest.result.textContent, /Preference removed/);
  guest.language.dispatchEvent(new Event('click'));
  assert.ok(guest.menu.open && guest.dialog.removed);
  const blocked = cookieSettings({ blocked: true });
  blocked.forget.dispatchEvent(new Event('click'));
  assert.match(blocked.result.textContent, /could not remove/);
  assert.equal(blocked.forget.hidden, false);
});

test('players use the real advertising choices and account preferences, staff cannot edit them', () => {
  const game = cookieSettings({ player: true });
  assert.equal(game.mounted[0], game.consent);
  assert.match(game.dialog.innerHTML, /href="\/account\/appearance"/);
  assert.match(game.dialog.innerHTML, /href="\/account\/privacy#analytics"/);
  assert.doesNotMatch(game.dialog.innerHTML, /data-forget-motion/);
  game.document.dispatchEvent(Object.assign(new Event('universus:ad-consent'), { detail: { source: game.consent } }));
  assert.equal(game.mounted[1], game.privacy);
  const staff = cookieSettings({ player: true, staff: true });
  assert.equal(staff.mounted.length, 0);
  assert.doesNotMatch(staff.dialog.innerHTML, /data-cookie-ads|\/account\//);
});

test('browser inventory filters and rescans names only, with HttpOnly declarations apart', () => {
  const { inventory, cookies } = cookieSettings();
  const list = inventory['cookie-list'];
  assert.match(list.innerHTML, /universus_session_mark/);
  assert.match(list.innerHTML, /Session change/i);
  assert.doesNotMatch(list.innerHTML, /01234|still|universus_token|<script>/);
  assert.match(list.innerHTML, /&lt;script&gt;/);
  assert.match(inventory.inventory.innerHTML, /universus_token/);
  assert.match(inventory['cookie-total'].textContent, /Local storage/);
  inventory['cookie-source'].value = 'sessionStorage';
  inventory['cookie-source'].dispatchEvent(new Event('change'));
  assert.doesNotMatch(list.innerHTML, /universus_session_mark/);
  assert.match(list.innerHTML, /Selected colony/);
  inventory['cookie-source'].value = '';
  inventory['cookie-kind'].value = 'other';
  inventory['cookie-kind'].dispatchEvent(new Event('change'));
  assert.doesNotMatch(list.innerHTML, /universus.colony/);
  cookies.set('extra', 'redacted==');
  inventory.rescan.dispatchEvent(new Event('click'));
  assert.match(list.innerHTML, /extra/);
  assert.doesNotMatch(list.innerHTML, /redacted/);
  inventory['cookie-search'].value = 'EXTRA';
  inventory['cookie-search'].dispatchEvent(new Event('input'));
  assert.doesNotMatch(list.innerHTML, /script/);
  assert.equal(cookies.get('extra'), 'redacted==');
});

test('page counts use the privacy consent version and update live counting after a successful write', async () => {
  const target = { isConnected: true };
  const button = Object.assign(new EventTarget(), { focus() {} });
  const commands = [];
  let on = true, pending;
  const helpers = {
    startView: {}, $: () => button, escapeHtml: String, t: String, jsonBody: body => body,
    withButtonLock: (_, run) => { pending = run(); }, failure: (_, error) => { throw error; },
    api: async (path, command) => {
      if (!command) return { pageCountsEnabled: on, currentPolicyVersion: 4, consents: [{ purpose: 'page_counts', channel: 'all', version: 3 }] };
      commands.push([path, command]);
      on = command.body.status === 'granted';
    }
  };
  const code = read('src/client/cookie_settings.js').split('  function openCookieSettings')[0];
  await new Function(...Object.keys(helpers), code + 'return cookiePageCounts;')(...Object.values(helpers))(target);
  button.dispatchEvent(new Event('click'));
  await pending;
  assert.deepEqual(commands, [['/api/privacy/consents/all', { method: 'PUT', body: {
    purpose: 'page_counts', status: 'withdrawn', policyVersion: 4, expectedVersion: 3, confirmed: false
  } }]]);
  assert.ok(helpers.startView.countsDisabled);
  assert.match(target.innerHTML, /counts_off/);
});
