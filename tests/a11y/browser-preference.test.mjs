import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens','base','components','account'].map(key => read('src/styles/' + key + '.css')).join('\n').replace(/@font-face\s*\{[^}]*\}/g,'');

const social=read('src/client/social/notifications.js');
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
    const icon=()=>'',signedOut=false,formatNumber=String,pretty=String,loading=()=>{},finish=()=>{},notify=()=>{},withButtonLock=(b,fn)=>fn();
    const refusal=()=> ' disabled aria-disabled="true"',panelHead=()=>'',noticeType=String,named=String,id=String,numeric=Number,failure=(_,err)=>{throw err};
    const dataTable=({rows,columns})=>rows.map(row=>columns.map(c=>c.html(row)).join('')).join('');
    window.types=[{type:'under_attack',group:'combat',browser:false,mandatory:true,inApp:true,minPriority:1},
      {type:'build_complete',group:'combat',browser:true,inApp:false,minPriority:1}];
    window.bulk=[];
    const feedback=(root,line)=>$('.form-feedback',root).textContent=line;
    window.saved=[]; window.requests=[]; window.applied=[]; window.sent=0; window.device='default';
    const current=window.current={allowed:true,enabled:false,priorityFloor:2,minPriority:1,minCooldownSeconds:20,cooldownSeconds:10,
      backgroundOnly:true,showPreview:true,previewAllowed:false,silent:false,promptAllowed:true,promptDismissed:false};
    const browserAlerts={permission:()=>device,apply:s=>applied.push(s),test:async()=>++window.sent>0,
      request:async()=>{requests.push(navigator.userActivation.isActive);return (window.device=window.answer)==='granted'}};
    const captureApi=async path=>({ok:true,value:path==='/api/notifications/browser'?structuredClone(current):{}});
    const keyboardNavigation={apply:()=>{}};
    const api=async (path,options)=>{
      if(path==='/api/notifications/preferences'){
        if(options?.method==='PUT'){
          if(window.columnError)throw Error('offline');
          const change=JSON.parse(options.body);
          bulk.push(change);
          for(const row of types)if((!change.group || row.group===change.group) && !(row.mandatory&&change.channel==='inApp'))row[change.channel]=change.enabled;
        }
        return structuredClone(types);
      }
      if(path==='/api/notifications/preferences/under_attack')return Object.assign(types[0],JSON.parse(options.body));
      if(path!='/api/notifications/browser'||options.method!=='PUT')throw Error('wrong endpoint');
      if(window.offline)throw Error('offline');
      const body=JSON.parse(options.body);
      saved.push(body);
      return structuredClone(Object.assign(current,body));
    };
    ${read('src/client/account/fields.js')}
    ${read('src/client/account/profile.js')}
    ${social.slice(social.indexOf('  const NOTICE_WAYS'),social.indexOf('  // --- Sound and browser alerts'))}
    window.showChoices=()=>{document.body.dataset.browserAllowed='true';return showNoticeChoices(document.body)};
    window.show=()=>loadChannels(document.body);
    await show();
  })()`);
  assert.equal(await js('q("#browser-notifications a").getAttribute("href")'),'/notifications?tab=choices');
  assert.equal(await js('q("[data-alert=showPreview]").disabled'),true);
  assert.equal(await js('q("[data-alert=minPriority]").value'),"2");
  assert.equal(await js('q("[data-alert=cooldownSeconds]").min'),"20");
  assert.equal(await js('q("[data-device-test]").disabled'),true);
  assert.equal(await js('q("[data-column=browser]").indeterminate'),true);
  assert.equal(await js('q("[data-column=inApp]").checked'),false);
  await tab.click('[data-column=inApp]');
  await tab.click('[data-column=inApp]');
  assert.deepEqual(await js('bulk'),[{channel:'inApp',enabled:true},{channel:'inApp',enabled:false}]);
  assert.deepEqual(await js('Array.from(document.querySelectorAll("[data-channel=inApp]"),i=>i.checked)'),[true,false]);
  await js('window.columnError=true');
  await tab.click('[data-column=sound]');
  assert.equal(await js('q("[data-column=sound]").checked'),false);
  await js('window.columnError=false');
  await tab.click('[data-channel=browser]');
  assert.equal(await js('q("[data-column=browser]").checked'),true);
  await tab.click('[data-column=browser]');
  assert.deepEqual(await js('types.map(row=>row.browser)'),[false,false]);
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
  assert.equal(await js('q("[data-column=browser]").disabled'),true);
  await tab.size(320,740);
  assert.equal(await js('q("#browser-notifications").scrollWidth<=q("#browser-notifications").clientWidth'),true);
  await js('showChoices()');
  await tab.click('[data-column=email]');
  assert.deepEqual(await js('types.map(row=>row.email)'),[true,true]);
  await js("types.push({type:'offer',group:'trade',email:true}),showChoices()");
  await tab.click('[data-channel-section="combat"] [data-column=email]');
  assert.deepEqual(await js('types.map(row=>row.email)'),[false,false,true]);
  await js('show()');
  assert.equal(await js('q("[data-column=email]").indeterminate'),true);
  await tab.click('[data-channel-section="trade"] [data-column=email]');
  assert.deepEqual(await js('types.map(row=>row.email)'),[false,false,false]);
  assert.deepEqual(tab.errors,[]);
});
