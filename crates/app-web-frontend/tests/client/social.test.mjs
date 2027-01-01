// Parts of the social and shop pages that decide something without a page.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['social', 'commerce', 'shell', 'gameplay', 'tooltips', 'public'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));

/** Functions of the scripts by name, with the parts of the page they use. */
function functions(files, names, given = {}) {
  const t = (key, values = {}) => {
    assert.ok(key in texts, key);
    const text = typeof texts[key] === 'string' ? texts[key] : texts[key].other;
    return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
  };
  const known = {
    playerPathRules: JSON.parse(read('src/client/player_paths.json')), window: {}, document: { addEventListener: () => {} }, t, texts, language: 'en-US', id: (value) => encodeURIComponent(value), jsonBody: JSON.stringify,
    escapeHtml: (value) => String(value ?? '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"', '&quot;'),
    icon: (name) => `<i ${name}></i>`, numeric: (value) => Number(value) || 0, formatNumber: String, pretty: String,
    named: (key, value) => (texts[key] ? t(key) : value), place: (at) => `[${at.galaxy}:${at.system}:${at.position}]`, ...given
  };
  return new Function(...Object.keys(known), `return (() => {\n${['player_paths.js', ...files].map((file) => read(`src/client/${file}`)).join('\n')}\nreturn { ${names.join(', ')} };\n})();`)(...Object.values(known));
}

test('Matrix filters preserve the active tab and tolerate an empty collection', () => {
  const items = [{ code: 'a', kind: 'theme' }, { code: 'b', kind: 'badge' }];
  const cards = items.map(({ code }) => ({ dataset: { card: code } }));
  const buttons = ['all', 'theme', 'badge'].map(kind => ({
    dataset: { kind }, setAttribute(_, value) { this.pressed = value; },
    addEventListener(_, handler) { this.click = handler; }
  }));
  let url = new URL('https://example.test/matrix-shop?tab=cosmetics&kind=theme');
  const { wireCategories } = functions(['commerce/matrix-shop.js'], ['wireCategories'], {
    registerView() {}, query: () => url.searchParams,
    window: { location: url, history: { replaceState(_, title, next) { url = next; } } },
    $: selector => selector === '#panel-cosmetics' ? buttons : null,
    $$: (selector, panel) => selector === '[data-kind]' ? panel || [] : cards
  });
  wireCategories({}, 'mine', []);
  wireCategories({}, 'cosmetics', items);
  assert.deepEqual(cards.map(card => card.hidden), [false, true]);
  buttons[2].click();
  assert.deepEqual(cards.map(card => card.hidden), [true, false]);
  assert.equal(buttons[2].pressed, 'true');
  buttons[0].click();
  assert.equal(url.search, '?tab=cosmetics');
  assert.ok(cards.every(card => !card.hidden));
});

test('alliance descriptions and legacy artwork preserve whitespace without active HTML or outside links (ALL-013)', () => {
  const { allianceWords } = functions(['social/community.js', 'social/alliance.js'], ['allianceWords']);
  const description = '\n  **stars**\n\n- <img>  [[player:42]]  \n';
  const html = allianceWords({description});
  assert.ok(html.includes('\n  **stars**\n\n- &lt;img>  <span data-community-ref="player:42">[[player:42]]</span>  \n'));
  for (const address of ['https://example.test/a?b=1&c=2', 'javascript:alert(1)', 'data:text/html,x', '//example.test', 'https://bank.test@evil.test/', '/account', 'ftp://example.test']) {
    assert.ok(!allianceWords({description: `[here](${address})`}).includes('<a'), address);
  }
  for (const attack of ['<img src=x onerror=alert(1)>', '**<script>x</script>**', '- <b>x</b>', '[<i>x</i>](https://example.test/"onclick="x)', '[x](https://example.test/<svg>)']) {
    const safe = allianceWords({description: attack}).replace(/<\/?(?:pre|span)\b[^>]*>/g, '');
    assert.ok(!safe.includes('<'), attack);
  }
});

test('an order that is sent again keeps its key until it is done', () => {
  const { orderKeys } = functions(['social/shared.js'], ['orderKeys']);
  const keys = orderKeys();
  const first = keys.sign({ body: 'Hello' }).commandId;
  assert.match(first, /^[A-Za-z0-9_-]{1,64}$/);
  assert.equal(keys.sign({ body: 'Hello' }).commandId, first);
  assert.notEqual(keys.sign({ body: 'Hello again' }).commandId, first);
  const last = keys.sign({ body: 'Hello' }).commandId;
  keys.done();
  assert.notEqual(keys.sign({ body: 'Hello' }).commandId, last);
});

test('ten of one kind within a minute become one entry, fewer do not', () => {
  const { groupNotices } = functions(['social/shared.js', 'social/notifications.js'], ['groupNotices']);
  const notices = (count, type, start, step) => Array.from({ length: count }, (_, index) => ({ id: `${type}${index}`, type, createdAt: `unix:${start - index * step}` }));
  const sizes = (list) => groupNotices(list).map((entry) => entry.items.length);
  assert.deepEqual(sizes(notices(12, 'fleet_arrived', 5000, 5)), [12]);
  assert.deepEqual(sizes(notices(9, 'fleet_arrived', 5000, 5)), Array(9).fill(1));
  assert.deepEqual(sizes(notices(12, 'fleet_arrived', 5000, 60)), Array(12).fill(1));
  const mixed = [{ id: 'x', type: 'under_attack', createdAt: 'unix:5001' }, ...notices(10, 'fleet_arrived', 5000, 1)];
  assert.deepEqual(sizes(mixed), [1, 10]);
});

test('notifications sort loaded groups without changing history, links, or unread actions', () => {
  const { orderedNotices, noticeTable } = functions(['social/shared.js', 'social/notifications.js'], ['orderedNotices', 'noticeTable'], { shortMoment: String });
  const entries = [
    { type: 'news', id: 21, createdAt: 'unix:601', title: 'Update 10', isRead: true, priority: 2 },
    { type: 'news', id: 20, createdAt: 'unix:600', title: 'Update 2', isRead: false, priority: 3, message: '<img>' },
    ...Array.from({ length: 10 }, (_, id) => ({ id, type: 'fleet_arrived', createdAt: 'unix:' + (500 - id), priority: id === 9 ? 5 : 1, isRead: id > 1 }))
  ];
  const ids = (key, desc) => orderedNotices(entries, { key, desc }).map(row => row.items[0].id);
  assert.deepEqual(ids('priority', true), [0,20,21]);
  assert.deepEqual(ids('date', false), [0,20,21]);
  assert.deepEqual(ids('status', false), [20,0,21]);
  assert.deepEqual(ids('subject', false).filter(Boolean), [20,21]);
  assert.equal(entries[0].id, 21);
  const html = noticeTable(entries, { key: 'priority', desc: true });
  assert.match(html, /aria-sort="descending"><button[^>]+data-notice-sort="priority"/);
  assert.match(html, /data-read="0,1"/);
  assert.match(html, /data-visit="9"/);
  assert.match(html, /data-read="20"/);
  assert.doesNotMatch(html, /data-read="21"|<img>/);
  assert.match(html, /&lt;img>/);
});

test('a notice leads to its report, invitation or order', () => {
  const { noticeAddress } = functions(['social/shared.js', 'social/notifications.js'], ['noticeAddress']);
  const address = (type, metadata) => noticeAddress({ type, metadata });
  assert.equal(address('combat_report', { event: 'combat_report', combatReportId: '7' }), '/reports?battle=7');
  assert.equal(address('espionage_report', { event: 'espionage_report', espionageReportId: 8 }), '/reports?spy=8');
  assert.equal(address('joint_attack_invitation', { event: 'joint_attack_invitation', groupId: '9' }), '/fleet?join=9');
  assert.equal(address('purchase_notice', { event: 'order_changed', orderId: 3 }), '/shop?order=3');
  assert.equal(address('something_new', null), '');
});

test('a notice of an order says what was finished and where', () => {
  const names = { TRADE_GOODS: [], listFormat: new Intl.ListFormat('en'), unitName: (key) => texts[`gameplay.unit.${key}`], buildingName: (key) => texts[`gameplay.building.${key}`], techName: (key) => texts[`gameplay.tech.${key}`], ruleKey: String, amountsText: (missing) => JSON.stringify(missing) };
  const { noticeText, noticeAddress, noticeTitle } = functions(['social/shared.js', 'social/notifications.js'], ['noticeText', 'noticeAddress', 'noticeTitle'], names);
  const target = { kind: 'planet', galaxy: 1, system: 2, position: 3 };
  const told = (event, facts) => noticeText({ message: 'Server', title: 'Title', metadata: { event, target, ...facts } });
  assert.equal(told('research_adjusted', { facts: { technology: 'energy_technology', from: 4, to: 0, reason: 'Audit' } }), 'Energy technology changed from level 4 to level 0. Reason: Audit');
  assert.equal(told('building_complete', { item: 'metal_mine', level: 4 }), 'Metal mine level 4 at [1:2:3]');
  const demolition = { item: 'metal_mine', level: 0, isDemolition: true };
  assert.equal(noticeTitle({ type: 'building_complete', metadata: demolition }), 'Demolition completed');
  assert.equal(told('building_complete', demolition), 'Metal mine level 0 at [1:2:3]');
  assert.equal(noticeTitle({ type: 'order_failed', metadata: demolition }), 'Demolition failed');
  assert.equal(told('order_failed', demolition), 'Metal mine at [1:2:3]');
  assert.equal(told('research_complete', { item: 'energy_technology', level: 2 }), `${texts['gameplay.tech.energy_technology']} level 2 at [1:2:3]`);
  assert.equal(told('shipyard_complete', { item: 'cruiser', quantity: 5 }), '5 × Cruiser at [1:2:3]');
  assert.match(told('order_not_started', { item: 'metal_mine', level: 5, missing: { metal: 7 } }), /\[1:2:3\]\. Missing: \{"metal":7\}/);
  assert.equal(noticeText({ message: 'Server', title: 'Title', metadata: { event: 'building_complete' } }), 'Server');
  assert.equal(noticeAddress({ type: 'fleet_arrived', metadata: { event: 'ally_holding', target } }), '/alliance/depot');
  assert.equal(noticeAddress({ type: 'building_complete', metadata: { event: 'building_complete', moonId: 4 } }), '/moons');
});

test('a notice says what happened in the language of the player', () => {
  const names = {
    buildingName: (key) => texts[`gameplay.building.${key}`], unitName: (key) => texts[`gameplay.unit.${key}`], amountsText: JSON.stringify, resourceName: String,
    signed: (value) => (value > 0 ? `+${value}` : String(value)), listFormat: { format: (list) => list.join(', ') }, formatDateTime: (value) => `day ${value}`
  };
  const { noticeText, noticeTitle } = functions(['social/shared.js', 'social/market.js', 'social/alliance.js', 'commerce/shared.js', 'social/notifications.js'], ['noticeText', 'noticeTitle'], names);
  const told = (metadata, type = 'x') => noticeText({ type, message: 'Server', title: 'Title', metadata });
  assert.equal(told({ event: 'war_declared', tag: 'ABC', facts: {} }), 'Your alliance is now at war with [ABC].');
  assert.equal(told({ event: 'war_ended', tag: 'ABC', facts: { result: 'won' } }), 'Your alliance won.');
  assert.equal(told({ event: 'rank_changed', tag: 'ABC', facts: { rank: 'officer' } }), 'Your rank in [ABC] is now Officer.');
  assert.equal(told({ event: 'resources_adjusted', facts: { metal: 5, crystal: -3, deuterium: 0, reason: 'Fault' } }), '+5 metal, -3 crystal. Reason: Fault');
  assert.equal(told({ event: 'planet_adjusted', facts: { name: 'Nova Vale', reason: 'Correction' } }), 'Nova Vale · Reason: Correction');
  assert.equal(told({ event: 'planet_moved', facts: { from: { galaxy: 1, system: 2, position: 3 }, to: { galaxy: 1, system: 2, position: 4 }, reason: 'Fault' } }), 'From [1:2:3] to [1:2:4]. Reason: Fault');
  assert.equal(told({ event: 'building_adjusted', facts: { building: 'metal_mine', from: 4, to: 0, reason: 'Fault' } }), 'Metal mine: level 0 instead of 4. Reason: Fault');
  assert.equal(told({ event: 'report_decided', facts: { actionTaken: false } }), 'Thank you. We found no breach of the rules.');
  assert.equal(told({ event: 'order_changed', status: 'refunded' }), texts['commerce.order_about.refunded']);
  assert.equal(told({ event: 'expedition_result', outcome: 'resources', metal: 7, target: { galaxy: 1, system: 2, position: 16 } }), 'The expedition found 7 metal.');
  assert.equal(told({ event: 'expedition_result', facts: { outcome: 'resources', crystal: 12 } }), 'The expedition found 12 crystal.');
  assert.equal(told({ event: 'expedition_result', facts: { outcome: 'resources', deuterium: 8 } }), 'The expedition found 8 deuterium.');
  assert.match(told({ event: 'expedition_result', facts: { outcome: 'ships', amount: 3, shipType: 'light_fighter' } }), /3 × Light fighter.*return/);
  assert.match(told({ event: 'expedition_result', facts: { outcome: 'black_hole', lost: 11 } }), /black hole.*11 ships/);
  for (const outcome of ['pirates', 'aliens']) {
    const report = told({ event: 'expedition_result', facts: { outcome, lost: 1, enemyLost: 6, rounds: 3, strengthPercent: 75 } });
    assert.equal(report, texts['gameplay.simulator.exp_' + outcome] + ' (75%) · Rounds 3 · Ships lost 1 · Enemy ships lost 6');
  }
  assert.equal(told({ fromUserId: 3 }, 'private_message'), 'A player wrote to you.');
  assert.match(told({ darkMatter: 500, amount: '2.99', currency: 'USD', item: 'x' }, 'purchase_receipt'), /500.* for \$2\.99/);
  assert.equal(noticeTitle({ type: 'private_message', title: 'Title', metadata: {} }), 'New message');
  // The server sends facts and no sentences (NOT-008): nothing may be missing without them.
  const fresh = (metadata, type = 'fleet_returned') => ({ type, title: null, message: null, metadata });
  const target = { kind: 'planet', galaxy: 1, system: 2, position: 3 };
  assert.equal(noticeText(fresh({ event: 'mission_turned_back', reason: 'target_allied', target })), '[1:2:3]: the target is an ally now. Your fleet is returning.');
  assert.equal(noticeText(fresh({ event: 'colony_refused', reason: 'position_taken', target })), '[1:2:3]: somebody has already settled there. Your fleet is returning.');
  assert.equal(noticeText(fresh({ event: 'missiles_lost', outcome: 'target_protected', target })), '[1:2:3]: the target is protected.');
  assert.equal(noticeText(fresh({ event: 'expedition_result', outcome: 'empty', target })), texts['gameplay.result.empty']);
  assert.equal(noticeText(fresh({ event: 'fleet_returned', origin: target })), '[1:2:3]');
  assert.equal(noticeText(fresh({ event: 'circular', facts: { subject: 'Meeting' } })), 'Meeting');
  for (const event of Object.keys(texts).filter((key) => key.startsWith('social.notice.')).map((key) => key.slice('social.notice.'.length))) {
    const [title, text] = [noticeTitle(fresh({ event })), noticeText(fresh({ event }))];
    assert.ok(title && !/null|undefined/.test(title), `${event}: ${title}`);
    assert.ok(typeof text === 'string' && !/null|undefined/.test(text), `${event}: ${text}`);
  }
  // Older notices lack the facts, and unknown ones have no text.
  assert.equal(told({ event: 'war_declared' }), 'Server');
  assert.equal(told({ event: 'something_new' }), 'Server');
  assert.equal(told({ event: 'war_ended', facts: {} }), 'Server');
});

test('the mark of a computer player becomes a chip, and names stay text', () => {
  const { playerName, markBots } = functions(['components.js'], ['playerName', 'markBots'], { $: () => null, $$: () => [], apiPrefix: '', tipText: (text) => ` data-tip="${text}"` });
  assert.match(playerName('Zed [BOT]'), /^<bdi>Zed<\/bdi> <span class="bot-chip"/);
  assert.equal(playerName('<img>'), '<bdi>&lt;img></bdi>');
  assert.match(markBots('Attack by Zed [BOT] and <b>'), /Attack by Zed <span class="bot-chip".*<\/span> and &lt;b>$/);
});

const checkout = () => functions(['commerce/shared.js', 'commerce/checkout.js'], ['orderState', 'orderStatus', 'orderSupport', 'packList', 'countries', 'money'], {
  statusChip: String, orderCard: ({ title, body }) => `${title}${body}`, isMoment: () => false
});

test('sales support opens the right subject without losing the order or the withdrawal shortcut', () => {
  const { orderSupport } = checkout();
  for (const [status, credited, subject] of [['failed', false, 'payment_error'], ['paid', false, 'missing_delivery'], ['paid', true, 'other']]) {
    const links = orderSupport({ id: 21, status, credited });
    assert.ok(links.includes('category=sales&amp;subject=' + subject + '&amp;order=21'));
    assert.ok(links.includes('category=withdrawal&amp;order=21'));
  }
});

test('a payment counts as done only when it is credited', () => {
  const { orderState, orderStatus } = checkout();
  assert.equal(orderState({ status: 'paid', credited: false, review: 'none' }), 'paid_waiting');
  assert.match(orderStatus({ status: 'paid', credited: false, review: 'none' }), /not credited yet/);
  assert.equal(orderState({ status: 'paid', credited: true, review: 'none' }), 'paid');
  assert.equal(orderState({ status: 'created', review: 'waiting' }), 'review');
});

test('without a payment provider nothing is for sale', () => {
  const { packList, money } = checkout();
  const packs = [{ code: 'dm-500', darkMatter: 500, prices: [{ currency: 'USD', amountMinor: 299, amount: '2.99' }] }];
  for (const offer of [{ providers: [], packs }, { providers: [{}], packs: [] }]) {
    const empty = packList(offer);
    assert.match(empty, /Not available/);
    assert.match(empty, /class="empty-bag" aria-hidden="true"/);
    assert.doesNotMatch(empty, /data-pack=/);
  }
  const sold = packList({ providers: [{ provider: 'mollie', isTest: true }], packs });
  assert.doesNotMatch(sold, /empty-bag/);
  assert.match(sold, /Test mode/);
  assert.match(sold, /\$2\.99/);
  assert.match(money({ currency: 'JPY', amount: '500' }), /500$/);
});

test('countries have names, and only the served ones are offered', () => {
  const { countries } = checkout();
  assert.deepEqual(countries(['PT', 'DE']), [['DE', 'Germany'], ['PT', 'Portugal']]);
  const all = countries(null);
  assert.ok(all.length > 230 && all.length < 260, String(all.length));
});

test('what leaves the treasury has a minus, what comes in a plus', () => {
  const { costSigned } = functions(['social/shared.js', 'social/diplomacy.js'], ['costSigned'], {
    registerView: () => {}, RESOURCE_LABELS: { metal: () => 'Metal', crystal: () => 'Crystal', deuterium: () => 'Deuterium' }, TRADE_GOODS: ['metal', 'crystal', 'deuterium'],
    signed: (value) => (value > 0 ? `+${value}` : `−${-value}`)
  });
  for (const [kind, sign] of [['deposit', '+'], ['refund', '+'], ['withdrawal', '−'], ['payout', '−']]) {
    assert.ok(costSigned({ kind, metal: 500, crystal: 0, deuterium: 0 }).includes(`>${sign}500<`) || costSigned({ kind, metal: 500 }).includes(`</span>${sign}500`), kind);
  }
});

test('a cosmetic on sale strikes out the price from before the sale', () => {
  const { cosmeticCard } = functions(['social/shared.js', 'commerce/shared.js', 'commerce/matrix-shop.js'], ['cosmeticCard'], {
    orderCard: ({ body }) => body, moment: () => '', unitName: String, statusChip: String
  });
  const card = cosmeticCard({ code: 'x', kind: 'theme', rarity: 'rare', price: 1100, unlocked: true, owned: false, sale: { price: 1100, regularPrice: 1500, endsAt: 1, stockLeft: null } });
  assert.match(card, /<s>[^/]*1500/);
  assert.doesNotMatch(card, /<s>[^/]*1100/);
});

test('a gift is named, as the server sends its item', () => {
  const { giftList } = functions(['social/shared.js', 'commerce/shared.js', 'commerce/shop.js'], ['giftList'], {
    registerView: () => {}, moment: () => '', playerName: String, panelHead: String, statusChip: String, emptyState: String
  });
  const row = giftList([{ id: 1, isOwn: true, to: 'Odo', from: 'Iris', state: 'accepted', item: { code: 'officer-geologist', name: 'Geologist' }, createdAt: 1 }]);
  assert.match(row, /<strong>Geologist<\/strong>/);
});

test('only a direct message sender can display a recognized staff role', () => {
  const { messageRow, messageSenderBadge } = functions(
    ['social/shared.js', 'social/messages.js', 'social/chat_actions.js'], ['messageRow', 'messageSenderBadge'],
    { document: { documentElement: { lang: 'en-US' } }, playerName: String, shortOf: () => '' }
  );
  const item = { id: 1, kind: 'player', from: 'Ada', fromUserId: 7, staffBadge: 'admin', subject: 'Hi' };
  assert.match(messageRow(item, 'inbox'), /Ada <span class="chat-role role-admin">Admin<\/span>/);
  assert.match(messageSenderBadge({ ...item, staffBadge: 'moderator' }), /role-moderator">Moderator/);
  for (const change of [{ fromDeleted: true }, { staffBadge: '<img>' }, { staffBadge: null }, { kind: 'alliance' }]) {
    assert.equal(messageSenderBadge({ ...item, ...change }), '');
  }
  assert.doesNotMatch(messageRow({ id: 2, kind: 'player', to: 'Eve', toUserId: 8, staffBadge: 'admin' }, 'outbox'), /chat-role/);
});

test('mail of the game does not say "From" twice', () => {
  const { messageRow } = functions(['social/shared.js', 'social/messages.js'], ['messageRow'], { registerView: () => {}, moment: () => '', playerName: String, shortOf: () => '', shortTime: () => '' });
  const row = messageRow({ id: 1, kind: 'battle', subject: 'Battle', from: null, unread: false, createdAt: 1 }, 'inbox');
  assert.match(row, /<small>From the game<\/small>/);
});

test('a joint battle shows everyone who fought, and all that is left', () => {
  const { partiesOf } = functions(['gameplay/reports.js'], ['partiesOf']);
  const report = { attacker: { username: 'A' }, defender: { username: 'D' }, participants: [{ side: 'attacker', username: 'A' }, { side: 'defender', username: 'D' }, { side: 'attacker', username: 'B' }] };
  assert.deepEqual(partiesOf(report, 'attacker').map((party) => party.username), ['A', 'B']);
  assert.deepEqual(partiesOf({ ...report, participants: undefined }, 'attacker'), [report.attacker]);
  assert.deepEqual(partiesOf({}, 'defender'), [{}]);
});

test('who fought can share a battle, and the alliance sees who did (CMB-018)', () => {
  const { sharingHtml, battleRow } = functions(['gameplay/reports.js'], ['sharingHtml', 'battleRow'], { markBots: (value) => value, shortMoment: String });
  assert.equal(sharingHtml({ sharing: { inAlliance: false, shared: false } }), '');
  assert.match(sharingHtml({ sharing: { inAlliance: true, shared: false } }), /data-share>Share with the alliance</);
  assert.match(sharingHtml({ sharing: { inAlliance: true, shared: true } }), /data-share>Stop sharing</);
  const report = { reportId: 7, role: 'attacker', winner: 'attacker', sharedBy: 'Raider', opponent: 'Settler', target: { galaxy: 1, system: 2, position: 3 } };
  assert.equal(sharingHtml(report), '<p>Shared by Raider</p>');
  const row = battleRow(report);
  assert.match(row, /Raider – Settler/);
  assert.doesNotMatch(row, /You attacked/);
});

test('tabs that share one panel keep it in sight', () => {
  const panel = { hidden: false };
  const tab = (name) => {
    const heard = {}; const attributes = { 'aria-controls': 'room', 'aria-selected': String(name === 'one') };
    return { heard, getAttribute: (key) => attributes[key], setAttribute: (key, value) => { attributes[key] = value; }, addEventListener: (type, call) => { heard[type] = call; }, focus() {}, getBoundingClientRect: () => ({ right: 0 }) };
  };
  const tabs = [tab('one'), tab('two'), tab('three')];
  const { wireTabs } = functions(['components.js'], ['wireTabs'], { document: { addEventListener() {}, getElementById: () => panel }, $$: () => tabs, $: () => null });
  let changes = 0;
  wireTabs({ scrollLeft: 0, getBoundingClientRect: () => ({ right: 0 }) }, () => { changes++; });
  tabs[0].heard.click();
  assert.equal(changes, 0);
  tabs[1].heard.click();
  tabs[1].heard.click();
  assert.equal(changes, 1);
  assert.equal(panel.hidden, false);
});

test('all shop products have a fixed square tile independent of sort order or locale', () => {
  const { shopArt } = functions(['commerce/shared.js'], ['shopArt']);
  const rows = (step, table) => read(`../../database/sql/steps/${step}.sql`)
    .split(`INSERT INTO ${table}`)[1].split('ON CONFLICT')[0];
  const codes = (sql) => [...sql.matchAll(/\('([a-z0-9-]+)',/g)].map((match) => match[1]);
  const products = {
    premium: codes(rows('167_premium_shop', 'premium_items')),
    matrix: codes(rows('180_cosmetics', 'cosmetics')),
    matter: ['ad-free', ...codes(rows('165_payment_orders', 'payment_packs'))]
  };
  assert.deepEqual(Object.values(products).map((list) => list.length), [16, 15, 5]);
  for (const [sheet, list] of Object.entries(products)) {
    list.forEach((code, index) => {
      const tile = shopArt(code);
      const expected = code === 'signal-badge' ? 'shop-art first-signal' : code === 'matrix-badge' ? 'shop-pins shop-x0 shop-y2' : code === 'matrix-cruiser' ? 'shop-legends shop-x0 shop-y3' : `shop-${sheet} shop-x${index % 4} shop-y${Math.floor(index / 4)}`;
      assert.ok(tile.includes(expected), code);
      assert.match(tile, /aria-hidden="true"/);
      assert.doesNotMatch(tile, /style=|<img/);
    });
  }
  ['fleet-pink', 'defense-pink', 'dome-pink', 'fleet-green', 'defense-green', 'dome-green'].forEach((code, index) => {
    assert.ok(shopArt(code, 'cosmetic').includes(`shop-beams shop-x${index % 3} shop-y${Math.floor(index / 3)}`), code);
  });
  assert.match(shopArt('custom"><script>', 'pack'), /shop-matter shop-x1 shop-y1/);
  assert.doesNotMatch(shopArt('"><script>', 'unknown'), /script/);
});

test('shop examples use server speed factors, ceiling, and hourly production without unrelated bonuses', () => {
  const { premiumExamples, itemGroups } = functions(['commerce/shared.js', 'commerce/shop.js'], ['premiumExamples', 'itemGroups']);
  const time = (effects) => premiumExamples({ effects });
  assert.match(time({ building_time: 20 }), /1h<\/th><td>50m<\/td><td>10m/);
  assert.match(time({ research_time: 25 }), /1h<\/th><td>48m<\/td><td>12m/);
  assert.match(time({ research_time: 50 }), /1h<\/th><td>40m<\/td><td>20m/);
  assert.match(time({ building_time: 15 }), /1h<\/th><td>52m 11s<\/td><td>7m 49s/);
  const production = time({ metal: 10, crystal: 20, deuterium: 30 });
  for (const [resource, value, gain] of [['Metal',11000,1000],['Crystal',6000,1000],['Deuterium',2600,600]]) {
    assert.ok(production.includes(resource));
    assert.ok(production.includes(`<td>${value}</td><td>+${gain}</td>`));
  }
  assert.equal(premiumExamples({ category: 'resource_pack', effects: { metal: 2000 } }), '');
  assert.match(time({ building_queue: 2 }), /<td>3<\/td><td>5<\/td>/);
  assert.match(time({ fleet_slots: 2, ship_losses: 5 }), /<td>100<\/td><td>95<\/td>/);
  assert.match(time({ energy: 10 }), /<td>1000<\/td><td>1100<\/td>/);
  assert.match(premiumExamples({ category: 'resource_pack', effects: { metal: 2000 } }, { name:'Home',metal: 111 }), /<td>111<\/td><td>2111<\/td>/);
  assert.match(itemGroups({ paidBoosts: 'none', items: [] }), /cosmetic purchases only/);
});

test('cards, purchase dialogs, gifts and Matrix rewards show the same product art', () => {
  let dialog;
  const shop = functions(['gameplay/shared.js', 'gameplay/details.js', 'commerce/shared.js', 'commerce/shop.js', 'commerce/checkout.js', 'commerce/matrix-shop.js'],
    ['shopArt', 'itemCard', 'cosmeticCard', 'packList', 'openPurchase', 'openCheckout', 'openCosmetic', 'matrixPanel', 'promoReward', 'discountText'], {
      formDialog: ({ fields }) => { dialog = fields; }, choiceHtml: () => '', fieldHtml: () => '', orderKeys: () => ({}),
      isMoment: () => false, statusChip: String, panelHead: String
    });
  const officer = { code: 'officer-admiral', group: 'admiral', category: 'officer', price: 5000, durationHours: 168 };
  const cosmetic = { code: 'matrix-cruiser', kind: 'ship_skin', rarity: 'epic', price: 1500, unlocked: true };
  const pack = { code: 'dm-2500', darkMatter: 2500, prices: [{ currency: 'USD', amount: '9.99' }] };
  const offer = { providers: [{ provider: 'stripe' }], packs: [pack], allowedCountries: ['US'], seller: {} };
  const items = { resourcePacks: [], balance: 6000 };
  for (const [item, html, open] of [
    [officer, shop.itemCard(officer, items), () => shop.openPurchase(officer, { shop: items })],
    [cosmetic, shop.cosmeticCard(cosmetic), () => shop.openCosmetic(cosmetic, items.balance)],
    [pack, shop.packList(offer), () => shop.openCheckout(offer, pack)]
  ]) {
    const tile = shop.shopArt(item.code);
    assert.ok(html.includes(tile));
    assert.match(html, /order-card shop-card has-art/);
    open();
    assert.ok(dialog.includes(tile));
  }
  const gift = { kind: 'cosmetic', reward: cosmetic.code };
  const track = shop.matrixPanel({ level: 1, points: 10, sources: [], levels: [
    { level: 1, reward: shop.promoReward(gift), reached: true, points: 10 },
    { level: 2, reward: { type: 'booster', code: 'booster-research' }, points: 20 }
  ] });
  assert.ok(track.includes(shop.shopArt(cosmetic.code)));
  assert.ok(track.includes(shop.shopArt('booster-research')));
  assert.ok(track.includes(shop.discountText(gift)));
});

test('Matrix details explain the selected milestone and reward without claiming it', () => {
  const { matrixPanel, matrixDetails } = functions(['commerce/shared.js', 'commerce/matrix-shop.js'], ['matrixPanel', 'matrixDetails'], {
    statusChip: String, panelHead: String
  });
  const progress = { points: 51, level: 2, nextLevelAt: 120, sources: [
    { source: 'visit', points: 10, earned: 50 }, { source: 'purchase', points: 1, per: 100, earned: 1 }
  ], levels: [
    { level: 1, points: 10, reached: true, claimed: true, reward: { type: 'cosmetic', code: 'signal-badge' } },
    { level: 2, points: 50, reached: true, reward: { type: 'cosmetic', code: 'signal-avatar' } },
    { level: 3, points: 120, reward: { type: 'booster', code: 'booster-building' } },
    { level: 4, points: 250, reward: null }
  ] };
  const items = [{ code: 'booster-building', effects: { building_time: 15 }, durationHours: 6 }];
  const panel = matrixPanel(progress);
  assert.match(panel, /data-matrix-points/);
  assert.equal(panel.match(/data-matrix-level=/g).length, 4);
  assert.equal(panel.match(/data-matrix-source=/g).length, 2);
  assert.deepEqual(panel.match(/data-claim="\d+"/g), ['data-claim="2"']);
  const details = matrixLevel => matrixDetails(progress, { matrixLevel }, items);
  assert.match(details('1'), /This badge commemorates the first signal[\s\S]*Claimed/);
  assert.match(details('2'), /Points still needed<\/dt><dd>0[\s\S]*Ready to claim/);
  assert.match(details('3'), /Construction speed \+15%[\s\S]*6 hours/);
  assert.match(details('3'), /Points still needed<\/dt><dd>69[\s\S]*max="120" value="51"/);
  assert.doesNotMatch(details('3'), /data-claim|Ready to claim/);
  assert.match(details('4'), /No reward/);
  const visit = matrixDetails(progress, { matrixSource: 'visit' }, items);
  assert.match(visit, /50 so far[\s\S]*midnight UTC/);
  assert.doesNotMatch(visit, /Refunds/);
  assert.match(matrixDetails({ ...progress, points: 250, level: 4, nextLevelAt: null }, {}, items), /All levels reached/);
});

test('alliance dashboard owns invitations, applications and founding while the directory only searches', async () => {
  const calls = [];
  const results = {};
  const root = {};
  const forms = {};
  const facts = [];
  const planet = { id: 8, name: 'Terra', galaxy: 1, system: 2, position: 3 };
  const entry = { id: 7, name: 'North Star', tag: 'STAR', applicationsOpen: true };
  const item = { id: 12, allianceId: 7, allianceName: entry.name, allianceTag: entry.tag };
  let member = false;
  let profile = '';
  const rules = { acsAttackEnabled: true, acsDefendEnabled: true };
  const { loadAlliance, loadAllianceSearch } = functions(['social/shared.js', 'social/alliance.js'], ['loadAlliance', 'loadAllianceSearch'], {
    wireCommunityText() {}, jointRules: async () => rules,
    tipText: (text) => ` data-tip="${text}"`,
    query: () => new URLSearchParams(profile),
    api: async (path) => {
      calls.push(path);
      if (path === '/api/alliance') {
        if (member) return { ...entry, myRank: 'founder', myRights: [] };
        throw Object.assign(new Error(), { status: 404 });
      }
      if (path === '/api/alliance/my-invitations' || path === '/api/alliance/my-applications') return [item];
      if (path === '/api/alliances/7') return entry;
      if (path === '/api/users/me') return { id: 2 };
      if (path.endsWith('/members')) return [];
      if (path.startsWith('/api/alliances?')) return { alliances: [entry], pageSize: 10, total: 1 };
      assert.fail(path);
    },
    chosenPlanet: async () => ({ planet, planets: [planet] }),
    pageHead: { fill: (summary) => facts.push(summary.facts) },
    loading() {}, finish() {}, failure: (_, error) => { throw error; },
    $$: () => [], $: (selector) => selector === '#alliance-results' ? results : {
      addEventListener(event, callback) { if (event === 'submit') forms[selector] = callback; }
    },
    dataTable: () => '', statusChip: String, emptyState: String
  });
  await loadAlliance(root);
  assert.match(root.innerHTML, /href="\/alliance\/find"/);
  assert.match(root.innerHTML, /id="found-form"/);
  assert.match(root.innerHTML, /id="found-from".*value="8" selected/);
  assert.match(root.innerHTML, /data-accept="12".*data-decline="12"/);
  assert.match(root.innerHTML, /data-retract="12"/);
  assert.ok(forms['#found-form']);
  assert.deepEqual(facts[0].map(([, , count]) => count), ['1', '1']);
  assert.doesNotMatch(root.innerHTML, /alliance-search|alliance-results/);
  assert.deepEqual(calls.splice(0), ['/api/alliance', '/api/alliance/my-invitations', '/api/alliance/my-applications']);

  await loadAllianceSearch(root);
  assert.deepEqual(calls.splice(0), ['/api/alliances?search=&page=1']);
  assert.ok(forms['#alliance-search']);
  assert.match(root.innerHTML, /id="alliance-results"/);
  assert.doesNotMatch(root.innerHTML, /found-form|data-accept|data-retract/);
  assert.match(results.innerHTML, /href="\/alliance\?id=7"/);

  profile = 'id=7';
  await loadAlliance(root);
  assert.match(root.innerHTML, /You have applied/);
  assert.doesNotMatch(root.innerHTML, /found-form|alliance-search/);
  member = true;
  await loadAlliance(root);
  assert.ok(root.innerHTML.includes('/fleet?mission=acs_defend'));
  assert.ok(root.innerHTML.includes('/fleet?mission=attack'));
  rules.acsAttackEnabled = rules.acsDefendEnabled = false;
  await loadAlliance(root);
  assert.ok(!root.innerHTML.includes('/fleet?mission='));
  assert.match(root.innerHTML, /href="\/chat\?channel=alliance"/);
  assert.doesNotMatch(root.innerHTML, /found-form|alliance-search/);
});

test('paid packs choose exactly one delivery path, independently of a discount code', () => {
  const { packDelivery } = functions(['commerce/checkout.js'], ['packDelivery']);
  const fields = { delivery: { value: 'player' }, recipient: { value: '  Maia  ' }, code: { value: 'PROMO' } };
  assert.deepEqual(packDelivery(fields), { giftTo: 'Maia' });
  fields.delivery.value = 'code';
  assert.deepEqual(packDelivery(fields), { giftCode: true });
  fields.delivery.value = 'self';
  assert.deepEqual(packDelivery(fields), {});
  fields.delivery.value = 'player';
  fields.recipient.value = '  ';
  assert.throws(() => packDelivery(fields), /another available player/);
});

test('direct gifts and single-use packs have their own order states and never promise a buyer credit', () => {
  const { orderState, deliveryNote } = functions(['commerce/checkout.js'], ['orderState', 'deliveryNote']);
  const paid = { status: 'paid', credited: 500, giftTo: 'Maia<script>' };
  assert.equal(orderState(paid), 'gift_sent');
  assert.equal(orderState({ ...paid, giftTo: null, giftDirect: true }), 'gift_sent');
  assert.match(deliveryNote(paid), /Maia&lt;script/);
  const code = { status: 'paid', credited: 0, giftCode: true, giftRedeemed: false };
  assert.equal(orderState(code), 'gift_ready');
  assert.equal(orderState({ ...code, giftRedeemed: true }), 'gift_redeemed');
  assert.equal(orderState({ ...code, status: 'chargeback_won' }), 'gift_ready');
  assert.equal(orderState({ ...code, review: 'waiting' }), 'review');
  assert.equal(orderState({ ...code, status: 'disputed' }), 'disputed');
});

test('gift codes require a confirmed paid order and disappear on close without entering markup', async () => {
  const code = 'a4'.repeat(24);
  const order = { id: 45, status: 'paid', giftCode: true };
  const root = { isConnected: true };
  const sent = [];
  let confirmed = false;
  let closed;
  const dialog = { setAttribute() {}, addEventListener(_, run) { closed = run; }, remove() {} };
  const field = { value: '', select() {} };
  const { issueGiftCode } = functions(['commerce/checkout.js'], ['issueGiftCode'], {
    confirmAction: async () => confirmed,
    send: async (...args) => { sent.push(args); return { code, expiresAt: 12345 }; },
    serverNow: () => 0, momentOf: (value) => String(value),
    window: { addEventListener() {}, removeEventListener() {} },
    document: { createElement: () => dialog, body: { append() {} } },
    $: (selector) => selector === 'textarea' ? field : { addEventListener() {} },
    whenLeft() {}, openDialog() {}, tellRefusal(error) { throw error; },
    t: (key) => key
  });
  await issueGiftCode(root, order);
  confirmed = true;
  for (const change of [{ status: 'pending' }, { giftRedeemed: true }, { giftCode: false }, { status: 'refunded' }]) {
    await issueGiftCode(root, { ...order, ...change });
  }
  assert.equal(sent.length, 0);
  await issueGiftCode(root, order);
  assert.deepEqual(sent, [['/api/payments/orders/45/gift-code', {}]]);
  assert.equal(field.value, code);
  assert.ok(!dialog.innerHTML.includes(code));
  assert.match(dialog.innerHTML, /commerce.pack_gift.redeem_by 12345/);
  closed();
  assert.equal(field.value, '');
});

test('expired codes show a renewal hint while legacy and claimed gifts have no deadline', () => {
  const { deliveryNote, codeReady } = functions(['commerce/checkout.js'], ['deliveryNote', 'codeReady'], {
    serverNow: () => 12345000, momentOf: String, t: (key) => key
  });
  const order = { giftCode: true, status: 'paid', credited: 0 };
  assert.doesNotMatch(deliveryNote(order), /deadline/);
  const expired = { ...order, giftExpiresAt: 12345 };
  assert.match(deliveryNote(expired), /commerce.pack_gift.expired 12345/);
  assert.equal(codeReady(expired), true);
  assert.doesNotMatch(deliveryNote({ ...expired, giftRedeemed: true }), /deadline/);
});

test('redeeming a gift submits only the trimmed code and clears the field on success', async () => {
  const code = 'F0'.repeat(24);
  const sent = [];
  let dialog;
  let updates = 0;
  const { redeemPack } = functions(['commerce/shared.js', 'commerce/shop.js'], ['redeemPack'], {
    send: async (...args) => { sent.push(args); return { darkMatter: 500 }; },
    fieldHtml: () => '', formDialog: (options) => { dialog = options; }, shell: { refresh() { updates++; } }
  });
  redeemPack(() => { updates++; });
  const giftToken = { value: 'bad' };
  await assert.rejects(dialog.task({ giftToken }), /Check the code/);
  assert.equal(sent.length, 0);
  giftToken.value = ' ' + code + ' ';
  const result = await dialog.task({ giftToken });
  assert.equal(giftToken.value, '');
  assert.deepEqual(sent, [['/api/payments/gifts/redeem', { code }]]);
  assert.equal(updates, 2);
  assert.match(result, /500/);
  assert.ok(!result.includes(code));
});

test('pack currency uses available preferences, browser region and EUR without choosing a provider or billing country', () => {
  let dialog;
  const selects = {};
  const navigator = { language: 'en-GB' };
  const button = new EventTarget();
  const { openCheckout } = functions(['commerce/shared.js','commerce/checkout.js'], ['openCheckout'], {
    formDialog: options => { dialog = options; }, choiceHtml: field => { selects[field.name] = field.value; return ''; },
    fieldHtml: () => '', orderKeys: () => ({}), navigator, $: () => button
  });
  const pack = {code:'dm-500',darkMatter:500,prices:['EUR','USD','GBP'].map(currency=>({currency,amount:'2.99'}))};
  const offer = {providers:[{provider:'stripe'}], seller:{},allowedCountries:['US','GB'], preferredCurrency:'USD'};
  openCheckout(offer,pack);
  assert.deepEqual(selects, {currency:'USD',country:undefined,provider:undefined});
  offer.preferredCurrency='BRL';
  openCheckout(offer,pack);
  assert.equal(selects.currency,'GBP');
  navigator.language='pt';
  openCheckout(offer,pack);
  assert.equal(selects.currency,'EUR');
  const field = value => Object.assign(new EventTarget(),{value});
  const fields = {currency:field('EUR'),provider:field(''),country:field('US'),code:field('')};
  dialog.opened({elements:fields});
  fields.country.dispatchEvent(new Event('change'));
  assert.equal(fields.currency.value,'USD');
  fields.currency.value='EUR';
  fields.currency.dispatchEvent(new Event('change'));
  fields.country.value='GB';
  fields.country.dispatchEvent(new Event('change'));
  assert.equal(fields.currency.value,'EUR');
});

test('older servers cannot sell a gift as an ordinary order and enabled checkout posts the chosen player', async () => {
  let dialog;
  const sent = [];
  const { openCheckout } = functions(['commerce/shared.js', 'commerce/checkout.js'], ['openCheckout'], {
    formDialog: (options) => { dialog = options; }, choiceHtml: ({ name }) => '<select name="' + name + '"></select>',
    fieldHtml: () => '', orderKeys: () => ({ sign: (body) => body, done() {} }), $: () => ({}),
    send: async (path, body) => { sent.push({ path, body }); return { order: { id: 8 } }; },
    window: { location: { assign: (url) => assert.equal(url, '/shop?order=8') } }
  });
  const pack = { code: 'dm-500', darkMatter: 500, prices: [{ currency: 'USD', amount: '2.99', amountMinor: 299 }] };
  const offer = { termsVersion: 'Sale-12', providers: [{ provider: 'stripe' }], seller: {}, allowedCountries: ['US'] };
  const fields = { code: { value: '' }, delivery: { value: 'player' }, recipient: { value: 'Nina' }, currency: { value: 'USD' },
    provider: { value: 'stripe' }, country: { value: 'US' }, terms: { checked: true }, now: { checked: true } };
  openCheckout(offer, pack);
  assert.match(dialog.fields, /href="\/returns"[^>]*>Returns and refunds<\/a>/);
  assert.doesNotMatch(dialog.fields, /name="delivery"/);
  openCheckout({ ...offer, supportsGifts: true }, pack);
  assert.match(dialog.fields, /name="delivery"/);
  await dialog.task(fields, {});
  assert.equal(sent[0].path, '/api/payments/orders');
  assert.equal(sent[0].body.giftTo, 'Nina');
  assert.equal(sent[0].body.giftCode, undefined);
  assert.equal(sent[0].body.shownAmountMinor, 299);
  assert.equal(sent[0].body.termsVersion, 'Sale-12');
});

test('checkout receipts keep the original declaration after refunds without inventing legacy consent', () => {
  const { receiptConsent } = functions(['commerce/checkout.js'], ['receiptConsent'], { momentOf: time => 'at ' + time });
  const order = { acceptedTerms: true, immediateDelivery: true, acceptedAt: 123, termsVersion: '<b>v7', status: 'refunded' };
  const confirmation = receiptConsent(order);
  assert.match(confirmation, /immediate delivery/);
  assert.match(confirmation, /at 123/);
  assert.match(confirmation, /&lt;b>v7/);
  assert.equal(receiptConsent({ status: 'paid', credited: true }), '');
  assert.equal(receiptConsent({ ...order, immediateDelivery: 'true' }), '');
  assert.equal(receiptConsent({ ...order, acceptedTerms: false }), '');
});

test('Positions shows rank, player and points in this universe and preserves existing links', async () => {
  const calls = [];
  let url = new URL('https://example.test/leaderboard?board=global&category=research');
  const root = { setAttribute() {} };
  const button = () => ({ addEventListener(type, handler) { this[type] = handler; } });
  const own = button();
  const category = { ...button(), value: 'economy' };
  const next = { ...button(), dataset: { page: '2' } };
  const table = { dataset: {}, isConnected: true };
  const history = { dataset: {} };
  let tab, scrolled, lastFacts, unavailable = false, refusal, unranked = false, personalPosition;
  const { playerName, dataTable } = functions(['components.js'], ['playerName', 'dataTable'], {
    $: () => null, $$: () => [], tipSign: () => '', tipCard: () => '', tipWord: String, tipText: String
  });
  const { loadLeaderboard, rankColumns } = functions(['social/shared.js', 'social/leaderboard.js'], ['loadLeaderboard', 'rankColumns'], {
    window: { location: url, history: { replaceState(_, title, next) { url = next; } } },
    query: () => url.searchParams, playerName,
    $: selector => ({ '#ranking-table': table, '#ranking-history': history, '[data-own]': own,
      '.is-own': { scrollIntoView() { scrolled = true; } }, '#ranking': root })[selector],
    $$: selector => selector === '[data-page]' ? [next] : [category],
    wireTabs: (_, choose) => { tab = board => choose({ id: 'tab-' + board, dataset: { board } }); },
    api: async path => {
      calls.push(path);
      if (unavailable) throw { status: 503 };
      if (path.includes('/history')) return { days: [] };
      if (unranked && path.includes('page=own')) throw { status: 404 };
      const first = path.includes('page=1');
      if (path.includes('category=bandit')) return { honorEnabled: true, honorRatio: 5, banditThreshold: 100, honorCap: 500,
        honorPoints: -150, ownRank: 1, total: 1, pages: 1, page: 1, entries: [{ id: 8, rank: 1, name: 'Alfa<', points: -150 }] };
      return { honorEnabled: true, personalPosition, ownRank: unranked ? null : 51, total: 70, pages: 2, page: first ? 1 : 2,
        entries: [{ rank: first ? 1 : 51, name: 'Alfa<', points: 210, ...(path.includes('/players') ? { id: 8 } : {}) }] };
    },
    pageHead: { fill({ facts }) { lastFacts = facts; } },
    dataTable, loading() {}, finish() {}, failure(_, error) { throw error; },
    notify: ({ text }) => { refusal = text; }, emptyState: String, refusal: () => ''
  });
  await loadLeaderboard(root);
  assert.match(root.innerHTML, /aria-selected="true" data-board="global">Positions</);
  assert.deepEqual(calls, ['/api/leaderboard/global?category=research&page=1']);
  assert.equal(history.hidden, true);
  assert.match(table.innerHTML, /Players in this universe/);
  assert.match(table.innerHTML, /data-global-rank>Your rank 51/);
  assert.deepEqual(lastFacts[1], ['trophy', 'Your rank', '51']);
  assert.deepEqual(rankColumns('global').map(column => column.label), ['Rank', 'Player', 'Points']);
  assert.match(table.innerHTML, /<th scope="row">1<\/th><td data-label="Player"><bdi>Alfa&lt;<\/bdi><\/td><td data-label="Points" class="number">210<\/td>/);
  assert.doesNotMatch(table.innerHTML, /href=|Change|is-own|All universes|global rank/);
  await own.click();
  assert.equal(calls.at(-1), '/api/leaderboard/global?category=research&page=own');
  assert.match(table.innerHTML, /class="is-own"/);
  assert.equal(scrolled, true);
  await category.change();
  assert.equal(url.search, '?board=global&category=economy');
  await next.click();
  assert.equal(calls.at(-1), '/api/leaderboard/global?category=economy&page=2');
  assert.equal(lastFacts[1][2], '51');
  unranked = true;
  await own.click();
  assert.equal(refusal, texts['social.rank.not_ranked']);
  assert.match(table.innerHTML, /Not ranked/);
  unavailable = true;
  await assert.rejects(own.click(), { status: 503 });
  unavailable = false;
  personalPosition = { rank: 1, total: 72 };
  await tab('players');
  assert.equal(history.hidden, false);
  assert.ok(calls.includes('/api/leaderboard/history?board=players'));
  assert.match(table.innerHTML, /href="\/players\?id=8"/);
  assert.equal(rankColumns('alliances').length, 4);
  assert.equal(url.search, '?category=economy');
  assert.deepEqual(lastFacts, [['trophy', 'Your universe position', '1 out of 72'], ['ranking', 'Public rank', 'Not ranked']]);
  assert.equal(own.hidden, true);
  assert.match(table.innerHTML, /rank-context/);
  assert.doesNotMatch(table.innerHTML, /is-own/);
  unranked = false;
  personalPosition = { rank: 53, total: 72 };
  await next.click();
  assert.equal(own.hidden, false);
  assert.deepEqual(lastFacts[0], ['trophy', 'Your universe position', '53 out of 72']);
  assert.deepEqual(lastFacts[1], ['ranking', 'Public rank', '51']);
  assert.match(table.innerHTML, /is-own/);
  await tab('global');
  assert.deepEqual(lastFacts[0], ['trophy', 'Your universe position', '53 out of 72']);
  assert.match(table.innerHTML, /data-global-rank>Public rank 51/);
  await tab('players');
  category.value = 'bandit';
  await category.change();
  assert.equal(history.hidden, true);
  assert.equal(calls.at(-1), '/api/leaderboard/players?category=bandit&page=1');
  assert.match(table.innerHTML, /-150/);
  assert.match(table.innerHTML, /Alfa&lt;/);
  assert.equal(rankColumns('honor').length, 3);
  await tab('global');
  assert.equal(calls.at(-1), '/api/leaderboard/global?category=total&page=1');
});

test('personal positions require valid figures and never apply to alliance standings', () => {
  const { universePosition } = functions(['social/leaderboard.js'], ['universePosition']);
  for (const personalPosition of [null, { rank: 0, total: 1 }, { rank: 2, total: 1 }, { rank: 1, total: 1.2 }]) {
    assert.equal(universePosition('players', { personalPosition }), '');
  }
  assert.equal(universePosition('alliances', { personalPosition: { rank: 1, total: 2 } }), '');
});

const noticeBatch = (ids, nextCursor = null) => ({ items: ids.map((id) => ({ id })), nextCursor });

test('older notification pages preserve the unread filter, deduplicate and stop at the end', async () => {
  const previous = noticeBatch([5, 4], '1000001:4');
  const api = async (url) => {
    assert.equal(url, '/api/notifications?paged=true&limit=30&unreadOnly=true&before=1000001%3A4');
    return noticeBatch([4, 3, 2]);
  };
  const { noticePage } = functions(['social/notifications.js'], ['noticePage'], { api });
  assert.deepEqual(await noticePage(previous, 'older', true, () => true), noticeBatch([5, 4, 3, 2]));
  assert.deepEqual(previous, noticeBatch([5, 4], '1000001:4'));
});

test('archive search applies to every cursor without an inbox-only unread filter', async () => {
  const { noticePage } = functions(['social/notifications.js'], ['noticePage'], { api: async url => {
    assert.equal(url, '/api/notifications?paged=true&limit=30&search=Moon%20%26%20ice&archived=true&before=100%3A4');
    return noticeBatch([3]);
  } });
  assert.deepEqual(await noticePage(noticeBatch([4], '100:4'), 'older', true, () => true, 'Moon & ice', true), noticeBatch([4,3]));
});

test('a live burst spans multiple pages without skipping a gap or losing older notifications', async () => {
  const previous = noticeBatch([5, 4, 3, 2], '100:2');
  const responses = [noticeBatch([8, 7], '200:7'), noticeBatch([6, 5], '200:5')];
  const api = async () => responses.shift();
  const { noticePage } = functions(['social/notifications.js'], ['noticePage'], { api });
  assert.deepEqual(await noticePage(previous, 'live', false, () => true), noticeBatch([8, 7, 6, 5, 4, 3, 2], '100:2'));
  assert.equal(responses.length, 0);
});

test('a read refresh preserves loaded depth and removes stale unread rows', async () => {
  const responses = [noticeBatch([5, 3], '100:3'), noticeBatch([2, 1])];
  const { noticePage } = functions(['social/notifications.js'], ['noticePage'], { api: async () => responses.shift() });
  assert.deepEqual(await noticePage(noticeBatch([5, 4, 3, 2], '100:2'), 'reload', true, () => true), noticeBatch([5, 3, 2, 1]));
});

test('abandoned notification loads stop, failures and repeated cursors leave the same page retriable', async () => {
  const previous = noticeBatch([5, 4], '100:4');
  let active = true;
  const responses = [noticeBatch([7, 6], '200:6'), noticeBatch([4], '100:4'), [], noticeBatch([3])];
  const api = async () => { active = false; return responses.shift(); };
  const { noticePage } = functions(['social/notifications.js'], ['noticePage'], { api });
  assert.equal(await noticePage(previous, 'live', false, () => active), undefined);
  for (let i = 0; i < 2; i++) await assert.rejects(noticePage(previous, 'older', false, () => true));
  assert.deepEqual(await noticePage(previous, 'older', false, () => true), noticeBatch([5, 4, 3]));
});

test('avatar sheets match the same tiles when previewed, purchased, equipped and worn', () => {
  const sheets = [['avatars', '360_matrix_avatars', 15], ['legends', '373_legend_avatars', 12], ['legends', '451_meme_avatars', 2, 13]];
  const portraits = sheets.flatMap(([sheet, migration, count, offset = 0]) => {
    const sql = read('../../database/sql/steps/' + migration + '.sql');
    const codes = [...sql.matchAll(/\('([a-z-]+-avatar)',/g)].map(match => match[1]);
    assert.equal(codes.length, count);
    return codes.map((code, index) => ({ code, index: index + offset, sheet }));
  });
  let preview, purchase;
  const shop = functions(['gameplay/shared.js', 'gameplay/details.js', 'commerce/shared.js', 'commerce/matrix-shop.js', 'social/players.js'],
    ['shopArt', 'cosmeticCard', 'openCosmetic', 'collectionRow', 'profilePicture', 'openThing'], {
      formDialog: ({ fields }) => { purchase = fields; }, fieldHtml: () => '', statusChip: String, momentOf: String,
      document: { addEventListener() {}, createElement: () => ({ setAttribute() {}, addEventListener() {} }), body: { append() {} } },
      openDialog: dialog => { preview = dialog.innerHTML; }, $$: () => [],
      $: (selector, source) => selector === '.shop-art' ? { outerHTML: source.picture } : null
    });
  assert.match(shop.profilePicture([]), /order-icon/);
  for (const {code, index, sheet} of portraits.reverse()) {
    const picture = shop.shopArt(code);
    assert.ok(picture.includes('shop-' + sheet + ' shop-x' + (index % 4) + ' shop-y' + Math.floor(index / 4)), code);
    const item = { kind: 'avatar', rarity: 'rare', price: 500, code, name: code, unlocked: true };
    const catalogue = shop.cosmeticCard(item);
    assert.ok(catalogue.includes(picture));
    assert.ok(catalogue.includes('data-cosmetic="' + code + '"'));
    assert.doesNotMatch(catalogue, /data-wear/);
    shop.openCosmetic(item, 1000);
    assert.ok(purchase.includes(picture));
    item.owned = true;
    const collection = shop.collectionRow(item);
    assert.ok(collection.includes(picture));
    assert.ok(collection.includes('data-thing="p-' + code + '"'));
    const wear = 'data-wear="' + code + '"';
    assert.ok(collection.includes(wear) && shop.cosmeticCard(item).includes(wear));
    shop.openThing({ dataset: { thing: 'p-' + code }, textContent: item.name, closest: () => ({ picture }) });
    assert.ok(preview.includes(picture));
    assert.match(shop.cosmeticCard(item, code), /data-off="avatar"/);
    assert.match(shop.collectionRow({ ...item, worn: true }), /is-worn[\s\S]+data-off="avatar"/);
    assert.ok(shop.profilePicture([{ kind: 'badge' }, item]).includes(picture));
  }
});

test('Matrix sorting includes sale prices and level locks without changing source order', () => {
  const { sortedCosmetics, cosmeticCard } = functions(['gameplay/shared.js', 'commerce/shared.js', 'commerce/matrix-shop.js'], ['sortedCosmetics', 'cosmeticCard'], { statusChip: String, thingLink: String });
  const items = [
    {code: 'amber', name:'Amber', kind:'avatar', matrixLevel:3, rarity:'rare', price:500, unlocked:false},
    {code: 'pearl', name:'Pearl', kind:'avatar', price:800, sale:{price:300}},
    {code: 'blue', name:'Blue', kind:'avatar', price:400}
  ];
  const order = sort => sortedCosmetics(items, sort).map(item => item.code);
  assert.deepEqual(order('level'), ['pearl','blue','amber']);
  assert.deepEqual(order('high'), ['amber','blue','pearl']);
  assert.deepEqual(order('low'), ['pearl','blue','amber']);
  assert.deepEqual(order('name'), ['amber','blue','pearl']);
  assert.equal(items[0].code, 'amber');
  assert.match(cosmeticCard(items[0]), /order-reason/);
  assert.doesNotMatch(cosmeticCard(items[0]), /data-cosmetic/);
  assert.match(cosmeticCard({...items[0], unlocked:true}), /data-cosmetic/);
});

test('picture-only catalogue and collection filters keep separate URL choices', () => {
  const items = [{ code: 'eclipse-avatar', kind: 'avatar' }, { code: 'matrix-badge', kind: 'badge' }];
  const location = new URL('https://example.test/matrix-shop?kind=avatar&collection=badge&tab=mine');
  const panels = Object.fromEntries(['cosmetics', 'mine'].map(name => ['#panel-' + name, {
    cards: items.map(item => ({ dataset: name === 'mine' ? { category: item.kind } : { card: item.code } })),
    buttons: ['all', 'avatar', 'badge'].map(kind => ({
      dataset: { kind }, setAttribute(_, value) { this.pressed = value; }, addEventListener(_, handler) { this.click = handler; }
    }))
  }]));
  const { wireCategories, categoryPicker } = functions(['commerce/matrix-shop.js'], ['wireCategories', 'categoryPicker'], {
    query: () => location.searchParams, window: { location, history: { replaceState(_, title, url) { location.href = url.href; } } },
    $: selector => panels[selector], $$: (selector, panel) => selector === '[data-kind]' ? panel.buttons : panel.cards
  });
  assert.match(categoryPicker(items, 'mine'), /data-kind="avatar"/);
  wireCategories({}, 'mine', items);
  wireCategories({}, 'cosmetics', items);
  assert.deepEqual(panels['#panel-cosmetics'].cards.map(card => card.hidden), [false, true]);
  const mine = panels['#panel-mine'];
  assert.deepEqual(mine.cards.map(card => card.hidden), [true, false]);
  mine.buttons[1].click();
  assert.deepEqual(mine.cards.map(card => card.hidden), [false, true]);
  assert.equal(location.search, '?kind=avatar&collection=avatar&tab=mine');
});

test('season notices show the localized cosmetic, paid amount and duplicate status', () => {
  const { noticeAbout } = functions(['social/shared.js', 'commerce/shared.js', 'social/notifications.js'], ['noticeAbout']);
  const reward = { season: 'Spring', rank: 1, darkMatter: 500, cosmetic: 'veteran-avatar', cosmeticGranted: true };
  const earned = noticeAbout('season_reward', reward);
  assert.match(earned, /Spring.*500.*Old Guard/);
  assert.doesNotMatch(earned, /You have it/);
  const duplicate = noticeAbout('season_reward', { ...reward, darkMatter: 0, cosmeticGranted: false });
  assert.match(duplicate, /Old Guard.*You have it/);
  assert.doesNotMatch(duplicate, /Dark Matter/);
});

test('daily progress counts enabled rewards and never repeats a claimed action', () => {
  const { checkInPanel } = functions(['commerce/shared.js','social/players.js'], ['checkInPanel'], { statusChip: String });
  const matrix = { sources: [{ source: 'visit', points: 7 }], visitedToday: false };
  const open = checkInPanel({enabled:true, amount:25, claimed:true}, matrix);
  assert.match(open, /1 \/ 2/);
  assert.match(open, /data-claim-signal/);
  assert.doesNotMatch(open, /data-claim-day/);
  assert.match(checkInPanel({enabled:false}, matrix), /0 \/ 1/);
  assert.equal(checkInPanel({enabled:false}, {sources:[]}), '');
});

test('profile visibility keeps the private count and per-connection sharing independent', async () => {
  let dialog, saved, reloads=0;
  const { profileViewCount, profileVisibility }=functions(['social/players.js'], ['profileViewCount','profileVisibility'], {
    choiceHtml:args=>args.value+' ', formDialog:config=>{dialog=config;},
    api:async (path,options)=>{saved=[path,options.method,JSON.parse(options.body)];}
  });
  assert.equal(profileViewCount({}), '');
  assert.match(profileViewCount({profileViews:0}), /Profile views.*>0</);
  profileVisibility({viewVisibility:'public',showRelationships:false},()=>reloads++);
  assert.match(dialog.fields,/public .*private /s);
  await dialog.task({views:{value:'private'},sharing:{value:'shared'}});
  assert.deepEqual(saved,['/api/users/me/profile-visibility','PUT',{viewVisibility:'private',showRelationships:true}]);
  assert.equal(reloads,1);
});

test('daily check-in previews, bonus and redeemed state keep one explicit claim action', () => {
  const { checkInPanel } = functions(['commerce/shared.js','social/players.js'], ['checkInPanel'], { statusChip: String });
  const state = { enabled: true, day: '2026-12-27', amount: 10, bonus: 5, claimed: false };
  assert.equal(checkInPanel({enabled:false}), '');
  const open = checkInPanel(state);
  assert.match(open, /data-claim-day/);
  assert.match(open, /10 Dark Matter/);
  assert.match(open, /bonus of 5/);
  assert.match(open, /00:00 UTC/);
  const closed = checkInPanel({...state,claimed:true});
  assert.match(closed, /Claimed today/);
  assert.doesNotMatch(closed, /data-claim-day|bonus of/);
});

test('achievement translations and icons override built-ins only for revealed goals', () => {
  const { achievementName, achievementAbout, noticeTitle, goalPicture, recentMilestones } = functions(
    ['social/badge_art.js', 'social/players.js', 'social/notifications.js'],
    ['achievementName', 'achievementAbout', 'noticeTitle', 'goalPicture', 'recentMilestones'],
    { language: 'de-DE', momentOf: () => 'today' });
  const translations = { 'en-US': { name: 'New goal', description: 'Custom text' }, 'de-DE': { name: 'Neues Ziel' } };
  const earned = { code: 'career_architect_1', art: 'first_fleet', translations };
  assert.equal(achievementName(earned), 'Neues Ziel');
  assert.equal(achievementAbout(earned), 'Custom text');
  assert.match(goalPicture(earned), /sheet-a col-0 row-0/);
  const hidden = { ...earned, code: null };
  assert.equal(achievementName(hidden), texts['social.achievements.secret']);
  assert.equal(achievementAbout(hidden), texts['social.achievements.secret_about']);
  assert.match(goalPicture(hidden), /goal-locked/);
  const metadata = { code: 'architect', names: { 'de-DE': '<Titel>' }, art: 'first_fleet' };
  assert.match(recentMilestones([metadata]), /sheet-a col-0 row-0.*&lt;Titel>/);
  assert.match(noticeTitle({ type: 'achievement_unlocked', metadata }), /<Titel>/);
});

test('achievement previews show scaled points including zero and preserve the listed reward', () => {
  const { achievementItem } = functions(['social/badge_art.js', 'social/players.js'], ['achievementItem']);
  const item = { code: 'architect', threshold: 15, reward: { type: 'dark_matter', amount: 25 } };
  assert.match(achievementItem({ ...item, points: 0 }), /0 points.*25 Dark Matter/);
  assert.match(achievementItem({ ...item, points: 14 }), /14 points.*25 Dark Matter/);
  assert.doesNotMatch(achievementItem({ isSecret: true, points: null }), /0 points/);
});

test('expanded Architect goals show I before II once, separate from the level 15 milestone', () => {
  const { goalList, toggleCareer } = functions(['social/badge_art.js', 'social/players.js'], ['goalList', 'toggleCareer'], {
    momentOf: () => 'today', $: (_, details) => details.html
  });
  const tracks = [];
  const preview = goalList([
    { code: 'architect', threshold: 15 },
    { code: 'career_architect_2', threshold: 7 },
    { code: 'career_architect_1', threshold: 3, unlocked: true }
  ], tracks);
  assert.match(preview, /Master Builder/);
  assert.match(preview, /Architect · II<.*level 7/);
  const details = { open: true, previousElementSibling: {}, html: '', insertAdjacentHTML(_, text) { this.html += text; } };
  toggleCareer(details, tracks[0]);
  assert.equal(details.previousElementSibling.hidden, true);
  assert.match(details.html, /Architect · I<.*level 3.*Architect · II<.*level 7/);
  details.open = false;
  toggleCareer(details, tracks[0]);
  assert.equal(details.previousElementSibling.hidden, false);
  details.open = true;
  toggleCareer(details, tracks[0]);
  assert.equal(details.html.match(/<h3>Architect/g).length, 2);
});

test('profile flags include local pirate artwork without shifting country flags', () => {
  const { profileFlag, flagChooser } = functions(['social/players.js'], ['profileFlag', 'flagChooser']);
  assert.equal(profileFlag(), '');
  assert.equal(profileFlag('<script>'), '');
  assert.match(profileFlag('PT'), /aria-label="Portugal"/);
  const choices = flagChooser('PT');
  assert.match(choices, /value=""\>No flag/);
  assert.match(choices, /value="PT" selected>Portugal/);
  assert.equal(choices.match(/<option /g).length, 251);
  assert.match(profileFlag('AD'), /flag-col-0 flag-row-0/);
  assert.match(profileFlag('ZW'), /flag-col-8 flag-row-15/);
  assert.equal(profileFlag('ZZ'), '');
  for (const language of ['en-US','de-DE','es-ES','pt-PT','fr-FR','it-IT']) {
    const labels = JSON.parse(read(`locales/${language}/social.json`));
    const pirate = labels['social.profile.pirate'];
    assert.ok(pirate);
    const local = functions(['social/players.js'], ['profileFlag', 'flagChooser'], {
      language, t: key => labels[key]
    });
    const selection = local.flagChooser('XP');
    assert.ok(selection.includes(`value="XP" selected>${pirate}</option>`));
    assert.equal(selection.match(/ selected>/g).length, 1);
    const html = local.profileFlag('XP');
    assert.ok(html.includes(`role="img" aria-label="${pirate}"`));
    assert.match(html, /pirate-flag[\s\S]*<svg[\s\S]*<path/);
    assert.doesNotMatch(html, /flag-col-|href=|src=/);
  }
});

test('shop estimates use stationed units, gross energy, raid rules and actual job quotes', () => {
  const { premiumExamples } = functions(['gameplay/shared.js', 'commerce/shared.js', 'commerce/shop.js'], ['premiumExamples'], {
    unixOf: Number, serverNow: () => 100000, formatDuration: seconds => seconds + 's'
  });
  const planet = { id: 8, name: 'Home <img>', metal: 900000, crystal: 10, deuterium: 0,
    defences: { rocketLauncher: 7 }, ships: { smallCargo: 41, cruiser: 19, solarSatellite: 500 },
    resources: { energy: { supply: 350, demand: 420, net: -70 }, raidPercent: 50,
      productionPerHour: { metal: 130, deuterium: -10 },
      productionBreakdown: { baseMetalPerHour: 30, fusionFuelPerHour: 30 } } };
  const shop = { effects: [], travel: { universeSpeed: 2, fleetSpeedMilli: 1250 }, preview: {
    planets: [planet], units: [{shipType:'rocketLauncher',stats:{attack:80,shield:20,hull:200}},
      {shipType:'smallCargo',stats:{speed:5000}}, {shipType:'cruiser',stats:{speed:27000}}],
    levels: [{techId:'computerTechnology', level:6}],
    buildings: [{ buildingType:'metalMine', nextLevel:9, quote:{timeSeconds:7200}, queueLimit:8 }],
    research: [{techId:'laserTechnology', nextLevel:7, planetId:8, timeSeconds:600}]
  } };
  const view = (effects, group = 'bonus') => premiumExamples({effects, group}, planet, shop);
  const engineer = view({energy:10, defence:10});
  assert.match(engineer, /Home &lt;img>/);
  assert.match(engineer, /<td>350<\/td><td>385/);
  assert.match(engineer, /<td>-70<\/td><td>-35/);
  assert.match(engineer, /<td>560<\/td><td>616/);
  const admiral = view({fleet_slots:2, ship_losses:5});
  assert.match(admiral, /<td>7<\/td><td>9/);
  assert.match(admiral, /<td>59<\/td><td>57/);
  assert.match(view({protection:50}), /<td>450000<\/td><td>600030/);
  const time = pct => Math.round((10 + 3500 * Math.sqrt(27950 / 5000)) / (2 * 1.25 * (1 + pct / 100)));
  assert.ok(view({fleet_speed:30}).includes(`<td>${time(0)}s</td><td>${time(30)}s`));
  assert.match(view({building_queue:2}), /<td>8<\/td><td>10/);
  assert.match(view({building_time:20}), /<td>7200s<\/td><td>6000s/);
  assert.match(view({research_time:25}), /<td>600s<\/td><td>480s/);
  assert.match(view({metal:20}), /<td>130<\/td><td>150/);
  assert.match(view({deuterium:20}), /<td>-10<\/td><td>-6/);
  shop.effects = [{group:'bonus',effects:{energy:10, metal:10,protection:50},startsAt:90,endsAt:110},
    {group:'future',effects:{metal:100},startsAt:101,endsAt:500}];
  assert.match(view({energy:10}), /<td>350<\/td><td>350[\s\S]*No extra strength/);
  assert.match(view({protection:50}), /<td>600030<\/td><td>600030/);
  assert.match(view({metal:20}), /<td>130<\/td><td>139/);
  planet.defences = {}; planet.ships = {};
  assert.match(view({defence:10}), /Example with one rocket launcher/);
  assert.match(view({ship_losses:5}), /<td>100<\/td><td>95/);
  assert.match(view({fleet_speed:30}), /Example/);
});

test('relationship controls belong only to participants and incoming requests', () => {
  const { relationshipPanel } = functions(['social/relationships.js'], ['relationshipPanel'], {
    playerLink: (id, name) => id + '-' + name, statusChip: String, panelHead: String
  });
  const person = {id: 42, username:'Ada'};
  const row = {id: 99, username:'Ben', revision:5, state:'request', incoming:true};
  const participant = relationshipPanel(person, false, {entries:[row]});
  assert.match(participant, /data-relationship="accept" data-peer="42" data-revision="5"/);
  assert.doesNotMatch(participant, /data-relationship="share"/);
  const own = relationshipPanel(person, true, {entries:[{...row,incoming:false}]});
  assert.match(own, /data-relationship="cancel" data-peer="99"/);
  assert.doesNotMatch(own, /data-relationship="accept"/);
  const publicRow = relationshipPanel(person, false, {entries:[{id:8, username:'Cyrus',state:'friends', public:true}]});
  assert.match(publicRow, /Cyrus/);
  assert.doesNotMatch(publicRow, /data-relationship/);
  assert.equal(relationshipPanel(person, false, {canContact:false,entries:[]}), '');
  assert.match(relationshipPanel(person, false, {canContact:true,entries:[]}), /data-relationship="war"/);
  assert.match(relationshipPanel(person, true, {entries:[{...row,state:'friends',sharing:true}]}), /data-relationship="hide"/);
});

test('relationship changes wait for confirmation, bind the peer and revision, and skip staff views', async () => {
  let confirmed = false, handler, staff = false;
  const calls = [];
  const { loadRelationships } = functions(['social/relationships.js'], ['loadRelationships'], {
    meta: () => staff, panelHead: String, confirmAction: async () => confirmed,
    captureApi: async path => { calls.push(path); return {ok:true,value:{entries:[]}}; },
    api: async (path,options) => { calls.push([path,options.method,JSON.parse(options.body)]); },
    wireDeeds: (_, selector, callback) => { handler = callback; }
  });
  const slot = {isConnected:true}, person = {id:42, username:'Ada'};
  await loadRelationships(slot, person, true);
  const button = {dataset:{relationship:'accept',peer:'99',revision:'7'},closest:()=>null,textContent:'Accept'};
  await handler(button);
  assert.deepEqual(calls, ['/api/users/42/relationships']);
  confirmed = true;
  await handler(button);
  assert.deepEqual(calls[1], ['/api/users/99/relationships','PUT',{action:'accept',revision:7}]);
  staff = true;
  await loadRelationships(slot, person, true);
  assert.equal(calls.length, 2);
});

test('shop code warnings omit thresholds but show an active lock expiry', () => {
  const { codeWarning } = functions(['commerce/shared.js'], ['codeWarning'], {
    shortOf: seconds => 'until-' + seconds, serverNow: () => 1000
  });
  const policy = { attemptsPerHour: 3, lockThreshold: 19, lockHours: 4, maxLockHours: 64, newAccountDays: 11 };
  const warning = codeWarning(policy);
  assert.match(warning, /abuse.*temporary or permanent ban/);
  assert.doesNotMatch(warning, /\d/);
  assert.equal(codeWarning({ ...policy, newAccountDays: 0 }), warning);
  assert.match(codeWarning({ ...policy, lockedUntil: 200 }), /until-200/);
  assert.equal(codeWarning({ ...policy, lockedUntil: 1 }), warning);
  assert.equal(codeWarning(), warning);
});

test('all twelve alliance presets have distinct metal emblems and uploaded logos take precedence', () => {
  const { allianceLogo } = functions(['social/alliance.js'], ['allianceLogo'], {apiPrefix:'',escapeHtml:String});
  const names = ['star','comet','planet','rings','shield','sword','crown','phoenix','wolf','anchor','compass','galaxy'];
  const logos = names.map(logoPreset => allianceLogo({logoPreset}));
  assert.equal(new Set(logos).size,12);
  assert.ok(logos.every(markup => markup.includes('alliance-pin')));
  assert.equal(allianceLogo({logoPreset:'unknown'}), logos[0]);
  assert.match(allianceLogo({logoUrl:'/api/alliances/12/logo'}), /<img src="\/api\/alliances\/12\/logo/);
  assert.equal(allianceLogo({logoUrl:'https://example.org/logo'}),logos[0]);
});
