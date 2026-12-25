// Run with the admin-configuration example and SCRIPT pointing at this file.
import assert from 'node:assert/strict';
import { ADMIN, RUN, browser, codeIn, enter, register, slug, staffCommand } from './driver.mjs';

const chrome = await browser();
try {
  const page = await chrome.tab();
  const base = ADMIN + '/' + await slug();
  const boss = 'Nav' + RUN;
  await register(boss);
  await enter(page, base, boss, codeIn(await staffCommand('superadmin', boss)));
  await page.ready();
  await page.js('Boolean(window.originalDeck = document.querySelector(".deck"))');
  const current = async (path) => {
    const selector = '.rail a[aria-current="page"][href$="' + path + '"]';
    assert(await page.until('!!document.querySelector(' + JSON.stringify(selector) + ') && !document.querySelector(".changing-page")'), path);
    assert(await page.ready());
    assert(await page.js('window.originalDeck === document.querySelector(".deck")'));
    assert.equal(await page.js('location.pathname'), new URL(base + path).pathname);
    assert(await page.js('!!document.querySelector("#content [data-view],#content h1")'));
    console.log('Same shell', path, await page.js('document.title'));
  };
  await page.click('.rail a[href$="/settings"]');
  await current('/settings');
  await page.click('#tab-resources');
  await page.click('.rail a[href$="/players"]');
  await current('/players');
  await page.js('history.back()');
  await current('/settings');
  assert(await page.js('document.querySelector("#tab-resources").getAttribute("aria-selected")==="true"'));
  await page.js('history.forward()');
  await current('/players');
  await page.js(`['/settings','/reports'].forEach(path=>document.querySelector('.rail a[href$="'+path+'"]').click())`);
  await current('/reports');
  await page.size(390, 844, true);
  await page.click('#menu-button');
  await page.click('#menu-dialog a[href$="/settings"]');
  await current('/settings');
  assert(await page.js('!document.querySelector("dialog[open]")'));
  assert(await page.js('!performance.getEntriesByType("resource").some(r=>/icons-(core|things)-/.test(r.name))'));
  assert.deepEqual(page.errors, []);
} finally {
  await chrome.close();
}
