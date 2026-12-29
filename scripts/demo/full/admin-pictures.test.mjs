import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { adminPictures } from './admin.mjs';

test('staff demo exports real portraits for every queue and no bare filename suffix', () => {
  const files = adminPictures();
  for (const name of ['metal', 'metal_mine', 'armour_technology', 'cruiser', 'rocket_launcher', 'interplanetary_missile']) {
    assert.ok(files.includes(name + '-128.webp'), name);
  }
  for (const file of files.filter(name => name.endsWith('-128.webp'))) {
    assert.ok(existsSync(new URL('../../../crates/app-web-frontend/static/objects/' + file, import.meta.url)), file);
  }
});
