// SCRIPT=a11y/settings.mjs under the disposable admin-configuration stack.
import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { browser, GAME, register, RUN } from '../admin-configuration/driver.mjs';
import { comeIn } from './world.mjs';

const chrome = await browser();
try {
  const page = await chrome.tab();
  const player = 'Settings' + RUN;
  await register(player);
  await comeIn(page, player);
  await page.go(GAME + '/account/settings');
  const tabs = await page.js("[...document.querySelectorAll('.settings-tabs a')].map(a=>a.pathname)");
  assert.equal(new Set(tabs).size, 10);
  const original = await page.js('performance.timeOrigin');
  const current = async (path) => {
    assert(await page.until(`location.pathname==='${path}' && !!document.querySelector('.account-view[data-loaded]')`), await page.text());
    assert.equal(await page.js('performance.timeOrigin'), original, path);
    assert.deepEqual(await page.js("[...document.querySelectorAll('.settings-tabs [aria-current]')].map(a=>a.pathname)"), [path]);
    assert.equal(await page.js("document.querySelector('.rail .nav-link.active').pathname"), '/account/settings');
    assert(await page.js('document.documentElement.scrollWidth <= innerWidth'), path);
  };
  for (const [width, height] of [[1440, 900], [360, 800]]) {
    await page.size(width, height, width < 500);
    for (const path of tabs) {
      const selector = `.settings-tabs a[href="${path}"]`;
      if (path === '/account/privacy' && width > 500) {
        assert(await page.tabTo(selector));
        await page.key('Enter');
      } else {
        await page.click(selector);
      }
      await current(path);
    }
    assert(await page.js("!!document.querySelector('#requests') && !!document.querySelector('main[data-backup-days]')"));
    if (process.env.SHOTS) {
      const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
      writeFileSync(join(process.env.SHOTS, `privacy-${width}.png`), Buffer.from(data, 'base64'));
    }
    await page.js('history.back()');
    await current(tabs.at(-2));
    await page.js('history.forward()');
    await current('/account/privacy');
  }
  await page.go(GAME + '/account/privacy#correct');
  assert(await page.until("document.querySelector('#correct')?.getBoundingClientRect().top < innerHeight"));
  await page.go(GAME + '/alliance/dashboard');
  const alliance = ['/alliance', '/alliance/find', '/alliance/depot', '/alliance/treasury', '/alliance/diplomacy', '/alliance/wars', '/alliance/manage'];
  const start = await page.js('performance.timeOrigin');
  assert.deepEqual(await page.js("[...document.querySelectorAll('.alliance-tabs a')].map(a=>a.pathname)"), alliance);
  assert.deepEqual(await page.js("[...document.querySelectorAll('.rail a[href^=\"/alliance\"]')].map(a=>a.pathname)"), ['/alliance']);
  assert.equal(await page.js("document.querySelector('.alliance-tabs [aria-current]').pathname"), '/alliance');
  for (const [width, height] of [[1440, 900], [360, 800]]) {
    await page.size(width, height, width < 500);
    for (const path of [...alliance.slice(1), alliance[0]]) {
      await page.click(`.alliance-tabs a[href="${path}"]`);
      assert(await page.until(`location.pathname==='${path}' && document.querySelector('.alliance-tabs [aria-current]')?.pathname==='${path}' && document.querySelector('[data-view]')?.getAttribute('aria-busy')==='false'`), path);
      assert.equal(await page.js('performance.timeOrigin'), start, path);
      assert.equal(await page.js("document.querySelector('.rail .nav-link.active').pathname"), '/alliance');
      assert.equal(await page.js("document.querySelector('.page-head').dataset.head"), path.split('/').at(-1));
      assert(await page.js('document.documentElement.scrollWidth <= innerWidth'), path);
    }
  }
  assert.deepEqual(page.errors, []);
  console.log('Alliance and Settings routes, privacy, history and deep link passed on desktop and phone.');
} finally {
  await chrome.close();
}
