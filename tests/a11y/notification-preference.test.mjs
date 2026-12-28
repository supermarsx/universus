import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = name => readFileSync(new URL('../../crates/app-web-frontend/src/client/account/' + name + '.js', import.meta.url), 'utf8');

test('bell follows universe policy, personal preferences and reset independently of shortcuts', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(async () => {
    const $ = (s, r=document) => r.querySelector(s), $$ = (s,r=document) => Array.from(r.querySelectorAll(s));
    document.body.innerHTML='<section hidden></section>';
    const meta=()=>'',t=String,escapeHtml=String,jsonBody=JSON.stringify,registerView=()=>{};
    const signedOutHandlers = new Set(), signedOut=false, realtime={on(){}};
    const current = window.current = {keyboardNavigation:false, notificationPopup:true,notificationPopupAllowed:true,notificationPopupInherited:true};
    const captureApi = async () => ({ok:true,value:structuredClone(current)});
    const feedback=(root,line)=>$('.form-feedback',root).textContent=line;
    window.saved=[];
    window.changes=[];
    const api=async (path,request) => {
      if(path!='/api/themes/user/preferences'||request.method!='PUT')throw Error('wrong endpoint');
      const body=JSON.parse(request.body);
      saved.push(body);
      if(window.offline)throw Error('offline');
      current.notificationPopupInherited=body.notificationPopup===null;
      current.notificationPopup=body.notificationPopup??true;
      return structuredClone(current);
    };
    ${read('fields')}
    ${read('keyboard')}
    ${read('profile')}
    window.enabled=keyboardNavigation.notificationPopup;
    document.addEventListener('notificationpopupchange',()=>changes.push(enabled()));
    keyboardNavigation.start();
    window.show=()=>popupPreference($('section'));
    await show();
  })()`);
  assert.equal(await tab.js('enabled()'),true);
  await tab.click('[data-popup]');
  assert.equal(await tab.js('enabled()'),false);
  await tab.click('[data-popup-reset]');
  assert.equal(await tab.js('enabled()'),true);
  assert.deepEqual(await tab.js('saved'),[{notificationPopup:false},{notificationPopup:null}]);
  await tab.js('window.offline=true');
  await tab.click('[data-popup]');
  assert.equal(await tab.js('document.querySelector("[data-popup]").checked && enabled()'),true);
  await tab.js('(current.notificationPopupAllowed=false,show())');
  assert.equal(await tab.js('document.querySelector("[data-popup]").disabled'),true);
  assert.deepEqual(await tab.js('changes'),[true,false,true,false]);
  assert.deepEqual(tab.errors,[]);
});
