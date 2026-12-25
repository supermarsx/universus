// The type of a planet: named and described in every language, and always the
// one that the server says. Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const LANGUAGES = ['en-US', 'pt-PT', 'es-ES', 'fr-FR', 'de-DE', 'it-IT'];
const textsOf = (language) => JSON.parse(read(`locales/${language}/gameplay.json`));
/** The keys of the server, from the program that also chooses the picture. */
const KINDS = [...read('../game-planet-visuals/src/kind.rs').matchAll(/Self::\w+ => "(\w+)"/g)].map(([, key]) => key);

const source = read('src/client/components.js').match(/const worldName = [\s\S]*?\n {2}\}\);\n/)?.[0] ?? assert.fail('worldName is gone');
const helpers = (texts) => new Function('t', 'tipText', `${source}\nreturn { worldName, worldTip, worldCard };`)((key) => texts[key] ?? assert.fail(key), (text) => (text ? ` data-tip="${text}"` : ''));

test('every type has a name of its own and a description in every language (IMG-037)', () => {
  assert.equal(KINDS.length, 18);
  for (const language of LANGUAGES) {
    const texts = textsOf(language);
    const { worldName, worldCard } = helpers(texts);
    const names = KINDS.map((worldKind) => worldName({ worldKind }));
    assert.equal(new Set(names).size, KINDS.length, `${language}: ${names}`);
    for (const worldKind of KINDS) {
      const card = worldCard({ worldKind });
      assert.ok(card.title && card.text.length > 20, `${language} ${worldKind}`);
      assert.equal(card.note, worldKind === 'moon' ? '' : texts['gameplay.overview.type_note'], 'it is said that the type is only for looks');
    }
    const known = Object.keys(texts).filter((key) => /^gameplay\.world(_about)?\./.test(key));
    assert.equal(known.length, 2 * KINDS.length, `${language}: no text is left over`);
  }
  // A name taken over from English would be a word that was forgotten.
  const english = helpers(textsOf('en-US'));
  for (const language of LANGUAGES.slice(1)) {
    const own = helpers(textsOf(language));
    for (const worldKind of KINDS) assert.notEqual(own.worldName({ worldKind }), english.worldName({ worldKind }), `${language} ${worldKind}`);
  }
});

test('a place without a type says nothing, and no script works one out itself (IMG-037)', () => {
  const { worldName, worldTip } = helpers(textsOf('en-US'));
  assert.equal(worldName(null), '');
  assert.equal(worldTip({ planetType: 'ocean' }), '', 'only what the server calls it counts');
  assert.equal(worldTip({ worldKind: 'ocean' }), ' data-tip="Ocean world"');
  for (const file of readdirSync(new URL('../../src/client/', import.meta.url), { recursive: true })) {
    if (!String(file).endsWith('.js')) continue;
    const script = read(`src/client/${String(file).replaceAll('\\', '/')}`);
    assert.doesNotMatch(script, /visualArchetype/, String(file));
    if (!String(file).endsWith('components.js')) assert.doesNotMatch(script, /gameplay\.world[._]/, String(file));
  }
});

test('the type is the first fact of the overview', () => {
  const facts = read('src/client/gameplay/overview.js').match(/const facts = \[\s*(.*)\n/)[1];
  assert.match(facts, /t\('gameplay\.overview\.type'\), worldName\(planet\), worldCard\(planet\)/);
});
