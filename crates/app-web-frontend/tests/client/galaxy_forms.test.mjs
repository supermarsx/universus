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
    assert.equal(galaxyForm(i + 1), shape);
    const points = galaxySystems(1, shape, 499);
    assert.deepEqual(points, galaxySystems(1, shape, 499));
    assert.notDeepEqual(points, galaxySystems(2, shape, 499));
    assert.equal(new Set(points.map(p => [p.x,p.y].join())).size, 499);
    assert.ok(points.every(p => Math.hypot(p.x,p.y) <= 1.000001));
    layouts.add(JSON.stringify(points));
  }
  assert.equal(layouts.size, 9);
  assert.equal(galaxyForm(10), galaxyForm(1));
});
