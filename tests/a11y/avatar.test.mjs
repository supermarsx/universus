import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';
import { withFonts } from '../browser-fonts.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens', 'base', 'components', 'shell', 'gameplay', 'account', 'shop_art', 'social'].map(name => read('src/styles/' + name + '.css')).join('\n'));
const scripts = ['shell', 'social/shared', 'social/leaderboard', 'commerce/shared', 'commerce/matrix-shop', 'account/profile']
  .map(name => read('src/client/' + name + '.js')).join('\n');
const components = read('src/client/components.js');
const confirm = components.slice(components.indexOf('  function confirmAction('), components.indexOf('  const NOTICE_ICONS'));
const texts = Object.assign({}, ...['social', 'shell', 'commerce'].map(area => JSON.parse(read('locales/en-US/' + area + '.json'))));

test('account, navigation and ranking pictures match, with a separate purchase and equip decision', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(320, 720);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<button aria-controls="account-menu" class="tool"></button><div class="panel" id="pictures"></div><div id="ranking"></div>';
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const texts = ${JSON.stringify(texts)}, t = key => texts[key] || key, formatNumber = String, id = String;
    const named = (key, name) => texts[key] || name, escapeHtml = String, numeric = Number, statusChip = String;
    const registerView = () => {}, registerTip = () => {}, notify = () => {}, withButtonLock = (_, task) => task(), icon = () => '<i></i>';
    const playerName = String, moment = String, language = 'en-US';
    const item = {code:'uwu-avatar', kind:'avatar', rarity:'rare', price:500, worn:false};
    window.calls = [];
    const inventory = [item];
    const captureApi = async path => ({ok:true, value:inventory});
    const send = async (path, body) => { calls.push({path,body}); if (!path.endsWith('purchases')) item.worn = !!body.cosmetic; };
    const feedback = () => {}, validateForm = () => true, openDialog = dialog => dialog.showModal();
    const jsonBody = JSON.stringify;
    const tClose = e => { if (e.target.matches('[data-close]')) e.target.closest('dialog').close(); };
    document.addEventListener('click', tClose);
    ${confirm}
    ${scripts}
    const show = () => loadAccountAvatars($('#pictures'));
    window.expandChoices = () => {
      inventory.push({...item, code:'space-mate-avatar', worn:false}, {...item, code:'programmer-socks-avatar', worn:false}, {...item,kind:'badge'});
      Object.assign(item, {stockLimit:20, stockRemaining:0});
      inventory[1] = {...inventory[1], stockLimit:10, stockRemaining:4};
      return show();
    };
    await show();
    shell.refresh = () => {};
    window.buy = () => openCosmetic({...item, stockRemaining:4}, 1000, {sign: body => body, done() {}}, show);
    $('#ranking').innerHTML = ['global', 'players'].map(kind => rankColumns(kind)[kind === 'global' ? 1 : 0].html({id: 1, name: 'Test', rank: 1, avatar: item.code})).join('');
  })()`);
  const count = selector => page.js('document.querySelectorAll(' + JSON.stringify(selector + ' .shop-legends.shop-x0.shop-y1') + ').length');
  assert.equal(await count('#ranking'), 2);
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  await page.click('[data-wear]');
  assert.equal(await count('button[aria-controls="account-menu"]'), 1);
  assert.equal(await count('.account-portrait'), 1);
  await page.js('expandChoices()');
  assert.deepEqual(await page.js(`[...document.querySelectorAll('.portrait-meta [data-stock-left]')].map(node=>node.dataset.stockLeft)`), ['0','4']);
  for (const width of [320, 960]) {
    await page.size(width, 720);
    assert.ok(await page.js(`(() => {
      const table = document.querySelector('.portrait-table');
      const rows = [...table.tBodies[0].rows];
      return rows.length === 3 && rows[0].classList.contains('account-portrait') &&
        rows[1].querySelector('.shop-legends.shop-x2.shop-y3') && rows[1].textContent.includes('Programmer Socks') &&
        rows[2].querySelector('.shop-legends.shop-x1.shop-y3') && rows[2].textContent.includes('Space Mate') &&
        rows[0].querySelector('[data-off]') && table.querySelectorAll('[data-wear]').length === 2 &&
        rows.every(row => row.querySelector('th[scope="row"] strong').textContent.length &&
          row.querySelector('.shop-art').offsetWidth >= 40 &&
          row.cells[1].offsetLeft === rows[0].cells[1].offsetLeft) &&
        document.documentElement.scrollWidth <= innerWidth;
    })()`));
  }
  await page.size(320, 720);
  await page.click('[data-off]');
  assert.equal(await count('button[aria-controls="account-menu"]'), 0);
  await page.js('buy()');
  await page.js('document.querySelector("dialog form").requestSubmit()');
  assert.equal(await page.until('!!document.querySelector("[data-confirm]")'), true);
  assert.equal(await page.js('calls.length'), 3);
  await page.click('[data-close]');
  assert.equal(await page.js('calls.length'), 3);
  await page.js('buy()');
  await page.js('document.querySelector("dialog form").requestSubmit()');
  assert.equal(await page.until('!!document.querySelector("[data-confirm]")'), true);
  await page.click('[data-confirm]');
  assert.equal(await page.until('calls.length === 5'), true);
  assert.deepEqual(await page.js('calls'), [
    {path:'/api/shop-enhanced/my-cosmetics/wear', body:{cosmetic:'uwu-avatar'}},
    {path:'/api/shop-enhanced/my-cosmetics/take-off', body:{kind:'avatar'}},
    {path:'/api/shop-enhanced/purchases', body:{cosmetic:'uwu-avatar',price:500}},
    {path:'/api/shop-enhanced/purchases', body:{cosmetic:'uwu-avatar',price:500}},
    {path:'/api/shop-enhanced/my-cosmetics/wear', body:{cosmetic:'uwu-avatar'}}
  ]);
});
