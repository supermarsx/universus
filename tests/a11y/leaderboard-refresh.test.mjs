import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file + '.js', import.meta.url), 'utf8');
const components = read('components');

test('rank history shares a board snapshot across categories and skips repeated pointer writes', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(async () => {
    const $=(key,r=document)=>r.querySelector(key), $$=(key,r=document)=>[...r.querySelectorAll(key)];
    const language='en-US', t=(key,a)=>a?.points!=null?String(a.points):key, escapeHtml=String;
    const formatNumber=String, formatCompact=String, numeric=Number, id=String;
    const playerLink=(_,name)=>name, allianceLink=(_,tag)=>tag, playerName=String;
    const tipSign=()=>'',tipCard=()=>'',tipWord=String,tipText=()=>'',pager=()=>'',panelHead=()=>'',emptyState=()=>'-';
    const pageHead={fill(){}}, query=()=>new URLSearchParams(),playerPaths={expand:()=>new URL(location.href)};
    const wireTabs=(node,fn)=>node.onclick=e=>fn(e.target),loading=()=>{},finish=()=>{},failure=(_,err)=>{throw err};
    window.ticks=0;
    const performance = {now:()=>window.ticks};
    const days=Array.from({length:90},(_,i)=>({day:new Date(Date.UTC(2026,0,i+1)).toISOString().slice(0,10),
      scores:{total:i,economy:i+100,research:i+200,military:i+300},ranks:{}}));
    const entries=Array.from({length:50},(_,i)=>({id:i+1,name:'Pilot'+i,tag:'A'+i,members:2,rank:i+1,points:i}));
    window.calls=[];
    const api=async path=>{
      calls.push(path);
      if(path.includes('/history?')) {
        if(window.hold) await new Promise(resolve=>window.release=resolve);
        return {days};
      }
      return {page:1,pages:2,total:100,entries};
    };
    ${components.slice(components.indexOf('function dataTable('),components.indexOf('  // Give fast views'))}
    ${read('social/leaderboard')}
    document.body.innerHTML='<main></main>';
    window.openBoard=()=>loadLeaderboard($('main'));
    window.selectKind=kind=>$('[name=category][value='+kind+']').click();
    window.move=(steps=180)=>{
      const plot=$('.score-plot');
      const box=plot.getBoundingClientRect();
      for(let i=0;i<steps;i++)plot.dispatchEvent(new PointerEvent('pointermove',{clientX:box.left+i*box.width/steps}));
    };
    window.historyCalls=()=>calls.filter(url=>url.includes('/history?')).length;
    window.hold=true;
    window.initial=openBoard();
    selectKind('economy');
    selectKind('research');
  })()`);

  assert.equal(await tab.js('historyCalls()'),1);
  await tab.js('(hold=false,release(),initial)');
  const readout = 'document.querySelector("[data-readout]").textContent';
  assert.equal(await tab.js(readout),'289');
  assert.equal(await tab.js('document.querySelectorAll("#ranking-table tbody tr").length'),50);
  assert.equal(await tab.js('calls.length-historyCalls()'),3);
  assert.deepEqual(await tab.js(`(() => {
    const plot=document.querySelector('.score-plot');
    const readout=document.querySelector('[data-readout]');
    const cross=plot.querySelector('.cross');
    const observer=new MutationObserver(()=>{});
    observer.observe(readout,{childList:true});
    observer.observe(cross,{attributes:true});
    move(360);
    const writes=observer.takeRecords().length;
    plot.dispatchEvent(new PointerEvent('pointerleave'));
    const reset=readout.textContent==='289' && !cross.getAttribute('d');
    move(1);
    observer.disconnect();
    return {writes,reset,first:readout.textContent};
  })()`),{writes:180,reset:true,first:'200'});
  await tab.js("selectKind('military')");
  assert.equal(await tab.js(readout),'389');
  assert.equal(await tab.js('historyCalls()'),1);
  await tab.js("(ticks=31000,selectKind('total'))");
  assert.equal(await tab.js('historyCalls()'),2);
  await tab.js('document.querySelector("#tab-alliances").click()');
  assert.equal(await tab.js('historyCalls()'),3);
  await tab.js('document.querySelector("#tab-global").click()');
  assert.equal(await tab.js('document.querySelector("#ranking-history").hidden'),true);
  await tab.js('document.querySelector("#tab-players").click()');
  assert.equal(await tab.js('historyCalls()'),4);
  assert.equal(await tab.js('calls.length-historyCalls()'),8);
  assert.deepEqual(tab.errors, []);
});
