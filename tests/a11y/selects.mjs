// Standalone check with Chrome and Node 22: node tests/a11y/selects.mjs.
// Use both sites' actual shared field styles with a deliberately long option.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { browser, sleep } from '../admin-configuration/driver.mjs';

const css = (file) => readFileSync(new URL('../../crates/' + file, import.meta.url), 'utf8');
const shared = ['tokens', 'base', 'shell', 'components'].map((name) => css('app-web-frontend/src/styles/' + name + '.css')).join('\n');
const picker = css('app-web-frontend/src/client/picker.js');
const native = css('app-web-frontend/src/styles/picker.css');
assert.doesNotMatch(shared, /::picker|::checkmark|appearance:\s*base-select|text-wrap:\s*pretty/);
const chrome = await browser();
try {
  const page = await chrome.tab();
  const arrow = async () => {
    const key = { key: 'ArrowDown', code: 'ArrowDown', windowsVirtualKeyCode: 40 };
    for (const type of ['rawKeyDown', 'keyUp']) await page.cdp('Input.dispatchKeyEvent', { ...key, type });
  };
  for (const admin of [false, true]) {
    const site = admin ? 'admin' : 'player';
    await page.size(admin ? 720 : 320, 560);
    const html = `<!doctype html><html data-motion="still" dir="${admin ? 'rtl' : 'ltr'}">
      <meta charset="utf-8"><meta name="picker-css" content="data:text/css;base64,${Buffer.from(native).toString('base64')}"><style>${shared}${admin ? css('app-admin-web/src/styles/admin.css') : ''}</style>
      <body class="${site}"><main style="width:min(90%,24rem);margin:2rem auto">
        <label for="choice">Destination</label>
        <select id="choice" name="destination">
          <option value="1">New Carthage</option>
          <option value="2" disabled>Offline</option>
          <option value="3">Crystal moon</option>
          <option value="4">${'LongPlanetName'.repeat(8)}</option>
        </select>
        <select multiple aria-label="Fleet"><option>Scout</option></select>
      </main></body></html>`;
    const { frameTree } = await page.cdp('Page.getFrameTree');
    await page.cdp('Page.setDocumentContent', { frameId: frameTree.frame.id, html });
    await page.js(`(() => { ${picker} })()`);
    assert.ok(await page.until("document.querySelector('link[rel=stylesheet]')?.sheet != null", 2000), 'supported engine loads its picker sheet');
    assert.ok(await page.tabTo('#choice'));
    const field = "document.querySelector('#choice')";
    const isOpen = field + ".matches(':open')";
    assert.equal(await page.js(`getComputedStyle(${field}).appearance`), 'base-select');
    assert.notEqual(await page.js("getComputedStyle(document.querySelector('[multiple]')).appearance"), 'base-select');
    assert.equal(await page.js(`getComputedStyle(${field},'::picker-icon').transitionDuration`), '0s');
    await page.key(' ');
    assert.ok(await page.until(isOpen, 1200), 'Space opens the menu');
    await sleep(100);
    const visible = await page.js(`[...${field}.options].every(o=>{const r=o.getBoundingClientRect();return r.width>0 && r.x>=0 && r.right<=innerWidth && o.scrollWidth<=o.clientWidth+1;})`);
    assert.ok(visible, site + ' options fit the viewport');
    if (process.env.SHOTS) {
      const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
      writeFileSync(process.env.SHOTS + '/' + site + '-select.png', Buffer.from(data, 'base64'));
    }
    await arrow();
    await page.key('Escape');
    assert.equal(await page.js(field + '.value'), '1');
    assert.equal(await page.js(isOpen), false);
    await page.key(' ');
    await arrow();
    await page.key('Enter');
    assert.equal(await page.js(field + '.value'), '3', 'arrows skip disabled options');
    assert.equal(await page.js('document.activeElement.id'), 'choice');
    await page.cdp('Emulation.setEmulatedMedia', { features: [{ name: 'forced-colors', value: 'active' }] });
    assert.equal(await page.js(`getComputedStyle(${field}).appearance`), 'auto');
    await page.cdp('Emulation.setEmulatedMedia', { features: [] });
    // Exercise the non-base-select path with a dynamically mounted field.
    await page.js("document.querySelector('link[rel=stylesheet]').remove()");
    await page.js(`((CSS) => { ${picker} })({supports: property => {
      if (property !== 'appearance') throw Error('unsupported selector was parsed');
      return false;
    }})`);
    assert.equal(await page.js("document.querySelector('link[rel=stylesheet]') === null"), true, 'fallback never loads unsupported CSS');
    await page.js(`(() => {
      const dialog = document.createElement('dialog');
      dialog.innerHTML = '<form><select name="mode" aria-label="Mode"><option>One</option><option disabled>Two</option><optgroup label="Group"><option>Three</option><option>Four</option></optgroup></select></form>';
      document.body.append(dialog);
      dialog.showModal();
      window.edits = [];
      for (const type of ['input','change']) dialog.addEventListener(type, () => edits.push(type));
    })()`);
    const value = 'new FormData(document.querySelector("dialog form")).get("mode")';
    await page.click('dialog select');
    assert.ok(await page.until('!!document.querySelector("dialog .field-menu")', 1200));
    await arrow();
    await page.key('Escape');
    assert.equal(await page.js(value), 'One');
    await page.key(' ');
    await arrow();
    await page.key('Enter');
    assert.equal(await page.js(value), 'Three');
    assert.deepEqual(await page.js('edits'), ['input','change']);
    await page.key(' ');
    await page.key('f');
    await page.key('Enter');
    assert.equal(await page.js(value), 'Four');
    const tap = async selector => {
      const point = await page.js(`(() => {const r=document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()`);
      await page.cdp('Input.dispatchTouchEvent', {type:'touchStart',touchPoints:[point]});
      await page.cdp('Input.dispatchTouchEvent', {type:'touchEnd',touchPoints:[]});
    };
    await page.cdp('Emulation.setTouchEmulationEnabled', {enabled:true});
    await tap('dialog select');
    assert.ok(await page.until('!!document.querySelector("#field-option-0")', 1200));
    await tap('#field-option-0');
    assert.ok(await page.until(value + ' === "One"', 1200));
    await page.cdp('Emulation.setTouchEmulationEnabled', {enabled:false});
    await page.js('document.querySelector("dialog").remove()');
    console.log('PASS', site, 'native and fallback menus, keyboard, touch, forms, layout and forced colours');
  }
} finally { await chrome.close(); }
