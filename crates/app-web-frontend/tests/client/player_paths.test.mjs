import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL('../../src/client/' + file, import.meta.url), 'utf8');
const rules = JSON.parse(read('player_paths.json'));
const window = { location: new URL('https://game.test/overview') };
const { expand, clean } = new Function('window', 'playerPathRules', read('player_paths.js') + '\nreturn playerPaths;')(window, rules);

test('all configured player aliases round trip through their actual view', () => {
  for (const [page, pattern] of rules) {
    const sample = pattern.split('/:').map((field, index) => {
      if (!index) return field;
      const [, values] = field.split('=');
      return !values ? String(index) : values === 'key' ? 'ion_cannon' : values.split('|')[0];
    }).join('/');
    const url = expand(sample);
    assert.equal(url.pathname, page, sample);
    assert.equal(clean(url), sample);
    assert.equal(clean(sample), sample);
  }
});

test('legacy links retain the selected object, tab, fragment and unrelated filters', () => {
  for (const [legacy, tidy] of [
    ['/galaxy?at=1%3A2%3A3', '/galaxy/1/2/3'],
    ['/galaxy?galaxy=1&system=40', '/galaxy/1/40'],
    ['/shop?tab=buy', '/shop/buy'],
    ['/research?for=combustion_drive', '/research/tree/combustion_drive'],
    ['/moons?tab=gate&moon=13&planet=22#focus', '/moons/13/gate?planet=22#focus'],
    ['/players?id=63', '/player/63'],
    ['/reports?spy=14', '/reports/spy/14'],
    ['/matrix-shop?kind=theme', '/matrix-shop/category/theme'],
    ['/leaderboard?board=global&category=research&page=3', '/leaderboard/global/research/3']
  ]) {
    assert.equal(clean(legacy), tidy);
    const original = new URL(legacy, window.location);
    const result = expand(tidy);
    assert.equal(result.pathname, original.pathname);
    assert.equal(result.hash, original.hash);
    assert.deepEqual(Object.fromEntries(result.searchParams), Object.fromEntries(original.searchParams));
  }
});

test('auth, APIs, free text, invalid paths, external URLs and offline demo stay untouched', () => {
  for (const path of ['/login?next=%2Fplayers', '/api/players?id=1', '/players?id=0', '/shop?order=123',
    '/messages?to=Nina', '/shop?tab=wrong', '/research?for=..%2F..', 'https://other.test/shop?tab=buy']) {
    assert.equal(clean(path), path);
  }
  for (const path of ['/player/0', '/galaxy/1/2/5/6', '/shop/unknown', '/research/tree/a%2Fb', '/alliance/manage']) {
    assert.equal(expand(path).pathname, path);
  }
  window.practiceLocation = window.location;
  try { assert.equal(clean('/players?id=5'), '/players?id=5'); }
  finally { delete window.practiceLocation; }
});
