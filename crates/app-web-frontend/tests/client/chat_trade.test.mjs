import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const social = name => readFileSync(new URL('../../src/client/social/' + name + '.js', import.meta.url), 'utf8');
const planet = { id: 2, name: 'Home', galaxy: 3, system: 12, position: 7 };
const offer = { id: 12, offered: { resource: 'metal', amount: 100 }, wanted: { resource: 'crystal', amount: 50 }, place: planet, seller: { username: 'Alice' } };
const form = () => Object.fromEntries(Object.entries({ from: '2', offered: 'metal', wanted: 'crystal', offeredAmount: '100', wantedAmount: '50', small_cargo: '2', large_cargo: '0' }).map(([name, value]) => [name, { value }]));
function trade(extra = {}) {
  const values = {
    numeric: Number, t: (key, vars) => key + (vars?.id || ''), escapeHtml: text => String(text).replaceAll('<', '&lt;'),
    icon: String, unitName: String, RESOURCE_LABELS: { metal: () => 'Metal', crystal: () => 'Crystal', deuterium: () => 'Deuterium' },
    galaxyLink: at => 'galaxy/' + at.system, place: at => '[' + [at.galaxy, at.system, at.position].join(':') + ']',
    amountOf: item => item.resource + '-' + item.amount, amountText: item => item.resource + ' ' + item.amount,
    fieldHtml: () => '', choiceHtml: () => '', presentUnits: () => [], shell: { refresh() {} }, ...extra
  };
  return new Function(...Object.keys(values), ['market', 'mentions', 'chat_trade'].map(social).join('\n') +
    '\nreturn { chatTradeText, tradeDraft, autoTradeOrder, proposeChatTrade, wireChatTrade };')(...Object.values(values));
}

test('trade tags keep mentions intact and cannot inject a link or markup', () => {
  const { chatTradeText, tradeDraft } = trade();
  const draft = tradeDraft(offer);
  assert.equal(draft, '[metal:100] → [crystal:50] [3:12:7] [trade:12]');
  const html = chatTradeText({ text: draft + ' @Alice <svg> [metal] [trade:1" onclick="bad] [0:2:1]' }, 'Alice');
  for (const token of ['metal-100', 'crystal-50', 'galaxy/12', 'for-me', 'Metal', '&lt;svg>', '[0:2:1]']) assert.ok(html.includes(token), token);
  assert.equal(html.match(/data-chat-listing/g).length, 1);
  assert.match(html, /data-chat-listing="12"/);
  assert.doesNotMatch(html, /<svg/);
});

test('equal goods, fractions and no transports never request a trade', () => {
  const { autoTradeOrder } = trade();
  for (const [key, value] of [['wanted', 'metal'], ['offeredAmount', '1.8'], ['small_cargo', '0']]) {
    const fields = form();
    fields[key].value = value;
    assert.throws(() => autoTradeOrder(fields));
  }
});

test('review before matching or reserving, bind quoted caps, and draft only an unmatched listing', async () => {
  for (const matched of [false, true]) {
    let dialog;
    let proceed = false;
    const calls = [];
    const drafts = [];
    const quote = { listing: offer, matched, expectedListingId: matched ? 12 : 0, maxFee: 4, maxFuel: 42 };
    const { proposeChatTrade } = trade({
      formDialog: options => { dialog = options; },
      confirmAction: async ({ text }) => { assert.match(text, /deuterium 42/); assert.match(text, /metal 4/); return proceed; },
      send: async (path, body) => { calls.push({ path, body }); return quote; }
    });
    proposeChatTrade({ planets: [planet], planet }, { sign: body => ({ ...body, commandId: 'cmd' }), done() {} }, draft => drafts.push(draft));
    await dialog.task(form(), { isConnected: true });
    assert.equal(calls.length, 1);
    assert.equal(calls[0].path, '/api/marketplace/listings/auto-match/quote');
    proceed = true;
    await dialog.task(form(), { isConnected: true });
    assert.equal(calls[2].path, '/api/marketplace/listings/auto-match');
    assert.deepEqual(calls[2].body, { ...calls[0].body, commandId: 'cmd', expectedListingId: quote.expectedListingId, maxFuel: 42, maxFee: 4 });
    assert.equal(drafts.length, matched ? 0 : 1);
  }
});

test('the toolbar only inserts drafts in the trade room and honours the message length', async () => {
  let listener, bar, kind = 'global', writes = 0, warned = false;
  const { wireChatTrade } = trade({
    document: { createElement: () => ({ dataset: {}, setAttribute() {} }) }, tipText: () => '',
    $: () => ({ addEventListener: (_, fn) => { listener = fn; } }),
    orderKeys: () => ({}), notify: () => { warned = true; }, withButtonLock: (_, fn) => fn()
  });
  const input = {
    after() {}, form: { prepend: element => { bar = element; } }, isConnected: true, value: 'Hi', maxLength: 10,
    setRangeText(value) { this.value += value; }, focus() {}, dispatchEvent(event) { assert.equal(event.type, 'input'); writes++; }
  };
  const refresh = wireChatTrade({}, input, () => ({ kind, id: 1 }));
  const click = () => listener({ target: { closest: selector => selector.includes('[data-trade]') ? { dataset: { trade: 'metal' } } : null } });
  refresh();
  assert.equal(bar.hidden, true);
  click();
  assert.equal(writes, 0);
  kind = 'trade';
  refresh();
  assert.equal(bar.hidden, false);
  assert.match(bar.innerHTML, /data-trade="place"/);
  assert.match(bar.innerHTML, /data-trade="share"/);
  click();
  assert.equal(warned, true);
  assert.equal(writes, 0);
  input.maxLength = 100;
  click();
  assert.equal(input.value, 'Hi [metal] ');
  assert.equal(writes, 1);
});
