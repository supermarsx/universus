// The simulator deliberately omits catalogue animation frames. Use the actual
// portrait registry and icons, including artillery with a second idle frame.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');
const files = readdirSync(new URL('../../static/objects/', import.meta.url));
const symbols = read('static/icons.svg');
const names = files.filter(name => name.endsWith('-128.webp')).map(file => file.slice(0, -9));
const registry = 'ab0123|' + names.map(key => key + (names.includes(key + '_night') ? ':n' : ':p')).join(' ');

function fixture(images = true) {
  const sources = ['components', 'gameplay/shared', 'gameplay/simulator_images', 'gameplay/simulator'];
  if (images) sources.push('gameplay/art', 'commerce/shared');
  const code = sources.map(path => read('src/client/' + path + '.js')).join('\n').replace('@objects@', registry);
  const scope = {
    document: { addEventListener() {} }, window: {}, numeric: Number, language: 'en-US',
    escapeHtml: String, meta: () => 'icons.svg', t: String, pretty: String, texts: {}
  };
  return new Function(...Object.keys(scope), code + '\nreturn { simulatorImage, unitsFor, COMBAT_LEVELS };')(...Object.values(scope));
}

test('every simulator unit and technology has one static responsive portrait and an icon underneath', () => {
  const { simulatorImage, unitsFor, COMBAT_LEVELS } = fixture();
  const units = unitsFor('defenders', 0);
  assert.equal(new Set(units).size, 25);
  for (const key of [...units, ...Object.values(COMBAT_LEVELS)]) {
    const html = simulatorImage(key);
    assert.match(html, /^<span class="simulator-image" aria-hidden="true">/);
    assert.equal(html.match(/<img /g)?.length, 1, key);
    assert.match(html, /alt="" width="64" height="64" loading="lazy" decoding="async" data-picture/);
    assert.doesNotMatch(html, /data-art|data-catalogue|rest-frame|_idle/);
    const symbol = html.match(/icons\.svg#([^"]+)/)?.[1];
    assert.ok(symbol && symbols.includes('id="' + symbol + '"'), key);
    for (const width of [128, 256, 512]) {
      assert.ok(html.includes('/static/object-' + key + '-' + width + '.ab0123.webp'), key);
      assert.ok(files.includes(key + '-' + width + '.webp'), key);
    }
  }
});

test('outcome, loot, debris and moon use themed photographs and officers use their own shop tiles', () => {
  const { simulatorImage } = fixture();
  for (const [label, photo] of Object.entries({
    attacker: 'battleship', defender: 'large_shield_dome', draw: 'weapons_technology',
    loot: 'large_cargo', debris: 'recycler', moon: 'lunar_base',
    metal: 'metal', crystal: 'crystal', deuterium: 'deuterium'
  })) assert.ok(simulatorImage(label).includes('object-' + photo + '-128.ab0123.webp'), label);
  for (const key of ['admiral', 'engineer', 'protection']) assert.match(simulatorImage(key), /shop-premium/);
});

test('simulator remains usable with no artwork registry and never interpolates invalid icon keys', () => {
  const { simulatorImage } = fixture(false);
  assert.match(simulatorImage('cruiser'), /icons\.svg#u-cruiser/);
  assert.match(simulatorImage('armour'), /icons\.svg#t-armour_technology/);
  assert.match(simulatorImage('admiral'), /icons\.svg#o-admiral/);
  assert.doesNotMatch(simulatorImage('"><script>'), /<script>|<img/);
});
