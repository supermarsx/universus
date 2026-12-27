import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'gameplay', 'tooltip'].map(file => read('src/styles/' + file + '.css')).join('\n')
  .replaceAll('static:archivo.woff2', 'data:font/woff2;base64,' + readFileSync(new URL('../../crates/app-web-frontend/static/fonts/archivo.woff2', import.meta.url)).toString('base64'));
const map = read('src/client/gameplay/galaxy.js');

test('system star follows the map on hover, keyboard focus and touch', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(1024, 800);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<main><div class="map-frame">${map.match(/<canvas id="system-map".*?<\/button>/)[0]}</div></main>';
    const texts = ${read('locales/en-US/gameplay.json')};
    const language = 'en-US', signedOutHandlers = new Set(), numeric = n => Number(n) || 0;
    const escapeHtml = String, t = key => texts[key], icon = () => '', moves = () => false;
    ${read('src/client/tooltip.js')}
    ${map.slice(map.indexOf('  const colour ='), map.indexOf('  /** Numbers from 0 to 1'))}
    const system = systemCanvas(document.querySelector('canvas'), () => {});
    window.draw = letter => system.draw({ galaxy: 2, system: 14, positions: 3, slots: [],
      star: {letter, radius: 1.25, kelvin: 5900, orbits: [.1, 1, 4.8]} }, true);
    draw('G');
  })()`);
  const visible = 'document.querySelector(".system-sun")?.getAttribute("aria-describedby") === "tip"';
  await page.until('document.querySelector(".system-sun").clientHeight > 0');
  const point = await page.js('(() => {const r=document.querySelector("canvas").getBoundingClientRect();return {x:r.x+6,y:r.y+r.height/2}})()');
  await page.cdp('Input.dispatchMouseEvent', { type:'mouseMoved', ...point });
  assert(await page.until(visible));
  const content = await page.js('document.querySelector("#tip").innerText');
  for (const word of ['yellow star','1.25 R☉','0.1 – 4.8 AU','0 / 3']) assert.ok(content.includes(word), content);
  await page.key('Escape');
  await page.cdp('Input.dispatchMouseEvent', {type:'mouseMoved',x:600,y:600});
  await page.key('Tab');
  assert(await page.until(visible));
  await page.key('Escape');
  await page.size(360, 800, true);
  await page.cdp('Emulation.setTouchEmulationEnabled', {enabled:true});
  await page.js("draw('K')");
  await page.until('document.querySelector(".system-sun.is-tall") !== null');
  const touch = await page.js('(() => {const r=document.querySelector("canvas").getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+6}})()');
  await page.cdp('Input.dispatchTouchEvent', {type:'touchStart',touchPoints:[touch]});
  await page.cdp('Input.dispatchTouchEvent', {type:'touchEnd',touchPoints:[]});
  assert(await page.until(visible));
  assert.match(await page.js('document.querySelector("#tip").innerText'), /orange star/);
  assert.deepEqual(page.errors, []);
});
