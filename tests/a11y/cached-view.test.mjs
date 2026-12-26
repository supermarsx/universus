// Exercise the real page lifecycle, answer cache and error rendering with a controlled transport.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file + '.js', import.meta.url), 'utf8');
const core = read('core');
const visits = read('visits');
const script = [
  core.slice(core.indexOf('  function loading('), core.indexOf('  function feedback(')),
  read('answers'),
  visits.slice(0, visits.indexOf('  // --- From page to page'))
].join('\n');

test('only the right board survives an outage and recovers without stale orders', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  const js = code => tab.js(code);
  await js(`(() => {
    document.body.innerHTML = '<main id="content"></main>';
    const $ = (s, root = document) => root.querySelector(s), $$ = (s, root = document) => Array.from(root.querySelectorAll(s));
    const noop = () => {}, t = String, formatDateTime = String, serverNow = Date.now, escapeHtml = String;
    const tips = { close: noop }, meta = noop, notify = noop, restoreFocus = noop, describeFocus = noop;
    const keepTyping = noop, stopTyping = noop, realtime = { on: noop }, icon = String;
    const signedOutHandlers = new Set(), views = new Map(), KEPT_REFUSALS = [400, 404, 409, 422];
    let answers, pagesLeft = 0, signedOut = false, switched = false, colonyId = '1';
    const sessionChanged = () => switched, startAgain = () => { signedOut = true; signedOutHandlers.forEach(run => run()); };
    const colony = { remembered: () => colonyId }, readAnswer = (_, data) => data;
    let status = 200, revision = 1, fresh = false;
    const request = async (path, _, heard) => {
      if (status !== 200) throw Object.assign(new Error('unavailable'), { status });
      const result = path + ':' + revision;
      heard(JSON.stringify(result), 200, performance.now());
      return result;
    };
    ${script}
    async function load(root) {
      loading(root, 'loading');
      try {
        const value = await answers.read('/api/board/' + root.dataset.selectedPlanet, fresh);
        root.innerHTML = '<button id="order">Build</button><span>' + value + '</span>';
        finish(root);
      } catch (error) { failure(root, error, () => load(root)); }
    }
    for (const view of ['buildings', 'account']) views.set(view, { live: true, load });
    followNews();
    window.orders = 0;
    document.addEventListener('click', event => { if (event.target.id === 'order') orders++; });
    window.board = {
      async visit(view = 'buildings') {
        leavePage();
        $('#content').innerHTML = '<section data-view="' + view + '"></section>';
        await startView();
        await this.wait();
      },
      async wait() { while (page?.renewing) await page.renewing; },
      async refresh(code, onlyFresh = false) {
        status = code; fresh = onlyFresh; revision++; answers.changed();
        await showView(page);
        await this.wait();
      },
      async switchTo(id) {
        colonyId = id;
        document.dispatchEvent(new CustomEvent('universus:colony', {detail: {id}}));
        await this.wait();
      },
      expire: () => { switched = true; showView(page); },
      online: () => { status = 200; revision++; },
      forget: () => { answers.clear(); },
      state: () => [$('#order + span')?.textContent || '', $$('.old-state').length, $$('.error-state').length, orders]
    };
  })()`);
  const state = async (...expected) => assert.deepEqual(await js('board.state()'), expected);
  await js('board.visit()');
  for (const status of [502, 503, 504, 0]) {
    await js(`board.refresh(${status})`);
    await js('document.querySelector("#order").click()');
    await state('/api/board/1:1', 1, 0, 0);
  }
  await js('board.online(), document.querySelector(".old-state button").focus()');
  await tab.key('Enter');
  assert.ok(await tab.until('board.state()[1] === 0', 2000));
  await js('document.querySelector("#order").click()');
  await state('/api/board/1:6', 0, 0, 1);
  // No API answers left. Only the DOM snapshot could rescue this return visit.
  await js('board.forget(), board.visit("account")');
  await js('board.refresh(503, true)');
  await js('board.visit()');
  await state('/api/board/1:6', 1, 0, 1);
  await js('board.switchTo("2")');
  await state('', 0, 1, 1);
  await js('board.switchTo("1")');
  await state('/api/board/1:6', 1, 0, 1);
  await js('board.online(), window.dispatchEvent(new Event("online")), board.wait()');
  await state('/api/board/1:8', 0, 0, 1);
  for (const status of [403, 410, 401]) {
    await js(`board.refresh(${status})`);
    await state('', 0, 1, 1);
    await js('board.refresh(503)');
    await state('', 0, 1, 1);
    await js('board.refresh(200)');
  }
  await js('board.visit("account")');
  await js('board.visit()');
  await js('board.refresh(0, true)');
  await js('board.forget(), board.visit("account")');
  await state('', 0, 1, 1);
  await js('board.visit()');
  await js('board.refresh(200)');
  await js('board.refresh(0, true)');
  await js('board.expire()');
  await state('', 0, 0, 1);
});
