// The parts of the account pages that must not go wrong unseen: proof of
// identity, downloads and appeals. Run by tests/client.rs, or with
// `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/account/${name}.js`, import.meta.url), 'utf8');
const failWith = (code, message = code) => Object.assign(new Error(message), { code });

function make(files, wanted, helpers) {
  const chatBadge = code => code ? `<span class="chat-role role-${code}">social.chat.${code}</span>` : '';
  const all = { chatBadge, registerView() {}, meta: () => '', floatingChat: { apply() {} }, t: (key) => key, texts: {}, escapeHtml: String, numeric: Number, jsonBody: (value) => value, ...helpers };
  return new Function(...Object.keys(all), `${files.map(read).join('')}\nreturn { ${wanted} };`)(...Object.values(all));
}

test('notification presets preserve external delivery and priority, and reflect overrides', async () => {
  const button = (value) => ({ value, hasAttribute: () => false, addEventListener(event, handler) { this[event] = handler; } });
  const picker = button('default');
  const apply = button();
  const status = {};
  const rows = ['under_attack', 'research_complete', 'staff_action', 'security_notice'].map((type, i) => ({
    type, group: i > 1 ? 'system' : 'construction', mandatory: i === 3, inApp: true, sound: false, inherited: true,
    minPriority: 4, email: true, sms: true, browser: false, defaultPreset: 'standard'
  }));
  const requests = [];
  let failed = true;
  const { currentNotificationPreset, loadChannels } = make(['profile'], 'currentNotificationPreset, loadChannels', {
    $: (s) => s === '#notice-preset' ? picker : s === '[data-apply-preset]' ? apply : status,
    $$: (s) => s === 'input, select' ? [picker] : [],
    FORM_FEEDBACK: '', captureApi: async () => ({ ok: false }), pretty: String, dataTable: () => '', finish() {}, loading() {}, notify() {}, withButtonLock: (_, fn) => fn(),
    api: async (url, opts) => {
      if (!opts) return rows;
      requests.push([url, opts]);
      if (failed) throw new Error('offline');
      return rows.map((row) => ({ ...row, inherited: false, inApp: row.mandatory }));
    }
  });
  await loadChannels({});
  assert.equal(picker.value, 'default');
  picker.value = 'quiet';
  picker.change();
  assert.equal(requests.length, 0);
  await apply.click();
  assert.equal(apply.disabled, false);
  assert.match(status.textContent, /preset.default/);
  failed = false;
  await apply.click();
  assert.deepEqual(requests[1], ['/api/notifications/preferences', { method: 'PUT', body: { preset: 'quiet' } }]);
  assert.match(status.textContent, /preset.quiet/);
  assert.equal(apply.disabled, true);
  const edited = rows.map((r) => ({ ...r, inherited: false }));
  assert.equal(currentNotificationPreset(edited), 'standard');
  edited[0].sound = true;
  assert.equal(currentNotificationPreset(edited), 'balanced');
  edited.forEach((r) => { r.sound = true; });
  assert.equal(currentNotificationPreset(edited), 'everything');
  edited.forEach((r) => { r.sound = false; });
  edited[1].inApp = false;
  assert.equal(currentNotificationPreset(edited), 'essentials');
  edited[0].inherited = true;
  assert.equal(currentNotificationPreset(edited), 'custom');
});

test('a change is repeated after a fresh proof, and only then', async () => {
  const setUp = (links, api = {}) => {
    const seen = { proofs: 0, provider: null, tries: 0 };
    const { withIdentity } = make(['sign_in'], 'withIdentity', {
      api: async (path) => { if (path === '/api/auth/step-up') seen.proofs += 1; return links; },
      confirmAction: async () => true,
      openProvider: async (...values) => { seen.provider = values; },
      document: { createElement: () => { throw new Error('asked for the password'); } },
      ...api
    });
    return { seen, withIdentity };
  };
  const stale = async () => { throw failWith('step_up_required'); };

  const { withIdentity } = setUp({ linked: [], hasPassword: true });
  assert.equal(await withIdentity(async () => 7, '/x'), 7);
  await assert.rejects(withIdentity(async () => { throw failWith('other'); }, '/x'), /other/);
  await assert.rejects(withIdentity(stale, '/x'), /asked for the password/);

  // Without a password a linked provider that is still offered confirms it.
  const provider = setUp({ hasPassword: false, linked: [{ id: 'old', available: false }, { id: 'authentik', label: 'A', available: true }] });
  assert.equal(await provider.withIdentity(stale, '/account/privacy'), null);
  assert.deepEqual(provider.seen.provider, ['/api/auth/oauth/confirm', 'authentik', '/account/privacy']);
  await assert.rejects(setUp({ hasPassword: false, linked: [] }).withIdentity(stale, '/x'), /password_not_set/);
});

test('a refused download is a readable error and saves nothing', async () => {
  const saved = [];
  const download = (response, grant = { token: 'secret', parts: [1] }) => make(['privacy'], 'privacyDownload', {
    api: async () => grant,
    withIdentity: (change) => (grant ? change() : null),
    apiPrefix: '/game-api',
    navigator: { onLine: true },
    requestError: (status, code, text) => failWith(code, `${status} ${code} ${text}`),
    saveFile: (blob, name) => saved.push([blob, name]),
    fetch: async (url, { headers, method }) => {
      assert.equal(url, '/game-api/api/privacy/requests/5/download?part=1');
      assert.equal(method, 'POST');
      assert.equal(headers['x-privacy-delivery-token'], 'secret');
      if (!response) throw new TypeError('failed to fetch');
      return response;
    }
  }).privacyDownload('5');
  const answer = (status, body, headers = {}) => new Response(body, { status, headers });

  await assert.rejects(download(answer(503, '{"code":"privacy_delivery_unavailable","error":"no"}')), /503 privacy_delivery_unavailable no/);
  await assert.rejects(download(answer(502, '<html>')), /502 undefined/);
  await assert.rejects(download(null), /0 unreachable/);
  assert.equal(await download(null, null), false);
  assert.deepEqual(saved, []);

  assert.equal(await download(answer(200, '{}', { 'content-disposition': 'attachment; filename="mine.json"' })), true);
  assert.equal(await download(answer(200, '{}', { 'content-disposition': 'attachment; filename="../x"' })), true);
  assert.deepEqual(saved.map(([, name]) => name), ['mine.json', 'universus-data-export-5-1.json']);
});

test('the token to appeal is never written into the page', async () => {
  const state = { setAttribute() {}, focus() {}, innerHTML: '' };
  const sent = [];
  let submit;
  const form = { elements: { text: { value: ' It was my brother. ' } }, addEventListener: (type, listener) => { if (type === 'submit') submit = listener; } };
  let done;
  const { showAppeal } = make(['fields', 'appeal'], 'showAppeal', {
    $: (selector) => (selector === 'form' && state.innerHTML.includes('<form') ? form : null),
    banText: ({ reason }) => reason,
    formatDateTime: String,
    validateForm: () => true,
    submitForm: (_, __, task) => { done = task(); },
    api: async (path, { body }) => { sent.push([path, body]); return { appeal: { status: 'open', filedAtUnix: 5, decisionReason: null } }; },
    document: { createElement: () => state }
  });
  showAppeal({ replaceWith() {} }, { appealToken: '1.2.3.seal', appeal: null, reason: 'Two accounts' });
  assert.ok(state.innerHTML.includes('Two accounts') && state.innerHTML.includes('public.appeal.checks'));
  assert.ok(!state.innerHTML.includes('seal'));
  submit({ preventDefault() {} });
  await done;
  assert.deepEqual(sent, [['/api/appeals', { token: '1.2.3.seal', text: 'It was my brother.' }]]);
  assert.ok(state.innerHTML.includes('public.appeal.open') && !state.innerHTML.includes('seal'));
});

test('theme template download matches the example and appending preserves the current draft', async () => {
  const handlers = {}, files = [];
  let changes = 0;
  const { cssGuide, wireCssGuide, themeTemplate } = make(['look'], 'cssGuide, wireCssGuide, themeTemplate', {
    $: key => ({ addEventListener(event, fn) { handlers[key] = fn; } }),
    saveFile(blob, name) { files.push({blob, name}); }
  });
  const field = {
    value: '.panel { padding: 3px; }',
    setRangeText(value, from, to) { this.value = this.value.slice(0, from) + value + this.value.slice(to); },
    focus() {}, setSelectionRange(start, end) { this.selection = this.value.slice(start, end); },
    dispatchEvent(event) { assert.equal(event.type, 'input'); changes++; }
  };
  const draft = field.value;
  wireCssGuide({}, field);
  handlers['[data-template-download]']();
  handlers['[data-css-export]']();
  assert.equal(files[0].name, 'universus-template.css');
  assert.match(files[0].blob.type, /^text\/css/);
  assert.equal(await files[0].blob.text(), themeTemplate);
  assert.equal(await files[1].blob.text(), draft);
  assert.equal(field.value, draft);
  handlers['[data-template-add]']();
  handlers['[data-template-add]']();
  assert.equal(changes, 1);
  assert.equal(field.value, draft + '\n\n' + themeTemplate);
  assert.equal(field.selection, themeTemplate);
  assert.ok(cssGuide().includes(themeTemplate));
  assert.doesNotMatch(themeTemplate, /url\(|@import|position:|var\(/);
});

test('appearance offers planet time and fixed lighting beside motion and saves lighting in this browser', async () => {
  const root = {};
  const changes = [];
  let change;
  let light = 'night';
  const select = { dataset: { choice: 'daytime' }, value: light, addEventListener(_, run) { change = run; } };
  const element = { elements: { css: {} }, addEventListener() {} };
  const { loadAppearance } = make(['look'], 'loadAppearance', {
    daytime: { choice: () => light, choose(value) { changes.push(value); light = value; } },
    api: async (path, request) => {
      assert.equal(request, undefined, 'no account write for picture lighting');
      return path.endsWith('preferences') ? { themes: [], motion: 'reduced', dmPrivacy: 'alliance' } : { removed: [], customCss: '' };
    },
    window: { matchMedia: () => element }, $: () => element, $$: (selector) => selector === '[data-choice]' ? [select] : [],
    asksMotion: () => false, loading() {}, finish() {}, switchRow: () => '', FORM_FEEDBACK: '', onSubmit() {},
    notify: ({ tone }) => assert.equal(tone, 'good')
  });
  await loadAppearance(root);
  assert.match(root.innerHTML, /id="look-motion".*value="reduced" selected.*id="look-daytime" data-choice="daytime" aria-describedby="look-daytime-text"/);
  const privacy = root.innerHTML.match(/<select id="look-dm" data-choice="dmPrivacy" aria-describedby="look-dm-text">(.*?)<\/select>/)[1];
  assert.deepEqual([...privacy.matchAll(/value="(\w+)"/g)].map(([, value]) => value), ['everyone', 'alliance', 'nobody']);
  assert.match(privacy, /value="alliance" selected/);
  const options = root.innerHTML.match(/<select id="look-daytime"[^>]*>(.*?)<\/select>/)[1];
  assert.deepEqual([...options.matchAll(/value="(\w+)"/g)].map(([, value]) => value), ['auto', 'day', 'night']);
  assert.match(options, /value="night" selected/);
  await change();
  select.value = 'day';
  await change();
  await change();
  assert.deepEqual(changes, ['day']);
});

const families = ['spring', 'summer', 'autumn', 'winter', 'oled', 'terminal', 'underground', 'heroes', 'pop'];
const variants = ['dark', 'light'];
const theme = (key, owned = true) => ({ key, style: key, owned });
const originals = ['command', 'polar', 'ember', 'verdant'].map((key) => theme(key, false));

test('each purchased theme has two named swatches in one radio group in every language', () => {
  const themes = [...originals, theme('matrix-complete'), theme('architect-theme'),
    ...families.flatMap((family) => variants.map((variant) => theme(family + '-' + variant)))];
  for (const language of ['en-US', 'pt-PT', 'de-DE', 'es-ES', 'fr-FR', 'it-IT']) {
    const locale = (file) => JSON.parse(readFileSync(new URL(`../../locales/${language}/${file}.json`, import.meta.url), 'utf8'));
    const texts = locale('account');
    const shop = locale('commerce');
    const { themePicker } = make(['look'], 'themePicker', { texts, t: (key) => texts[key] });
    const html = themePicker({ themes, themeKey: 'winter-light' });
    assert.equal(html.match(/type="radio" name="theme"/g).length, 24);
    assert.equal(html.match(/ checked/g).length, 1);
    assert.match(html, /value="winter-light" aria-labelledby="family-winter theme-\d+" checked/);
    assert.equal(html.match(/class="theme-family"/g).length, 9);
    for (const family of families) {
      const title = texts['account.look.family.' + family];
      assert.ok(title && html.includes(`id="family-${family}">${title}</h3>`));
      assert.equal(shop[`commerce.cosmetic.${family}_dark.name`], title);
      assert.ok(shop[`commerce.cosmetic.${family}_dark.about`]);
      for (const variant of variants) {
        const key = family + '-' + variant;
        const id = html.split(`value="${key}" aria-labelledby="family-${family} `)[1].split('"')[0];
        const label = texts['account.look.variant.' + variant];
        assert.ok(label && html.includes(`id="${id}">${label}</span>`));
        assert.ok(html.includes('swatch-' + key + '"'));
      }
    }
  }
});

test('appearance offers only owned pairs, saves a light variant and restores it on refusal', async () => {
  const root = {};
  const changes = [];
  const themes = [...originals, theme('architect-theme'), theme('spring-dark'), theme('spring-light'), theme('pop-dark', false)];
  let change;
  const inputs = themes.map(({ key }) => ({ value: key }));
  const element = { elements: { css: {} }, addEventListener() {} };
  const notices = [];
  const { loadAppearance } = make(['look'], 'loadAppearance', {
    daytime: { choice: () => 'auto' },
    api: async (path, request) => {
      if (!request) return path.endsWith('preferences') ? { themes, themeKey: 'command' } : { removed: [], customCss: '' };
      changes.push([path, request.method, request.body]);
      if (changes.length > 1) throw Error('refused');
      return { themes, themeKey: 'spring-light' };
    },
    window: { matchMedia: () => element },
    $: (selector) => selector === '[data-look]' ? { addEventListener(_, run) { change = run; } } : element,
    $$: (selector) => selector === 'input[name="theme"]' ? inputs : [],
    asksMotion: () => false, loading() {}, finish() {}, switchRow: () => '', FORM_FEEDBACK: '', onSubmit() {},
    notify: ({ tone }) => notices.push(tone)
  });
  await loadAppearance(root);
  assert.match(root.innerHTML, /href="\/matrix-shop\?kind=theme"/);
  assert.doesNotMatch(root.innerHTML, /family-pop|pop-dark|family-summer/);
  assert.match(root.innerHTML, /value="architect-theme"/);
  await change({ target: { value: 'spring-light' } });
  assert.deepEqual(changes[0], ['/api/themes/user/preferences', 'PUT', { themeKey: 'spring-light' }]);
  await change({ target: { value: 'spring-dark' } });
  assert.deepEqual(inputs.filter((input) => input.checked).map((input) => input.value), ['spring-light']);
  assert.deepEqual(notices, ['good', 'danger']);
});

test('floating chat controls reflect the effective account and staff policy', () => {
  let staff = false;
  const { chatSettings } = make(['fields', 'look'], 'chatSettings', { meta: key => key === 'staff-view' && staff });
  const look = { chatAllowed: true, floatingChat: true, chatUnread: false };
  const enabled = chatSettings(look, name => name);
  assert.match(enabled, /data-flag="floatingChat" checked/);
  assert.match(enabled, /chatPosition/);
  assert.match(enabled, /data-flag="chatUnread">/);
  assert.equal(chatSettings({ ...look, chatAllowed: false }), '');
  const fullOnly = chatSettings({ chatAutoScrollAllowed: true, chatAutoScroll: true });
  assert.match(fullOnly, /data-flag="chatAutoScroll" checked/);
  assert.doesNotMatch(fullOnly, /data-flag="floatingChat"/);
  staff = true;
  assert.equal(chatSettings(look), '');
});

test('private messages stay configurable without floating chat and only eligible accounts see a badge switch', () => {
  let staffView = false;
  const { messageSettings } = make(['fields', 'look'], 'messageSettings', { meta: key => key === 'staff-view' && staffView });
  const settings = (eligibleStaffBadge, showStaffBadge = false) => messageSettings({ eligibleStaffBadge, showStaffBadge }, name => name);
  assert.match(settings(null), /dmPrivacy/);
  assert.doesNotMatch(settings(null, true), /showStaffBadge/);
  assert.doesNotMatch(settings('unknown', true), /data-staff-badge/);
  assert.match(settings('moderator'), /role-moderator">social.chat.moderator/);
  assert.match(settings('admin'), /role-admin">social.chat.admin/);
  assert.match(settings('moderator'), /account.look.badge_mod/);
  assert.match(settings('admin'), /account.look.badge_admin/);
  assert.match(settings('support'), /account.look.badge_support/);
  assert.match(settings('admin', true), /data-flag="showStaffBadge" checked/);
  assert.doesNotMatch(settings('moderator'), /data-flag="showStaffBadge" checked/);
  staffView = true;
  assert.equal(settings('admin'), '');
});

test('the badge style preview follows the exact eligible role unless a more general label is selected', () => {
  const { staffBadgeSettings } = make(['fields', 'look'], 'staffBadgeSettings');
  for (const role of ['superadmin', 'super_game_master', 'game_master', 'super_mod', 'mod', 'community_mod', 'support']) {
    const group = role === 'support' ? 'support' : role.endsWith('mod') ? 'moderator' : 'admin';
    const render = staffBadgeStyle => staffBadgeSettings({ eligibleStaffBadge: group, eligibleStaffRole: role, staffBadgeStyle });
    assert.match(render(), /value="role" selected/);
    assert.ok(render().includes('role-' + role + '"'));
    assert.ok(render('group').includes('role-' + group + '"'));
    assert.match(render('staff'), /role-staff"/);
    assert.doesNotMatch(render('staff'), /data-flag="showStaffBadge" checked/);
  }
  assert.equal(staffBadgeSettings({eligibleStaffRole:'superadmin',staffBadgeStyle:'staff'}), '');
});

test('badge style immediately previews, saves only its field and restores both label and choice on failure', async () => {
  const { wireBadgeStyle } = make(['fields', 'look'], 'wireBadgeStyle', { notify() {} });
  const select = { value:'role', addEventListener(type, cb) { this[type] = cb; } };
  const preview = {};
  const look = { eligibleStaffRole:'super_game_master', eligibleStaffBadge:'admin' };
  const changes = [];
  wireBadgeStyle(select, preview, () => look, async change => {
    changes.push(change);
    if (changes.length > 1) throw new Error('offline');
    Object.assign(look, change);
  });
  select.value = 'staff';
  const save = select.change();
  assert.match(preview.innerHTML, /role-staff/);
  assert.equal(select.disabled, true);
  await save;
  select.value = 'group';
  const failed = select.change();
  assert.match(preview.innerHTML, /role-admin/);
  await failed;
  assert.equal(select.disabled, false);
  assert.equal(select.value, 'staff');
  assert.match(preview.innerHTML, /role-staff/);
  assert.deepEqual(changes, [{ staffBadgeStyle:'staff' }, { staffBadgeStyle:'group' }]);
});

test('staff badge places default to four chat rooms and preserve an explicit empty selection', () => {
  const { staffBadgeSettings } = make(['fields', 'look'], 'staffBadgeSettings');
  const render = staffBadgePlaces => staffBadgeSettings({ eligibleStaffBadge: 'moderator', showStaffBadge: false, staffBadgePlaces });
  const selected = html => Array.from(html.matchAll(/data-badge-place="([a-z]+)" checked/g), m => m[1]);
  assert.equal(render().match(/data-badge-place=/g).length, 7);
  assert.deepEqual(selected(render()), ['global', 'trade', 'help', 'alliance']);
  assert.deepEqual(selected(render([])), []);
  assert.deepEqual(selected(render(['help', 'profile', 'leaderboard', 'messages'])), ['help', 'profile', 'leaderboard', 'messages']);
});

test('a badge place saves only the selection, locks its group while pending and rolls back on error', async () => {
  const group = {};
  const inputs = ['global', 'trade', 'help', 'alliance', 'profile', 'leaderboard', 'messages'].map(badgePlace => ({
    checked: false, dataset: { badgePlace }, addEventListener(type, cb) { this[type] = cb; }
  }));
  const { wireStaffBadge } = make(['fields', 'look'], 'wireStaffBadge', {
    $: () => group, $$: () => inputs, notify() {}, withButtonLock: (_, run) => run()
  });
  const changes = [];
  wireStaffBadge({}, async change => {
    changes.push(change);
    if (changes.length === 2) throw new Error('offline');
  });
  inputs[4].checked = true;
  const first = inputs[4].change();
  assert.equal(group.disabled, true);
  await first;
  assert.equal(group.disabled, false);
  inputs[1].checked = true;
  await inputs[1].change();
  assert.equal(inputs[1].checked, false);
  assert.equal(group.disabled, false);
  inputs[4].checked = false;
  await inputs[4].change();
  assert.deepEqual(changes, [{staffBadgePlaces:['profile']}, {staffBadgePlaces:['trade', 'profile']}, {staffBadgePlaces:[]}]);
});

test('handover requires confirmation and fresh proof, then reflects withdrawals', async () => {
  const panel = { isConnected: true };
  const entry = { id: 8, player: 'Vela', valid: true, expiresAt: 123 };
  let confirmed = false;
  const calls = [];
  const button = { dataset: { handover: 'accept' }, closest: () => ({ dataset: { reviewId: '8' } }),
    addEventListener(event, listener) { this[event] = listener; } };
  const { loadHandovers } = make(['profile'], 'loadHandovers', {
    captureApi: async () => ({ ok: true, value: { enabled: true, requests: [entry] } }),
    signedOut: false, formatDateTime: String, accountField: () => '', FORM_FEEDBACK: '',
    $: () => null, $$: () => [button], withButtonLock: (_, task) => task(),
    confirmAction: async () => confirmed,
    withIdentity: async task => { calls.push('proof'); return task(); },
    api: async (path, { body }) => { calls.push([path, body]); entry.accepted = true; return { caseId: 99 }; }
  });
  await loadHandovers(panel);
  assert.match(panel.innerHTML, /data-handover="accept"/);
  await button.click();
  assert.deepEqual(calls, []);
  confirmed = true;
  await button.click();
  assert.deepEqual(calls, ['proof', ['/api/support/handovers', { action: 'accept', id: 8 }]]);
  assert.doesNotMatch(panel.innerHTML, /data-handover="accept"/);
  assert.match(panel.innerHTML, /data-handover="revoke"/);
  entry.revoked = true;
  await loadHandovers(panel);
  assert.match(panel.innerHTML, /account.handover.withdrawn/);
  assert.doesNotMatch(panel.innerHTML, /data-handover=/);
});

test('order time selection distinguishes explicit duration from inheritance and rolls back a refusal', async () => {
  const root = {}, requests = [], dropped = [], tones = [];
  const element = { elements: { css: {} }, addEventListener() {} };
  const input = { dataset: { choice: 'orderEndTime' }, addEventListener(_, fn) { this.change = fn; } };
  const look = { themes: [], orderEndTime: true, orderEndTimeOverride: null };
  let fail = false;
  const { loadAppearance } = make(['look'], 'loadAppearance', {
    daytime: { choice: () => 'auto' }, answers: { drop: path => dropped.push(path) },
    api: async (path, request) => {
      if (!request) return path.endsWith('preferences') ? look : { removed: [], customCss: '' };
      assert.equal(path, '/api/themes/user/preferences');
      assert.equal(request.method, 'PUT');
      requests.push(request.body);
      if (fail) throw new Error('offline');
      return { ...look, orderTimeDisplay: request.body.orderDurationMode, orderEndTimeOverride: request.body.orderDurationMode ? false : request.body.orderEndTime ?? null, orderEndTime: request.body.orderEndTime ?? true };
    },
    window: { matchMedia: () => element }, $: () => element, $$: selector => selector === '[data-choice]' ? [input] : [],
    asksMotion: () => false, loading() {}, finish() {}, switchRow: () => '', FORM_FEEDBACK: '', onSubmit() {},
    t: (key, vars) => vars?.display || key, notify: ({ tone }) => tones.push(tone)
  });
  await loadAppearance(root);
  assert.match(root.innerHTML, /id="look-order_time"[^>]+aria-describedby="look-order_time-text"><option value="inherit" selected/);
  assert.match(root.innerHTML, /data-order-default aria-live="polite">account.look.order_time.finish/);
  for (const value of ['duration', 'both', 'total', 'finish', 'inherit']) {
    input.value = value;
    await input.change();
    await input.change();
  }
  assert.deepEqual(requests, [{ orderEndTime: false }, { orderDurationMode: 'both' }, { orderDurationMode: 'total' }, { orderEndTime: true }, { resetOrderEndTime: true }]);
  assert.equal(dropped.filter(path => path === '/api/themes/current').length, 5);
  assert.equal(element.textContent, 'account.look.order_time.finish');
  fail = true;
  input.value = 'duration';
  await input.change();
  assert.equal(input.value, 'inherit');
  assert.equal(input.disabled, false);
  assert.deepEqual(tones, ['good', 'good', 'good', 'good', 'good', 'danger']);
});
