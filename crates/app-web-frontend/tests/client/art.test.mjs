// The pictures of ships and buildings in src/client/gameplay/art.js: the right
// stage, light and ground, and a line icon where there is no picture.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const source = readFileSync(fileURLToPath(new URL('../../src/client/gameplay/art.js', import.meta.url)), 'utf8');
const KNOWN = '00c0ffee|cruiser:p gauss_cannon:l ground_desert:l ground_green:l ground_ice:l ground_moon:l ground_orbit:l layer-cruiser:l174 layer-weld-day:p9 lunar_base:s shipyard:s space_dock:s';

function made(known = KNOWN) {
  const numeric = (value) => Number(value) || 0;
  return new Function('numeric', `${source.replace('@objects@', known)} return art;`)(numeric);
}
const files = (html) => [...html.matchAll(/src="\/static\/object-([^."]+)\.00c0ffee\.webp"/g)].map(([, name]) => name);

test('one local clock follows the selected colony or moon and manual overrides', () => {
  let now = 0;
  const callbacks = {};
  const dataset = {};
  const document = { documentElement: { dataset }, querySelectorAll: () => [], addEventListener(name, call) { callbacks[name] = call; } };
  const timers = new Set();
  const window = { setTimeout(call) { timers.add(call); return call; }, clearTimeout(call) { timers.delete(call); } };
  const colony = {};
  const leaves = [];
  const files = ['daytime.js', 'gameplay/catalogue_light.js'].map((name) =>
    readFileSync(new URL('../../src/client/' + name, import.meta.url), 'utf8'));
  const context = { document, window, colony, serverNow: () => now, numeric: Number, whenLeft: (_, stop) => leaves.push(stop) };
  const { art, daytime, catalogueLight } = new Function(...Object.keys(context),
    source.replace('@objects@', '00c0ffee|lunar_base:n') + files.join('\n') + '\nreturn { art, daytime, catalogueLight };')(...Object.values(context));
  const place = (offsetSeconds) => ({ day: { lengthSeconds: 1000, offsetSeconds } });
  const select = (planet) => { colony.current = planet; callbacks['universus:colony']({ detail: planet }); };
  select(place(100));
  assert.equal(dataset.catalogueLight, 'day');
  now = 410000;
  [...timers][0]();
  assert.equal(dataset.catalogueLight, 'dusk');
  const root = { isConnected: true };
  catalogueLight(root, place(300));
  assert.equal(dataset.catalogueLight, 'night');
  assert.match(art.html('lunar_base'), /lunar_base_night-256/);
  catalogueLight(root, place(600));
  assert.equal(dataset.catalogueLight, 'dawn');
  select(place(100));
  assert.equal(dataset.catalogueLight, 'dawn');
  assert.equal(leaves.length, 1);
  daytime.choose('night');
  assert.equal(dataset.catalogueLight, 'night');
  leaves[0]();
  assert.equal(dataset.catalogueLight, 'night');
  daytime.choose('auto');
  assert.equal(dataset.catalogueLight, 'dusk');
  assert.doesNotMatch(art.html('lunar_base'), /_night/);
  assert.equal(timers.size, 1);
});

test('all building portraits switch in place with responsive sources and warm only visible artwork', () => {
  const symbols = readFileSync(new URL('../../static/icons.svg', import.meta.url), 'utf8');
  const buildings = [...symbols.matchAll(/<symbol id="b-([a-z_]+)"/g)].map((match) => match[1]);
  assert.equal(buildings.length, 19);
  const known = KNOWN.split('|')[0] + '|cruiser:p ' + buildings.map((key) => key + ':n').join(' ');
  const images = [];
  const frames = buildings.map((key, index) => {
    const img = {
      sizes: index ? '360px' : '64px', naturalWidth: 128,
      getAttribute: () => index ? '360' : '64', classList: { remove() {} },
      getBoundingClientRect: () => ({ top: index * 400, bottom: index * 400 + 200, width: 200 })
    };
    return { dataset: { art: key, portraitLight: 'day' }, querySelector: () => img, img };
  });
  const context = {
    numeric: Number, window: { innerHeight: 700 }, document: { querySelectorAll: () => frames },
    navigator: { connection: {} }, Image: class { constructor() { images.push(this); } }
  };
  const art = new Function(...Object.keys(context), source.replace('@objects@', known) + '\nreturn art;')(...Object.values(context));
  art.illuminate({ part: 'dusk', night: .1 });
  assert.equal(images.length, 2);
  assert.match(images[0].srcset, /metal_mine_night-128/);
  assert.equal(images[0].sizes, '64px');
  art.illuminate({ part: 'dusk', night: .51 });
  for (const { img, dataset } of frames) {
    const key = dataset.art;
    assert.equal(dataset.portraitLight, 'night');
    assert.equal(img.src, `/static/object-${key}_night-${img.sizes === '64px' ? 128 : 256}.00c0ffee.webp`);
    for (const size of [128, 256, 512]) assert.ok(img.srcset.includes(`${key}_night-${size}.00c0ffee.webp ${size}w`));
    assert.deepEqual(files(art.html(key, { size: 320 })), [key + '_night-256']);
  }
  assert.deepEqual(files(art.html('cruiser')), ['cruiser-256']);
  context.navigator.connection.saveData = true;
  art.illuminate({ part: 'dawn', night: .95 });
  assert.equal(images.length, 2);
  art.illuminate({ part: 'dawn', night: .5 });
  for (const { img, dataset } of frames) {
    assert.equal(dataset.portraitLight, 'day');
    assert.doesNotMatch(img.src + img.srcset, /_night/);
  }
});

test('a building lies over the ground of its planet, both in the same light', () => {
  const art = made();
  const planet = { planetType: 'ocean' };
  assert.deepEqual(files(art.html('shipyard', { level: 7, place: planet })), ['ground_green-day-256', 'shipyard-2-day-256']);
  assert.deepEqual(files(art.html('shipyard', { level: 30, place: planet, light: 'night' })), ['ground_green-night-256', 'shipyard-3-night-256']);
  assert.deepEqual(files(art.html('gauss_cannon', { place: { planetType: 'desert' } })), ['ground_desert-day-256', 'gauss_cannon-day-256']);
});

test('the three stages begin at the levels 1, 5 and 15', () => {
  const { stageOf } = made();
  assert.deepEqual([0, 1, 4, 5, 14, 15, 40].map(stageOf), [1, 1, 1, 2, 2, 3, 3]);
});

test('moon buildings stand on a moon and the dock is in orbit', () => {
  const art = made();
  assert.equal(art.groundOf('lunar_base', null), 'ground_moon');
  assert.equal(art.groundOf('robotics_factory', { isMoon: true }), 'ground_moon');
  assert.equal(art.groundOf('space_dock', { planetType: 'lava' }), 'ground_orbit');
});

test('every family of planets has a ground', () => {
  const art = made();
  const sql = readFileSync(fileURLToPath(new URL('../../../../database/sql/steps/124_planet_traits.sql', import.meta.url)), 'utf8');
  const families = new Set([...sql.matchAll(/\(\d+, \d+, '[a-z-]+', '([a-z-]+)', \d+\)/g)].map(([, family]) => family));
  assert.equal(families.size, 14);
  const grounds = readFileSync(fileURLToPath(new URL('../../src/client/gameplay/art.js', import.meta.url)), 'utf8').match(/const GROUNDS = \{[\s\S]*?\};/)[0];
  for (const family of families) {
    assert.match(grounds, new RegExp(`(^|[\\s'])${family}'?: '`, 'm'), family);
    assert.match(art.groundOf('shipyard', { planetType: family }), /^ground_(desert|green|ice|rock|lava)$/);
  }
});

test('without a picture there is nothing, so the page keeps its icon', () => {
  assert.equal(made().html('unknown_ship'), '');
  assert.equal(made('@objects@').html('cruiser'), '');
  assert.equal(made('00c0ffee|').html('cruiser'), '');
});

test('up to 48 pixels the icon is shown, never the large picture made small', () => {
  const art = made();
  for (const size of [20, 40, 48]) assert.equal(art.html('cruiser', { size }), '', `${size}`);
  assert.notEqual(art.html('cruiser', { size: 49 }), '');
});

test('sprites have an address only if they were drawn', () => {
  const art = made();
  assert.equal(art.url('layer-cruiser-night'), '/static/object-layer-cruiser-night.00c0ffee.webp');
  assert.equal(art.url('layer-weld-day'), '/static/object-layer-weld-day.00c0ffee.webp');
  assert.equal(art.url('layer-weld-day', 2), '/static/object-layer-weld-day-2x.00c0ffee.webp');
  assert.equal(art.url('layer-weld-night'), '');
  assert.equal(art.url('layer-frigate-day'), '');
  assert.deepEqual(['cruiser', 'weld', 'frigate'].map(art.metres), [174, 9, 0]);
});

test('a picture is decoration, has its size, loads late and is always the same text', () => {
  const art = made();
  const html = art.html('cruiser', { size: 64 });
  assert.equal(html, art.html('cruiser', { size: 64 }));
  assert.match(html, /alt="" width="64" height="64" loading="lazy"/);
  for (const width of [128, 256, 512]) {
    assert.ok(html.includes(`cruiser-${width}.00c0ffee.webp ${width}w`), `${width}`);
    assert.ok(art.html('cruiser').includes(`cruiser-${width}.00c0ffee.webp ${width}w`), `${width}`);
  }
  assert.doesNotMatch(html, /style=/);
});

test('firing portraits pair with the right rest exposure when available', () => {
  for (const [weapon, idle] of Object.entries({
    heavy_laser: 'heavy_idle', light_laser: 'laser_idle', ion_cannon: 'ion_idle',
    plasma_turret: 'plasma_idle', gauss_cannon: 'gauss_idle'
  })) {
    const catalog = '00c0ffee|' + weapon + ':p';
    const art = made(catalog + ' ' + idle + ':p');
    assert.deepEqual(files(art.html(weapon)), [weapon + '-256', idle + '-256']);
    assert.deepEqual(files(made(catalog).html(weapon)), [weapon + '-256']);
    assert.equal(art.html(weapon, { size: 32 }), '');
  }
});

test('only the five resource icons use the small WebP portraits', () => {
  const keys = ['metal', 'crystal', 'deuterium', 'energy', 'dark_matter'];
  const art = made(KNOWN + ' ' + keys.map((key) => key + ':p').join(' '));
  for (const key of keys) {
    const name = key === 'dark_matter' ? 'darkMatter' : key;
    assert.equal(art.resourceUrl(name), '/static/object-' + key + '-128.00c0ffee.webp');
    assert.equal(made().resourceUrl(name), '');
  }
  for (const name of ['shipyard', 'cruiser', 'warning', 'menu']) assert.equal(art.resourceUrl(name), '');
});
