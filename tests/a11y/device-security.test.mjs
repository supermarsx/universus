import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const words = JSON.parse(read('locales/en-US/account.json'));
const css = ['tokens', 'base', 'components', 'account'].map(key => read('src/styles/' + key + '.css')).join('\n');
const shared = read('src/client/social/shared.js');
const choice = shared.slice(shared.indexOf('  function choiceHtml('), shared.indexOf('\n  }',shared.indexOf('  function choiceHtml(')) + 4);
const scripts = ['fields','device','sign_in'].map(key => read('src/client/account/' + key + '.js')).join('\n');

test('saving device security updates the current session list and the other game tab', async t => {
  const server = createServer((_, res) => res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><main></main>'));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const chrome = await browser();
  t.after(() => chrome.close());
  const start = async () => {
    const page = await chrome.tab();
    await page.size(360, 820);
    await page.go('http://127.0.0.1:' + server.address().port + '/account/security');
    await page.js(`(async () => {
      document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
      const $ = (s,r=document) => r.querySelector(s), texts = ${JSON.stringify(words)}, t = (k,v) => (texts[k] || k).replace('{minutes}',v?.minutes), escapeHtml = String;
      const registerView=()=>{}, loading=registerView, finish=loading, whenLeft=loading, failure=(_,e)=>{throw e};
      const meta=()=>'', captureApi=async()=>({ok:true,value:{id:5,universeId:1}}), signedOut=false, signedOutHandlers=new Set();
      const pageMark='abc', cookieMark=()=>pageMark, serverNow=Date.now;
      const feedback=(root,msg)=>$('.form-feedback', root).textContent=msg;
      const api=async path=>path.endsWith('/sessions') ? [{address:'192.0.2.1',expiresAtUnix:Date.now()/1000+3600}] : {linked:[],offered:[]};
      const dataTable=({columns,rows})=>columns[1].html(rows[0]);
      ${choice}
      ${scripts}
      await loadSecurity($('main'));
    })()`);
    return page;
  };
  const sibling = await start();
  const page = await start();
  assert.ok(await page.js('document.querySelector("[data-warn]").disabled'));
  await page.set('#auto-logout','5');
  assert.ok(await page.js('!document.querySelector("[data-warn]").disabled'));
  await page.click('[data-mask]');
  await page.click('[data-device-security] button[type=submit]');
  for (const tab of [page,sibling]) {
    assert.ok(await tab.until('!!document.querySelector("[data-session-list] details:not([open])")'));
    assert.equal(await tab.js('document.querySelector("#auto-logout").value'), '5');
    assert.ok(await tab.js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'));
  }
  await page.click('details summary');
  assert.equal(await page.js('document.querySelector("details[open] bdi").innerText'), '192.0.2.1');
});
