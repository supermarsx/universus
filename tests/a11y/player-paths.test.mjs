import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file, import.meta.url), 'utf8');
const source = read('visits.js');
const router = source.slice(source.indexOf('  const visits ='), source.indexOf('  const openPage ='));

test('clean player paths survive legacy links, tabs, reload and browser history', async t => {
  const script = `(() => {
    const playerPathRules = ${read('player_paths.json')};
    ${read('player_paths.js')}
    window.universusPages = Object.fromEntries(['/shop','/research','/players','/galaxy'].map(path =>
      [path, {title:path, view:path.slice(1), help:'', body:'', needs:[]}]));
    const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
    const noop = () => {}, signedOut=false, languageChanged=false, sameSession=()=>true, siteVersion='v', meta=k=>k==='page-changes'?'on':k==='site-version'?'v':k==='site-name'?'North & South':'';
    const leavePage=noop, pageAds={noteFirst:noop,needsDocument:()=>false,show:noop};
    const looks={start:noop,has:()=>true,use:noop}, pageHead={show:noop,preload:noop}, notices={drop:noop}, colony={}, shell={refresh:noop}, installed={drawBack:noop};
    const answers={ahead:noop}, crossfade=fn=>fn(), holdPlace=()=>({goTo:noop,stop:noop});
    function startView() {
      const current = playerPaths.expand();
      $('#content').textContent = current.pathname + ' ' + [...current.searchParams.values()].join(' ');
    }
    ${router}
    visits.start();
    startView();
    $('#history').onclick = () => {playerPaths.select('tab','history');startView();};
  })()`;
  const server = createServer((_, res) => {
    res.setHeader('content-type', 'text/html');
    res.end(`<!doctype html><h1>Test</h1><div id="page-help"></div>
      <a href="/players?id=14">Player</a><a href="/galaxy/2/72/8">System</a>
      <button id="history">History</button><main id="content"></main><script>${script}</script>`);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  const origin = 'http://127.0.0.1:' + server.address().port;
  const check = async (address, content) => {
    assert(await page.until(`location.pathname+location.search === ${JSON.stringify(address)} && document.querySelector('main').textContent === ${JSON.stringify(content)}`, 3000), address + ' ' + page.errors);
  };
  await page.go(origin + '/shop?tab=buy');
  await check('/shop/buy', '/shop buy');
  const start = await page.js('performance.timeOrigin');
  await page.js("document.querySelector('button').click()");
  await check('/shop/history', '/shop history');
  await page.js("document.querySelector('a').click()");
  await check('/player/14', '/players 14');
  await page.js("document.querySelector('a+a').click()");
  await check('/galaxy/2/72/8', '/galaxy 2:72:8');
  assert.equal(await page.js('document.title'), '/galaxy - North & South');
  await page.js('history.back()');
  await check('/player/14', '/players 14');
  await page.js('history.back()');
  await check('/shop/history', '/shop history');
  await page.js('history.forward()');
  await check('/player/14', '/players 14');
  assert.equal(await page.js('performance.timeOrigin'), start);
  await page.go(origin + '/player/14');
  await check('/player/14', '/players 14');
  assert.deepEqual(page.errors, []);
});
