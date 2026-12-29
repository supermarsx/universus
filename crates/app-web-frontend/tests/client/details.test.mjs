// The window about a building, technology, unit, officer or resource in
// src/client/gameplay/details.js. Run by tests/client.rs, or with
// `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const translations = (language) => Object.assign({}, ...['gameplay', 'shell', 'social'].map((area) => JSON.parse(read(`locales/${language}/${area}.json`))));
const texts = translations('en-US');

/** The scripts of the page over a small document; `drawn` says which things have a large picture. */
function page(drawn = '', language = 'en-US') {
  const texts = translations(language);
  const opened = [];
  const tips = [];
  let press;
  const document = {
    addEventListener: (_, run) => { press = run; }, body: { append() {} },
    createElement: () => ({ setAttribute() {}, addEventListener() {}, innerHTML: '' })
  };
  const known = {
    document, window: {}, texts, language, coordinates: p => p.at,
    tipCard: card => { tips.push(card); return ' data-tip-card'; },
    isFlying: fleet => ['outbound', 'holding', 'returning'].includes(fleet.status),
    fleetStatus: String,
    t: (key, values = {}) => {
      assert.ok(key in texts, key);
      const text = typeof texts[key] === 'string' ? texts[key] : texts[key].other;
      return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
    },
    numeric: (value) => Number(value) || 0, escapeHtml: (value) => String(value).replaceAll('<', '&lt;'),
    pretty: String, formatNumber: String, icon: (name) => `<i ${name}></i>`, costList: () => '<ul class="cost"></ul>', formatDuration: String,
    openDialog: (dialog) => opened.push(dialog.innerHTML),
    $: () => null, $$: (_, source) => source.facts ?? []
  };
  const parts = ['art', 'shared', 'simulator_images', 'details', 'research'].map((name) => read(`src/client/gameplay/${name}.js`)).join('\n').replace('@objects@', drawn);
  const made = new Function(...Object.keys(known), `${parts}\nreturn { rapidMatchups, statLabel, aboutUnit, aboutTech, orderCard, unitTiles, thingLink, buildingUnlocks, unitLocations, researchBenefits, researchLevelRows, requirementList, prerequisiteTable };`)(...Object.values(known));
  made.tips = tips;
  made.pressArrow = () => {
    const link = { pathname: '/shipyard' };
    press({ target: { closest: selector => selector === 'a.facility-link' ? link : selector.includes('.order-card > .art') ? {} : null } });
    assert.equal(opened.length, 0);
  };
  made.image = (thing, name) => {
    let focused = false;
    const button = { dataset: { thing }, textContent: name, closest: () => null, focus() { focused = true; } };
    const image = { hasAttribute: () => false, parentElement: { querySelector: () => button } };
    press({ target: { closest: selector => selector.includes('.order-card > .art') ? image : null } });
    assert.ok(focused);
    return opened.at(-1);
  };
  /** Presses the name of a thing on a card with this data and these parts. */
  made.open = (thing, name, source = { dataset: {} }) => {
    const button = { dataset: { thing }, textContent: name, closest: () => source };
    press({ target: { closest: (selector) => (selector === 'button[data-thing]' ? button : null) } });
    return opened.at(-1);
  };
  return made;
}

test('unlock chains sort by level and deduplicate branches and cycles', () => {
  const nodes = new Map([
    ['research_lab', { requirements: [{ id: 'advanced', level: 2 }] }],
    ['higher', { requirements: [{ id: 'researchLab', level: 8 }] }],
    ['basic', { requirements: [{ id: 'researchLab', level: 1 }] }],
    ['advanced', { requirements: [{ id: 'basic', level: 2 }, { id: 'higher', level: 3 }] }],
    ['ship', { requirements: [{ id: 'advanced', level: 6 }] }],
    ['unrelated', { requirements: [] }]
  ]);
  const { direct, later } = page().buildingUnlocks(nodes, 'research_lab');
  assert.deepEqual(direct.map(edge => edge.id), ['basic', 'higher']);
  assert.deepEqual(later.map(edge => edge.id), ['advanced', 'ship']);
});

test('every name on a card or line is a button, and only the name of a thing', () => {
  const { orderCard, unitTiles } = page();
  const card = orderCard({ symbol: 'b-metal_mine', title: 'Metal mine', key: 'metal_mine', level: 7, stock: { place: { planetType: 'ice', isMoon: false } } });
  assert.match(card, /<h3><button type="button" class="thing-link" data-thing="b-metal_mine" aria-haspopup="dialog">Metal mine<\/button><\/h3>/);
  assert.match(card, /data-card="metal_mine" data-level="7" data-planet-type="ice">/);
  assert.match(unitTiles({ smallCargo: 2 }, ''), /data-thing="u-small_cargo"/);
  // A booster has the sign of a mine and is not one.
  assert.ok(!orderCard({ symbol: 'b-metal_mine', thing: '', title: 'Booster', key: 'booster' }).includes('data-thing'));
  assert.ok(!orderCard({ symbol: 'research', title: 'Booster', key: 'booster' }).includes('data-thing'));
});

test('only completed facilities link to real destinations and clicks bypass the details dialog', () => {
  const planet = { research_lab: '/research', shipyard: '/shipyard', missile_silo: '/missiles', alliance_depot: '/alliance/depot' };
  const moon = { shipyard: 'units', jump_gate: 'gate', sensor_phalanx: 'phalanx' };
  const keys = new Set([...Object.keys(planet), ...Object.keys(moon), 'metal_mine', 'lunar_base']);
  const { orderCard, pressArrow, image } = page('0123|' + [...keys].map(key => key + ':n').join(' '));
  for (const isMoon of [false, true]) for (const key of keys) {
    const card = level => orderCard({ symbol: 'b-' + key, key, title: key, level, targetLevel: level + 1, locked: true, place: { isMoon, id: 8 } });
    assert.doesNotMatch(card(0), /facility-link/);
    const href = isMoon ? moon[key] && '/moons?moon=8&tab=' + moon[key] : planet[key];
    if (href) {
      assert.ok(card(2).includes('href="' + href + '"'));
      assert.match(card(2), /class="facility-link" [^>]+aria-label="[^"]+"/);
    } else assert.doesNotMatch(card(2), /facility-link/);
  }
  pressArrow();
  assert.doesNotMatch(image('b-shipyard', 'Shipyard'), /facility-link/);
});

test('tree precedes level on locked and open technology and building headers', () => {
  const { orderCard } = page();
  for (const symbol of ['t-laser_technology', 'b-shipyard']) for (const locked of [false, true]) {
    const card = orderCard({ symbol, title: symbol, tree: '<button data-building-tree></button>', badge: '<span class="level-chip">1</span>', action: locked ? '' : '<button>Order</button>' });
    assert.match(card, /order-head.*data-building-tree.*level-chip/);
    if (locked) assert.doesNotMatch(card, /order-action/);
    else assert.match(card, /level-chip.*order-action.*Order/);
  }
});

test('all catalogue cards and details share the same local light and large artwork', () => {
  const examples = ['b-metal_mine', 'b-lunar_base', 't-laser_technology', 'u-cruiser', 'u-gauss_cannon', 'u-interplanetary_missile'];
  const { orderCard, open } = page('0123|' + examples.map((item) => item.slice(2) + ':p').join(' ') + ' metal:p dark_matter:p');
  for (const symbol of examples) {
    const key = symbol.slice(2);
    const card = orderCard({ symbol, key, title: key, locked: true });
    assert.match(card, /has-art facility/);
    assert.match(card, /data-catalogue><img [^>]+sizes="360px"/);
    assert.equal(card.match(/<img /g).length, 1);
    assert.match(open(symbol, key), /data-catalogue><img [^>]+sizes="320px"/);
    assert.equal(page('0123|' + key + ':p').image(symbol, key), open(symbol, key));
  }
  for (const name of ['metal', 'darkMatter']) {
    const portrait = open('r-' + name, name);
    assert.match(portrait, /<img /);
    assert.doesNotMatch(portrait, /data-catalogue/);
  }
  assert.doesNotMatch(orderCard({ symbol: 'b-metal_mine', thing: '', key: 'metal_mine', title: 'Boost' }), /facility|data-catalogue/);
});

test('ship inventory includes moons and active missions and reverses the return route', () => {
  const rows = page().unitLocations('heavy_fighter',
    [{ name: 'Home', at: '[1:2:3]', ships: { heavyFighter: 4 } }, { ships: { cruiser: 1 } }],
    [{ name: 'Rock', at: '[1:2:3]', ships: { heavy_fighter: 2 } }],
    ['completed', 'returning'].map(status => ({ status, mission: 'attack', units: { heavy_fighter: 5 }, origin: '[1:2:3]', destination: '[1:3:4]' })),
    place => place.ships);
  assert.deepEqual(rows.map(row => row.count), [4, 2, 5]);
  assert.equal(rows[2].place, '[1:3:4] → [1:2:3]');
});

test('technology, ship and defence cards introduce the design and reserve mechanics for the second paragraph', () => {
  const { open, aboutUnit, aboutTech, orderCard } = page();
  const intros = Object.keys(texts).filter(key => /^gameplay\.(tech|unit)_intro\./.test(key));
  assert.equal(intros.length, 41);
  for (const intro of intros) {
    const [, kind, key] = intro.split('.');
    const about = (kind === 'tech_intro' ? aboutTech : aboutUnit)(key);
    const symbol = kind[0] + '-' + key;
    const mechanics = texts[intro.replace('_intro.', '_about.')];
    assert.equal(about, texts[intro]);
    const card = orderCard({ symbol, key, title: key, about, locked: true });
    assert.ok(card.includes(about) && !card.includes(mechanics), key);
    assert.ok(open(symbol, key).includes(`<p>${about}</p><p>${mechanics}</p>`), key);
  }
  assert.equal(aboutUnit('anti_ballistic_missile'), texts['gameplay.unit_about.anti_ballistic_missile']);
});

test('each defence has a localized design on the card and distinct tactical guidance in details', () => {
  for (const language of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT']) {
    const local = JSON.parse(read(`locales/${language}/gameplay.json`));
    const { open, orderCard, aboutUnit } = page('', language);
    for (const key of ['rocket_launcher', 'light_laser', 'heavy_laser', 'gauss_cannon', 'ion_cannon', 'plasma_turret', 'small_shield_dome', 'large_shield_dome']) {
      const symbol = 'u-' + key;
      const title = local['gameplay.unit.' + key];
      const intro = local['gameplay.unit_intro.' + key];
      const tactics = local['gameplay.unit_about.' + key];
      assert.ok(intro && tactics && intro !== tactics, language + key);
      const card = orderCard({ symbol, key, title, about: aboutUnit(key) });
      assert.ok(card.includes(`<p class="order-about">${intro}</p>`) && !card.includes(tactics), language + key);
      assert.ok(open(symbol, title).includes(`<p>${intro}</p><p>${tactics}</p>`), language + key);
    }
  }
});

test('every kind of thing says what it is', () => {
  const { open } = page();
  assert.ok(open('b-metal_mine', 'Metal mine').includes(texts['gameplay.building_about.metal_mine']));
  assert.ok(open('t-laser_technology', 'Laser').includes(texts['gameplay.tech_about.laser_technology']));
  assert.ok(open('u-cruiser', 'Cruiser').includes(texts['gameplay.unit_about.cruiser']));
  for (const name of ['metal', 'crystal', 'deuterium']) assert.ok(open(`r-${name}`, name).includes(texts[`gameplay.resource_about.${name}`]), name);
  const officer = open('o-admiral', 'Admiral', { dataset: {}, facts: [{ outerHTML: '<ul class="effects"></ul>' }] });
  assert.ok(officer.includes('<i o-admiral>') && officer.includes('<ul class="effects">'));
});

test('the large picture is shown once there is one, on the ground and in the stage of the card', () => {
  const without = page().open('b-shipyard', 'Shipyard');
  assert.ok(without.includes('<span class="thing-design"><i b-shipyard>') && !without.includes('<img'));
  const { open } = page('00c0ffee|cruiser:p ground_ice:l ground_moon:l ground_rock:l shipyard:s');
  const shown = open('b-shipyard', 'Shipyard', { dataset: { level: '7', planetType: 'ice' } });
  assert.ok(shown.includes('object-ground_ice-day-256') && shown.includes('object-shipyard-2-day-256') && !shown.includes('thing-design'));
  assert.ok(open('b-shipyard', 'Shipyard', { dataset: { moon: 'true' } }).includes('object-ground_moon-day-256'));
  assert.ok(open('u-cruiser', 'Cruiser').includes('object-cruiser-256'));
});

test('a name cannot bring markup into the window', () => {
  assert.ok(page().open('u-cruiser', '<img src=x>').includes('&lt;img src=x>'));
});

test('technology badges show base bonuses, next capacity milestones and actual requirements', () => {
  const { researchBenefits, researchLevelRows, tips } = page();
  const levels = [{level: 1}, {level: 2}];
  assert.deepEqual(researchLevelRows(levels, 'weapons_technology', new Map()).map(row => row.benefits[0]), ['Attack +10%', 'Attack +20%']);
  const bare = (key, level = 3) => researchBenefits(key, level, new Map());
  const keys = Object.keys(texts).filter(key => key.startsWith('gameplay.tech.'));
  assert.equal(keys.length, 16);
  for (const key of keys) {
    assert.match(bare(key.split('.').at(-1)), /tip-word research-benefit" data-tip-card/);
    assert.ok(tips.at(-1).text);
  }
  assert.match(bare('weapons_technology'), /Attack \+10%/);
  assert.deepEqual(tips.at(-1).rows, [['Level 3', '+30%'], ['Level 4', '+40%', 'good']]);
  assert.match(bare('impulse_drive'), /Speed \+20%/);
  assert.match(bare('hyperspace_drive'), /Speed \+30%/);
  bare('energy_technology');
  assert.deepEqual(tips.at(-1).rows.map(row => row[1]), ['220', '230']);
  bare('astrophysics', 4);
  assert.deepEqual(tips.at(-2).rows, [['Level 4', '3'], ['Level 5', '4', 'good']]);
  assert.deepEqual(tips.at(-1).rows, [['Level 4', '2'], ['Level 9', '3', 'good']]);
  const nodes = new Map([
    ['heavy_laser', { id: 'heavyLaser', kind: 'unit', requirements: [{ id: 'laserTechnology', level: 6 }] }],
    ['light_laser', { id: 'lightLaser', kind: 'unit', requirements: [{ id: 'laserTechnology', level: 3, met: true }] }]
  ]);
  assert.match(researchBenefits('laser_technology', 3, nodes), /Level 6/);
  assert.deepEqual(tips.at(-1).rows.map(row => row[1]), ['Level 3', 'Level 6']);
  assert.match(researchBenefits('laser_technology', 7, nodes), /Unlocks.*Level 6.*\+1/);
  assert.doesNotMatch(researchBenefits('laser_technology', 3, nodes), />Effects</);
});

test('level tables explain every technology, base limits and direct unlocks in each language', () => {
  for (const language of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const { researchLevelRows } = page('', language);
    const local = translations(language);
    const rows = Array.from({length: 11}, (_, level) => ({level, effects:{}}));
    const tree = new Map([['heavy_laser', { id: 'heavyLaser', kind: 'unit', requirements: [{ id: 'laserTechnology', level: 6 }] }]]);
    const check = key => researchLevelRows(rows, key, tree);
    for (const key of Object.keys(local).filter(key => key.startsWith('gameplay.tech.'))) {
      assert.ok(check(key.split('.').at(-1)).every(row => row.benefits[0]), key);
    }
    const fleets = check('computer_technology');
    assert.equal(fleets[0].benefits[0],local['gameplay.benefit.fleets'] + ' 1');
    assert.equal(fleets[7].benefits[0],local['gameplay.benefit.fleets'] + ' 8');
    assert.equal(fleets[7].changes[0],'+1');
    assert.deepEqual(check('astrophysics')[4].changes,['','+1']);
    assert.ok(check('espionage_technology')[10].benefits[0].includes(local['page.research']));
    const laser = check('laser_technology');
    assert.ok(laser[5].benefits[0].includes('6'));
    assert.ok(laser[6].benefits[0].includes(local['gameplay.research.unlocks']));
    assert.equal(laser[7].benefits[0],local['gameplay.research.no_unlock']);
  }
});

test('locked cards explain each outstanding facility and research level', () => {
  const { requirementList, tips } = page();
  const needs = [{ id: 'researchLab', currentLevel: 1, level: 4, met: false },
    { id: 'laser_technology', currentLevel: 0, level: 2, met: false },
    { id: 'metal_mine', currentLevel: 4, level: 1, met: true }];
  const html = requirementList(needs, { onlyMissing: true });
  assert.equal(html.match(/need-badge/g).length, 1);
  assert.match(html, /Missing requirements.*<bdi>2/);
  assert.match(html, /class="order-caption">Missing requirements<\/span>/);
  assert.doesNotMatch(html, /class="need-level"/);
  assert.equal(tips[0].title, 'Missing requirements');
  assert.equal(tips.length, 1);
  assert.deepEqual(tips[0].rows, [
    ['Research laboratory', '1 → 4', 'warn'], ['Build level 2', 'Levels left · 3'],
    ['Laser technology', '0 → 2', 'warn'], ['Research level 1', 'Levels left · 2']
  ]);
  assert.equal(requirementList([needs[2]], { onlyMissing: true }), '');
});

test('the detail tree lists reached and missing levels without a badge', () => {
  const { prerequisiteTable } = page();
  const table = prerequisiteTable([
    { id: 'researchLab', currentLevel: 3, level: 4, met: false },
    { id: 'metalMine', currentLevel: 9, level: 6, met: true }
  ]);
  assert.match(table, /<table.*Prerequisite.*Current.*Required level/);
  assert.match(table, /research\?for=research_lab/);
  assert.match(table, /Still missing.*3<\/td>\s*<td>4/);
  assert.match(table, /Reached.*9<\/td>\s*<td>6/);
  assert.doesNotMatch(table, /need-badge/);
  assert.doesNotMatch(prerequisiteTable([]), /<table/);
});

test('specs use distinct icons and both directions show the actual ship or defence', () => {
  const { rapidMatchups, statLabel } = page('hash|cruiser:p rocket_launcher:p');
  const icons = new Set();
  const sprite = read('static/icons.svg');
  for (const [field,key] of Object.entries({attack:'spec.attack',shield:'spec.shield',structure:'spec.integrity',hull:'spec.hp',speed:'fleet.speed',cargo:'spec.cargo',fuel:'spec.fuelRate'})) {
    const name = statLabel(field, key).match(/<i ([^>]+)>/)[1];
    assert.ok(sprite.includes(`id="${name}"`));
    icons.add(name);
  }
  assert.equal(icons.size, 7);
  const cruiser = { shipType: 'cruiser', stats: { rapidFire: [{ shipType: 'rocketLauncher', value: 10 }] } };
  const defence = { shipType: 'rocket_launcher', stats: {} };
  assert.match(rapidMatchups(cruiser), /rapid-out[\s\S]*object-rocket_launcher-128.hash.webp/);
  assert.match(rapidMatchups(defence, [cruiser]), /rapid-in[\s\S]*object-cruiser-128.hash.webp/);
});

test('rapid fire shows the chance of another shot from both sides of the matchup', () => {
  const { rapidMatchups } = page();
  const cruiser = { shipType: 'cruiser', stats: { rapidFire: [{ shipType: 'rocketLauncher', value: 10 }] } };
  const launcher = { shipType: 'rocketLauncher', stats: { rapidFire: [] } };
  assert.match(rapidMatchups(cruiser), /Rapid fire against[\s\S]*Rocket launcher.*×10.*90%/);
  assert.match(rapidMatchups(launcher, [cruiser]), /Rapid fire from[\s\S]*Cruiser.*×10.*90%/);
  assert.match(rapidMatchups(launcher, [launcher]), /No rapid fire/);
});
