import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const script = readFileSync(new URL('../../crates/app-web-frontend/src/client/social/notifications.js', import.meta.url), 'utf8').split('  // --- How a player')[0];

test('a live arrival and a read from another tab update the open notification list without losing its sort or filters', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.js(`(async () => {
    const $ = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    document.body.innerHTML='<main></main>';
    const realtime = {on: f => {window.push = f; return () => {window.push = null;};}};
    const whenLeft = (root,fn) => {window.leave = fn;};
    const texts={}, language='en-US', t = String, shortOf=String, numeric=Number, unixOf=Number, formatNumber=String;
    const named=String, escapeHtml=String, icon=()=>'', pageHead={fill(){}}, describeFocus=()=>null;
    const wantedTab=()=> 'list', tabStrip=()=>'',tabPanel=(k,c,html)=>html,keepTab=()=>{};
    const wireDeeds=()=>{}, showNoticeChoices=()=>{}, finish=()=>{}, emptyState=String;
    const failure=(_,e)=>{throw e;};
    const rows = window.rows = [{id:1,title:'Arrival',type:'fleet_arrived',createdAt:100}];
    const id=encodeURIComponent, shell={refresh(){}}, withButtonLock=(b,fn)=>fn();
    window.requests=[];
    window.writes=[];
    const confirmAction = async opts => {window.dialog=opts;return window.sure};
    const send = async path => {
      const row = rows.find(row=>path.includes('/'+row.id+'/'));
      if (!row) throw Error(path);
      writes.push(path);
      if(path.endsWith('/delete')) rows.splice(rows.indexOf(row),1);
      else {row.archived=path.endsWith('/archive');row.isRead=true;}
    };
    const api = async (path,options) => {
      if (!options?.fresh) throw Error('stale request');
      requests.push(path);
      const params = new URL(path,'https://example.test/').searchParams;
      const matches = rows.filter(row => !!row.archived === params.has('archived') && (!params.has('unreadOnly') || !row.isRead)
        && row.title.includes(params.get('search')||''));
      return {items:structuredClone(matches),nextCursor:null};
    };
    ${script}
    await loadNotifications($('main'));
  })()`);
  const count = 'document.querySelectorAll("[data-notice-id]").length';
  assert.equal(await page.js(count), 1);
  await page.click('#only-unread');
  await page.click('[data-notice-sort="subject"]');
  await page.js('rows.unshift({id:2,title:"Zeta",type:"combat_report",createdAt:202}) && push({data:{eventType:"notification.created"}})');
  assert(await page.until(count + ' === 2'));
  assert.equal(await page.js('document.querySelector("[data-notice-id]").dataset.noticeId'), '1');
  await page.js('(rows[1].isRead=true, push({data:{eventType:"notification.read"}}))');
  assert(await page.until(count + ' === 1'));
  assert.equal(await page.js('document.querySelector("[data-notice-id]").dataset.noticeId'), '2');
  assert.equal(await page.js('document.querySelector("#only-unread").checked'), true);
  assert.equal(await page.js('document.querySelector("[aria-sort]").getAttribute("aria-sort")'), 'ascending');
  await page.click('[data-notice-action="archive"]');
  assert(await page.until(count + ' === 0'));
  await page.click('[data-notice-archive]');
  assert(await page.until(count + ' === 1'));
  assert.equal(await page.js('requests.at(-1)'),'/api/notifications?paged=true&limit=30&archived=true');
  await page.js(`(()=>{const q=document.querySelector('[data-notice-search]');q.value='Zeta +';q.dispatchEvent(new Event('input'))})()`);
  assert(await page.until(count + ' === 0'));
  assert.equal(await page.js('requests.at(-1)'),'/api/notifications?paged=true&limit=30&search=Zeta%20%2B&archived=true');
  await page.js('rows.unshift({id:3,title:"Zeta + test",type:"combat_report",isRead:true,archived:true,createdAt:303}) && push({data:{eventType:"notification.archived"}})');
  assert(await page.until(count + ' === 1'));
  await page.click('[data-notice-action="delete"]');
  assert.equal(await page.js('dialog.danger && writes.length === 1'),true);
  await page.js('window.sure=true');
  await page.click('[data-notice-action="delete"]');
  assert(await page.until(count + ' === 0'));
  await page.js(`(()=>{const q=document.querySelector('[data-notice-search]');q.value='';q.dispatchEvent(new Event('input'))})()`);
  assert(await page.until(count + ' === 1'));
  await page.click('[data-notice-action="restore"]');
  assert(await page.until(count + ' === 0'));
  assert.deepEqual(await page.js('writes'),['/api/notifications/2/archive','/api/notifications/3/delete','/api/notifications/2/restore']);
  await page.click('[data-notice-archive]');
  assert.equal(await page.js('requests.at(-1)'),'/api/notifications?paged=true&limit=30&unreadOnly=true');
  await page.js('leave()');
  assert.equal(await page.js('push === null'),true);
  assert.deepEqual(page.errors,[]);
});

test('bell preview follows live policy, marks a single item and releases listeners', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360,780);
  const source = readFileSync(new URL('../../crates/app-web-frontend/src/client/social/notifications.js', import.meta.url), 'utf8');
  await page.js(`(() => {
    const $ = (s,r=document) => r.querySelector(s);
    document.body.innerHTML='<a href="#inbox" id="alerts-link">Alerts</a>';
    const keyboardNavigation={notificationPopup:()=>window.enabled};
    const realtime = {on: f => {window.push = f; return () => {window.push = null;};}};
    const texts={}, t=String, shortOf=String, escapeHtml=String, icon=()=>'', id=String;
    const shell={refresh(){}}, withButtonLock=(b,fn)=>fn(), openDialog=d=>d.showModal();
    const rows = window.rows = Array.from({length:6},(_,id)=>({id,title:'Arrival '+id,type:'fleet_arrived',createdAt:100}));
    const api=async path=>{window.path=path;return {items:rows}};
    const send=async path=>{window.sent=path;rows[0].isRead=true};
    ${source}
    wireNoticePreview();
  })()`);
  await page.click('#alerts-link');
  assert.equal(await page.js('location.hash'), '#inbox');
  await page.js("window.enabled=true,document.dispatchEvent(new Event('notificationpopupchange'))");
  await page.click('#alerts-link');
  assert.ok(await page.until("document.querySelectorAll('.notice-preview li').length===5"));
  assert.equal(await page.js('window.path'),'/api/notifications?paged=true&limit=5');
  assert.equal(await page.js("document.querySelector('.notice-preview-links a').getAttribute('href')"),'/notifications');
  await page.click('.notice-preview [data-read]');
  assert.equal(await page.js('window.sent'),'/api/notifications/0/read');
  await page.js("rows[1].title='New fleet',push({data:{eventType:'notification.created'}})");
  assert.ok(await page.until("document.querySelector('.notice-preview').innerText.includes('New fleet')"));
  await page.js("window.enabled=false,document.dispatchEvent(new Event('notificationpopupchange'))");
  assert.ok(await page.until("window.push===null && !document.querySelector('.notice-preview')"));
  assert.deepEqual(page.errors,[]);
});
