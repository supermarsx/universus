import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = path => readFileSync(new URL('../../crates/app-web-frontend/' + path, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['account', 'public', 'shell', 'commerce'].map(area => JSON.parse(read('locales/en-US/' + area + '.json'))));
const css = ['tokens', 'base', 'components', 'account'].map(name => read('src/styles/' + name + '.css')).join('\n');
const visits = read('src/client/visits.js');
const router = visits.slice(visits.indexOf('  const visits ='), visits.indexOf('  const openPage ='));
const startup = visits.slice(visits.indexOf('  function startView()'), visits.indexOf('  /** Once for all pages'));
const tabs = ['settings', 'notifications', 'appearance', 'security', '2fa', 'password', 'email', 'phone', 'assistants', 'privacy'];
const links = tabs.map(tab => `<a href="/account/${tab}">${texts['page.account.' + tab]}</a>`).join('');
const pages = Object.fromEntries(tabs.map(tab => ['/account/' + tab, {
  title:texts['page.account.' + tab], view:tab, needs:[], help:'',
  body:`<div class="settings-frame"><nav class="settings-tabs">${links}</nav><div class="account-view" data-view="${tab}"></div></div>`
}]));

test('keyboard search crosses settings tabs without reload and preserves local drafts', async t => {
  const server = createServer((_, res) => {
    res.setHeader('content-type', 'text/html');
    res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><h1>Settings</h1><div id="page-help"></div><main id="content"></main>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 800, true);
  await page.go('http://127.0.0.1:' + server.address().port + '/account/settings');
  const start = await page.js('performance.timeOrigin');
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const texts = ${JSON.stringify(texts)}, t = k => texts[k], escapeHtml = String;
    const $ = (s, root=document) => root.querySelector(s), $$ = (s, root=document) => [...root.querySelectorAll(s)];
    globalThis.universusPages = ${JSON.stringify(pages)};
    const noop = () => {}, signedOut=false, languageChanged=false, sameSession=()=>true, siteVersion='v', meta=k=>k==='page-changes'?'on':k==='site-version'?'v':'';
    const views = {get:()=>({})}, watchRoot=noop, leavePage=noop, pageAds={noteFirst:noop,needsDocument:()=>false,show:noop};
    const looks={start:noop,has:()=>true,use:noop}, pageHead={show:noop,preload:noop}, notices={drop:noop}, colony={}, shell={refresh:noop}, installed={drawBack:noop};
    const answers={ahead:noop}, crossfade=fn=>fn();
    let page;
    const showView = ({root}) => new Promise(resolve=>setTimeout(()=>{
      root.innerHTML = root.dataset.view==='appearance' ? '<textarea id="own-css"></textarea><select id="look-motion"><option>Reduced</option></select>' : '<select id="language"></select>';
      resolve();
    }, 40));
    ${read('src/client/picker.js')}
    ${read('src/client/account/search.js')}
    ${startup}
    const playerPathRules = ${read('src/client/player_paths.json')};
    ${read('src/client/player_paths.js')}
    ${router}
    $('#content').innerHTML = universusPages[location.pathname].body;
    visits.start();
    startView();
  })()`);
  const type = async value => {
    await page.js('document.getElementById("settings-search").focus()');
    await page.type(value);
  };
  await type('animat');
  assert.equal(await page.js('document.querySelector("[data-setting-result]").getAttribute("href")'), '/account/appearance?setting=motion');
  assert(await page.js('document.documentElement.scrollWidth <= innerWidth'));
  await page.key('ArrowDown');
  assert.equal(await page.js('document.activeElement.dataset.settingResult'), 'motion');
  await page.key('Enter');
  assert(await page.until('document.activeElement.id==="look-motion"', 3000), await page.text());
  assert.equal(await page.js('location.pathname+location.search'), '/account/appearance?setting=motion');
  await page.js('document.getElementById("own-css").value="draft"');
  await type('qqqqzzzzz');
  assert.equal(await page.js('document.querySelector(".settings-search [role=status]").textContent'), texts['account.search.none']);
  await page.key('Escape');
  await page.type('CSS');
  await page.key('Enter');
  assert.equal(await page.js('document.activeElement.id'), 'own-css');
  assert.equal(await page.js('document.activeElement.value'), 'draft');
  assert.equal(await page.js('location.search'), '?setting=own');
  assert.equal(await page.js('performance.timeOrigin'), start);
});
