// The tooltips (A11-020 to A11-024): pointer, keyboard and touch, on wide, small
// and zoomed windows, in a dialog, and with a long table. `run.mjs` tells how to
// start it. SHOTS names a directory for pictures.
import fs from 'node:fs';
import path from 'node:path';
import { browser, check, sleep, GAME } from '../admin-configuration/driver.mjs';
import { SIZES, axe, none } from './checks.mjs';
import { RICH, comeIn } from './world.mjs';

const { SHOTS } = process.env;
/** A window of 1280 by 900 at 400 %. */
const ZOOM_400 = [320, 225, false];
const PAGES = ['/overview', '/buildings', '/research', '/shipyard', '/defences', '/fleet', '/galaxy', '/leaderboard', '/marketplace', '/alliance/manage', '/achievements', '/shop'];
const TRIGGER = '[data-tip],[data-tip-card],[data-tip-live]';

const isOpen = "!!document.querySelector('#tip')?.matches(':popover-open')";
const says = "document.querySelector('#tip')?.innerText??''";

/** What is wrong with the open bubble: out of the window, over what it explains, empty, or not tied to it. */
function wrongWithBubble() {
  const tip = document.querySelector('#tip');
  const anchor = document.querySelector('[aria-describedby~="tip"]') || document.activeElement;
  if (!tip) return ['there is no bubble'];
  const [a, b] = [tip.getBoundingClientRect(), anchor.getBoundingClientRect()];
  const about = `${anchor.tagName.toLowerCase()}.${anchor.className} "${anchor.innerText?.slice(0, 30)}"`;
  const wrong = [];
  if (a.left < -1 || a.top < -1 || a.right > innerWidth + 1 || a.bottom > innerHeight + 1) wrong.push(`out of the window (${[a.left, a.top, a.right, a.bottom].map(Math.round)}): ${about}`);
  if (a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1) wrong.push(`covers what it explains: ${about}`);
  if (!tip.innerText.trim()) wrong.push(`says nothing: ${about}`);
  if (/\{\w+\}|undefined|NaN|null/.test(tip.innerText)) wrong.push(`says "${tip.innerText}": ${about}`);
  if ([...tip.querySelectorAll('*')].some((n) => n.scrollWidth > n.clientWidth + 1 && n.clientWidth > 0)) wrong.push(`text is cut off: ${about}`);
  return wrong;
}

export async function tooltips() {
  const chrome = await browser();
  const page = await chrome.tab();
  const scene = async (what, run) => {
    let problem = '';
    page.errors.length = 0;
    try { await run(); } catch (error) { problem = error.stack; }
    check(`tooltips: ${what}`, !problem && !page.errors.length, problem || page.errors);
  };
  const must = (what, holds, detail = '') => { if (!holds) throw Error(`${what} ${JSON.stringify(detail)}`); };
  const spot = (selector) => page.js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});if(!n)throw Error('no '+${JSON.stringify(selector)});n.scrollIntoView({block:'center'});const r=n.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`);
  const move = ([x, y]) => page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
  /** An empty place of the page, wherever its contents are. A finger is wide: the
      browser moves a tap to the nearest thing that can be pressed. */
  const beside = async () => {
    const place = await page.js(`(()=>{
      const things=[...document.querySelectorAll('a[href],button,input,select,textarea,summary,label,[tabindex],[data-tip],[data-tip-card],[data-tip-live],#tip')].filter(n=>n.checkVisibility()).map(n=>n.getBoundingClientRect());
      const far=(x,y)=>Math.min(...things.map(r=>Math.max(r.left-x,x-r.right,r.top-y,y-r.bottom)));
      const main=document.querySelector('main');
      let best=[0,0,0];
      for(let y=innerHeight-8;y>8;y-=8)for(let x=8;x<innerWidth;x+=8){const n=document.elementFromPoint(x,y),room=far(x,y);if(room>best[2]&&n&&(n===document.body||n===document.documentElement||main.contains(n)))best=[x,y,room]}
      return best})()`);
    if (place[2] < 6) throw Error(`no empty place on this page: ${place}`);
    return place.slice(0, 2);
  };
  const touch = async ([x, y], ms) => {
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    await sleep(ms);
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await sleep(120);
  };
  const shot = async (name) => {
    if (!SHOTS) return;
    const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(SHOTS, `tooltip-${name}.png`), Buffer.from(data, 'base64'));
  };
  const metal = '[data-resource="metal"] .resource-more';
  const crystal = '[data-resource="crystal"] .resource-more';

  try {
    await comeIn(page, RICH);
    await page.size(...SIZES.desktop);
    await page.go(`${GAME}/overview`);

    await scene('the pointer opens one, it stays while the pointer is on it, and it asks the server nothing', async () => {
      // The page asks again by itself once its live connection stands. What is counted comes after that.
      let quiet = -1;
      for (let tries = 0; tries < 12 && quiet !== page.requests.length; tries += 1) { quiet = page.requests.length; await sleep(3000); }
      must('the page has come to rest', quiet === page.requests.length);
      const asked = page.requests.length;
      await move(await spot(metal));
      must('nothing opens at once', !await page.js(isOpen));
      must('it opens', await page.until(isOpen, 2000));
      must('it has a table of figures', (await page.js("document.querySelectorAll('#tip dl > div').length")) >= 5, await page.js(says));
      must('all five resource portraits are loaded, with a line fallback', await page.js(`(() => {
        const cells = [...document.querySelectorAll('#resource-bar .resource')];
        return cells.length === 5 && cells.every((cell) => {
          const key = cell.dataset.resource;
          const picture = cell.querySelector(':scope > .resource-picture[aria-hidden="true"]');
          const image = picture?.querySelector('img[alt=""]');
          const asset = key === 'darkMatter' ? 'dark_matter' : key;
          return image?.naturalWidth === 128 && image.src.includes('object-' + asset + '-128.')
            && picture.querySelector('use')?.getAttribute('href').endsWith('#' + key)
            && picture.offsetWidth > 0 && picture.offsetHeight > 0;
        });
      })()`));
      must('metal has a detailed portrait', await page.until(`document.querySelector('#tip .tip-title img[src*="object-metal-"]')?.naturalWidth > 0`, 3000));
      none('tooltips: the resource bar', await page.js(`(${wrongWithBubble})()`));
      await shot('metal-desktop');
      const [x, y] = await page.js("(()=>{const r=document.querySelector('#tip').getBoundingClientRect();return [r.x+r.width/2,r.y+12]})()");
      await move([x, y]);
      await sleep(700);
      must('it stays under the pointer', await page.js(isOpen));
      await move(await spot(crystal));
      await sleep(250);
      const crystalName = await page.js(`document.querySelector('#tip .tip-title')?.innerText`);
      must('its neighbour follows quickly', crystalName && crystalName !== 'Metal', crystalName);
      await move([700, 700]);
      must('it closes when the pointer has left', await page.until(`!(${isOpen})`, 2000));
      // Pictures that are still being drawn are asked for by the clock, bubble or not.
      must('nothing is asked of the server', page.requests.slice(asked).every(({ url }) => !url.includes('/game-api/') || url.includes('/planet-images')), page.requests.slice(asked).map(({ url }) => url));
    });

    await scene('the focus opens it, Escape closes it, and nothing stays in the page', async () => {
      await page.js('(document.activeElement?.blur(),scrollTo(0,0),1)');
      must('Tab reaches the metal', await page.tabTo(metal, 30));
      must('it opens', await page.until(isOpen, 1000));
      must('it is the description', await page.js(`document.querySelector(${JSON.stringify(metal)}).getAttribute('aria-describedby')==='tip'&&document.querySelector('#tip').getAttribute('role')==='tooltip'`));
      none('tooltips: axe with an open bubble', await axe(page, SIZES.desktop));
      must('it is still open', await page.js(isOpen));
      await page.key('Escape');
      must('Escape closes it', !await page.js(isOpen));
      must('the focus stays', await page.js(`document.activeElement.matches(${JSON.stringify(metal)})`));
      must('nothing is left', await page.js("!document.querySelector('#tip')&&!document.querySelector('[aria-describedby~=tip]')"));
    });

    await scene('resource pictures respect motion and forced colours', async () => {
      const mode = await page.js("document.documentElement.dataset.motion");
      const styles = (property, value) => page.js(`[...document.querySelectorAll('#resource-bar .resource-picture img')].filter(n => getComputedStyle(n)[${JSON.stringify(property)}] === ${JSON.stringify(value)}).length === 5`);
      try {
        await page.js("document.documentElement.dataset.motion='full'");
        const motions = () => page.js("[...document.querySelectorAll('#resource-bar .resource-picture')].map(n => getComputedStyle(n, '::after').animationName)");
        const active = await motions();
        must('each resource has its own reflection', ['metal-sheen', 'crystal-glint', 'deuterium-rise', 'energy-flare', 'dark-orbit'].every(name => active.includes(name)));
        must('reflections stay inside the pictures', await page.js("[...document.querySelectorAll('#resource-bar .resource-picture')].every(n => getComputedStyle(n).overflow === 'hidden')"));
        await page.js("document.documentElement.dataset.motion='still'");
        must('still preference stops motion', (await motions()).every(name => name === 'none'));
        await page.js("document.documentElement.dataset.motion='full'");
        await page.cdp('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
        must('device preference stops motion', (await motions()).every(name => name === 'none'));
        await page.cdp('Emulation.setEmulatedMedia', { features: [{ name: 'forced-colors', value: 'active' }] });
        must('forced colours show line symbols only', await styles('display', 'none'));
      } finally {
        await page.cdp('Emulation.setEmulatedMedia', { features: [] });
        await page.js(`document.documentElement.dataset.motion=${JSON.stringify(mode)}`);
      }
    });

    await scene('Escape in a dialog closes the bubble first and the dialog after it', async () => {
      await page.size(...SIZES.phone);
      await page.js("(document.querySelector('#menu-button').click(),1)");
      must('the dialog is open', await page.until("!!document.querySelector('dialog[open]')"));
      await page.js("(()=>{const b=document.createElement('button');b.type='button';b.id='tried';b.textContent='x';b.dataset.tip='Inside';document.querySelector('dialog[open] .dialog-heading').append(b);return 1})()");
      must('Tab reaches it', await page.tabTo('#tried', 10));
      must('it opens in the dialog', await page.until("!!document.querySelector('dialog[open] #tip:popover-open')", 1000));
      await page.key('Escape');
      must('the dialog stays', await page.js("!!document.querySelector('dialog[open]')&&!document.querySelector('#tip')"));
      await page.key('Escape');
      must('then the dialog closes', await page.until("!document.querySelector('dialog[open]')", 1500));
      await page.size(...SIZES.desktop);
    });

    await scene('a refused button tells its reason and orders nothing', async () => {
      await page.go(`${GAME}/research`);
      must('costs use the same resource pictures', await page.until(`(() => {
        const pictures = [...document.querySelectorAll('.cost .resource-picture img')];
        return pictures.length > 0 && pictures.every((picture) => picture.naturalWidth === 128);
      })()`, 3000));
      const refused = '#content button[data-tip-refused]';
      must('there is one', await page.js(`!!document.querySelector(${JSON.stringify(refused)})`));
      must('Tab reaches it', await page.tabTo(refused, 200));
      must('the reason is shown', await page.until(isOpen, 1000) && (await page.js(says)).trim().length > 5);
      await shot('refused-desktop');
      const asked = page.requests.length;
      await page.key('Enter');
      await page.click(refused);
      await sleep(400);
      must('no order leaves', page.requests.slice(asked).every(({ method }) => method === 'GET'));
      must('the reason is still there', await page.js(isOpen));
    });

    await scene('a finger: tap on a sign, long press on a link, and a tap still follows the link', async () => {
      await page.size(...SIZES.phone);
      await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: true });
      await page.go(`${GAME}/overview`);
      await touch(await spot(metal), 60);
      must('the tap opens it', await page.until(isOpen, 1000));
      none('tooltips: the resource bar on a phone', await page.js(`(${wrongWithBubble})()`));
      await shot('metal-phone');
      await touch(await beside(), 60);
      must('a tap beside it closes it', await page.until(`!(${isOpen})`, 1000));
      const link = 'main a[data-tip-live="place"]';
      if (await page.js(`!!document.querySelector(${JSON.stringify(link)})`)) {
        await page.js("(window.__pressed=[],['pointerdown','pointerup','pointercancel','contextmenu','click','dragstart'].forEach(t=>window.addEventListener(t,e=>window.__pressed.push([t,e.detail,e.pointerType,Math.round(performance.now())]),true)),1)");
        await touch(await spot(link), 700);
        must('a long press opens it', await page.js(isOpen), await page.js('location.pathname'));
        must('and does not follow the link', await page.js("location.pathname==='/overview'"), await page.js("[location.pathname,window.__pressed]"));
        await touch(await beside(), 60);
        must('a tap beside it closes that too', await page.until(`!(${isOpen})`, 1000));
        await touch(await spot(link), 60);
        must('a tap follows it', await page.until("location.pathname.startsWith('/galaxy/') && document.querySelector('#galaxy-controls') !== null", 4000));
      }
      await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: false });
    });

    // Each one on many pages: inside the window, beside what it explains, whole.
    for (const [size, format] of Object.entries({ desktop: SIZES.desktop, narrow: SIZES.narrow, 'zoom-400': ZOOM_400 })) {
      await scene(`every one has its place, ${size}`, async () => {
        const wrong = [];
        let seen = 0;
        for (const address of PAGES) {
          await page.size(...format);
          await page.go(GAME + address);
          // The browser shows the focus only to those who use the keyboard.
          await page.key('Tab');
          const count = await page.js(`(window.__tips=[...document.querySelectorAll(${JSON.stringify(TRIGGER)})].filter(n=>n.checkVisibility()&&n.matches('button,a[href],input,summary,select')),window.__tips.length)`);
          for (let at = 0; at < Math.min(count, 60); at += 1) {
            const found = await page.js(`(()=>{const n=window.__tips[${at}];if(!n.isConnected||!n.checkVisibility())return null;n.scrollIntoView({block:'center',behavior:'instant'});document.activeElement?.blur();n.focus({preventScroll:true,focusVisible:true});if(!document.querySelector('#tip'))return n.matches(':focus-visible')?['nothing opens: '+n.outerHTML.slice(0,120)]:null;return (${wrongWithBubble})()})()`);
            if (found) { seen += 1; wrong.push(...found.map((text) => `${address} ${text}`)); }
          }
        }
        console.log(`     ${size}: ${seen} bubbles looked at`);
        must('there are many', seen > 60, seen);
        none(`tooltips: every one, ${size}`, [...new Set(wrong)].slice(0, 12));
      });
    }

    await scene('no movement for those who do not want it', async () => {
      await page.size(...SIZES.desktop);
      await page.device({ 'prefers-reduced-motion': 'reduce' });
      await page.go(`${GAME}/overview`);
      await move(await spot(metal));
      must('it opens', await page.until(isOpen, 2000));
      const moves = await page.js("(()=>{const s=getComputedStyle(document.querySelector('#tip'));return [s.animationName,parseFloat(s.transitionDuration)]})()");
      must('nothing moves', moves[0] === 'none' && !(moves[1] > 0.001), moves);
      await page.device();
    });

    await scene('a table of 5,000 rows is not slowed down', async () => {
      const took = await page.js(`(()=>{
        const box=document.createElement('div');
        box.innerHTML='<table><tbody>'+Array.from({length:5000},(_,i)=>'<tr><td><button type="button" class="tip-word" data-tip="Row '+i+'">'+i+'</button></td></tr>').join('')+'</tbody></table>';
        document.querySelector('#content').append(box);
        const words=[...box.querySelectorAll('button')];
        const start=performance.now();
        for(const word of words)word.dispatchEvent(new PointerEvent('pointerover',{bubbles:true,pointerType:'mouse'}));
        const all=performance.now()-start;
        box.remove();
        return all;
      })()`);
      console.log(`     5,000 rows passed over in ${took.toFixed(1)} ms`);
      must('each row costs next to nothing', took < 250, took);
    });
  } finally { await chrome.close(); }
}
