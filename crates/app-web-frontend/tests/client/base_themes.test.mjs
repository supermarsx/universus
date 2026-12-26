import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');

test('free palettes keep their original dark keys and offer paired light choices in all languages', () => {
  const bases = ['command', 'polar', 'ember', 'verdant'];
  const themes = bases.flatMap(base => [base, base + '-light']).map(key => ({ key, style: key, owned: false }));
  const make = new Function('t', 'registerView', 'escapeHtml', read('src/client/account/look.js') + '\nreturn themePicker;');
  for (const locale of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const texts = JSON.parse(read('locales/' + locale + '/account.json'));
    const picker = make(key => texts[key], () => {}, String);
    for (const choice of themes) {
      const html = picker({ themes, themeKey: choice.key });
      assert.equal(html.match(/type="radio"/g).length, 8);
      assert.equal(html.match(/ checked/g).length, 1);
      assert.ok(html.includes('value="' + choice.key + '" aria-labelledby="family-' + choice.key.split('-')[0]));
      assert.doesNotMatch(html, /undefined/);
      assert.equal(html.match(/class="theme-family"/g).length, 4);
    }
  }
});
