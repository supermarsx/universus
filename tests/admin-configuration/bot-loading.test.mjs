import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/src/client/' + file, import.meta.url), 'utf8');
const common = read('configuration/common.js');
const session = read('session.js');
const components = read('../../../app-web-frontend/src/client/components.js');

test('bot overview and list share one revision and overview per refresh', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(() => {
    const $ = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    const views={}, registerView=(key,fn)=>views[key]=fn, language='en-US', t=String, can=()=>false;
    const escapeHtml=String, formatNumber=String, formatDateTime=String, tipText=()=>'',statusChip=String;
    const loading=()=>{},finish=()=>{}, failure=(_,error,retry)=>{ if(_.hasAttribute('data-list')) window.retry=retry; }, page={root:document.body};
    const withButtonLock=(_,fn)=>fn();
    document.body.innerHTML='<main></main>';
    window.calls=[];
    const staffApi=async path=>{
      const key=path.split('?')[0].split('/').pop();
      calls.push(key);
      if(key==='overview' && window.rejectSummary) throw Error('unavailable');
      await new Promise(resolve=>setTimeout(resolve, key==='overview'?65:25));
      if(key==='revision') return {revision:42};
      if(key==='places') return {shards:[{shardId:'one'}]};
      if(key==='overview') return {enabled:true,universes:[{universeId:1,name:'First',paused:window.paused,active:52}]};
      const next=path.includes('after=');
      return {bots:Array.from({length:next?1:51},(_,i)=>({id:i+(next?52:1),username:'Pilot'+i,universeId:1,state:'active',personality:'casual',difficulty:3,nextTurnAt:100})),nextAfter:next?null:51};
    };
    ${components.slice(components.indexOf('function dataTable('),components.indexOf('  // Give fast views'))}
    ${session.slice(session.indexOf('  function shardPages('),session.indexOf('  async function serverNames'))}
    ${common}
    ${read('configuration/game.js')}
    window.draw=()=>views.bots($('main'));
  })()`);

  const paths = () => tab.js('calls.slice().sort()');
  await tab.js('draw()');
  assert.deepEqual(await paths(), ['bots','overview','places','revision']);
  assert.equal(await tab.js('document.querySelectorAll("[data-list] tbody tr").length'), 50);
  await tab.js('calls.length=0,window.paused=true,document.querySelector("[data-act=next]").click()');
  await tab.until('document.querySelectorAll("[data-list] tbody tr").length===2');
  assert.deepEqual(await paths(), ['bots','overview','revision']);
  assert.equal(await tab.js('document.querySelector("[data-list] tbody").textContent.includes("configuration.bots.state.paused")'), true);
  await tab.js('calls.length=0,window.rejectSummary=true,draw()');
  assert.deepEqual(await paths(), ['bots','overview','places','revision']);
  await tab.js('calls.length=0,window.rejectSummary=false,window.paused=false,retry()');
  assert.deepEqual(await paths(), ['bots','overview','places','revision']);
  assert.equal(await tab.js('document.querySelectorAll("[data-list] tbody tr").length'), 50);
  assert.deepEqual(tab.errors, []);
});
