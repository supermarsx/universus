import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'shell', 'components', 'account', 'quick_start'].map(name => read('src/styles/' + name + '.css')).join('\n');
const code = read('src/client/quick_start.js');

async function mount(page, lang, options) {
  const texts = Object.assign({}, ...['shell', 'gameplay'].map(name => JSON.parse(read('locales/' + lang + '/' + name + '.json'))));
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width,initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div id="colony-switcher" style="height:48px"><button class="colony-button">Earth</button></div><div id="resource-bar"><span data-resource="energy">100</span></div><button aria-controls="account-menu">Account</button><nav class="rail"><a class="nav-link" href="/buildings">Buildings</a></nav><button id="menu-button">Menu</button><div data-tour-settings hidden><button data-tour-replay>Replay</button></div>';
    const $ = (s, r=document) => r.querySelector(s), $$ = s => Array.from(document.querySelectorAll(s));
    const meta = () => window.staff || '', sameSession = () => true;
    const words = ${JSON.stringify(texts)}, escapeHtml = String;
    const t = (k, values={}) => words[k].replace(/\\{(\\w+)\\}/g, (_, key) => values[key]);
    window.orders = []; window.visits = [];
    const send = async (...args) => orders.push(args), openPage = path => visits.push(path);
    ${code}
    quickStart.settings($('[data-tour-settings]'));
    window.config = quickStart.configure;
    config(${JSON.stringify(options)});
  })()`);
}

test('first login tour spotlights the actual interface, skips once and replays on request', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  for (const [width, lang] of [[320, 'de-DE'], [1240, 'en-US']]) {
    const page = await chrome.tab();
    await page.size(width, 720, true);
    await mount(page, lang, {enabled:true,automatic:true,seen:false});
    assert(await page.until('document.activeElement.id === "tour-title"'));
    assert.equal(await page.js('innerWidth'), width);
    const spotlight = 'document.querySelector(".tour-focus").getBoundingClientRect()';
    assert(await page.js(spotlight + '.width > 0'), await page.js(`JSON.stringify([innerWidth,innerHeight,...['.colony-button','.tour-body','.tour-focus'].map(s=>document.querySelector(s).getBoundingClientRect())])`));
    await page.click('[data-next]');
    assert.equal(await page.js('document.querySelector("progress").value'), 2);
    await page.click('[data-back]');
    assert.equal(await page.js('document.querySelector("progress").value'), 1);
    await page.click('[data-skip]');
    assert(await page.until('orders.length === 1'));
    assert.deepEqual(await page.js('orders'), [['/api/users/me/quick-start', {}]]);
    await page.click('[data-tour-replay]');
    for (let step = 1; step <= 9; step++) {
      assert(await page.js(`document.querySelector('progress').value === ${step} && document.querySelector('#tour-copy').textContent.length > 10 &&
        [...document.querySelectorAll('.tour-body, .tour-body button:not([hidden])')].every(node => {
          const r = node.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight;
        })`), lang + ' step ' + step);
      await page.click('[data-next]');
    }
    assert(await page.until('!document.querySelector("dialog")'));
    await page.click('[data-tour-replay]');
    await page.key('Escape');
    assert(await page.until('document.activeElement.hasAttribute("data-tour-replay")'));
    assert.deepEqual(await page.js('visits'), []);
    assert.equal(await page.js('orders.length'), 1);
  }
});

test('disabled and staff sessions are excluded, manual tours open only requested pages', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await mount(page, 'fr-FR', {enabled:false,automatic:true,seen:false});
  assert(await page.js('document.querySelector("[data-tour-settings]").hidden'));
  await page.js('window.staff = true, config({enabled:true,automatic:true,seen:false}), window.staff = false');
  assert(await page.js('document.querySelector("[data-tour-settings]").hidden'));
  await page.js('config({enabled:true,automatic:false,seen:false})');
  assert(await page.js('!document.querySelector("dialog")'));
  await page.click('[data-tour-replay]');
  for (let i=0; i<3; i++) await page.click('[data-next]');
  await page.click('[data-explore]');
  assert(await page.until('visits.length === 1'));
  assert.deepEqual(await page.js('visits'), ['/buildings']);
  assert.equal(await page.js('orders.length'), 1);
});
