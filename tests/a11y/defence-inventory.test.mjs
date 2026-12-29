import { withFonts } from '../browser-fonts.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
test('planetary defenses show hit points per battery and contributions to the total', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(360,780);
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(withFonts(['tokens','base','components','gameplay','tooltip'].map(file=>read('src/styles/'+file+'.css')).join('\n')))};
    const texts=${read('locales/en-US/gameplay.json')};
    const language='en-US', signedOutHandlers=new Set(), t=k=>texts[k], escapeHtml=v=>String(v).replaceAll('"','&quot;'), icon=()=>'', art={html:()=>''};
    const DEFENCES=['rocket_launcher'], FLYING=[], statNumber=String, formatNumber=String, statLabel=String,
      combatFields=[['attack','spec.attack'],['shield','spec.shield'],['structure','spec.integrity']],
      queuePortrait=()=>'<span></span>', unitName=()=> 'Rocket launcher';
    ${read('src/client/tooltip.js')}
    ${read('src/client/gameplay/shipyard.js')}
    const baseStats={hull:200,attack:80,structure:2000,shield:20};
    document.body.innerHTML=defenceInventory(new Map([['rocket_launcher',3]]),new Map([['rocket_launcher',{baseStats,stats:{...baseStats,hull:240}}]]));
  })()`);
  const point=await page.js('(()=>{const r=document.querySelector(".defence-inventory button").getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+10}})()');
  await page.cdp('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
  assert(await page.until('document.querySelector("#tip")?.innerText.includes("200 → 240 × 3 = 720")'));
  await page.key('Escape');
  await page.js('document.querySelector(".unit-summary div:last-child").focus()');
  assert(await page.until('document.querySelector("#tip")?.innerText.includes("Rocket launcher") && document.querySelector("#tip").innerText.includes("720")'));
  assert.deepEqual(page.errors,[]);
});
