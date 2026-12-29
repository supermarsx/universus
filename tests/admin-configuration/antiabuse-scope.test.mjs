import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file=>readFileSync(new URL('../../crates/app-admin-web/'+file,import.meta.url),'utf8');
const platform = read('src/client/configuration/platform.js');
const code = platform.slice(platform.indexOf('  async function showRuleScope'),platform.indexOf('  const ruleName =',platform.indexOf('  async function showRuleScope')));

test('switching rule scope detaches stale global and universe responses',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  const js=expr=>tab.js(expr);
  await js(`(async()=>{
    const $=window.q=(s,r=document)=>r.querySelector(s),t=k=>texts[k]||k,texts=${read('locales/en-US/configuration.json')},escapeHtml=String;
    const replaceStaffAddress=url=>{window.selected=url.searchParams.get('universe')},staffAddress=()=>new URL('https://local.test/anticheat-rules?universe=3');
    const readPlaces=async()=>({universes:[{id:2,name:'East'},{id:3,name:'West'},{id:4,name:'Old',mergedInto:3}]});
    window.result={};
    const showRules=(target,world)=>{result[world?.id||0]=()=>target.textContent=world?.name||'Global'};
    ${code}
    await showRuleScope(document.body,{});
    window.pick=value=>{$('#rule-scope').value=value;$('#rule-scope').dispatchEvent(new Event('change'))};
  })()`);
  assert.equal(await js('q("#rule-scope").value'),'3');
  assert.equal(await js('q("#rule-scope").options.length'),3);
  assert.equal(await js('(pick(2),result[2](),result[3](),q("[data-scoped-rules]").textContent)'),'East');
  assert.equal(await js('selected'),'2');
  assert.equal(await js('(pick(""),result[0](),result[2](),q("[data-scoped-rules]").textContent)'),'Global');
  assert.equal(await js('selected'),null);
  assert.deepEqual(tab.errors,[]);
});
