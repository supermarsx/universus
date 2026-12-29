import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens','base','components','account'].map(key => read('src/styles/' + key + '.css')).join('\n').replace(/@font-face\s*\{[^}]*\}/g,'');

test('browser notifications require a gesture and preserve choices, privacy limits and prompt reset',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  await tab.size(375,780);
  const js=expr=>tab.js(expr);
  await js(`(async()=>{
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $=window.q=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>Array.from(r.querySelectorAll(s));
    const meta=()=>'',t=k=>texts[k]||k,texts=${read('locales/en-US/account.json')},escapeHtml=String,jsonBody=JSON.stringify,registerView=()=>{};
    const signedOut=false,formatNumber=String,pretty=String,loading=()=>{},finish=()=>{},notify=()=>{},withButtonLock=(b,fn)=>fn();
    const dataTable=({rows,columns})=>'<table><tbody><tr><td>'+columns[3].html(rows[0])+'</td></tr></tbody></table>';
    const feedback=(root,line)=>$('.form-feedback',root).textContent=line;
    window.saved=[]; window.requests=[]; window.applied=[]; window.sent=0; window.device='default';
    const current=window.current={allowed:true,enabled:false,priorityFloor:2,minPriority:1,minCooldownSeconds:20,cooldownSeconds:10,
      backgroundOnly:true,showPreview:true,previewAllowed:false,silent:false,promptAllowed:true,promptDismissed:false};
    const browserAlerts={permission:()=>device,apply:s=>applied.push(s),test:async()=>++window.sent>0,
      request:async()=>{requests.push(navigator.userActivation.isActive);return (window.device=window.answer)==='granted'}};
    const captureApi=async path=>({ok:true,value:path==='/api/notifications/browser'?structuredClone(current):{}});
    const keyboardNavigation={apply:()=>{}};
    const api=async (path,options)=>{
      if(path==='/api/notifications/preferences')return [{type:'under_attack',group:'combat',browser:false}];
      if(path==='/api/notifications/preferences/under_attack')return JSON.parse(options.body);
      if(path!='/api/notifications/browser'||options.method!=='PUT')throw Error('wrong endpoint');
      if(window.offline)throw Error('offline');
      const body=JSON.parse(options.body);
      saved.push(body);
      return structuredClone(Object.assign(current,body));
    };
    ${read('src/client/account/fields.js')}
    ${read('src/client/account/profile.js')}
    window.show=()=>loadChannels(document.body);
    await show();
  })()`);
  assert.equal(await js('q("#browser-notifications a").getAttribute("href")'),'/notifications?tab=choices');
  assert.equal(await js('q("[data-alert=showPreview]").disabled'),true);
  assert.equal(await js('q("[data-alert=minPriority]").value'),"2");
  assert.equal(await js('q("[data-alert=cooldownSeconds]").min'),"20");
  assert.equal(await js('q("[data-device-test]").disabled'),true);
  await tab.click('[data-channel=browser]');
  assert.deepEqual(await js('requests'),[]);
  await js('window.answer="denied"');
  await tab.click('[data-alert=enabled]');
  assert.deepEqual(await js('requests'),[true]);
  assert.deepEqual(await js('saved'),[]);
  assert.equal(await js('q("[data-alert=enabled]").disabled'),true);
  await js('(window.device="default",window.answer="granted",show())');
  await tab.click('[data-alert=enabled]');
  assert.deepEqual(await js('saved'),[{enabled:true}]);
  await tab.click('[data-device-test]');
  assert.equal(await js('sent'),1);
  await js('window.offline=true');
  await tab.click('[data-alert=silent]');
  assert.equal(await js('q("[data-alert=silent]").checked'),false);
  await js('window.offline=false');
  await tab.click('[data-alert=enabled]');
  await tab.click('[data-prompt-reset]');
  assert.deepEqual(await js('saved'),[{enabled:true},{enabled:false,promptDismissed:true},{promptDismissed:false}]);
  assert.equal(await js('applied.at(-1).promptDismissed'),false);
  await js('(current.allowed=false,show())');
  assert.equal(await js('q("[data-channel=browser]").disabled && q("[data-alert=enabled]").disabled'),true);
  assert.deepEqual(tab.errors,[]);
});
