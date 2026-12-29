import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file, import.meta.url), 'utf8');
const part = (file,start,end) => {
  const src = read(file);
  return src.slice(src.indexOf(start),src.indexOf(end,src.indexOf(start)));
};

test('switching planners preserves battle drafts and production previews never save', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(() => {
    document.body.innerHTML='<main><input id="draft" value="127"></main>';
    const $=window.q=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
    const language='en-US', t=String, numeric=Number, signed=String, id=String, icon=()=>'', escapeHtml=String,
      formatDuration=String, unitName=String, buildingName=String, loading=()=>{}, crossfade=f=>f(), query=()=>new URLSearchParams(),
      playerPaths={select(){}}, ruleKey=String, jsonBody=JSON.stringify;
    const RESOURCE_NAMES=['metal','crystal','deuterium'];
    const RESOURCE_LABELS=Object.fromEntries(RESOURCE_NAMES.map(k=>[k,()=>k]));
    window.calls=[];
    const captureApi=async (path,options)=>{
      calls.push([path,options.method || 'GET']);
      if(!options.body) return {ok:true,value:{metalMine:50}};
      const settings=JSON.parse(options.body);
      if(settings.autoBalance) settings.metalMine=70;
      return {ok:true,value:{settings,energy:{supply:100,demand:80,net:20},productionPerHour:{metal:settings.metalMine,crystal:0,deuterium:0}}};
    };
    ${part('components.js','  function wireTabs','  /** Opens a')}
    ${part('social/shared.js','  const tabStrip','  const panelHead')}
    ${part('gameplay/overview.js','  const OUTPUT_KEYS','  async function openProduction')}
    ${read('gameplay/simulator_planners.js')}
    simulatorPlanners($('main'),{name:'Home',id:1,buildings:{metalMine:2}},[],{});
  })()`);
  await tab.click('#tab-production');
  assert(await tab.until('q("[data-estimate]").innerText.includes("50")'));
  await tab.click('[data-full]');
  assert(await tab.until('q("[data-estimate]").innerText.includes("100")'));
  await tab.click('[data-balance]');
  assert(await tab.until('q("#output-metalMine").value==="70"'));
  await tab.js('q(".output-preview select").value="24",q(".output-preview select").dispatchEvent(new Event("change",{bubbles:true}))');
  assert.match(await tab.js('q(".output-preview").innerText'),/1200 → 1680/);
  await tab.click('#tab-combat');
  assert.equal(await tab.js('q("#draft").value'),'127');
  assert.equal(await tab.js('calls.every(([path,m])=>m==="GET" || path.endsWith("/production-preview"))'), true);
  assert.deepEqual(tab.errors, []);
});
