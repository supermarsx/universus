import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/'+file,import.meta.url),'utf8');
const source = read('social/browser_alerts.js');

test('an isolated Chrome profile delivers only eligible notifications through the service worker', async t => {
  const server = createServer((req,res)=>{
    if (req.url === '/sw.js') {
      res.setHeader('content-type','application/javascript');
      res.end('const BUILD="test", SHELL=[], PAGES=["/notifications","/overview"], LANGUAGES={};\n'+read('worker.js'));
    } else {
      res.setHeader('content-type','text/html');
      res.end('<!doctype html><html><body><div hidden id="invite"></div></body></html>');
    }
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>server.close());
  const origin='http://127.0.0.1:'+server.address().port;
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  await tab.go(origin);
  await tab.cdp('Browser.grantPermissions',{origin,permissions:['notifications']});
  await tab.js(`(async()=>{
    const signedOut=false, language='en-US', meta=k=>k==='service-worker'?'on':'';
    const noticeAddress=()=>'/overview', noticeTitle=()=> 'Visible title',noticeText=()=> 'Private coordinates';
    const t=k=>k;
    window.settings={enabled:true,allowed:true,backgroundOnly:true,previewAllowed:false,showPreview:true,
      silent:true,minPriority:1,priorityFloor:4,cooldownSeconds:0,minCooldownSeconds:0};
    const captureApi=async()=>({ok:true,value:settings});
    ${source}
    window.alerts=browserAlerts;
    await navigator.serviceWorker.register('/sw.js');
    window.reg=await navigator.serviceWorker.ready;
    window.sendOne=(id,priority=5)=>alerts.deliver([{id,priority}]);
    window.list=async()=> (await reg.getNotifications()).map(n=>[n.title,n.body,n.data.address,n.silent]);
  })()`);
  assert.equal(await tab.js('alerts.permission()'),'granted');
  await tab.js('sendOne(1)');
  assert.deepEqual(await tab.js('list()'),[]);
  await tab.js('settings.backgroundOnly=false');
  await tab.js('sendOne(2,3)');
  assert.deepEqual(await tab.js('list()'),[]);
  await tab.js('sendOne(3)');
  assert.deepEqual(await tab.js('list()'),[['social.browser.private','','/overview',true]]);
  await tab.js('settings.allowed=false');
  await tab.js('sendOne(4)');
  assert.equal((await tab.js('list()')).length,1);
  await tab.js('Object.assign(settings,{allowed:true,previewAllowed:true})');
  await tab.js('sendOne(5)');
  assert.ok((await tab.js('list()')).some(item=>item[1]==='Private coordinates'));
  await tab.js('settings.minCooldownSeconds=60');
  await tab.js('sendOne(6)');
  assert.equal((await tab.js('list()')).length,2);
  assert.ok(await tab.js('alerts.test()'));
  await tab.js('(async()=>{for(const n of await reg.getNotifications())n.close()})()');
  assert.deepEqual(tab.errors,[]);
});

test('the overview never requests permission until a player opts in',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  await tab.js(`(async()=>{
    const signedOut=false,meta=()=>'',t=k=>k,icon=()=>'',escapeHtml=String,$=(q,r)=>r.querySelector(q);
    const jsonBody=JSON.stringify, notify=()=>{}, feedback=()=>{},withButtonLock=(b,fn)=>fn();
    window.calls=[];
    const Notification={permission:'default',requestPermission:async()=>{calls.push('permission');return window.answer}};
    const globalThis={Notification,isSecureContext:true};
    const captureApi=async path=>({ok:true,value:path.endsWith('preferences')?[{type:'under_attack',inApp:true}]:
      {allowed:true,promptAllowed:!window.blocked,enabled:false,promptDismissed:false}});
    const api=async(path,{body})=>{calls.push([path,JSON.parse(body)]);return JSON.parse(body)};
    ${source}
    window.invite=async()=>{document.body.innerHTML='<section hidden></section>';await browserAlerts.invite(document.querySelector('section'))};
    window.blocked=true;
    await invite();
  })()`);
  assert.equal(await tab.js('document.querySelector("section").hidden'),true);
  await tab.js('window.blocked=false');
  await tab.js('invite()');
  assert.deepEqual(await tab.js('calls'),[]);
  await tab.click('[data-dismiss]');
  assert.deepEqual(await tab.js('calls'),[['/api/notifications/browser',{promptDismissed:true}]]);
  await tab.js('invite()');
  await tab.js('window.answer="denied"');
  await tab.click('[data-allow]');
  assert.equal(await tab.js('calls.length'),2);
  await tab.js('window.answer="granted"');
  await tab.click('[data-allow]');
  assert.deepEqual(await tab.js('calls.slice(1)'),['permission','permission',
    ['/api/notifications/preferences/under_attack',{browser:true}],
    ['/api/notifications/browser',{enabled:true,promptDismissed:true}]]);
  assert.deepEqual(tab.errors,[]);
});
