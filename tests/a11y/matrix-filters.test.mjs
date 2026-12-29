import { withFonts } from '../browser-fonts.mjs';
import { test } from 'node:test';
import { createServer } from 'node:http';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = path => readFileSync(new URL('../../crates/app-web-frontend/' + path, import.meta.url));
const css = withFonts(['tokens', 'base', 'components', 'gameplay', 'social']
  .map(name => read('src/styles/' + name + '.css')).join('\n'));
const matrix = read('src/client/commerce/matrix-shop.js').toString();
const translations = Object.fromEntries(['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']
  .map(name => [name, JSON.parse(read('locales/' + name + '/commerce.json'))]));

test('Matrix filters align counts, wrap localized names and preserve independent selections', async t => {
  const server = createServer((_, res) => {
    res.setHeader('content-type', 'text/html');
    res.end('<!doctype html><title>Matrix</title>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.go('http://127.0.0.1:' + server.address().port + '/matrix-shop');
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $ = (s, root = document) => root.querySelector(s), $$ = (s, root = document) => [...root.querySelectorAll(s)];
    const texts = ${JSON.stringify(translations)};
    let locale;
    const named = key => texts[locale][key], t = named, escapeHtml = String, formatNumber = String;
    const playerPathRules = ${read('src/client/player_paths.json')};
    ${read('src/client/player_paths.js')}
    const query = () => playerPaths.expand().searchParams;
    ${matrix}
    const items = COSMETIC_KINDS.flatMap((kind, n) =>
      Array.from({length: n === 2 ? 30 : n + 1}, (_, i) => ({kind, code:kind+i})));
    window.showFilters = lang => {
      locale = document.documentElement.lang = lang;
      document.body.innerHTML = '<main data-view="matrix-shop" style="padding:1rem"><section id="panel-cosmetics">' +
        categoryPicker(items, 'cosmetics') + '</section><section id="panel-mine">' +
        categoryPicker(items.slice(0, 3), 'mine') + '</section></main>';
      wireCategories(document, 'cosmetics', items);
      wireCategories(document, 'mine', items.slice(0, 3));
    };
  })()`);
  for (const width of [320, 570, 1024]) {
    await page.size(width, 640);
    for (const lang of Object.keys(translations)) {
      await page.js(`showFilters('${lang}'), document.fonts.ready.then(() => true)`);
      assert(await page.js(`document.documentElement.scrollWidth <= innerWidth &&
        [...document.querySelectorAll('.matrix-filter')].every(button => {
          const label = button.firstElementChild, count = button.lastElementChild;
          return label.scrollWidth <= label.clientWidth + 1 && count.getBoundingClientRect().right <= button.getBoundingClientRect().right
            && getComputedStyle(button).backgroundImage === 'none' && button.offsetHeight >= 36;
        })`), lang + ' at ' + width);
      if (process.env.MATRIX_FILTER_SHOT && (lang === 'en-US' || lang === 'de-DE')) {
        writeFileSync(process.env.MATRIX_FILTER_SHOT + '-' + width + '-' + lang + '.png', Buffer.from((await page.cdp('Page.captureScreenshot')).data, 'base64'));
      }
    }
  }
  await page.js('document.querySelector("#panel-cosmetics [data-kind=avatar]").focus()');
  await page.key('Enter');
  const selected = '[...document.querySelectorAll(".matrix-filter[aria-pressed=true]")].map(b=>b.dataset.kind)';
  assert.deepEqual(await page.js(selected), ['avatar','all']);
  assert.equal(await page.js('document.activeElement.lastElementChild.textContent'), '30');
  assert.equal(await page.js('getComputedStyle(document.activeElement).outlineStyle'), 'solid');
  await page.click('#panel-mine [data-kind=building_skin]');
  assert.deepEqual(await page.js(selected), ['avatar','building_skin']);
  assert.deepEqual(await page.js('Object.fromEntries(new URLSearchParams(location.search))'), {kind:'avatar',collection:'building_skin'});
  assert.deepEqual(page.errors, []);
});
