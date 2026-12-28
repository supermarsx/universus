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
