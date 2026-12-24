// Waiting times and storage: the pages must work out what the server credits.
// `forecast.cases.json` has the server's side; a test of `platform-db` writes it
// and fails when it is out of date.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const { cases, storage } = JSON.parse(read('tests/client/forecast.cases.json'));
const texts = Object.assign({}, ...['shell', 'gameplay', 'forecast'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const STOCKS = ['metal', 'crystal', 'deuterium'];

const t = (key, values = {}) => {
  assert.ok(key in texts, key);
  const text = typeof texts[key] === 'string' ? texts[key] : texts[key][values.count === 1 ? 'one' : 'other'];
  return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
};
const escapeHtml = (value) => String(value ?? '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;').replaceAll("'", '&#39;');

function script(given = {}) {
  const known = {
    t, texts, language: 'en-US', escapeHtml, icon: (name) => `<i ${name}></i>`, numeric: (value) => Number(value) || 0, serverNow: () => 0,
    formatDuration: (seconds) => `${seconds}s`, resourceName: (name) => name, buildingName: (key) => key, id: encodeURIComponent,
    listFormat: new Intl.ListFormat('en-US'), tipLive: (name, key = '') => ` data-tip-live="${name}" data-tip-key="${escapeHtml(key)}"`,
    placeKey: (at) => `${at.galaxy}:${at.system}:${at.position}`, ...given
  };
  const names = ['outlookOf', 'stockAt', 'secondsUntil', 'capacityOf', 'levelFor', 'waitFor', 'storageState', 'storageText', 'noWaitText', 'dayTime', 'waitText', 'learnColonies', 'learnColony', 'outlooks', 'shortcuts', 'priceLine'];
  return new Function(...Object.keys(known), `${read('src/client/gameplay/forecast.js')}\n${read('src/client/gameplay/energy.js')}\nreturn { ${names.join(', ')} };`)(...Object.values(known));
}

const HOUR = 3600000;
const AT = 5 * HOUR;

test('every stock is what the server credits at that moment (ECO-010)', () => {
  const { outlookOf, stockAt } = script();
  for (const { name, resources, later } of cases) {
    const outlook = outlookOf({}, resources, AT);
    for (const { seconds, stock } of later) {
      for (const resource of STOCKS) {
        const mine = stockAt(outlook, resource, AT + seconds * 1000);
        assert.ok(Math.abs(mine - stock[resource]) <= 1e-6 * Math.max(1, stock[resource]), `${name}, ${resource} after ${seconds} s: ${mine}, ${stock[resource]}`);
      }
    }
  }
});

test('a price can be paid from the very second the server takes it (ECO-010)', () => {
  const { outlookOf, waitFor } = script();
  for (const { name, resources, prices } of cases) {
    const outlook = outlookOf({}, resources, AT);
    for (const { cost, seconds } of prices) {
      const wait = waitFor(cost, outlook, AT);
      assert.equal(wait.seconds ?? null, seconds, `${name}: ${JSON.stringify(cost)} ${JSON.stringify(wait)}`);
      assert.equal(Boolean(wait.why), seconds === null, name);
      if (!seconds) continue;
      // Later the same moment comes out, also after the tab has slept.
      const slept = Math.floor(seconds / 3);
      assert.equal(waitFor(cost, outlook, AT + slept * 1000).seconds, seconds - slept, name);
      assert.equal(waitFor(cost, outlook, AT + (seconds + 1) * 1000).why ?? waitFor(cost, outlook, AT + (seconds + 1) * 1000).seconds, 0, name);
    }
  }
});

test('the storage levels hold what the server says (ECO-006)', () => {
  const { capacityOf, levelFor } = script();
  storage.forEach((capacity, level) => {
    assert.equal(capacityOf(level), capacity);
    assert.equal(levelFor(capacity), level);
    assert.equal(levelFor(capacity + 1), level + 1);
  });
});

/** A colony of round numbers. */
const colony = (more = {}) => ({
  storageCap: { metal: 10000, crystal: 10000, deuterium: 10000 }, energy: { net: 40 }, onVacation: false,
  forecast: { stock: { metal: 1000, crystal: 1000, deuterium: 1000 }, perHour: { metal: 600, crystal: 300, deuterium: 60 }, drainedPerHour: null }, ...more
});

test('the slowest resource decides, and what is missing is named', () => {
  const { outlookOf, waitFor } = script();
  const outlook = outlookOf({}, colony(), 0);
  assert.deepEqual(waitFor({ metal: 1600, crystal: 1600, deuterium: 5 }, outlook, 0), { missing: { metal: 600, crystal: 600 }, seconds: 7200, last: 'crystal' });
  assert.deepEqual(waitFor({ metal: 1000 }, outlook, 0), { missing: {}, seconds: 0 });
});

test('waiting that does not help is said, with its reason (ECO-011)', () => {
  const { outlookOf, waitFor, noWaitText } = script();
  const wait = (cost, more) => waitFor(cost, outlookOf({}, colony(more), 0), 0);
  const { forecast } = colony();
  assert.deepEqual(wait({ metal: 12501 }), { missing: { metal: 11501 }, why: 'storage', name: 'metal', level: 1 });
  assert.equal(wait({ deuterium: 2000 }, { forecast: { ...forecast, perHour: { ...forecast.perHour, deuterium: 0 } } }).why, 'none');
  assert.equal(wait({ metal: 2000 }, { onVacation: true }).why, 'vacation');
  assert.deepEqual(wait({ metal: 1, energy: 100 }), { missing: {}, why: 'energy', amount: 60 });
  // The reactor burns 500 an hour; the metal takes longer than the deuterium lasts.
  const burning = { forecast: { ...forecast, perHour: { metal: 600, crystal: 300, deuterium: -500 }, drainedPerHour: { metal: 100, crystal: 50, deuterium: 0 } } };
  assert.equal(wait({ metal: 5000, deuterium: 900 }, burning).why, 'used_up');
  assert.equal(wait({ metal: 5000 }, burning).seconds, (2 + 2800 / 100) * 3600, 'slower without the reactor');
  for (const why of ['vacation', 'storage', 'none', 'used_up', 'energy']) assert.ok(noWaitText({ why, name: 'metal', level: 3, amount: 5 }));
  assert.equal(noWaitText({ why: 'none', name: 'metal' }, true), t('forecast.moon'));
});

test('a storage tells when it is full, when it is empty and what is lost (ECO-012)', () => {
  const { outlookOf, storageState, storageText } = script();
  const state = (stock, rate, more) => storageState(outlookOf({}, colony({ forecast: { stock: { metal: stock }, perHour: { metal: rate }, drainedPerHour: null }, ...more }), 0), 'metal', 0);
  const text = (stock, rate) => storageText(state(stock, rate));
  assert.deepEqual([state(8999, 100).isNear, state(9000, 100).isNear, state(9000, 100).percent], [false, true, 90]);
  assert.match(text(9000, 100), /^Full in 36000s \(/);
  assert.deepEqual([state(10000, 100).isFull, state(10000, 100).isNear, state(10000, 100).lost], [true, false, 100]);
  assert.equal(text(12000, 100), t('forecast.full_lost', { amount: 100 }), 'loot above the storage');
  assert.equal(text(12000, 0), t('forecast.full'), 'nothing is lost without production');
  assert.match(text(500, -100), /^Empty in 18000s \(/);
  assert.equal(text(500, 0), t('forecast.steady'));
});

test('the moment is told by the clock of the player, rounded up to the minute', () => {
  const noon = new Date(2026, 5, 1, 12, 0, 0).getTime();
  const { dayTime, waitText } = script({ serverNow: () => noon });
  const plain = (text) => text.replaceAll(' ', ' ');
  assert.equal(plain(dayTime(noon + 30 * 1000)), 'today 12:01 PM');
  assert.equal(plain(dayTime(noon + 11 * HOUR + 59.5 * 60000)), 'tomorrow 12:00 AM');
  assert.equal(plain(dayTime(noon + 48 * HOUR)), 'Wed, Jun 3 12:00 PM');
  assert.equal(waitText(3599), '3599s');
  assert.equal(waitText(3601), '3660s');
});

test('shortcuts: a storage to raise, or the nearest colony that has all of it', () => {
  const { learnColonies, shortcuts, outlooks } = script();
  const at = (number, system, stock) => ({ id: number, name: `<b>${number}`, galaxy: 1, system, position: 4, resources: colony({ forecast: { ...colony().forecast, stock } }) });
  const rich = { metal: 9000, crystal: 9000, deuterium: 9000 };
  learnColonies([at(1, 10, { metal: 0, crystal: 0, deuterium: 0 }), at(2, 90, rich), at(3, 20, rich), at(4, 11, { ...rich, crystal: 1 })]);
  const here = outlooks.get('1').planet;
  const [way] = shortcuts({ missing: { metal: 500, crystal: 70 }, seconds: 7200 }, here);
  assert.equal(way.href, '/fleet?mission=transport&from=planet-3&to=1:10:4&metal=500&crystal=70');
  assert.equal(way.label, t('forecast.send', { name: '<b>3' }));
  assert.deepEqual(shortcuts({ missing: { metal: 500 }, seconds: 60 }, here), [], 'a minute is no flight');
  assert.deepEqual(shortcuts({ missing: { metal: 99000 }, why: 'storage', name: 'metal' }, here).map((item) => item.href), ['/buildings?for=metal_storage']);
  assert.match(shortcuts({ missing: { metal: 5 }, why: 'none' }, { galaxy: 1, system: 20, position: 4, isMoon: true })[0].href, /&to=1:20:4&kind=moon&metal=5$/);
  learnColonies([at(1, 10, rich)]);
  assert.deepEqual([...outlooks.keys()], ['1'], 'a colony that is gone is forgotten');
});

test('a hostile name stays text in a waiting line', () => {
  const { priceLine } = script();
  const html = priceLine({ metal: 1 }, { planet: '"><img src=x onerror=alert(1)>' });
  assert.ok(!html.includes('<img'), html);
});
