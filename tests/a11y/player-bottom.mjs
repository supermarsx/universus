import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { browser, sleep } from '../admin-configuration/driver.mjs';

// Standalone Chrome check with the real clock, footer template and styles.
const source = path => readFileSync(new URL('../../crates/app-web-frontend/' + path, import.meta.url));
const css = ['tokens', 'base', 'shell', 'components', 'tooltip', 'homeworld']
  .map(name => source('src/styles/' + name + '.css')).join('\n')
  .replace('static:archivo.woff2', 'data:font/woff2;base64,' + source('static/fonts/archivo.woff2').toString('base64'));
const clock = source('src/client/components.js').toString().match(/function startServerClock[\s\S]*?\n  \}/)[0];
const labels = Object.assign({}, ...['shell', 'public', 'help'].map(section =>
  JSON.parse(source(`locales/es-ES/${section}.json`).toString())));
const footer = source('src/layout.rs').toString().match(/<footer class="site-footer">[\s\S]*?<\/footer>/)[0]
  .replace(/{{([\w.-]+)}}/g, (_, key) => labels[key] ?? key).replace('@barrier', '')
  .replace('@info', '<i class="icon">ⓘ</i>').replace('@more', '')
  .replace('@languages', '<form class="languages"><details><summary><i class="icon"></i>ES<i class="icon"></i></summary><div class="language-list"><button>Español</button></div></details></form>');
const tab = '<li><a href="#" class="nav-link"><i class="icon"></i>Inicio</a></li>';
const viewports = [[1440, 900], [1280, 780], [390, 844], [320, 568], [730, 360], [820, 700]];
const chrome = await browser();
try {
  const page = await chrome.tab();
  const { frameTree } = await page.cdp('Page.getFrameTree');
  const html = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
    <style>${css}</style><body class="app"><header class="deck"></header>
    <div class="frame"><nav class="rail"><div class="rail-links"><div style="height:150vh"></div></div></nav>
    <main><div class="notices"><div class="notice danger">Aviso</div></div>
    <div data-view><div class="loading-state" style="height:160vh"></div><button id="last">Final</button></div></main></div>
    <div class="player-bottom">${footer}<nav class="tab-bar"><ul>${tab.repeat(5)}</ul></nav></div></body>`;
  await page.cdp('Page.setDocumentContent', { frameId: frameTree.frame.id, html });
  await page.js(`(() => {
    const $ = s => document.querySelector(s), $$ = s => document.querySelectorAll(s);
    const language = 'es-ES', serverNow = () => Date.now();
    const homeworld = { statusClock: () => $('.server-time').insertAdjacentHTML('beforebegin',
      '<button class="tip-word scene-phase">☀<span data-phase-name>Día</span></button>') };
    ${clock}
    startServerClock();
    document.documentElement.style.setProperty('--notice-room', ($('.notices').offsetHeight + 16) + 'px');
  })()`);
  for (const [width, height] of viewports) {
    await page.size(width, height, width < 768);
    const inset = width === 390 ? 24 : 0;
    await page.cdp('Emulation.setSafeAreaInsetsOverride', { insets: { bottom: inset } });
    await sleep(150);
    const read = () => page.js(`(() => {
      const rect = s => document.querySelector(s).getBoundingClientRect();
      const bar = rect('.player-bottom'), footer = rect('footer'), tabs = rect('.tab-bar');
      const links = rect('.footer-links'), copy = rect('.footer-copy'), tools = rect('.footer-tools');
      return { fixed: Math.abs(bar.bottom - innerHeight) <= 1, height: bar.height,
        solid: getComputedStyle(document.querySelector('footer')).backgroundColor.startsWith('rgb('),
        aligned: Math.abs(copy.x + copy.width/2 - footer.width/2) < 1 && links.right <= tools.left && rect('time').right <= innerWidth,
        visible: getComputedStyle(document.querySelector('footer')).visibility,
        wide: document.documentElement.scrollWidth > innerWidth,
        above: rect('.notices').bottom <= bar.top && rect('.rail-links').bottom <= bar.top + 1,
        tabs: tabs.height > 0 && tabs.top >= footer.bottom - 1 && Math.abs(tabs.bottom + ${inset} - innerHeight) <= 1,
        clear: rect('#last').bottom <= rect('.notices').top };
    })()`);
    const first = await read();
    await page.js('window.scrollTo(0, document.documentElement.scrollHeight)');
    await sleep(80);
    const end = await read();
    assert.ok(first.fixed && end.fixed && end.above && end.clear && !end.wide, JSON.stringify({ width, first, end }));
    assert.equal(end.visible, 'visible');
    assert.ok(end.aligned && end.solid, JSON.stringify({ width, end }));
    assert.equal(end.tabs, width < 768);
    if (process.env.SHOTS) {
      const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
      writeFileSync(process.env.SHOTS + '/footer-' + width + '.png', Buffer.from(data, 'base64'));
    }
    await page.js('document.querySelector(".languages details").open = true');
    await sleep(80);
    assert.ok(await page.js(`(() => {const r=document.querySelector('.language-list button').getBoundingClientRect();return r.top>=0 && r.bottom<=innerHeight && document.elementFromPoint(r.x+8,r.y+8).tagName==='BUTTON'})()`));
    await page.js('document.querySelector(".languages details").open = false, window.scrollTo(0,0)');
    console.log('PASS', width, height, 'bar height', end.height);
  }
  const publicPage = await chrome.tab();
  const tree = await publicPage.cdp('Page.getFrameTree');
  await publicPage.cdp('Page.setDocumentContent', { frameId: tree.frameTree.frame.id, html:
    `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
    <style>${css}</style><body class="public auth-page"><main data-view><div class="loading-state" style="height:150vh"></div>
    <button id="last">Final</button></main>${footer}</body>` });
  await publicPage.js(`(() => {
    const $ = s => document.querySelector(s), $$ = s => document.querySelectorAll(s);
    const language = 'es-ES', serverNow = () => Date.now();
    $('.footer-links .languages').insertAdjacentHTML('afterend', '<button class="link-button sky-pause" data-playing="true">Pausar animación</button>');
    ${clock}
    startServerClock();
  })()`);
  for (const [width, height] of viewports) {
    await publicPage.size(width, height, width < 768);
    await sleep(120);
    await publicPage.js('window.scrollTo(0, document.documentElement.scrollHeight)');
    await sleep(80);
    const state = await publicPage.js(`(() => {
      const rect = s => document.querySelector(s).getBoundingClientRect();
      const summary = document.querySelector('.footer-legal summary');
      summary.click();
      const menu = rect('.footer-menu'), bar = rect('footer'), copy = rect('.footer-copy');
      const style = getComputedStyle(document.querySelector('footer'));
      summary.click();
      return {fixed: Math.abs(bar.bottom-innerHeight)<1 && style.position === 'fixed',
        solid: style.visibility === 'visible' && style.backgroundColor.startsWith('rgb('),
        clear: rect('#last').bottom <= bar.top + 1,
        centered: Math.abs(copy.x + copy.width/2 - bar.width/2)<1,
        menu: menu.width>0 && menu.top>=0 && menu.right<=innerWidth && menu.bottom<=bar.bottom,
        fits: document.documentElement.scrollWidth <= innerWidth && rect('.sky-pause').right <= rect('.footer-tools').left };
    })()`);
    assert.ok(Object.values(state).every(Boolean), JSON.stringify({width,state}));
    console.log('PASS public', width, height);
  }
} finally { await chrome.close(); }
