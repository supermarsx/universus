import { withFonts } from '../browser-fonts.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens','base','components','shell','account'].map(sheet => read('src/styles/' + sheet + '.css')).join('\n'));
test('desktop sidebar follows mode and policy, keeps keyboard access and rolls back failed saves', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  const js = code => tab.js(code);
  const move = (x, y) => tab.cdp('Input.dispatchMouseEvent', { type:'mouseMoved', x, y });
  await tab.size(1280, 800);
  await js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.className = 'app';
    document.body.innerHTML = '<header class="deck"><a class="brand">Game</a></header>'
      + '<div class="frame"><nav class="rail"><div class="rail-links"><a class="nav-link" href="#first">First</a>'
      + '<a class="nav-link active" href="#second">Current</a></div></nav>'
      + '<main><section id="sidebar-settings" hidden></section><button id="outside">Outside</button></main></div>';
    const $ = window.q = (s,r=document) => r.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
    const words = ${read('locales/en-US/account.json')};
    const t = key => words[key] || key, icon = name => '<i>'+name+'</i>', meta = () => '',
      escapeHtml = String, jsonBody = JSON.stringify;
    const feedback = (panel,text) => $('.form-feedback',panel).textContent = text;
    let signedOut = false;
    const current = window.current = { sidebarAllowed:true, sidebarMode:'fixed' };
    const signedOutHandlers = new Set(), realtime = { on(fn) { window.resync = () => fn({ type:'resync' }); return () => {}; } };
    window.saves = [];
    const captureApi = async () => ({ ok:true, value:structuredClone(current) });
    const api = async (path, req) => {
      if (path !== '/api/themes/user/preferences' || req.method !== 'PUT') throw Error('Unexpected request');
      const body = JSON.parse(req.body);
      saves.push(body);
      if (window.refuse) throw Error('Could not save');
      return Object.assign(current,body);
    };
    ${read('src/client/account/sidebar.js')}
    ${read('src/client/account/keyboard.js')}
    keyboardNavigation.start();
    window.mode = value => {
      const field = q('[data-sidebar-mode]');
      field.value = value;
      field.dispatchEvent(new Event('change', { bubbles:true }));
    };
    window.stopSidebar = () => { signedOut = true; signedOutHandlers.forEach(fn => fn()); };
  })()`);
  const toggle = '.sidebar-toggle';
  const open = 'q(".sidebar-toggle")?.getAttribute("aria-expanded") === "true" && q(".rail").offsetWidth > 0';
  const closed = 'q(".sidebar-toggle")?.getAttribute("aria-expanded") === "false" && q(".rail").offsetWidth === 0';
  const fixed = '!q(".sidebar-toggle") && q(".rail").offsetWidth > 0';
  assert.equal(await js(fixed), true);
  assert.equal(await js('q("#desktop-mode").value'), 'fixed');
  await js('mode("manual")');
  assert.equal(await js(open), true);
  assert.equal(await js('q(".sidebar-toggle").getAttribute("aria-controls") === q(".rail").id'), true);
  await tab.click(toggle);
  assert.equal(await js(closed), true);
  await tab.size(375, 750);
  await tab.until('!q(".sidebar-toggle") && !q(".rail").hidden && !q(".rail").offsetWidth');
  await tab.size(1280, 800);
  await tab.until(closed);
  await tab.tabTo(toggle);
  await tab.key('Enter');
  assert.equal(await js('document.activeElement.matches(".nav-link.active")'), true);
  await js('window.refuse = true');
  await js('mode("auto")');
  assert.deepEqual(await js('[q("#desktop-mode").value, q("#desktop-mode").disabled, q(".form-feedback").textContent]'), ['manual',false,'Could not save']);
  assert.equal(await js(open), true);
  await js('window.refuse = false');
  await js('mode("auto")');
  assert.equal(await js(closed), true);
  const left = await js('q("main").getBoundingClientRect().left');
  await move(2, 220);
  await tab.until(open);
  assert.equal(await js('q("main").getBoundingClientRect().left'), left);
  await move(750, 300);
  await tab.until(closed);
  await tab.click(toggle);
  assert.equal(await js(open), true);
  await tab.key('Escape');
  assert.equal(await js(closed), true);
  assert.equal(await js('document.activeElement.matches(".sidebar-toggle")'), true);
  await tab.click(toggle);
  await move(700,300);
  await tab.cdp('Input.dispatchMouseEvent', { type:'mousePressed', button:'left', clickCount:1, x:700, y:300 });
  await tab.cdp('Input.dispatchMouseEvent', { type:'mouseReleased', button:'left', clickCount:1, x:700, y:300 });
  assert.equal(await js(closed), true);
  await js('(current.sidebarAllowed = false, resync())');
  assert.equal(await js(fixed), true);
  assert.equal(await js('q("#desktop-mode")'), null);
  assert.equal(await js('q("#sidebar-settings").hidden'), false);
  await js('(current.sidebarAllowed = true, resync())');
  assert.equal(await js(closed), true);
  await js('mode("fixed")');
  assert.equal(await js(fixed), true);
  assert.deepEqual(await js('saves'), ['manual','auto','auto','fixed'].map(sidebarMode => ({sidebarMode})));
  await js(`(() => {
    const links = '<p class="nav-heading">Game</p><ul class="nav-group">'+
      ['fleet','research','account/settings'].map(path => '<li><a class="nav-link" href="/'+path+'"><span>'+path+'</span></a></li>').join('')+'</ul>';
    q('.rail-links').innerHTML = links;
    document.body.insertAdjacentHTML('beforeend','<dialog id="menu-dialog">'+links+'</dialog>');
    q('main').insertAdjacentHTML('afterbegin','<section id="sidebar-items"></section>');
    resync();
  })()`);
  await tab.until('!!q("[data-save-items]")');
  assert.equal(await js('q("[data-item]:last-child input").disabled'),true);
  await tab.click('[data-item]:first-of-type input');
  await tab.click('[data-item]:first-of-type [data-down]');
  await js('window.refuse = true');
  await tab.click('[data-save-items]');
  assert.equal(await js('q("#sidebar-items .form-feedback").textContent'), 'Could not save');
  assert.equal(await js('q("[data-sidebar-hidden]")'),null);
  await js('window.refuse = false');
  await tab.click('[data-save-items]');
  assert.deepEqual(await js('current.sidebarItems'),{hidden:['/fleet'],order:['/research','/fleet','/account/settings']});
  assert.equal(await js('document.querySelectorAll("li[data-sidebar-hidden]").length'),2);
  assert.equal(await js('q("#menu-dialog a").getAttribute("href")'),'/research');
  assert.equal(await js('q(".rail-links [data-sidebar-hidden]").offsetWidth'),0);
  await js('(current.sidebarAllowed = false, resync())');
  assert.equal(await js('q("#sidebar-items").hidden && !q("[data-sidebar-hidden]")'),true);
  await js('(current.sidebarAllowed = true, resync())');
  await tab.click('[data-reset-items]');
  assert.equal(await js('q(".rail a").getAttribute("href")'),'/fleet');
  assert.equal(await js('q("[data-sidebar-hidden]")'),null);
  await js('stopSidebar()');
  assert.deepEqual(tab.errors, []);
});
