// Too little energy: what the pages say about the figures of the server.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['shell', 'gameplay', 'forecast'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
const STOCKS = ['metal', 'crystal', 'deuterium'];

const t = (key, values = {}) => {
  assert.ok(key in texts, key);
  return texts[key].replace(/\{(\w+)\}/g, (_, name) => {
    assert.ok(name in values, `${key}: ${name}`);
    return String(values[name]);
  });
};
const escapeHtml = (value) => String(value ?? '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;').replaceAll("'", '&#39;');

function script(given = {}) {
  const known = {
    t, STOCKS, escapeHtml, icon: (name) => `<i ${name}></i>`, numeric: (value) => Number(value) || 0, formatDuration: (seconds) => `${seconds}s`,
    amountsText: (amounts) => Object.entries(amounts).map(([name, amount]) => `${amount} ${name}`).join(' and '),
    signed: (value) => `${value >= 0 ? '+' : '−'}${Math.abs(value)}`, id: encodeURIComponent, ruleKey: (key) => key,
    RESOURCE_LABELS: Object.fromEntries([...STOCKS, 'energy'].map((name) => [name, () => name])), formatNumber: String,
    sum: (values) => Object.values(values).reduce((total, value) => total + value, 0),
    tipCard: (card) => ` data-tip-card="${escapeHtml(JSON.stringify(card))}"`, costList: (cost) => `<b>${cost.metal}</b>`,
    unitName: (key) => texts[`gameplay.unit.${key}`], buildingName: (key) => texts[`gameplay.building.${key}`], outlooks: new Map(), ...given
  };
  const names = ['shortageOf', 'shortageIn', 'energyStrip', 'energyWays', 'energyLines', 'energyMark', 'hardlyShort'];
  return new Function(...Object.keys(known), `${read('src/client/gameplay/energy.js')}\nreturn { ${names.join(', ')} };`)(...Object.values(known));
}

const resources = (more = {}) => ({ energy: { net: -40 }, productionFactor: 0.68, lostToEnergy: { metal: 1240, crystal: 610, deuterium: 0 }, onVacation: false, ...more });
const plain = (html) => html.replaceAll(/<[^>]*>/g, ' ').replaceAll(/\s+/g, ' ').trim();

test('a shortage names the share and the loss (ECO-013)', () => {
  const { shortageOf, energyStrip } = script();
  const short = shortageOf(resources());
  assert.deepEqual(short, { energy: 40, percent: 68, lost: { metal: 1240, crystal: 610 } });
  const words = plain(energyStrip(short, ''));
  assert.match(words, /You are 40 energy short\. Your mines work at 68%/);
  assert.match(words, /You lose 1240 metal and 610 crystal an hour/);
  assert.ok(energyStrip(short, '').includes('href="/help/resources#shortage"'));
});

test('nothing is said without a shortage, in vacation, or by a gateway that does not tell', () => {
  const { shortageOf, energyStrip } = script();
  for (const more of [{ energy: { net: 0 }, productionFactor: 1 }, { onVacation: true }, { productionFactor: undefined }]) assert.equal(shortageOf(resources(more)), null);
  assert.equal(energyStrip(null, ''), '');
});

test('a loss that nobody notices is no shortage (ECO-013)', () => {
  const { shortageOf, hardlyShort } = script();
  const tiny = { metal: 0, crystal: 0, deuterium: 0 };
  for (const more of [{ productionFactor: 0.998 }, { productionFactor: 0.9901 }, { lostToEnergy: tiny }]) {
    assert.equal(shortageOf(resources(more)), null);
    assert.equal(hardlyShort(resources(more)), true);
  }
  assert.equal(shortageOf(resources({ productionFactor: 0.99 })).percent, 99);
  assert.equal(shortageOf(resources({ lostToEnergy: { ...tiny, metal: 1 } })).percent, 68);
  // A gateway that does not tell the loss still tells the share.
  assert.equal(shortageOf(resources({ lostToEnergy: undefined })).percent, 68);
  for (const more of [{}, { onVacation: true }, { energy: { net: 0 } }]) assert.equal(hardlyShort(resources(more)), false);
});

const outlook = (more = {}) => ({
  net: 20, productionFactor: 1, ways: [],
  mines: [{ building: 'metal_mine', perHour: 1200.4, fullPerHour: 1200.4, energy: 345 }],
  nextLevels: [
    { building: 'metal_mine', level: 13, net: -120, productionFactor: 0.91, gain: 40.2, fullGain: 310.1, outputFalls: false },
    { building: 'solar_plant', level: 9, net: -5, productionFactor: 0.99, gain: null, fullGain: null, outputFalls: false }
  ],
  ...more
});

/** The mark on a card: what is seen, what is spoken, and its tooltip. */
function markOf(html) {
  assert.match(html, /^<li class="resource-energy energy-mark[^>]*><button[^>]*><i energy><\/i><span>[^<]*<\/span>(<i warning><\/i>)?<\/button><\/li>$/, 'sign, figure and triangle, like a resource');
  const read = (name) => html.match(new RegExp(` ${name}="([^"]*)"`))[1].replaceAll('&quot;', '"').replaceAll('&#39;', "'").replaceAll('&amp;', '&');
  return { figure: plain(html), label: read('aria-label'), classes: read('class').split(' '), warns: html.includes('<i warning>'), card: JSON.parse(read('data-tip-card')) };
}
/** The next level of the metal mine with other figures. */
const nextMine = (more) => {
  const changed = outlook();
  changed.nextLevels[0] = { ...changed.nextLevels[0], ...more };
  return changed;
};

test('before a mine is built its mark says what it does to energy (ECO-015)', () => {
  const { energyLines } = script();
  const mark = markOf(energyLines('metal_mine', outlook()));
  assert.equal(mark.figure, '−120');
  assert.equal(mark.label, 'After this level you are 120 energy short.');
  assert.ok(mark.warns && mark.classes.includes('is-short') && !mark.classes.includes('is-falling'));
  assert.deepEqual(mark.card.text, [
    'After this level you are 120 energy short.', 'Your mines then work at 91%.', 'metal: +40 an hour, with enough energy +310.',
    'More energy helps, for example from the solar plant.'
  ]);
  assert.equal(mark.card.title, 'Not enough energy');
  assert.ok(!markOf(energyLines('metal_mine', nextMine({ net: 0 }))).warns);
  // More energy is never warned about, and a moon has none of it.
  assert.equal(energyLines('solar_plant', outlook()), '');
  assert.equal(energyLines('metal_mine', null), '');
});

test('the solar plant is named only if its next level is enough', () => {
  const { energyLines } = script();
  const helps = (net) => {
    const changed = outlook();
    changed.nextLevels[1].net = net;
    return markOf(energyLines('metal_mine', changed)).card.text.at(-1);
  };
  // 20 now, 120 missing after the mine: the plant must bring more than 120.
  assert.equal(helps(141), 'Solar plant level 9 covers it.');
  assert.match(helps(140), /More energy helps/);
});

test('under one percent or one unit an hour there is no warning, and equal figures are not compared', () => {
  const { energyLines } = script();
  // What a player saw: "Energy falls to −1 ... +66 an hour instead of +66".
  for (const more of [
    { net: -1, productionFactor: 0.998, gain: 65.6, fullGain: 66.1 }, { net: -1, productionFactor: 0.991, gain: 60, fullGain: 66 }, { net: -1, productionFactor: 0.95, gain: 9.5, fullGain: 10.4 }
  ]) {
    const mark = markOf(energyLines('metal_mine', nextMine(more)));
    assert.equal(mark.figure, '21');
    assert.ok(!mark.warns && !mark.classes.includes('is-short'));
    assert.deepEqual(mark.card.text, ['After this level you use 1 more energy than you have. That has hardly any effect.']);
    // The first level needs energy as well, and there is no output yet.
    const first = markOf(energyLines('metal_mine', { ...nextMine(more), mines: [] }));
    assert.deepEqual([first.figure, first.warns, first.card.rows], ['21', false, []]);
  }
  assert.ok(markOf(energyLines('metal_mine', nextMine({ net: -5, productionFactor: 0.99, gain: 65, fullGain: 66 }))).warns);
});

test('no sentence ever has the same figure twice', () => {
  const { energyLines } = script();
  for (const outputFalls of [false, true]) {
    for (let step = 0; step <= 400; step += 1) {
      const fullGain = 66.3;
      const more = { net: -7, productionFactor: 1 - step / 1000, gain: fullGain - step / 40, fullGain, outputFalls };
      for (const line of markOf(energyLines('metal_mine', nextMine(more))).card.text) {
        const compared = line.match(/: ([+−]\d+) an hour, with enough energy ([+−]\d+)/);
        assert.ok(!compared || compared[1] !== compared[2], line);
        assert.doesNotMatch(line, /at 100%/);
      }
    }
  }
});

test('a level that lowers the production says so first, with a stronger mark (ECO-015)', () => {
  const { energyLines } = script();
  // 1200.4 now; afterwards (1200.4 + 310.1) × 0.7 = 1057.35.
  const mark = markOf(energyLines('metal_mine', nextMine({ productionFactor: 0.7, gain: -143.05, outputFalls: true })));
  assert.ok(mark.classes.includes('is-falling') && mark.warns);
  assert.equal(mark.label, 'All your mines together then make 143 less an hour than now.');
  assert.equal(mark.card.title, 'Production falls');
  assert.equal(mark.card.text[0], mark.label);
  assert.ok(mark.card.text.includes('metal: −143 an hour, with enough energy +310.'));

  // A small mine that slows a large one by half a percent: said all the same.
  const large = nextMine({ building: 'crystal_mine', net: -3, productionFactor: 0.995, gain: 4.5, fullGain: 5, outputFalls: true });
  large.mines = [{ building: 'metal_mine', perHour: 100000, fullPerHour: 100000, energy: 9 }];
  const slowed = markOf(energyLines('crystal_mine', large));
  assert.ok(slowed.classes.includes('is-falling'));
  assert.deepEqual(slowed.card.text.slice(0, 3), ['All your mines together then make 495 less an hour than now.', 'After this level you are 3 energy short.', 'crystal: +5 an hour.']);
  // Less than one unit an hour is no fall.
  large.mines[0] = { ...large.mines[0], perHour: 100, fullPerHour: 100 };
  large.nextLevels[0] = { ...large.nextLevels[0], productionFactor: 0.95, gain: 0.1, fullGain: 0.9, net: -3 };
  large.mines[0].perHour = 96;
  assert.ok(!markOf(energyLines('crystal_mine', large)).warns);
});

test('the tooltip of a mine has its real and its full output (ECO-014)', () => {
  const { energyLines, shortageIn } = script();
  const calm = markOf(energyLines('metal_mine', nextMine({ net: 3 })));
  assert.equal(calm.figure, '17');
  assert.equal(calm.label, 'The next level needs 17 more energy');
  assert.deepEqual(calm.card.rows.map(([label, value]) => [label, value]), [['metal an hour now', '1200'], ['Energy this mine needs now', '345']]);
  assert.deepEqual(calm.card.text, []);
  const short = outlook({ net: -10, productionFactor: 0.5, nextLevels: [], mines: [{ building: 'metal_mine', perHour: 600.2, fullPerHour: 1200.4, energy: 345 }] });
  const mark = markOf(energyLines('metal_mine', short));
  assert.equal(mark.figure, '−10');
  assert.deepEqual(mark.card.text, ['You are 10 energy short.', 'Your mines work at 50%.']);
  assert.deepEqual(mark.card.rows.map(([, value]) => value), ['600', '1200', '345']);
  assert.deepEqual(shortageIn(short), { energy: 10, percent: 50, lost: { metal: 600 } });
});

test('every way out has its price, its time and a link, and none is invented (ECO-016)', () => {
  const { energyWays } = script();
  const way = { level: null, count: null, ordered: false, metal: 500, crystal: 200, deuterium: 0, seconds: 90 };
  const html = energyWays([
    { ...way, item: 'solar_plant', level: 9 }, { ...way, item: 'solar_satellite', count: 4 }, { ...way, item: 'fusion_reactor', level: 3, ordered: true }
  ], {});
  assert.match(html, /href="\/buildings\?for=solar_plant"/);
  assert.match(html, /href="\/shipyard\?for=solar_satellite"/);
  assert.match(plain(html), /Solar plant to level 9 500 Duration 90s/);
  assert.match(plain(html), /4 × Solar satellite/);
  assert.match(plain(html), /Fusion reactor to level 3 Already in the queue$/);
  assert.equal(plain(energyWays([], {})), texts['forecast.short.no_way']);
});

test('a planet is marked only when its figures are known (ECO-017)', () => {
  const outlooks = new Map([['7', { short: { percent: 50, lost: {} } }], ['8', { short: null }]]);
  const { energyMark } = script({ outlooks });
  assert.match(plain(energyMark({ id: 7 })), /Too little energy/);
  assert.equal(energyMark({ id: 8 }), '');
  assert.equal(energyMark({ id: 9 }), '');
});
