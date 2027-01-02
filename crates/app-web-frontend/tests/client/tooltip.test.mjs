// Tooltips: where they go, what they hold, and that names in them stay text.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['shell', 'gameplay', 'tooltips', 'forecast'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const HOSTILE = '"><img src=x onerror=alert(1)>\'&{name}';

const t = (key, values = {}) => {
  assert.ok(key in texts, key);
  const text = typeof texts[key] === 'string' ? texts[key] : texts[key][values.count === 1 ? 'one' : 'other'];
  return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
};
const escapeHtml = (value) => String(value ?? '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;').replaceAll("'", '&#39;');
const unescape = (value) => value.replaceAll('&#39;', "'").replaceAll('&quot;', '"').replaceAll('&gt;', '>').replaceAll('&lt;', '<').replaceAll('&amp;', '&');

/** The scripts without a page: listeners are taken and never called. */
function scripts(given = {}) {
  const deaf = { addEventListener() {} };
  const known = {
    window: { ...deaf }, document: { ...deaf, documentElement: deaf }, MutationObserver: class {}, signedOutHandlers: new Set(),
    t, texts, language: 'en-US', escapeHtml, icon: (name) => `<i ${escapeHtml(name)}></i>`, numeric: (value) => Number(value) || 0,
    formatNumber: (value) => String(Math.floor(value)), formatCompact: (value) => (value >= 1000 ? `${Math.floor(value / 1000)}K` : String(value)), formatDuration: (seconds) => `${Math.round(seconds)}s`,
    sum: (values) => Object.values(values).reduce((total, value) => total + value, 0),
    signed: (value) => (value < 0 ? `−${-value}` : `+${value}`), serverNow: () => 0, orderFinishText: (seconds, until) => '@' + (until / 1000 + seconds), shortMoment: (unix) => `@${Math.round(unix)}`, place: (at) => `[${at.galaxy}:${at.system}:${at.position}]`,
    buildingName: (key) => t(`gameplay.building.${key}`), resourceName: (name) => name, amountsText: JSON.stringify, listFormat: new Intl.ListFormat('en-US'),
    art: { html: () => '' },
    RESOURCE_LABELS: { metal: () => 'Metal', crystal: () => 'Crystal', deuterium: () => 'Deuterium', energy: () => 'Energy', darkMatter: () => 'Dark Matter' }, ...given
  };
  const names = ['tipText', 'tipCard', 'tipLive', 'refusal', 'tipWord', 'tipSign', 'shortNumber', 'tipHtml', 'tipPlace', 'tipMakers', 'resourceCard', 'storageState', 'coordinatesCard', 'orderTip', 'learnColony', 'storageNeed', 'priceLine', 'outlookOf', 'blockers', 'waitFor', 'waitCard', 'describeOrder', 'orderShortfall'];
  return new Function(...Object.keys(known), `${read('src/client/tooltip.js')}\n${read('src/client/gameplay/forecast.js')}\n${read('src/client/gameplay/energy.js')}\n${read('src/client/gameplay/tips.js')}\nreturn { ${names.join(', ')} };`)(...Object.values(known));
}

test('a hostile name stays text, in the attribute and in the bubble (A11-024)', () => {
  const { tipText, tipCard, tipLive, refusal, tipSign, tipHtml } = scripts();
  const card = { title: HOSTILE, icon: HOSTILE, text: HOSTILE, rows: [[HOSTILE, HOSTILE, HOSTILE]], note: HOSTILE };
  for (const html of [tipText(HOSTILE), tipCard(card), tipLive(HOSTILE, HOSTILE), refusal(HOSTILE), tipSign(HOSTILE, tipText(HOSTILE)), tipHtml(card)]) {
    assert.ok(!html.includes('<img'), html);
    assert.equal((html.match(/"/g) || []).length % 2, 0, html);
  }
  const attribute = tipCard(card).match(/data-tip-card="([^"]*)"$/)[1];
  assert.deepEqual(JSON.parse(unescape(attribute)), card, 'and arrives whole');
});

test('a refused button is not disabled and carries its reason (A11-022)', () => {
  const { refusal } = scripts();
  assert.equal(refusal(''), '');
  const html = refusal('Too few');
  assert.ok(html.includes('aria-disabled="true"') && html.includes('data-tip="Too few"') && html.includes('data-tip-refused'));
  assert.ok(!/ disabled/.test(html));
});

test('orders are unavailable until the last unit arrives and a later shortage blocks them again', () => {
  const attrs = new Map([['aria-describedby', 'existing']]);
  const button = {
    dataset: {}, hasAttribute: (key) => attrs.has(key), getAttribute: (key) => attrs.get(key),
    setAttribute: (key, value) => attrs.set(key, value), removeAttribute: (key) => attrs.delete(key),
    toggleAttribute: (key, on) => on ? attrs.set(key, '') : attrs.delete(key)
  };
  const line = { closest: () => ({}) }, mark = { id: 'wait-shipyard' }, note = { classList: { toggle(_, hide) { note.hidden = hide; } } };
  const { describeOrder, orderShortfall, outlookOf, waitFor } = scripts({
    $: (selector) => selector === '[data-shortfall]' ? note : button,
    amountsText: (amounts) => Object.entries(amounts).map(([key, amount]) => `${amount} ${key}`).join(' and ')
  });
  const outlook = outlookOf({ metal: 10, deuterium: 5 }, { productionPerHour: { metal: 3600, deuterium: -3600 }, energy: { net: 5 } });
  const draw = (now) => describeOrder(line, mark, orderShortfall(waitFor({ metal: 12, deuterium: 3 }, outlook, now)));
  draw(1999);
  assert.equal(note.textContent, 'Missing: 1 metal.');
  assert.equal(attrs.get('aria-disabled'), 'true');
  assert.ok(attrs.has('data-tip-refused'));
  assert.equal(attrs.get('aria-describedby'), 'existing wait-shipyard wait-shipyard-missing');
  draw(2000);
  assert.equal(note.textContent, '');
  assert.ok(!attrs.has('aria-disabled') && !attrs.has('data-tip-refused'));
  draw(3000);
  assert.equal(note.textContent, 'Missing: 1 deuterium.');
  assert.equal(attrs.get('aria-disabled'), 'true');
  assert.equal(orderShortfall(waitFor({ metal: 356, energy: 16 }, outlook, 0)), 'Missing: 346 metal and 11 energy.');
  button.dataset.payLater = 'check';
  describeOrder(line, mark, 'Missing: 1 metal.', true);
  assert.ok(attrs.has('data-payment-warning') && !attrs.has('aria-disabled'));
  assert.match(note.textContent, /Missing: 1 metal. Payment is due/);
  describeOrder(line, mark, '', true);
  assert.ok(!attrs.has('data-payment-warning') && !button.dataset.tip);
  button.dataset.payLater = 'covered';
  describeOrder(line, mark, 'Missing: 1 metal.', true);
  assert.ok(attrs.has('data-payment-covered') && !attrs.has('data-payment-warning'));
  assert.ok(!attrs.has('aria-disabled') && !note.hidden);
  assert.equal(note.textContent, texts['gameplay.buildings.payment_covered']);
  button.dataset.payLater = 'risk';
  describeOrder(line, mark, '', true);
  assert.ok(attrs.has('data-payment-warning') && !attrs.has('data-payment-covered'));
  assert.ok(note.hidden);
  describeOrder(line, mark, 'Storage too small', false);
  assert.ok(attrs.has('aria-disabled') && !attrs.has('data-payment-warning'));
  button.dataset.pending = 'true';
  draw(2000);
  assert.equal(attrs.get('aria-disabled'), 'true', 'the pending command owns the lock');
  button.dataset.pending = 'false';
  attrs.set('data-queue-busy', '');
  button.dataset.tip = 'Already researching';
  draw(2000);
  assert.equal(button.dataset.tip, 'Already researching');
  assert.equal(attrs.get('aria-disabled'), 'true', 'the occupied research queue still blocks the order');
});

test('a shortened number has the whole one behind it, others have nothing', () => {
  const { shortNumber } = scripts();
  assert.match(shortNumber(1234567), /^<button[^>]*data-tip="1234567"[^>]*>1234K<\/button>$/);
  assert.equal(shortNumber(12), '12');
});

test('a bubble stays in the window and never covers what it explains (A11-021)', () => {
  const { tipPlace } = scripts();
  const areas = [{ left: 0, top: 0, width: 320, height: 256 }, { left: 0, top: 0, width: 390, height: 844 }, { left: 40, top: 100, width: 200, height: 300 }];
  const sizes = [{ width: 180, height: 40 }, { width: 180, height: 220 }, { width: 180, height: 900 }];
  for (const area of areas) for (const size of sizes) {
    for (const x of [0, 0.5, 1]) for (const y of [0, 0.3, 0.6, 1]) {
      const left = area.left + x * (area.width - 30);
      const top = area.top + y * (area.height - 24);
      const target = { left, top, right: left + 30, bottom: top + 24 };
      const at = tipPlace(target, size, area);
      assert.ok(at.left >= area.left && at.left + size.width <= area.left + area.width, 'sideways');
      assert.ok(at.height > 0 && at.height <= size.height);
      assert.ok(at.top >= area.top && at.top + at.height <= area.top + area.height, 'up and down');
      assert.ok(at.top + at.height <= target.top || at.top >= target.bottom, 'beside the target');
    }
  }
});

const projection = (more = {}) => ({
  productionFactor: 1, onVacation: false, raidPercent: 50, energy: { supply: 100, demand: 80, net: 20 },
  productionBreakdown: { baseMetalPerHour: 30, baseCrystalPerHour: 15, fusionFuelPerHour: 10 }, ...more
});
/** What the bar gives for a resource, from the same calculation. */
const stock = ({ amount = 1000.5, rate = 130, cap = 10000 } = {}) => {
  const outlook = { at: 0, stock: { metal: amount }, rate: { metal: rate }, cap: { metal: cap }, drained: null };
  return { ...scripts().storageState(outlook, 'metal', 0), rate };
};
const rowsOf = (card) => Object.fromEntries(card.rows);

test('resource details show the material while compact tips keep their symbol', () => {
  const keys = ['metal', 'crystal', 'deuterium', 'energy', 'dark_matter'];
  const catalog = 'ab0123|' + keys.map((key) => `${key}:p`).join(' ');
  const art = new Function('numeric', `${read('src/client/gameplay/art.js').replace('@objects@', catalog)} return art;`)(Number);
  const { resourceCard, tipHtml } = scripts({ art });
  for (const key of keys) {
    const name = key === 'dark_matter' ? 'darkMatter' : key;
    const card = resourceCard(name, { projection: projection(), stock: stock(), darkMatter: 1 });
    const html = tipHtml(card);
    assert.ok(html.includes(`/static/object-${key}-128.ab0123.webp`));
    assert.ok(html.includes('alt=""') && html.includes('width="64"'));
    assert.ok(!html.includes('loading="lazy"'));
    assert.ok(tipHtml({ title: card.title, icon: name }).includes(`<i ${name}>`));
    assert.ok(tipHtml({ ...card, portrait: HOSTILE }).includes(`<i ${name}>`));
  }
});

test('energy shows actual source contributions including a stopped reactor', () => {
  const { resourceCard } = scripts();
  const energy = { supply: 100, demand: 80, net: 20, sources: { solarPlant: 65, solarSatellite: 35, fusionReactor: 0 } };
  const rows = rowsOf(resourceCard('energy', { projection: projection({ energy }) }));
  assert.equal(rows['Solar plant'], '65');
  assert.equal(rows['Solar satellite'], '35');
  assert.equal(rows['Fusion reactor'], '0');
  assert.equal(rows[texts['tooltips.energy.supply']], '100');
  assert.ok(!('Solar plant' in rowsOf(resourceCard('energy', { projection: projection() }))));
});

test('the parts of a production add up to what the bar shows', () => {
  const { resourceCard } = scripts();
  const metal = rowsOf(resourceCard('metal', { projection: projection(), stock: stock() }));
  assert.equal(metal['Metal mine'], '+100');
  assert.equal(metal[texts['tooltips.base_income']], '+30');
  assert.equal(metal[texts['gameplay.production.per_hour']], '+130');
  assert.equal(metal[texts['tooltips.safe']], '500');
  assert.ok(texts['shell.resource.full'] in metal);
  const fuel = rowsOf(resourceCard('deuterium', { projection: projection(), stock: stock({ rate: -4 }) }));
  assert.equal(fuel['Deuterium synthesizer'], '+6');
  assert.equal(fuel['Fusion reactor'], '−10');
  assert.ok(texts['tooltips.empty'] in fuel && !(texts['shell.resource.full'] in fuel));
});

test('the tooltip of a resource says what missing energy costs (ECO-013)', () => {
  const { resourceCard } = scripts();
  const short = { energy: { supply: 60, demand: 100, net: -40 }, productionFactor: 0.6, lostToEnergy: { metal: 67, crystal: 0, deuterium: 0 } };
  const row = texts['tooltips.lost_to_energy'];
  assert.equal(rowsOf(resourceCard('metal', { projection: projection(short), stock: stock() }))[row], '−67');
  assert.ok(!(row in rowsOf(resourceCard('crystal', { projection: projection(short), stock: stock() }))));
  assert.ok(!(row in rowsOf(resourceCard('metal', { projection: projection(), stock: stock() }))));
});

test('one energy too few is told without a warning, and a list of thoughts has a line for each', () => {
  const { resourceCard, tipHtml } = scripts();
  const barely = projection({ energy: { supply: 99, demand: 100, net: -1 }, productionFactor: 0.998, lostToEnergy: { metal: 0, crystal: 0, deuterium: 0 } });
  const energy = resourceCard('energy', { projection: barely });
  assert.equal(energy.text, t('forecast.short.slight', { amount: 1 }));
  assert.ok(!energy.rows.some(([, , tone = '']) => /warn|danger/.test(tone)));
  assert.ok(!resourceCard('metal', { projection: barely, stock: stock() }).text);
  assert.equal(tipHtml({ text: ['One', '', '<b>'] }), '<p dir="auto">One</p><p dir="auto">&lt;b&gt;</p>');
});

test('nothing is guessed: what the server does not say is not there', () => {
  const { resourceCard } = scripts();
  assert.ok(!(texts['tooltips.safe'] in rowsOf(resourceCard('metal', { projection: projection({ raidPercent: null }), stock: stock() }))));
  const full = resourceCard('metal', { projection: projection(), stock: stock({ amount: 10000 }) });
  assert.equal(full.text, texts['tooltips.storage_full']);
  assert.equal(rowsOf(full)[texts['tooltips.lost']], '−130');
  assert.ok(!(texts['shell.resource.full'] in rowsOf(full)));
  assert.deepEqual(resourceCard('darkMatter', { projection: null, darkMatter: null }).rows, []);
  const away = resourceCard('metal', { projection: projection({ onVacation: true }), stock: stock({ rate: 0 }) });
  assert.equal(away.text, texts['gameplay.production.vacation']);
  assert.ok(!(texts['tooltips.safe'] in rowsOf(away)), 'nobody can attack');
});

test('storage requirements count only short stores, including after a delivery over capacity', () => {
  const { storageNeed, learnColony } = scripts();
  const stock = { planet: 7 };
  const cost = { metal: 30000, crystal: 20000, deuterium: 10000 };
  const update = metal => learnColony({ id: 7, metal }, { storageCap: { metal: 10000, crystal: 10000, deuterium: 10000 } });
  update(0);
  assert.match(storageNeed(cost, stock), /<bdi>2<\/bdi>/);
  update(31000);
  const badge = storageNeed(cost, stock);
  assert.match(badge, /<bdi>1<\/bdi>/);
  assert.match(badge, /Crystal storage/);
  assert.doesNotMatch(badge, /Metal storage/);
  assert.equal(storageNeed({ ...cost, crystal: 10000 }, stock), '');
  assert.equal(storageNeed(cost, { moon: {} }), '');
});

test('the mark of a price has all of it in its tooltip, and every reason (ECO-011)', () => {
  const { outlookOf, blockers, waitFor, waitCard, tipHtml } = scripts();
  const outlook = outlookOf({}, {
    storageCap: { metal: 100, crystal: 100, deuterium: 100 }, energy: { net: 0 },
    forecast: { stock: { metal: 10, crystal: 10, deuterium: 0 }, perHour: { metal: 60, crystal: 30, deuterium: 0 }, drainedPerHour: null }
  }, 0);
  const card = (cost, isMoon = false) => {
    const wait = waitFor(cost, outlook, 0);
    return waitCard({ wait, reasons: blockers(cost, wait.missing, outlook), cost, cap: outlook.cap, isMoon });
  };
  const soon = card({ metal: 70, crystal: 70 });
  assert.equal(soon.title, t('forecast.enough_in', { time: '7200s' }));
  assert.equal(rowsOf(soon).Metal, '70 (60 missing)');
  assert.equal(rowsOf(soon).Crystal, '70 (60 missing)');
  assert.ok(texts['tooltips.enough'] in rowsOf(soon), 'with the moment');
  assert.equal(soon.note, `${t('forecast.last', { name: 'crystal' })} ${texts['forecast.current_rate']}`);

  const never = card({ metal: 200, crystal: 20, deuterium: 5, energy: 3 });
  assert.equal(never.title, texts['forecast.energy_low'], 'the first reason is the one of the mark');
  assert.equal(never.text, `${t('forecast.energy_short', { amount: 3 })} Deuterium is not produced here, so waiting does not help.`);
  assert.equal(rowsOf(never)['Metal storage'], t('forecast.holds', { amount: 100, level: 0 }), 'the storage has a row');
  assert.equal(rowsOf(never).Metal, '200 (190 missing)');
  assert.ok(!(texts['tooltips.enough'] in rowsOf(never)) && !never.note, 'no time is promised');
  assert.equal(card({ metal: 200 }).title, texts['forecast.storage_small']);
  assert.equal(card({ deuterium: 5 }).title, t('forecast.not_enough', { name: 'deuterium' }));
  assert.equal(card({ deuterium: 5 }, true).text, texts['forecast.moon']);
  const dry = { ...outlook, rate: { metal: 0, crystal: 30, deuterium: 0 } };
  const wait = waitFor({ metal: 20, deuterium: 5 }, dry, 0);
  assert.equal(waitCard({ wait, reasons: blockers({ metal: 20, deuterium: 5 }, wait.missing, dry), cost: { metal: 20, deuterium: 5 }, cap: dry.cap, isMoon: false }).text, 'Metal and deuterium are not produced here, so waiting does not help.', 'several in one sentence');
  assert.ok(!tipHtml(card({ metal: 200 })).includes('undefined'));
});

test('a hostile name stays text in the mark of a price (A11-024)', () => {
  const html = scripts().priceLine({ metal: 1 }, { planet: HOSTILE }, null, HOSTILE);
  assert.ok(!html.includes('<img'), html);
});

test('the tooltip of an order says the same as the line beside its price (ECO-011)', () => {
  const { tipMakers, orderTip, learnColony } = scripts();
  const card = (cost) => {
    const attribute = orderTip({ title: HOSTILE, symbol: 'b-shipyard', cost, seconds: 60, planet: 7 });
    return tipMakers.get('order')(unescape(attribute.match(/data-tip-key="([^"]*)"/)[1]));
  };
  assert.ok(!(texts['tooltips.enough'] in rowsOf(card({ metal: 60 }))), 'nothing about a colony without figures');
  learnColony({ id: 7 }, {
    storageCap: { metal: 100, crystal: 100, deuterium: 100 }, energy: { net: 0 },
    forecast: { stock: { metal: 0, crystal: 0, deuterium: 0 }, perHour: { metal: 60, crystal: 30, deuterium: 0 }, drainedPerHour: null }
  });
  assert.match(rowsOf(card({ metal: 60, crystal: 60 }))[texts['tooltips.enough']], /^in 7200s \(/);
  assert.equal(card({ metal: 60, deuterium: 1 }).note, 'Deuterium is not produced here, so waiting does not help.');
  assert.equal(card({ metal: 101 }).note, t('forecast.too_small', { name: 'Metal storage', level: 0 }));
  assert.equal(card({ metal: 0 }).note, '');
});
