import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = path => readFileSync(new URL(path, import.meta.url), 'utf8');
const { awardFields, awardChanges, awardEditor } = new Function('registerView','entryName','t',
  read('../../app-web-frontend/src/client/social/badge_art.js') +
  read('../src/client/configuration/achievements.js') +
  'return { awardFields, awardChanges, awardEditor }'
)(() => {}, (_, entry) => entry.code, String);

test('award edits send changed fields only, preserving other locales and leaving rewards alone', () => {
  const de = {name: 'Sonne', description: 'Stern'};
  const entry = {name: 'Sun', description: 'Star', art: 'moonrise', secret: true, threshold: 1,
    translations: {'de-DE': de, 'en-US': {name: 'Sun', description: 'Star'}}};
  const fields = awardFields(entry);
  assert.deepEqual(awardChanges(entry, fields), {});
  assert.deepEqual(awardChanges(entry, {...fields, secret: false, art: null, threshold: 2}),
    {secret: false, art: '', threshold: 2});
  assert.deepEqual(awardChanges(entry, {...fields, 'title-fr-FR': 'Soleil', 'about-fr-FR': 'Étoile'}),
    {translations: {'de-DE': de, 'fr-FR': {name: 'Soleil', description: 'Étoile'}}});
  assert.deepEqual(awardChanges(entry, {...fields, 'title-de-DE': null, 'about-de-DE': null}), {translations: {}});
  assert.equal(new Set(awardEditor().find(f => f.name === 'art').options.map(o => o[0])).size,32);
});
