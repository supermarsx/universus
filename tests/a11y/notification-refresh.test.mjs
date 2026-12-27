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
    const api = async (path,options) => {
      if (!options?.fresh) throw Error('stale request');
      return {items:structuredClone(rows.filter(row => !path.includes('unreadOnly') || !row.isRead)),nextCursor:null};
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
  await page.js('leave()');
  assert.equal(await page.js('push === null'),true);
  assert.deepEqual(page.errors,[]);
});
