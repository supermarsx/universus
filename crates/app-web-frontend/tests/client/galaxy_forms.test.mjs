import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const src = readFileSync(new URL('../../src/client/gameplay/galaxy.js', import.meta.url), 'utf8');
const { forms, galaxyForm, galaxySystems } = new Function(
  src.slice(src.indexOf('  const GALAXY_FORMS'), src.indexOf('  function galaxyPage')) +
  src.slice(src.indexOf('  function steadyChance'), src.indexOf('  /** The dust')) +
  'return { forms: GALAXY_FORMS, galaxyForm, galaxySystems }'
)();

test('map shapes keep distinct, stable system targets within the canvas', () => {
  const layouts = new Set();
  for (const [i, shape] of forms.entries()) {
    assert.equal(galaxyForm(i + 1, 2, shape), shape);
    const points = galaxySystems(1, shape, 499);
    assert.deepEqual(points, galaxySystems(1, shape, 499));
    assert.notDeepEqual(points, galaxySystems(2, shape, 499));
    assert.equal(new Set(points.map(p => [p.x,p.y].join())).size, 499);
    assert.ok(points.every(p => Math.hypot(p.x,p.y) <= 1.000001));
    layouts.add(JSON.stringify(points));
  }
  assert.equal(layouts.size, 9);
  assert.equal(galaxyForm(10), 'flocculent');
  assert.equal(galaxyForm(1, 5, 'bad'), 'flocculent');
  assert.doesNotMatch(src, /galaxy-shape|gameplay\.galaxy\.form\./);
});

test('observed maps are repeatable and vary across universes with the intended frequencies', () => {
  const counts = Object.fromEntries(forms.map(key => [key, 0]));
  const total = 100000;
  for (let i = 1; i <= total; ++i) {
    const shape = galaxyForm(1, i, 'observed');
    assert.equal(shape, galaxyForm(1, i, 'observed'));
    counts[shape]++;
  }
  assert.ok(forms.every(key => counts[key] > 0));
  assert.ok(Math.abs(counts.barred / total - 1162 / 5836) < .005);
  assert.ok(Math.abs(counts.irregular / total - 2440 / 5836) < .005);
  assert.ok(counts.polar < 50);
});
