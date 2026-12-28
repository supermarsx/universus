import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';

const read = (file) => readFileSync(new URL(file, import.meta.url), 'utf8');

test('each seeded achievement has its own tile and a hidden goal stays hidden', () => {
  const script = read('../../src/client/social/badge_art.js');
  const picture = new Function('icon', script + 'return goalPicture;')((name) => name);
  const seed = read('../../../../database/sql/steps/161_achievements.sql').split('CREATE TEMPORARY TABLE catalogue_entry')[1].split(') AS entry')[0];
  const codes = [...seed.matchAll(/^\s*\('([a-z_]+)',/gm)].map((match) => match[1]);
  assert.equal(codes.length, 32);
  const badge = new Function(script + 'return badgePicture;')();
  const awards = [...seed.matchAll(/\('([a-z_]+)',[^\n]*\n[^\n]*, '([a-z_]+)'\)/g)];
  assert.equal(awards.length, 16);
  const medals = awards.map(([, , code]) => badge({ code }));
  assert.equal(new Set(medals).size, 16);
  for (const medal of medals) assert.match(medal, /service-pin/);
  assert.match(badge({ code: 'career_arsenal_4' }), /career-pin col-0 row-1/);
  assert.equal(badge({ code: 'career_architect_3' }), picture({ code: 'architect' }));
  const tiles = codes.map((code) => picture({ code }));
  assert.equal(new Set(tiles).size, codes.length);
  for (const tile of tiles) assert.match(tile, /sheet-[ab] col-[0-3] row-[0-3]/);
  assert.match(picture({}), /lock/);
  assert.match(picture({ code: 'custom' }), /sheet-b col-3 row-3/);
});

test('static memory hits are version-specific and never trap explicit updates or game actions', async () => {
  const events = {};
  const worker = { location: { origin: 'https://game.test' }, addEventListener(name, act) { events[name] = act; } };
  const old = 'https://game.test/static/fleet-960.aaaa.webp';
  const caches = { match: async (req) => req.url === old ? 'old image' : undefined };
  new Function('self', 'BUILD', 'caches', 'fetch', read('../../src/client/worker.js'))(worker, 'v1', caches, async () => ({ ok: false, value: 'network' }));
  function hit(url, cache = 'default', method = 'GET') {
    let reply;
    events.fetch({ request: { method, url, cache }, respondWith(value) { reply = value; } });
    return reply;
  }
  assert.equal(await hit(old), 'old image');
  assert.equal((await hit(old.replace('aaaa', 'bbbb'))).value, 'network');
  for (const mode of ['reload', 'no-store', 'no-cache']) assert.equal(hit(old, mode), undefined);
  assert.equal(hit(old, 'default', 'POST'), undefined);
  assert.equal(hit('https://game.test/game-api/planets'), undefined);
});

test('First Signal uses one full image across the shop, player profile and standalone staff badge', () => {
  const script = read('../../src/client/social/badge_art.js');
  const code = 'signal-badge';
  const staff = new Function(script + 'return badgePicture;')();
  const { shopArt, badgePicture } = new Function(read('../../src/client/commerce/shared.js') +
    script + 'return {shopArt,badgePicture};')();
  assert.equal(staff({code}), badgePicture({code}));
  for (const html of [staff({code}), shopArt(code, 'cosmetic'), shopArt(code)]) {
    assert.match(html, /first-signal/);
    assert.doesNotMatch(html, /shop-pins|shop-[xy]\d|col-|row-|sheet-/);
  }
  assert.match(shopArt('matrix-badge'), /shop-pins shop-x0 shop-y2/);
  assert.match(shopArt('im-rich-badge'), /shop-pins shop-x1 shop-y3/);
  const css = read('../../src/styles/components.css');
  assert.match(css, /\.goal-picture\.first-signal, \.shop-art\.first-signal\s*\{\s*background:[^;]*url\(static:first-signal\.webp\) center \/ contain no-repeat/);
  for (const file of ['../../src/static_files.rs', '../../../app-admin-web/src/assets.rs']) {
    assert.match(read(file), /art\/first-signal\.webp/);
  }
});
