import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const client = path => read('src/client/' + path + '.js');

test('Overview opens the daily claim and only the claim button redeems it', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.size(320, 640);
  const players = client('social/players');
  const overview = client('gameplay/overview');
  await tab.js(`(() => {
    const $ = (key,r=document) => r.querySelector(key);
    const meta=()=>'', query=()=>new URLSearchParams(window.search);
    const t=key=>key.split('.').pop(), icon=()=>'', escapeHtml=String, statusChip=String;
    const darkMatter=String, darkMatterNamed=String, serverNow=Date.now;
    const whenLeft=()=>{}, withButtonLock=(button,run)=>run(), shell={refresh(){}};
    window.claims=[];
    const state={enabled:true,claimed:false,amount:10,day:'2026-12-28'};
    const api=async()=>state, send=async(path,data)=>{
      window.claims.push([path,data.day]);
      return {...state,claimed:true};
    };
    ${players.slice(players.indexOf('function checkInShortcut'),players.indexOf('function badgeSettings'))}
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(read('src/styles/gameplay.css'))};
    const root=document.body;
    root.innerHTML=${JSON.stringify(overview.match(/<div data-check-in [^>]+><\/div>/)[0])};
    root.addEventListener('click',event=>{
      const link=event.target.closest('a');
      if(!link)return;
      event.preventDefault();
      window.search=link.getAttribute('href').split('?')[1];
      root.innerHTML=${JSON.stringify(players.match(/<div data-check-in [^>]+><\/div>/)[0])};
      showCheckIn(root);
    });
    showCheckIn(root);
  })()`);
  assert.ok(await tab.until('!!document.querySelector(".daily-link")', 3000));
  await tab.click('.daily-link');
  assert.ok(await tab.until('document.activeElement.matches("[data-claim-day]")', 3000));
  assert.deepEqual(await tab.js('claims'), []);
  await tab.click('[data-claim-day]');
  assert.ok(await tab.until('document.body.innerText.includes("done")', 3000));
  assert.deepEqual(await tab.js('claims'), [['/api/achievements/check-in','2026-12-28']]);
});

test('daily Matrix visit is explicit, shared with the shop and limited to players', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.size(320,640);
  const overview = client('gameplay/overview');
  await tab.js(`(() => {
    const $ = (s,r=document)=>r.querySelector(s), root=document.body;
    const escapeHtml=String, icon=()=>'', t=(key,args)=>args?.points || key.split('.').pop();
    const meta=()=>window.staff, whenLeft=()=>{}, withButtonLock=(b,fn)=>fn(), notify=()=>{},serverNow=Date.now;
    const progress={visitedToday:false,sources:[{source:'visit',points:7}]};
    window.calls=[];
    const api=async path=>{calls.push(path);return progress};
    const send=async path=>{calls.push(path);progress.visitedToday=true;return progress};
    ${overview.slice(overview.indexOf('function showDailySignal'), overview.indexOf('function eventOverview'))}
    root.innerHTML=${JSON.stringify(overview.match(/<div class="daily-signal" [^>]+><\/div>/)[0])};
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(read('src/styles/gameplay.css'))};
    window.staff=true;showDailySignal(root);
    window.staff=false;showDailySignal(root);
  })()`);
  assert.ok(await tab.until('!!document.querySelector("[data-claim-signal]")',3000));
  assert.deepEqual(await tab.js('calls'), ['/api/shop-enhanced/matrix/progress']);
  assert.ok(await tab.js('document.body.innerText.includes("+7") && document.body.scrollWidth <= 320'));
  await tab.click('[data-claim-signal]');
  assert.ok(await tab.until('document.body.innerText.includes("visited_today")',3000));
  assert.equal(await tab.js('document.querySelector("a").getAttribute("href")'),'/matrix-shop?tab=matrix');
  assert.deepEqual(await tab.js('calls'), ['/api/shop-enhanced/matrix/progress','/api/shop-enhanced/matrix/visit']);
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
