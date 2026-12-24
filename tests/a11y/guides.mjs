// The guides (UIX-032): axe, layout and Tab in light and dark on both sites, the
// search and the drawer with the keyboard alone, paper, and the pages without
// scripts. GUIDES is a directory that `build-guides` wrote: if it is set, the
// built files are looked at as well, straight from the disk.
import fs from 'node:fs';
import { pathToFileURL } from 'node:url';
import { ADMIN, GAME, browser, check, sleep } from '../admin-configuration/driver.mjs';
import { SIZES, axe, layout, none, shot, tabThrough } from './checks.mjs';
import { STAFF, makeStaff } from './world.mjs';

const { GUIDES } = process.env;
const scheme = (page, value, media = '') => page.cdp('Emulation.setEmulatedMedia', { media, features: [{ name: 'prefers-color-scheme', value }] });
/** What the page has the reader choose from now. */
const hits = (page) => page.js("[...document.querySelectorAll('.guide-results [role=option]')].map(n=>({text:n.innerText,href:n.getAttribute('href'),chosen:n.getAttribute('aria-selected')==='true'}))");
const count = (page) => page.js("document.querySelector('.guide-count').textContent");
const CTRL = 2;

export async function guides() {
  const chrome = await browser();
  const page = await chrome.tab();
  const part = async (name, run) => {
    page.errors = [];
    try {
      await run();
      none(`${name}: no script errors at the end`, page.errors.filter((error) => !(error.includes("Connecting to 'file:") && error.includes('guide.css'))));
    } catch (error) { check(`${name}: works`, false, error.stack); }
  };

  async function look(name, url) {
    await part(`guide ${name}`, async () => {
      for (const colors of ['light', 'dark']) {
        await scheme(page, colors);
        for (const [size, format] of Object.entries(SIZES)) {
          await page.size(...format);
          await page.go(url);
          const label = `guide ${name} ${size} ${colors}`;
          none(`${label}: no script errors`, page.errors);
          none(`${label}: axe`, await axe(page, format));
          // axe reads the style sheet again, which the policy of the built files refuses.
          page.errors = page.errors.filter((error) => !(url.startsWith('file:') && error.includes('Connecting to') && error.includes('guide.css')));
          none(`${label}: layout`, await layout(page));
          if (colors === 'dark' && size !== 'tablet') none(`${label}: Tab`, (await tabThrough(page)).found);
          await shot(page, `guide-${name}-${size}-${colors}`, { size: format });
        }
      }
    });
  }

  async function search(name, url, asked, answer) {
    await part(`search in ${name}`, async () => {
      await scheme(page, 'dark');
      for (const size of ['desktop', 'narrow']) {
        await page.size(...SIZES[size]);
        page.requests.length = 0;
        await page.go(url);
        const indexes = (await page.js("document.querySelector('[data-guide]').dataset.indexes")).split(' ').map((it) => it.split('/').pop());
        const loaded = () => page.requests.filter(({ url: it }) => indexes.includes(it.split('/').pop())).length;
        check(`${name} ${size}: no index before somebody searches`, loaded() === 0);
        await page.key(...(size === 'desktop' ? ['/'] : ['k', CTRL]));
        check(`${name} ${size}: the keyboard opens the search`, await page.until("document.activeElement?.matches('dialog[open] input[role=combobox]')"));
        check(`${name} ${size}: the "/" is not typed into it`, await page.js('document.activeElement.value') === '');
        await page.type(asked);
        check(`${name} ${size}: something is found`, await page.until("document.querySelectorAll('.guide-results [role=option]').length>0"), await count(page));
        check(`${name} ${size}: the index came once`, loaded() === indexes.length, [loaded(), indexes]);
        const found = await hits(page);
        check(`${name} ${size}: the count is told`, (await count(page)).includes(String(found.length)) && await page.js("!!document.querySelector('.guide-count').closest('[role=status],[aria-live]')||document.querySelector('.guide-count').matches('[role=status],[aria-live]')"), await count(page));
        check(`${name} ${size}: the best is chosen`, found[0].chosen && found[0].href.includes(answer), found.slice(0, 3));
        none(`${name} ${size}: axe in the search`, await axe(page, SIZES[size]));
        await shot(page, `guide-search-${name}-${size}`, { size: SIZES[size], whole: false });
        await page.key('ArrowDown');
        check(`${name} ${size}: an arrow goes to the next`, (await hits(page))[1].chosen && await page.js("document.getElementById(document.activeElement.getAttribute('aria-activedescendant'))?.getAttribute('aria-selected')==='true'"));
        await page.key('ArrowUp');
        await page.key('Enter');
        check(`${name} ${size}: Enter opens it`, await page.until(`location.href.includes(${JSON.stringify(answer)})`), await page.js('location.href'));
        await page.ready();
        await page.go(url);
        await page.key('/');
        await page.type('<xqzzy qqwx>');
        const nothing = await page.js("document.querySelector('[data-guide]').dataset.nothing");
        check(`${name} ${size}: nothing found is said, with three pages that come closest`, await page.until(`document.querySelector('.guide-count').textContent===${JSON.stringify(nothing)}`) && (await hits(page)).length === 3, await count(page));
        await page.key('Escape');
        check(`${name} ${size}: Escape leads back`, await page.until("!document.querySelector('dialog[open]')&&document.activeElement?.matches('[data-guide-find]')"));
      }
    });
  }

  async function drawer(name, url) {
    await part(`drawer of ${name}`, async () => {
      await page.size(...SIZES.phone);
      await page.go(url);
      check(`${name}: Tab reaches the contents`, await page.tabTo('[data-guide-menu]'));
      await page.key('Enter');
      check(`${name}: they open as a dialog that marks the page`, await page.until("!!document.querySelector('.guide-drawer[open] [aria-current=page]')"));
      none(`${name}: axe in the drawer`, await axe(page, SIZES.phone));
      await shot(page, `guide-drawer-${name}`, { size: SIZES.phone, whole: false });
      await page.key('Escape');
      check(`${name}: Escape leads back to the button`, await page.until("!document.querySelector('dialog[open]')&&document.activeElement?.matches('[data-guide-menu]')"));
    });
  }

  async function bare(name, url) {
    await part(`${name} without scripts and on paper`, async () => {
      await page.size(...SIZES.desktop);
      await scheme(page, 'dark', 'print');
      await page.go(url);
      const ink = await page.js("(()=>{const b=getComputedStyle(document.body);const m=document.querySelector('.guide-side');return [b.color,b.backgroundColor,getComputedStyle(m).display]})()");
      check(`${name}: paper is white and without a sidebar`, ink[2] === 'none' && /rgb\(255, 255, 255\)|rgba\(0, 0, 0, 0\)/.test(ink[1]), ink);
      await shot(page, `guide-${name}-print`, { size: SIZES.desktop });
      await scheme(page, 'dark');
      await page.cdp('Emulation.setScriptExecutionDisabled', { value: true });
      await page.cdp('Page.navigate', { url });
      await sleep(1000);
      const { root } = await page.cdp('DOM.getDocument', { depth: 0 });
      const has = async (selector) => (await page.cdp('DOM.querySelectorAll', { nodeId: root.nodeId, selector })).nodeIds?.length;
      check(`${name}: text and contents are there without a script`, await has('.guide-article h1') === 1 && await has('.guide-text p') > 0 && await has('.guide-side a') > 3);
      await page.cdp('Emulation.setScriptExecutionDisabled', { value: false });
    });
  }

  await look('contents', `${GAME}/help`);
  await look('chapter', `${GAME}/help/battles`);
  await look('table', `${GAME}/help/ships`);
  await search('game', `${GAME}/help/battles`, 'expeditoin', '/help/expeditions');
  await drawer('game', `${GAME}/help/battles`);
  await bare('game', `${GAME}/help/battles`);

  if (GUIDES) {
    const file = (name) => pathToFileURL(`${GUIDES}/${name}`).href;
    check('the guides were built', fs.existsSync(`${GUIDES}/index.html`));
    await look('files', file('index.html'));
    await look('server', file('server-admin/backups.html'));
    await search('files', file('server-admin/start.html'), 'databsae', '.html');
    await drawer('files', file('server-admin/start.html'));
    await bare('files', file('player/de-DE/battles.html'));
  }

  const { base } = await makeStaff(page, `${STAFF}g`);
  await look('admin-contents', `${base}/guide`);
  await look('admin-page', `${base}/guide/moderator-guide/reports`);
  await search('admin', `${base}/guide/moderator-guide/reports`, 'apeal', '/guide/');
  await drawer('admin', `${base}/guide/moderator-guide/reports`);
  await bare('admin', `${base}/guide/moderator-guide/reports`);
  check('the address of the admin site is not in the files of the guides', !(await page.js("Promise.all([...document.scripts].map(s=>s.src).filter(Boolean).map(a=>fetch(a).then(r=>r.text()))).then(all=>all.join(''))")).includes(base.slice(ADMIN.length + 1)));
  await chrome.close();
}
