// The messages over the page (UIX-035): they move nothing, never cover what has
// the focus, a dialog or the last button, and only good news goes by itself.
// `run.mjs` tells how to start it. SHOTS names a directory for pictures.
import fs from 'node:fs';
import path from 'node:path';
import { browser, check, sleep, sql, GAME } from '../admin-configuration/driver.mjs';
import { SIZES, axe, none } from './checks.mjs';
import { RICH, comeIn } from './world.mjs';

const { SHOTS } = process.env;
const shown = "[...document.querySelectorAll('#notices .notice')].filter(n=>!n.hidden)";

export async function notices() {
  const chrome = await browser();
  const page = await chrome.tab();
  let sessionEnd = 0;
  const scene = async (what, run) => {
    let problem = '';
    page.errors.length = 0;
    try { await run(); } catch (error) { problem = error.stack; }
    // Some scenes change these. The next one must not find what a failed one left.
    await page.js(`(document.cookie='universus_session_ends=${sessionEnd}; path=/',1)`);
    await page.size(...SIZES.desktop);
    check(`notices: ${what}`, !problem && !page.errors.length, problem ? [problem, ...page.errors] : page.errors);
  };
  const must = (what, holds, detail = '') => { if (!holds) throw Error(`${what} ${JSON.stringify(detail)}`); };
  const shot = async (name) => {
    if (!SHOTS) return;
    const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(SHOTS, `notices-${name}.png`), Buffer.from(data, 'base64'));
  };
  const mouse = (type, x, y) => page.cdp('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: type === 'mouseMoved' ? 0 : 1 });
  const away = () => mouse('mouseMoved', 700, 5);
  /** A message that stays, about a new version of the site. */
  const tell = async () => {
    await page.js("(document.dispatchEvent(new Event('universus:version')),1)");
    const isThere = await page.until("!!document.querySelector('[data-notice=version]')", 3000);
    must('a message is there', isThere, isThere || await page.js("[location.pathname,document.readyState,document.body.innerText.slice(0,300)]"));
  };
  // Measure in the tab so a delayed DevTools response does not count against the warning.
  const sessionIsTold = async (where) => {
    const elapsed = await page.js(`new Promise(resolve => {
      const start = performance.now();
      window.oldEnd = /universus_session_ends=([0-9]+)/.exec(document.cookie)[1];
      const observer = new MutationObserver(() => {
        if (document.querySelector('[data-notice=session]')) finish(performance.now() - start);
      });
      const timeout = setTimeout(() => finish(null), 8000);
      function finish(result) {
        clearTimeout(timeout);
        observer.disconnect();
        resolve(result);
      }
      observer.observe(document.body, { childList: true, subtree: true });
      document.cookie = 'universus_session_ends=' + (Math.floor(Date.now() / 1000) + 100) + '; path=/';
    })`);
    must(`${where}: the end of the session is told`, elapsed !== null && elapsed <= 8000, elapsed);
  };
  const fresh = async (where = '/buildings') => {
    await away();
    await page.go(`${GAME}${where}`);
    must('the page has no message yet', await page.js(`${shown}.length===0`), await page.js(`${shown}.map(n=>n.textContent)`));
  };
  /** Gives an order to build this and goes on once the page says so. */
  const build = async (index) => {
    const before = await page.js("document.querySelectorAll('#notices .notice').length");
    await page.js(`(()=>{const n=[...document.querySelectorAll('[data-card] [data-build]:not([disabled],[aria-disabled=true])')][${index}];n.setAttribute('data-mine','');return 1})()`);
    await page.click('[data-mine]');
    must(`order ${index} is told`, await page.until(`document.querySelectorAll('#notices .notice').length>${before}`, 8000), await page.js(`${shown}.map(n=>n.textContent)`));
    await page.js("(document.querySelectorAll('[data-mine]').forEach(n=>n.removeAttribute('data-mine')),1)");
  };
  const room = () => sql('DELETE FROM construction_queue');

  try {
    await page.size(...SIZES.desktop);
    await comeIn(page, RICH);
    sessionEnd = await page.js("Number(/universus_session_ends=(\\d+)/.exec(document.cookie)[1])");

    await scene('nothing on the page moves', async () => {
      await fresh();
      const places = "[...document.querySelectorAll('h1,#content button,#content a[href],.site-footer')].map(n=>Math.round(n.getBoundingClientRect().y))";
      for (const top of [0, 400, 99999]) {
        await page.js(`(document.querySelectorAll('#notices [data-dismiss]').forEach(n=>n.click()),scrollTo({top:${top},behavior:'instant'}),1)`);
        await sleep(200);
        const before = await page.js(places);
        await tell();
        await sleep(200);
        const after = await page.js(places);
        must(`from ${top}: a message that comes`, JSON.stringify(before) === JSON.stringify(after), [before.slice(0, 5), after.slice(0, 5)]);
        await page.js("(document.querySelector('#notices [data-dismiss]').click(),1)");
        await sleep(200);
        const gone = await page.js(places);
        must(`from ${top}: and one that goes`, JSON.stringify(before) === JSON.stringify(gone), [before.slice(0, 5), gone.slice(0, 5)]);
      }
    });

    await scene('it has a solid ground, lies below tooltips and passes axe', async () => {
      for (const [name, size] of [['desktop', SIZES.desktop], ['phone', SIZES.phone]]) {
        await page.size(...size);
        await fresh();
        await tell();
        await sleep(200);
        const found = await page.js("(()=>{const n=document.querySelector('.notice'),r=n.getBoundingClientRect(),bar=document.querySelector('.tab-bar').getBoundingClientRect();return {ground:getComputedStyle(n).backgroundColor,box:[r.left,r.top,r.right,r.bottom].map(Math.round),bar:bar.height?Math.round(bar.top):innerHeight,wide:innerWidth}})()");
        must(`${name}: solid`, /^rgb\(/.test(found.ground), found);
        must(`${name}: in the window and above the bar`, found.box[0] >= 0 && found.box[1] >= 0 && found.box[2] <= found.wide && found.box[3] <= found.bar, found);
        must(`${name}: it can be pressed`, await page.js("(()=>{const b=document.querySelector('.notice [data-dismiss]'),r=b.getBoundingClientRect();return b.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))})()"));
        none(`notices: axe, ${name}`, await axe(page, size));
        await shot(`one-${name}`);
      }
      await page.size(...SIZES.desktop);
    });

    await scene('it makes way for the control in use', async () => {
      for (const size of ['desktop', 'phone']) {
        await page.size(...SIZES[size]);
        await fresh();
        await tell();
        await sleep(150);
        // A control that stands exactly where the message is.
        await page.js("(()=>{const r=document.querySelector('.notice').getBoundingClientRect();document.querySelector('[data-dismiss]').click();const all=[...document.querySelectorAll('#content button,#content a[href]')].filter(n=>n.getClientRects().length);let n=null;for(let top=0;top<document.documentElement.scrollHeight&&!n;top+=60){scrollTo({top,behavior:'instant'});n=all.find(n=>{const b=n.getBoundingClientRect();return b.left<r.right&&b.right>r.left&&b.top>r.top&&b.bottom<r.bottom})}if(!n)throw Error('no control there');n.focus({preventScroll:true});n.setAttribute('data-there','');return 1})()");
        await tell();
        await sleep(200);
        const free = "(()=>{const n=document.querySelector('[data-there]'),r=n.getBoundingClientRect(),hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return document.activeElement===n&&n.contains(hit)})()";
        must(`${size}: what has the focus is free`, await page.js(free), await page.js("document.querySelector('#notices').className"));
        await shot(`high-${size}`);
      }
      await page.size(...SIZES.desktop);
    });

    await scene('a dialog stays free of it', async () => {
      for (const size of ['desktop', 'phone', 'narrow']) {
        await page.size(...SIZES[size]);
        await fresh('/shop');
        await page.click('[data-item=booster-research]');
        must('the question opens', await page.until("!!document.querySelector('dialog[open]')"));
        await tell();
        await sleep(200);
        const covered = await page.js("[...document.querySelectorAll('dialog[open] button')].filter(n=>{n.scrollIntoView({block:'nearest'});const r=n.getBoundingClientRect(),hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return r.width&&!n.contains(hit)}).map(n=>n.textContent)");
        must(`${size}: every button of the dialog is free`, covered.length === 0, covered);
      }
      await page.size(...SIZES.desktop);
    });

    await scene('a refused construction order is prominent, persistent and dismissible', async () => {
      await room();
      await fresh();
      // The order was affordable when the page loaded. Another tab spent the stock.
      await page.js(`(()=>{
        const request=window.fetch;
        window.fetch=(url,options)=>{
          if(options?.method==='POST' && String(url).endsWith('/build')){
            window.fetch=request;
            return Promise.resolve(Response.json({success:false,code:'not_enough_resources',error:'Not enough resources.'},{status:409}));
          }
          return request(url,options);
        };
        return 1;
      })()`);
      await build(0);
      const alert = '#notices .notice.danger[data-notice=order][role=alert]';
      must('a construction error, with the reason', await page.js(`(()=>{
        const n=document.querySelector('${alert}');
        return n?.querySelector('strong')?.textContent==='Construction not confirmed' &&
          n.querySelector('p')?.textContent.length>0 && n.getAttribute('aria-atomic')==='true';
      })()`));
      await away();
      await sleep(8500);
      for (const size of ['desktop', 'phone', 'narrow']) {
        await page.size(...SIZES[size]);
        await sleep(150);
        const found = await page.js(`(()=>{
          const n=document.querySelector('${alert}'),r=n.getBoundingClientRect();
          const b=n.querySelector('[data-dismiss]'),d=b.getBoundingClientRect();
          return {shown:r.height>0,inside:r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight,
            middle:Math.abs(r.left+r.right-innerWidth)<24,button:d.width>=44&&d.height>=44&&b.contains(document.elementFromPoint(d.x+d.width/2,d.y+d.height/2))};
        })()`);
        must(`${size}: the whole message stays in reach`, Object.values(found).every(Boolean), found);
        await shot(`construction-${size}`);
      }
      await page.click(`${alert} [data-dismiss]`);
      must('the player can dismiss the failure', await page.js(`!document.querySelector('${alert}')`));
    });

    await scene('good news goes by itself, the rest stays', async () => {
      await room();
      await fresh();
      await tell();
      await build(0);
      await away();
      must('the order goes', await page.until("!document.querySelector('.notice.good')", 20000));
      must('the other one stays', await page.js("!!document.querySelector('[data-notice=version]')"));
      await build(1);
      const [x, y] = await page.js("(()=>{const r=document.querySelector('.notice.good').getBoundingClientRect();return [r.x+40,r.y+r.height/2]})()");
      await mouse('mouseMoved', x, y);
      await sleep(16000);
      must('not while the pointer is on it', await page.js("!!document.querySelector('.notice.good')"));
      await away();
      must('but after that', await page.until("!document.querySelector('.notice.good')", 20000));
    });

    await scene('several are folded, and the end of the page is free', async () => {
      for (const [size, most] of [['desktop', 3], ['phone', 3], ['narrow', 1], ['zoom-200', 1]]) {
        await page.size(...SIZES[size]);
        await room();
        await fresh();
        await tell();
        // An order replaces the message of the one before, so these come from four places:
        // another window changed the language, and the session is about to end.
        await page.js("(document.querySelector('#menu-dialog').showModal(),new BroadcastChannel('universus.language').postMessage('de-DE'),1)");
        must('the language is told', await page.until("!!document.querySelector('[data-notice=language]')", 3000));
        await page.js("(document.querySelector('#menu-dialog').close(),1)");
        await sessionIsTold(size);
        await build(0);
        const count = await page.js(`[document.querySelectorAll('#notices .notice').length,${shown}.length,document.querySelector('.notices-more')?.textContent]`);
        must(`${size}: ${most} at once`, count[1] === Math.min(most, count[0]) && (count[0] <= most ? !count[2] : count[2]?.includes(String(count[0] - most))), count);
        await shot(`many-${size}`);
        must(`${size}: there are more than fit`, count[0] === 4, count);
        await page.js("(document.activeElement?.blur(),scrollTo({top:document.documentElement.scrollHeight,behavior:'instant'}),1)");
        await sleep(200);
        const free = await page.js("(()=>{const n=document.querySelector('.languages summary'),r=n.getBoundingClientRect(),hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return [n.contains(hit),hit?.outerHTML.slice(0,120)]})()");
        must(`${size}: the last control is free at the end of the page`, free[0], free);
        if (await page.js("!!document.querySelector('.notices-more')")) {
          await page.click('.notices-more');
          must(`${size}: all can be opened`, await page.js(`${shown}.length===document.querySelectorAll('#notices .notice').length&&document.querySelector('#notices').contains(document.activeElement)`));
          await shot(`open-${size}`);
          must(`${size}: and are within the window`, await page.js("(()=>{const r=document.querySelector('#notices').getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight})()"));
        }
        await page.js("(document.cookie=`universus_session_ends=${window.oldEnd}; path=/`,1)");
      }
      await page.size(...SIZES.desktop);
    });

    await scene('a warning stays on top of good news', async () => {
      await page.size(...SIZES.narrow);
      await room();
      await fresh();
      await sessionIsTold('narrow');
      await build(0);
      const found = await page.js(`[${shown}.map(n=>n.dataset.notice),document.querySelectorAll('#notices .notice').length]`);
      must('the newer good news is folded, not the warning', JSON.stringify(found) === '[["session"],2]', found);
      await shot('grave-narrow');
      await page.js("(document.cookie=`universus_session_ends=${window.oldEnd}; path=/`,1)");
      await page.size(...SIZES.desktop);
    });

    await scene('a change of page leaves no fold behind', async () => {
      await page.size(...SIZES.narrow);
      await room();
      await fresh();
      await tell();
      await build(0);
      must('one is folded', await page.js(`!!document.querySelector('.notices-more')&&${shown}.length===1`));
      await page.js("(document.querySelector('.rail a[href=\"/fleet\"]').click(),1)");
      must('the next page is there', await page.until("document.querySelector('#content').dataset.route==='/fleet'", 5000));
      const left = await page.js(`[${shown}.map(n=>n.dataset.notice),document.querySelectorAll('#notices .notice').length,!!document.querySelector('.notices-more')]`);
      must('the one about the site is shown, nothing is folded', JSON.stringify(left) === '[["version"],1,false]', left);
      await page.size(...SIZES.desktop);
    });

    await scene('it stands above the keyboard of a phone', async () => {
      await page.size(...SIZES.phone);
      await fresh();
      await tell();
      // No keyboard opens in a browser without a screen: only what it tells the page is played.
      await page.js("(Object.defineProperty(visualViewport,'height',{configurable:true,get:()=>innerHeight-320}),visualViewport.dispatchEvent(new Event('resize')),1)");
      await sleep(150);
      const bottom = await page.js("innerHeight-document.querySelector('.notice').getBoundingClientRect().bottom");
      must('above it', bottom >= 320, bottom);
      await page.js("(delete visualViewport.height,visualViewport.dispatchEvent(new Event('resize')),1)");
      await page.size(...SIZES.desktop);
    });
  } finally { await chrome.close(); }
}
