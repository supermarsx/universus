import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const client = path => read('src/client/' + path + '.js');

test('daily checklist combines both explicit claims, skips staff and focuses the next step', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.size(320, 640);
  const players = client('social/players');
  const overview = client('gameplay/overview');
  await tab.js(`(() => {
    const $ = (key,r=document) => r.querySelector(key);
    const meta=()=>window.staff, query=()=>new URLSearchParams('check-in=1');
    const t=(key,args)=>args?.points || key.split('.').pop(), icon=()=>'', escapeHtml=String, statusChip=String;
    const darkMatterNamed=String, serverNow=Date.now, notify=()=>{};
    const whenLeft=()=>{}, withButtonLock=(button,run)=>run(), shell={refresh(){}};
    window.claims=[]; window.calls=[];
    const state={enabled:true,claimed:false,amount:10,day:'2026-12-28'};
    const progress={visitedToday:false,sources:[{source:'visit',points:7}]};
    const api=async path=>{ calls.push(path); return path.endsWith('progress') ? progress : state; };
    const send=async(path,data)=>{
      window.claims.push([path,data?.day || '']);
      return data ? {...state,claimed:true} : {...progress,visitedToday:true};
    };
    ${players.slice(players.indexOf('function checkInPanel'),players.indexOf('function badgeSettings'))}
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(read('src/styles/gameplay.css'))};
    const root=document.body;
    root.innerHTML=${JSON.stringify(overview.match(/<div data-check-in [^>]+><\/div>/)[0])};
    window.staff=true;showCheckIn(root);
    window.staff=false;showCheckIn(root);
    window.reopen=()=>{root.innerHTML=${JSON.stringify(players.match(/<div data-check-in [^>]+><\/div>/)[0])};showCheckIn(root);};
  })()`);
  assert.ok(await tab.until('!!document.querySelector("[data-claim-day]")', 3000));
  assert.deepEqual(await tab.js('calls'), ['/api/achievements/check-in','/api/shop-enhanced/matrix/progress']);
  assert.deepEqual(await tab.js('claims'), []);
  assert.ok(await tab.js('document.body.innerText.includes("+7") && document.body.scrollWidth <= 320'));
  await tab.click('[data-claim-day]');
  assert.ok(await tab.until('document.activeElement.matches("[data-claim-signal]")',3000));
  assert.equal(await tab.js('document.querySelector(".daily-count").innerText'),'1 / 2');
  await tab.click('[data-claim-signal]');
  assert.ok(await tab.until('document.querySelector(".daily-count").innerText==="2 / 2"',3000));
  assert.deepEqual(await tab.js('claims'), [['/api/achievements/check-in','2026-12-28'],['/api/shop-enhanced/matrix/visit','']]);
  assert.equal(await tab.js('document.querySelectorAll("button").length'),0);
  await tab.js('reopen()');
  assert.ok(await tab.until('document.activeElement.matches("[data-claim-day]")',3000));
});

test('Matrix meter waits for the tab, counts to the server total and respects reduced motion', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  const shop = client('commerce/matrix-shop');
  await tab.js(`(() => {
    const $=(s,r)=>r.querySelector(s), $$=(s,r)=>r.querySelectorAll(s),numeric=Number;
    const t=(key,{points,total})=>points+'/'+total, moves=()=>window.motion,whenLeft=()=>{};
    ${shop.slice(shop.indexOf('function animateMatrix'),shop.indexOf('function matrixPanel'))}
    const root=document.body;
    root.innerHTML='<div hidden><button class="matrix-meter"><span data-matrix-count>80/100</span><progress max="100" value="80"></progress></button><ol class="matrix-track"><li class="is-reached">1</li><li>2</li></ol></div>';
    window.run=()=>animateMatrix(root,{points:80,nextLevelAt:100});
    window.motion=true; run();
  })()`);
  assert.equal(await tab.js('document.querySelectorAll(".matrix-reveal").length'),0);
  await tab.js('document.body.firstChild.hidden=false');
  assert.ok(await tab.until('document.querySelector("progress").value < 80',2000));
  assert.ok(await tab.until('document.querySelector("progress").value === 80 && document.querySelector("span").textContent === "80/100"',2000));
  assert.equal(await tab.js('document.querySelectorAll("li.matrix-reveal").length'),1);
  await tab.js('(()=>{document.body._stopMatrixMotion();window.motion=false;document.querySelectorAll(".matrix-reveal").forEach(n=>n.classList.remove("matrix-reveal"));run()})()');
  assert.equal(await tab.js('document.querySelectorAll(".matrix-reveal").length'),0);
});
