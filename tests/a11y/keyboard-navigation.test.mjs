import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens','base','components','shell','account'].map(sheet => read('src/styles/' + sheet + '.css')).join('\n')
  .replaceAll('static:archivo.woff2', 'data:font/woff2;base64,' + readFileSync(new URL('../../crates/app-web-frontend/static/fonts/archivo.woff2', import.meta.url)).toString('base64'));
const defaults = { overview:'o', buildings:'b', research:'r', shipyard:'s', fleet:'f', galaxy:'g', messages:'m', alliance:'a', chat:'c', leaderboard:'l',
  defences:'d', missiles:'i', moons:'u', reports:'p', simulator:'t', notifications:'n', marketplace:'k', achievements:'h', players:'y', shop:'w', 'matrix-shop':'x', vacation:'v' };

test('opt-in player shortcuts use the current universe, protect editing, and allow remap, reset and disable', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.size(1440,900);
  const words = Object.assign({}, ...['account','gameplay','social','commerce'].map(file => JSON.parse(read('locales/en-US/' + file + '.json'))));
  await tab.js(`(async () => {
    const defaults = ${JSON.stringify(defaults)}, words = ${JSON.stringify(words)};
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $ = (s, r = document) => r.querySelector(s), $$ = (s,r=document) => Array.from(r.querySelectorAll(s));
    document.body.innerHTML = '<div id="menu"></div><section id="keyboard-navigation" hidden></section><dialog></dialog><div contenteditable="true">Text</div>';
    $('#menu').innerHTML = Object.keys(defaults).map(name => '<a class="nav-link" href="/'+name+'">'+name+'</a>').join('');
    let signedOut = false;
    const t = key => words[key] || key, meta = () => '', escapeHtml = String, jsonBody = JSON.stringify;
    const signedOutHandlers = new Set(), realtime = {on(fn){ window.sync = fn; return () => {}; }};
    const current = window.current = {keyboardNavigationAllowed:true,keyboardNavigation:false,keyboardDefaults:defaults,keyboardKeys:defaults};
    window.saves = []; window.visits = [];
    const captureApi = async () => ({ok:true,value:structuredClone(current)});
    const api = async (path, req) => {
      if (path !== '/api/themes/user/preferences' || req.method !== 'PUT') throw new Error('unexpected path');
      const change = JSON.parse(req.body);
      saves.push(change);
      if (window.refuse) throw new Error('refused');
      if (change.keyboardKeys && !Object.keys(change.keyboardKeys).length) change.keyboardKeys = defaults;
      return structuredClone(Object.assign(current, change));
    };
    const openPage = url => visits.push(url);
    const feedback = (form, message) => $('.form-feedback',form).textContent = message;
    ${read('src/client/account/fields.js')}
    ${read('src/client/account/keyboard.js')}
    keyboardNavigation.start();
    await keyboardNavigation.settings($('#keyboard-navigation'));
    window.press = (key, options = {}) => {
      const e = new KeyboardEvent('keydown', { bubbles:true, cancelable:true, key, ...options });
      document.activeElement.dispatchEvent(e);
      return e.defaultPrevented;
    };
    window.stop = () => { signedOut = true; signedOutHandlers.forEach(f => f()); };
  })()`);
  const js = code => tab.js(code);
  const toggle = '[data-keyboard]';
  assert.equal(await js('press("g")'), false);
  assert.equal(await js('document.querySelectorAll("[aria-keyshortcuts]").length'), 0);
  assert.equal(await js('document.querySelector(".keyboard-grid").offsetHeight'), 0);
  await tab.click(toggle);
  assert.ok(await js('document.querySelector(".keyboard-grid").offsetHeight > 0'));
  assert(await tab.until('document.querySelectorAll("[aria-keyshortcuts]").length === 22'));
  assert.equal(await js('document.querySelector("[href=\\\"/galaxy\\\"]").dataset.hotkey'), 'G');
  await js('document.activeElement.blur()');
  await tab.key('g');
  assert.deepEqual(await js('visits'), ['/galaxy']);
  for (const modifier of ['altKey','ctrlKey','metaKey','shiftKey','isComposing','repeat']) {
    assert.equal(await js('press("b", {'+modifier+':true})'), false);
  }
  assert.equal(await js('press("Tab")'), false);
  await js('document.querySelector("dialog").showModal()');
  assert.equal(await js('press("g")'), false);
  await js('document.querySelector("dialog").close()');
  await js('document.querySelector("[contenteditable]").focus()');
  assert.equal(await js('press("g")'), false);
  await js('document.querySelector("input[name=galaxy]").focus()');
  assert.equal(await js('press("g")'), false);
  await tab.type('o');
  await tab.click('form [type="submit"]');
  assert.equal(await js('document.querySelectorAll("[aria-invalid=true]").length'), 2);
  assert.equal(await js('saves.length'), 1);
  await js('document.querySelector("input[name=galaxy]").focus()');
  await tab.type('7');
  await tab.click('form [type="submit"]');
  await js('document.activeElement.blur()');
  assert.equal(await js('press("g")'), false);
  assert.equal(await js('press("7")'), true);
  assert.deepEqual(await js('saves[1]'), { keyboardKeys:{ ...defaults,galaxy:'7' } });
  await js('document.querySelector("input[name=messages]").value = document.querySelector("input[name=shop]").value = ""');
  await tab.click('form [type="submit"]');
  await js('document.activeElement.blur()');
  assert.equal(await js('press("m")'), false);
  assert.equal(await js('press("w")'), false);
  assert.equal(await js('press("x")'), true);
  assert.equal(await js('visits.at(-1)'), '/matrix-shop');
  await tab.click('[data-keyboard-reset]');
  assert.equal(await js('document.querySelector("input[name=galaxy]").value'), 'g');
  await js('document.activeElement.blur()');
  assert.equal(await js('press("7")'), false);
  assert.equal(await js('press("g")'), true);
  await tab.click(toggle);
  assert.equal(await js('press("g")'), false);
  await js('window.refuse = true');
  await tab.click(toggle);
  assert.equal(await js('document.querySelector("[data-keyboard]").checked'), false);
  await js('Object.assign(current,{ keyboardNavigation:true,keyboardNavigationAllowed:true })');
  await js('document.activeElement.blur()');
  await js('document.dispatchEvent(new Event("visibilitychange"))');
  assert.equal(await js('press("g")'), true);
  await js('Object.assign(current,{ keyboardNavigation:true,keyboardNavigationAllowed:false })');
  await js('sync({type:"resync"})');
  assert.equal(await js('press("g")'), false);
  await tab.size(320,680);
  assert.equal(await js('document.querySelector("#keyboard-navigation").scrollWidth <= 320'), true);
  await js('stop()');
  assert.deepEqual(tab.errors, []);
});
