import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const css = read('src/styles/admin.css');
const source = read('src/client/configuration/game.js');
const script = source.slice(source.indexOf('  function planBots('), source.indexOf('  const botNameText'));
const words = JSON.parse(read('locales/en-US/configuration.json'));

test('UTC activity track supports mouse, keyboard, touch and creation stagger', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(360, 800);
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $ = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => Array.from(r.querySelectorAll(s));
    const words = ${JSON.stringify(words)}, t = key => words[key] || key, formatNumber = String, escapeHtml = String;
    const botDie='', wireBotNames=()=>{};
    document.body.innerHTML='<form data-edit><div class="form-feedback"></div></form>';
    const form = $('form');
    for (const [name,value] of Object.entries({difficulty:5,activeFromHour:0,activeHours:24,actionsPerHour:6,count:3,staggerHours:0})) {
      const field=document.createElement('input');
      field.type='number'; field.name=name; field.value=value;
      form.insertBefore(field,form.lastElementChild);
    }
    ${script}
    planBots(document);
    window.fields=()=>['activeFromHour','activeHours','staggerHours'].map(name=>form.elements.namedItem(name).valueAsNumber);
  })()`);
  await page.js('document.querySelector("[data-distribute]").click()');
  assert.deepEqual(await page.js('fields()'), [0,8,8]);
  const box = await page.js(`(() => {
    const track = document.querySelector('.bot-clock');
    track.scrollIntoView({block:'center'});
    const {x,y,width,height} = track.getBoundingClientRect();
    return {x,y,width,height};
  })()`);
  assert.ok(box.width > 200 && box.x >= 0 && box.x + box.width <= 360);
  const point = hour => ({x:box.x+(hour+.5)*box.width/24, y:box.y+box.height/2});
  const mouse = (type, hour) => page.cdp('Input.dispatchMouseEvent',{ type, ...point(hour), button:'left', buttons:type === 'mouseReleased'?0:1 });
  await mouse('mousePressed',21);
  await mouse('mouseMoved',2);
  await mouse('mouseReleased',2);
  assert.deepEqual(await page.js('fields()'), [21,6,8]);
  await page.key('ArrowRight');
  await page.key('ArrowLeft',8);
  assert.deepEqual(await page.js('fields()'), [22,5,8]);
  assert.equal(await page.js('document.querySelector(".bot-clock").getAttribute("aria-valuetext")'), '22:00 – 03:00 UTC');
  await page.cdp('Emulation.setTouchEmulationEnabled', {enabled:true});
  for (const [type,hour] of [['touchStart',4],['touchMove',12],['touchEnd',null]]) {
    await page.cdp('Input.dispatchTouchEvent',{type, touchPoints:hour === null ? [] : [point(hour)]});
  }
  assert.deepEqual(await page.js('fields()'), [4,9,8]);
});
