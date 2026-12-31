import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/src/client/' + file, import.meta.url), 'utf8');
const codec = 'const apiPrefix="/panel", staffRoutes=' + read('routes.json') + ';\n' + read('routes.js');

test('only recognized page parameters become segments, with no free text or API rewriting', () => {
  const location = new URL('https://host.test/panel');
  const { cleanStaffAddress, staffAddress } = new Function('location', codec + ';return {cleanStaffAddress,staffAddress}')(location);
  for (const [before, after] of [
    ['/players?id=22&shard=eu-1', '/players/22/eu-1'],
    ['/settings?tab=acs&universe=3#anchor', '/settings/3/acs#anchor'],
    ['/reports?case=91', '/reports/91'],
    ['/anticheat?list=rules', '/anticheat/rules'],
    ['/payments?order=4&universe=7&tab=orders', '/payments/7/orders/4'],
    ['/universes?tab=list', '/universes/list'],
    ['/seasons?universe=3&tab=new-event', '/seasons/3/new-event'],
    ['/approvals?request=4&shard=west', '/approvals/4/west'],
    ['/anticheat-rules?tab=rules&universe=7', '/anticheat-rules/7/rules']
  ]) {
    const raw = new URL(location.href + before);
    const clean = cleanStaffAddress(raw);
    assert.equal(clean.href, location.href + after);
    assert.deepEqual(Object.fromEntries(staffAddress(clean).searchParams), Object.fromEntries(raw.searchParams));
  }
  for (const input of ['/panel/api/admin/players?id=3','/panel/players?id=03','/panel/players?id=1&id=2',
    '/panel/players?search=name','/panel/settings?tab=foo%2Fbar','/panel/players?id=2&shard=..',
    'https://other.test/panel/universes?id=2','/panel/login?id=2','/panel/universes?id=unknown']) {
    const url = new URL(input, location);
    assert.equal(cleanStaffAddress(url), url);
  }
  assert.equal(staffAddress(new URL('/panel/settings/3/resources?universe=5',location)).searchParams.get('universe'),'3');
});

test('legacy staff links, new tabs, shell navigation, history and reload preserve the selected scope', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  const server = createServer((req, res) => {
    res.setHeader('content-type','text/html');
    res.end(`<!doctype html><html lang="en"><body class="app">
      <meta name="api-prefix" content="/panel">
      <aside class="rail"><a href="/panel/universes">Universes</a><a href="/panel/settings">Settings</a></aside>
      <main id="main"><div id="content"><section data-view="fixture">
      <a id="open" href="/panel/settings?universe=8&amp;tab=gameplay">Open settings</a>
      </section></div></main>
      <script>
      ${codec}
      const $=(key,root=document)=>root.querySelector(key), $$=(key,root=document)=>[...root.querySelectorAll(key)];
      const views = new Map(), signedOutHandlers = new Set(), signedOut=false, language='en', meta=()=>'', sessionTimes={learn(){}}, crossfade=action=>action();
      let page, pagesLeft=0;
      function registerStaffViews(){ views.set('fixture',{load: root=> root.dataset.selection=staffAddress().search}); }
      ${read('navigation.js')}
      startNavigation(); mountStaffView();
      </script>`);
  });
  await new Promise(resolve => server.listen(0,'127.0.0.1',resolve));
  t.after(() => server.close());
  const host = 'http://127.0.0.1:' + server.address().port;
  await tab.go(host + '/panel/universes?id=8');
  assert.equal(await tab.js('location.href'),host + '/panel/universes/8');
  assert.equal(await tab.js('document.querySelector("#open").href'),host + '/panel/settings/8/gameplay');
  await tab.click('#open');
  assert.ok(await tab.until('pagesLeft===1 && document.querySelector("[data-view]").dataset.selection==="?universe=8&tab=gameplay"'));
  await tab.js('history.back()');
  assert.ok(await tab.until('pagesLeft===2 && document.querySelector("[data-view]").dataset.selection==="?id=8"'));
  await tab.js('history.forward()');
  assert.ok(await tab.until('pagesLeft===3 && location.pathname.endsWith("/settings/8/gameplay")'));
  await tab.js('(()=>{const address=staffAddress(); address.searchParams.set("tab","buildings"); replaceStaffAddress(address)})()');
  assert.equal(await tab.js('location.href'),host + '/panel/settings/8/buildings');
  await tab.go(await tab.js('location.href'));
  assert.equal(await tab.js('document.querySelector("[data-view]").dataset.selection'),'?universe=8&tab=buildings');
});
