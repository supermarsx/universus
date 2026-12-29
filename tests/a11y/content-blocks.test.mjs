import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';
import { withFonts } from '../browser-fonts.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens','base','components','shell'].map(name => read('styles/' + name + '.css')).join('\n'));
const rows = [
  { title: 'Season', position: 'banner', image: '/branding/media/abc.webp', alt: 'Night sky', link:'/shop?x=3&y=2', action: 'Explore' },
  { title: 'Opens later', start:'2030-01-02T00:00:00Z' },
  { title: 'News', text: '</template><script>window.pwned=1</script> & ' + 'x'.repeat(220), action: 'Go', link: '//outside', image: '/logo.svg' },
  { title: 'Restricted', universe:3, page:'overview', end:'2030-01-03T00:00:00Z' },
  { title: 'Other', universe:4 }, { title: 'Bad', start: 'bad' },
  { title: 'Off', enabled:false }, { title: 'French', locale:'fr-FR' },
  { title: 'Side', position:'sidebar', locale:'en-US', link:'javascript:void(1)', action:'Unsafe', image:'https://test.invalid/x.jpg' },
  { title: 'Shop', position:'bottom', page:'shop' },
  { title: 'Entry', page:'login' }, { title: 'Create', page:'register' }
].map((row, id) => ({ id:String(id), enabled:true, universe:0, page:'*', position:'top', ...row }));
const payload = JSON.stringify(rows).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');

test('publisher blocks respect account, locale, time, route and mobile layout without rebuilding forms', async t => {
  const server = createServer(({url}, res) => {
    if (url.startsWith('/branding/media/')) { res.writeHead(204); return res.end(); }
    const form = url === '/login' || url === '/register';
    res.setHeader('content-type', 'text/html');
    res.end(`<!doctype html><html lang="en-US"><head><meta name="viewport" content="width=device-width, initial-scale=1">
      <template id="site-content">${payload}</template><style>${css}</style></head>
      <body class="${form?'public auth-page':'app'}">${form?
        '<main id="content" class="public-page"><h1>Title</h1><form id="'+url.slice(1)+'-form"><input></form></main>':
        '<div class="frame"><nav class="rail"><div class="rail-links"></div></nav><main id="main"><div class="page-head"><h1>Title</h1></div><div id="content"><div data-view="overview"><input></div></div></main></div>'}
      <script>
      const $=(s,r=document)=>r.querySelector(s), meta=k=>k==='staff-view'&&location.pathname==='/staff', language='en-US';
      let now=Date.parse('2030-01-01T00:00:00Z');
      const serverNow=()=>now, tick=()=>{now+=86400000;document.dispatchEvent(new Event('universus:clock'));};
      ${read('client/content_blocks.js')}
      const draft=$('input'); draft.value='abc'; draft.focus();
      siteContent.start();
      const names=selector=>Array.from(document.querySelectorAll(selector+' h2'), x=>x.textContent);
      </script></body></html>`);
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>server.close());
  const chrome=await browser();
  t.after(()=>chrome.close());
  const page=await chrome.tab();
  const origin='http://127.0.0.1:'+server.address().port;
  await page.size(1440,900);
  await page.go(origin+'/game');
  assert.deepEqual(await page.js("names('.site-top')"),['News']);
  assert.deepEqual(await page.js("names('.rail-links')"),['Side']);
  assert.equal(await page.js("document.querySelectorAll('.site-block a').length"),1);
  assert.equal(await page.js("$('.site-banner a').search"),'?x=3&y=2');
  assert.equal(await page.js("document.querySelectorAll('.site-block img').length"),1);
  assert.equal(await page.js("$('.site-banner img').alt"),'Night sky');
  assert.ok(await page.js("!window.pwned && $('.site-top p').textContent.startsWith('</template><script>')"));
  await page.js("window.first=$('.site-top article'),siteContent.scope(3),tick()");
  assert.deepEqual(await page.js("names('.site-top')"),['Opens later','News','Restricted']);
  await page.js("tick()");
  assert.deepEqual(await page.js("names('.site-top')"),['Opens later','News']);
  await page.js("siteContent.visit('shop')");
  assert.deepEqual(await page.js("names('.site-bottom')"),['Shop']);
  await page.size(320,680,true);
  assert.ok(await page.until("!!$('#main .site-sidebar')",2000));
  const fits = "Array.from(document.querySelectorAll('.site-block')).every(x=>x.scrollWidth<=x.clientWidth+1&&x.getBoundingClientRect().right<=innerWidth+1)";
  assert.ok(await page.js(fits));
  assert.ok(await page.js("first.isConnected && draft===document.activeElement && draft.value==='abc'"));
  for (const [path,title] of [['login','Entry'], ['register','Create']]) {
    await page.go(origin+'/'+path);
    assert.deepEqual(await page.js("names('.site-top')"),['News',title]);
    assert.ok(await page.js(fits));
    assert.ok(await page.js("draft===document.activeElement && draft.value==='abc'"));
  }
  await page.go(origin+'/staff');
  assert.equal(await page.js("document.querySelectorAll('.site-block').length"),0);
  assert.deepEqual(page.errors,[]);
});
