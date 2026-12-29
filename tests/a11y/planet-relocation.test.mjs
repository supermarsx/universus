import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file=>readFileSync(new URL('../../crates/app-web-frontend/'+file,import.meta.url),'utf8');
const clip = (file,start,end) => {
  const script=read('src/client/'+file+'.js');
  return script.slice(script.indexOf(start),script.indexOf(end,script.indexOf(start)));
};
const overview=clip('gameplay/overview','  async function relocationAvailable','  function refreshOverview');
const dialogs=clip('components','  function openDialog','  const NOTICE_ICONS');
const lock=clip('core','  async function withButtonLock','  /**');
const texts=Object.assign({},...['shell','gameplay'].map(file=>JSON.parse(read('locales/en-US/'+file+'.json'))));
const css=['tokens','base','components','gameplay'].map(file=>read('src/styles/'+file+'.css')).join('\n').replace(/@font-face\s*\{[^}]*\}/g,'');

test('relocation validates bounds, binds charge and origin, and refuses a blocked or hidden move', async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  const js=expr=>tab.js(expr);
  await tab.size(375,780,true);
  await js(`(async()=>{
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    document.body.innerHTML='<button hidden>Open</button>';
    const $=window.q=(s,r=document)=>r.querySelector(s),texts=${JSON.stringify(texts)};
    const t=(key,values={})=>Object.entries(values).reduce((s,[k,v])=>s.replace('{'+k+'}',v),texts[key]||key);
    const signedOut=false,id=String,meta=()=>window.staff,escapeHtml=String,formatNumber=String,numeric=Number,
      formatDuration=String,shortMoment=String,place=p=>'['+[p.galaxy,p.system,p.position].join(':')+']';
    const quote=window.quote={enabled:true,eligible:true,cost:300,remaining:2,limit:3,hours:48,cooldownHours:6,
      balance:450,expiresAtUnix:2100000000,galaxy:1,system:2,position:3,maxGalaxy:2,maxSystem:99,maxPosition:15};
    window.calls=[];window.output=[];
    const api=async()=>structuredClone(quote),captureApi=async()=>({ok:true,value:quote});
    const send=async(path,body)=>{calls.push({path,body});if(window.reject)throw Object.assign(Error('rejected'),{code:'relocation_changed',status:409});return body};
    const feedback=(root,line)=>$('.form-feedback',root).textContent=line,notify=msg=>output.push(msg.text),shell={refresh(){output.push('refresh')}};
    ${clip('gameplay/fleet','  const commands =','  /** Which way')}
    ${dialogs}
    ${lock}
    ${overview}
    const planet={id:14,name:'New Dawn'};
    window.show=async()=>wireRelocation($('button'),planet,{galaxy:2,system:4,position:5},relocationAvailable(planet),()=>output.push('reload'));
    window.order=at=>relocationOrder(quote,at);
    window.staff=true;await show();
  })()`);
  assert.equal(await js('q("button").hidden'),true);
  await js('(window.staff=false,quote.enabled=false,show())');
  assert.equal(await js('q("button").hidden'),true);
  await js('(quote.enabled=true,quote.eligible=false,quote.reason="relocation_busy",show())');
  await tab.click('button');
  assert.match(await js('q("dialog").textContent'),/missiles/);
  assert.equal(await js('q("form")'),null);
  await tab.click('[data-close]');
  await js('quote.eligible=true');
  for(const at of [[1,2,3],[1,1,16],[3,4,5],[2,100,1],[1,1,1.1],[1,0,1]]) {
    assert.equal(await js('order({galaxy:'+at[0]+',system:'+at[1]+',position:'+at[2]+'})'),null);
  }
  await tab.click('button');
  assert.equal(await js('q("dialog").scrollWidth<=q("dialog").clientWidth'),true);
  await tab.click('form [type="submit"]');
  assert.match(await js('q("#confirm-text").textContent'),/New Dawn.*\[1:2:3\].*\[2:4:5\].*300 Dark Matter/);
  await tab.click('dialog:last-of-type [data-close]');
  assert.deepEqual(await js('calls'),[]);
  await js('window.reject=true');
  await tab.click('form [type="submit"]');
  await tab.click('[data-confirm]');
  assert(await tab.until('q(".form-feedback").textContent.includes("price or origin changed")',2000),JSON.stringify([tab.errors,await js('[calls,output,document.body.innerText]')]));
  await js('window.reject=false');
  await tab.click('form [type="submit"]');
  await tab.click('[data-confirm]');
  const command={path:'/api/planets/14/relocate',body:{galaxy:2,system:4,position:5,fromGalaxy:1,fromSystem:2,fromPosition:3,cost:300}};
  assert(await tab.until('output.includes("reload")',2000));
  const calls=await js('calls');
  const ids=calls.map(({body})=>body.commandId);
  assert.notEqual(ids[0],ids[1]);
  assert.match(ids[0],/^[a-f0-9]{32}$/);
  for(const item of calls)delete item.body.commandId;
  assert.deepEqual(calls,[command,command]);
  assert.deepEqual(await js('output'),['New Dawn has moved to [2:4:5].','refresh','reload']);
  assert.deepEqual(tab.errors,[]);
});
