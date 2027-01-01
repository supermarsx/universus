import { withFonts } from '../browser-fonts.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const ships = read('src/client/gameplay/shared.js').split('\n').find(line => line.includes('const FLYING ='));
const words = JSON.parse(read('locales/en-US/gameplay.json'));

test('fleet inventory totals flying and stationary units, shows cargo last and handles an empty colony', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(360, 780);
  const flying = await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(withFonts(['tokens','base','components','gameplay','tooltip'].map(file=>read('src/styles/'+file+'.css')).join('\n')))};
    const texts=${JSON.stringify(words)}, language='en-US', signedOutHandlers=new Set();
    const t=k=>texts[k], escapeHtml=v=>String(v).replaceAll('"','&quot;'), icon=()=>'', art={html:()=>''};
    ${ships}
    const DEFENCES=['rocket_launcher'], statNumber=String, formatNumber=String, statLabel=(_,name)=>t('gameplay.'+name),
      combatFields=[['attack','spec.attack'],['shield','spec.shield'],['structure','spec.integrity']],
      queuePortrait=()=>'<span></span>', unitName=key=>t('gameplay.unit.'+key), place=from=>'['+from.planetId+']',
      emptyState=text=>'<p data-empty>'+escapeHtml(text)+'</p>';
    ${read('src/client/tooltip.js')}
    ${read('src/client/gameplay/shipyard.js')}
    const from={name:'Talos',kind:'planet',planetId:7};
    const held=new Map(), options=new Map();
    function add(key,count,attack,shield,structure,hull,cargo) {
      held.set(key,count);
      const stats={attack,shield,structure,hull,cargo};
      options.set(key,{baseStats:{...stats,cargo:cargo/2},stats});
    }
    for (const key of FLYING) add(key,2,1,2,3,4,10);
    add('excavator',3,0,3,5,7,999);
    add('solar_satellite',4,0,4,6,8,999);
    add('rocket_launcher',100,100,100,100,100,100);
    document.body.innerHTML='<main>'+defenceInventory(held,options,from)+'</main>';
    window.clearFleet=()=>{document.querySelector('main').innerHTML=defenceInventory(new Map(),options,from);};
    return FLYING;
  })()`);
  const n = flying.length * 2;
  assert.equal(await page.js('document.querySelector("main h2").textContent'), words['gameplay.overview.stationed'] + ' · Talos [7]');
  const keys = await page.js('Array.from(document.querySelectorAll("main [data-thing]"),node=>node.dataset.thing)');
  assert.deepEqual(keys.sort(), [...flying,'excavator','solar_satellite'].map(key=>'u-'+key).sort());
  assert.equal(await page.js('document.querySelector("main .count-badge").textContent'), String(n + 7));
  assert.deepEqual(await page.js('Array.from(document.querySelectorAll(".unit-summary dd"),node=>Number(node.textContent))'),
    [n, n*2+25, n*3+39, n*4+53, n*10]);
  assert.equal(await page.js('document.querySelector(".unit-summary div:last-child dt").textContent'), words['gameplay.spec.cargo']);
  assert.ok(await page.js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'));
  await page.cdp('Emulation.setFocusEmulationEnabled', {enabled:true});
  await page.key('Tab');
  assert.equal(await page.js('document.activeElement.dataset.thing'), 'u-small_cargo');
  assert.ok(await page.until('document.querySelector("#tip")?.innerText.includes("5 → 10 × 2 = 20")'));
  await page.key('Escape');
  await page.js('clearFleet()');
  assert.equal(await page.js('document.querySelectorAll("main [data-thing],main .unit-summary").length'), 0);
  assert.equal(await page.js('document.querySelector("main .count-badge").textContent'), '0');
  assert.equal(await page.js('document.querySelector("main [data-empty]").textContent'), words['gameplay.fleet.no_ships']);
  assert.deepEqual(page.errors, []);
});
