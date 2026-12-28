// node --test tests/a11y/status.test.mjs. No game or API required.
import { createServer } from 'node:http';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'shell'].map(name => read('src/styles/' + name + '.css')).join('\n');
const components = read('src/client/components.js');
const core = read('src/client/core.js');
const views = read('src/client/views.js');
const client = [
  core.slice(core.indexOf('  const meta ='), core.indexOf('  const signed =')),
  components.slice(components.indexOf('  const icon ='), components.indexOf('  const BOT_MARK')),
  components.match(/  function openDialog\(dialog\)[\s\S]*?\n  \}/)[0],
  views.slice(views.indexOf('  const helpPath'), views.indexOf('  // Keep the active game')),
  views.match(/  function gameReader\(event\)[\s\S]*?\n  \}/)[0],
  read('src/client/status.js')
].join('\n');

test('public status and in-game reader fit narrow screens, refresh in place and restore keyboard focus', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  const language = 'de-DE';
  const words = Object.assign({}, ...['public', 'shell'].map(name => JSON.parse(read('locales/' + language + '/' + name + '.json'))));
  await page.js(`(async () => {
    document.documentElement.lang = '${language}';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="public-page"><h1>Status</h1><div data-view="status"></div></div><a id="open" href="https://example.test/status">Status</a>';
    const location = { origin: 'https://example.test' };
    globalThis.universusText = ${JSON.stringify(words)};
    const registerView = () => {}, finish = node => node.setAttribute('aria-busy','false');
    let runs = 0;
    const api = async () => {
      if (++runs === 3) throw new Error('offline');
      return { incidents: runs > 3 ? [] : ['investigating', 'resolved'].map(state => ({
        title: 'X'.repeat(140), text: '<img src=x>\\n' + 'Y'.repeat(300), state, startedAtUnix: 1760000000, endedAtUnix: state === 'resolved' ? 1760000200 : null
      })) };
    };
    ${client}
    await loadStatus(document.querySelector('[data-view]'));
    document.addEventListener('click', gameReader);
  })()`);
  const fits = selector => page.js(`(() => {
    const node = document.querySelector('${selector}');
    return node.scrollWidth <= node.clientWidth + 1 && node.querySelectorAll('.incident').length === 2
      && !node.querySelector('img') && node.querySelector('.status-signal').dataset.state === 'degraded';
  })()`);
  for (const width of [1440, 320]) {
    await page.size(width, 640);
    assert.ok(await fits('.public-page'), 'public width ' + width);
  }
  await page.js('document.querySelector("#open").focus()');
  await page.key('Enter');
  assert.ok(await page.until("!!document.querySelector('dialog[open] .incident')", 2000));
  for (const width of [320, 1440]) {
    await page.size(width, 640);
    assert.ok(await fits('dialog .reader-text'), 'reader width ' + width);
  }
  await page.js("document.querySelector('dialog [data-refresh-status]').focus()");
  for (const state of ['unavailable', 'up']) {
    await page.key('Enter');
    assert.ok(await page.until(`document.querySelector('dialog .status-signal').dataset.state === '${state}'`, 2000));
    assert.ok(await page.js("document.activeElement.matches('dialog [data-refresh-status]')"));
    assert.equal(await page.js("document.querySelectorAll('dialog .incident').length"), state === 'up' ? 0 : 2);
  }
  await page.key('Escape');
  assert.ok(await page.until("document.activeElement.id === 'open' && !document.querySelector('dialog')", 2000));
});

test('opening returns from checkout keeps the order and leaves consent unchecked', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(320, 680);
  const words = Object.assign({}, ...['public', 'shell', 'gameplay'].map(name => JSON.parse(read('locales/en-US/' + name + '.json'))));
  assert.match(read('src/client/commerce/checkout.js'), /consent\('now'.*href="\/returns"/);
  await page.js(`(() => {
    document.documentElement.lang = 'en-US';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<dialog id="order"><input value="123"><label><input id="consent" type="checkbox"><a id="returns" href="https://example.test/returns" target="_blank">Returns</a></label></dialog>';
    const location = { origin: 'https://example.test' };
    globalThis.universusText = ${JSON.stringify(words)};
    const registerView = () => {}, finish = () => {}, loading = () => {};
    const fetch = async path => ({ok: path === '/returns?reader=1',text:async()=>'<div class="returns-policy"><p>14 days</p></div>'});
    ${client}
    document.addEventListener('click', gameReader);
    document.querySelector('#order').showModal();
    document.querySelector('#returns').focus();
  })()`);
  await page.key('Enter');
  assert.ok(await page.until("document.querySelector('.game-reader[open] h2')?.textContent === 'Returns and refunds' && !!document.querySelector('.returns-policy')", 2000));
  await page.key('Escape');
  assert.ok(await page.until("document.activeElement.id === 'returns' && !document.querySelector('.game-reader')", 2000));
  assert.ok(await page.js("document.querySelector('#order[open] input').value === '123' && !document.querySelector('#consent').checked"));
});

test('Help keeps the game mounted during search, chapter navigation, Back, Forward and Escape', async t => {
  const server = createServer((req, res) => {
    res.setHeader('content-type', 'text/html');
    if (!req.url.startsWith('/help')) return res.end('<div style="height:800px"></div><input id="draft"><a href="/help" id="help">Help</a><div style="height:800px"></div>');
    res.end(`<main id="content"><div class="guide" data-guide data-root="" data-indexes="">
      <nav class="guide-side" aria-label="Contents"><a href="/help/battles">Battles</a></nav>
      <a data-guide-menu href="#guide-side">Menu</a><a href="/help" data-guide-find>Search</a>
      <dialog data-guide-search><input><button data-guide-close>Close</button><div class="guide-count"></div><div class="guide-results"></div></dialog>
      <span data-guide-said></span><article class="guide-text"><h2 id="fleet">${req.url}</h2></article>
      <script>window.unwanted = true</script></div></main>`);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 720);
  await page.go(`http://127.0.0.1:${server.address().port}/fleet?tab=orders`);
  const words = Object.assign({}, ...['shell', 'gameplay', 'help'].map(name => JSON.parse(read('locales/en-US/' + name + '.json'))));
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css + read('../game-guide/assets/guide.css'))};
    globalThis.universusText = ${JSON.stringify(words)};
    const registerView = () => {}, finish = () => {}, loading = () => {};
    function mountGuide(guide, reader, signal) {
      ${read('../game-guide/assets/search.js')}
      ${read('../game-guide/assets/guide.js')}
    }
    ${client}
    window.guideIndex = [{rows: [['/help/battles#fleet', 'Battles', 'Fleet', 'Battle']] }];
    document.addEventListener('click', gameReader);
    window.addEventListener('popstate', helpHistory);
    document.querySelector('#draft').value = '123';
    window.scrollTo(0, 620);
    window.originalScroll = scrollY;
    document.querySelector('#help').focus();
    document.querySelector('#help').click();
  })()`);
  assert.ok(await page.until("!!document.querySelector('[data-guide-find]')", 2500));
  await page.js(`(() => { document.querySelector('[data-guide-find]').click();
    const box = document.querySelector('[data-guide-search] input');
    box.value = 'Battles'; box.dispatchEvent(new Event('input')); })()`);
  assert.ok(await page.until("!!document.querySelector('.guide-hit')", 2000));
  await page.js("document.querySelector('.guide-hit').click()");
  assert.ok(await page.until("document.querySelector('#fleet')?.textContent === '/help/battles'", 2000));
  await page.js('history.back()');
  assert.ok(await page.until("!document.querySelector('.help-reader') && document.activeElement.id === 'help'", 2000));
  await page.js('history.forward()');
  assert.ok(await page.until("document.querySelector('#fleet')?.textContent === '/help/battles'", 2000));
  await page.key('Escape');
  assert.ok(await page.until("!history.state?.helpReader && !document.querySelector('.help-reader')", 2000));
  assert.ok(await page.js("!window.unwanted && scrollY === window.originalScroll && scrollY > 0 && location.pathname + location.search === '/fleet?tab=orders' && document.querySelector('#draft').value === '123'"));
});
