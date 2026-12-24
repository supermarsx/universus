// The menu of languages (I18-008, I18-019, I18-020) on the player site and the
// admin site. `run.mjs` tells how to start it. SHOTS names a directory for
// pictures.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { RUN, browser, call, check, register, signIn, sleep, GAME } from '../admin-configuration/driver.mjs';
import { SIZES, axe, none } from './checks.mjs';
import { STAFF, comeIn, makeStaff } from './world.mjs';

const { SHOTS } = process.env;
const NAMES = ['English', 'Português', 'Español', 'Français', 'Deutsch', 'Italiano'];
const KEYS = { ArrowUp: 38, ArrowDown: 40, Home: 36, End: 35 };
const summary = '.languages summary';
const isOpen = "document.querySelector('.languages details').open";
const at = "document.activeElement?.innerText?.trim()";

/** The longest time from one step to the next. Each step waits 15 seconds for a page at most. */
const LIMIT = 120000;
class Stuck extends Error {}
const step = { name: '', at: 0 };
const pass = (name) => Object.assign(step, { name, at: Date.now() });

export async function language() {
  const chrome = await browser();
  const newTab = chrome.tab;
  // On from the start, so that a page that does not answer can say where it is.
  chrome.tab = async () => {
    const tab = await newTab();
    await tab.cdp('Debugger.enable');
    return tab;
  };
  const page = await chrome.tab();
  const scene = async (what, run) => {
    let problem = '';
    page.errors.length = 0;
    pass(`the beginning of "${what}"`);
    let watch;
    const stuck = new Promise((_, reject) => {
      watch = setInterval(() => { if (Date.now() - step.at > LIMIT) reject(new Stuck(`no step for ${LIMIT / 1000} s after: ${step.name}`)); }, 500);
    });
    try { await Promise.race([run(), stuck]); } catch (error) {
      problem = error.stack;
      if (error instanceof Stuck) {
        const place = fs.mkdtempSync(path.join(process.env.LOGS || os.tmpdir(), 'language-stuck-'));
        const found = await Promise.all(chrome.tabs.filter((tab) => !tab.isClosed).map((tab, index) => tab.explain(path.join(place, `tab-${index + 1}`))));
        console.log(`     ${error.message}\n     trace, pictures and open requests: ${place}\n     ${JSON.stringify(found)}`);
        // The scene is still at it, so the next ones would meet its page.
        check(`language: ${what}`, false, problem);
        throw error;
      }
    } finally { clearInterval(watch); }
    check(`language: ${what}`, !problem && !page.errors.length, problem || page.errors);
  };
  const must = (what, holds, detail = '') => {
    if (!holds) throw Error(`${what} ${JSON.stringify(detail)}`);
    pass(what);
  };
  const press = async (tab, key) => {
    if (!KEYS[key]) return tab.key(key);
    for (const type of ['rawKeyDown', 'keyUp']) await tab.cdp('Input.dispatchKeyEvent', { type, key, code: key, windowsVirtualKeyCode: KEYS[key] });
    return undefined;
  };
  const shot = async (tab, name) => {
    if (!SHOTS) return;
    await sleep(300);
    const { data } = await tab.cdp('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(SHOTS, `language-after-${name}.png`), Buffer.from(data, 'base64'));
  };
  const choose = async (tab, tag) => {
    await tab.click(summary);
    must('the list is open', await tab.until(isOpen, 1500));
    await tab.click(`.languages button[lang="${tag}"]`);
    must(`the page is in ${tag}`, await tab.until(`document.documentElement.lang==='${tag}'&&document.readyState==='complete'`));
    await tab.ready();
    await sleep(200);
  };

  try {
    await page.cdp('Network.setCookie', { name: 'universus_lang', value: 'en-US', url: GAME });

    await scene('the keyboard goes through the list', async () => {
      await page.size(...SIZES.desktop);
      await page.go(`${GAME}/login`);
      await page.js('(document.activeElement?.blur(),1)');
      must('Tab reaches the button', await page.tabTo(summary, 20));
      const before = await page.js("[document.documentElement.scrollHeight,document.querySelector('.public-header').offsetHeight]");
      await press(page, 'Enter');
      must('Enter opens it on the present language', await page.js(isOpen) && await page.js(at) === 'English', await page.js(at));
      must('nothing else moves', JSON.stringify(before) === JSON.stringify(await page.js("[document.documentElement.scrollHeight,document.querySelector('.public-header').offsetHeight]")));
      const names = await page.js("[...document.querySelectorAll('.languages button')].map(n=>[n.innerText.trim(),n.lang,n.value,n.getAttribute('aria-current')])");
      must('each has its own name and language', NAMES.every((name, index) => names[index][0] === name && names[index][1] === names[index][2]) && names.filter(([, , , current]) => current === 'true').length === 1, names);
      none('language: axe with the open list', await axe(page, SIZES.desktop));
      await shot(page, 'open-sign-in-desktop');
      for (const [key, name] of [['ArrowDown', 'Português'], ['ArrowDown', 'Español'], ['ArrowUp', 'Português'], ['Home', 'English'], ['d', 'Deutsch'], ['e', 'English'], ['e', 'Español']]) {
        await press(page, key);
        must(`${key} leads to ${name}`, await page.js(at) === name, await page.js(at));
      }
      await press(page, 'Home');
      await press(page, 'ArrowUp');
      must('it goes round', await page.js(at) !== 'English');
      await press(page, 'Escape');
      must('Escape closes it and gives the focus back', !await page.js(isOpen) && await page.js(`document.activeElement.matches('${summary}')`));
      must('nothing was chosen', await page.js("document.documentElement.lang==='en-US'"));
      await press(page, 'ArrowDown');
      must('an arrow opens it too', await page.js(isOpen));
      await page.cdp('Input.dispatchMouseEvent', { type: 'mousePressed', x: 700, y: 850, button: 'left', clickCount: 1 });
      await page.cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 700, y: 850, button: 'left', clickCount: 1 });
      must('a click beside it closes it', !await page.js(isOpen));
    });

    await scene('typed text and the place on the page stay, passwords do not', async () => {
      await page.size(...SIZES.phone);
      await page.go(`${GAME}/register`);
      await page.fill({ '[name=username]': 'Hopper', '[name=email]': 'hopper@example.test', '[name=password]': 'Not-To-Be-Kept-1' });
      await page.js("(document.querySelector('[name=accept_terms]').click(),scrollTo({top:100,behavior:'instant'}),1)");
      // Whoever is at the end stays at the end, which is another figure in every language.
      must('this is not the end of the page', await page.js("scrollY===100&&document.documentElement.scrollHeight-document.documentElement.clientHeight>110"));
      const title = await page.js('document.title');
      // As a finger would: the head of the page is above, so by the keyboard's way.
      await page.js(`(document.querySelector('${summary}').click(),document.querySelector('.languages button[lang="pt-PT"]').click(),1)`);
      must('the page is Portuguese', await page.until("document.documentElement.lang==='pt-PT'&&document.readyState==='complete'"));
      await page.ready();
      await sleep(300);
      const kept = await page.js("({name:document.querySelector('[name=username]').value,email:document.querySelector('[name=email]').value,password:document.querySelector('[name=password]').value,terms:document.querySelector('[name=accept_terms]').checked,top:Math.round(scrollY),title:document.title,store:Object.keys(sessionStorage).filter(k=>k.includes('change'))})");
      must('what was typed is there', kept.name === 'Hopper' && kept.email === 'hopper@example.test' && kept.terms, kept);
      must('the password is not', kept.password === '', kept);
      must('the place is the same', Math.abs(kept.top - 100) < 4, kept);
      must('the title is new', kept.title !== title, kept);
      must('nothing stays in the browser', kept.store.length === 0, kept);
    });

    await scene('whoever has begun to use the page is not thrown back', async () => {
      await page.size(...SIZES.phone);
      // The fonts come when the test says so, and with them the second look for the place.
      const { identifier } = await page.cdp('Page.addScriptToEvaluateOnNewDocument', { source: "(()=>{const ready=new Promise((done)=>{window.fontsCome=done});Object.defineProperty(document.fonts,'ready',{get:()=>ready})})()" });
      const isGoingBack = "document.documentElement.style.overflowAnchor==='none'";
      const fontsCome = async () => { await page.js('(window.fontsCome(),1)'); await sleep(400); };
      const ways = {
        'the wheel': ['es-ES', () => page.cdp('Input.dispatchMouseEvent', { type: 'mouseWheel', x: 180, y: 300, deltaX: 0, deltaY: 200 })],
        // As a search in the page or a screen reader does, without any key.
        'no event of a hand': ['fr-FR', () => page.js("(scrollTo({top:220,behavior:'instant'}),1)")]
      };
      try {
        for (const [way, [tag, scroll]] of Object.entries(ways)) {
          await page.go(`${GAME}/register`);
          await page.js("(scrollTo({top:100,behavior:'instant'}),1)");
          await page.js(`(document.querySelector('${summary}').click(),document.querySelector('.languages button[lang="${tag}"]').click(),1)`);
          must(`the page is in ${tag} and at its place`, await page.until(`document.documentElement.lang==='${tag}'&&Math.round(scrollY)===100`, 5000), await page.js('[document.documentElement.lang,scrollY]'));
          must('the page still waits for its fonts', await page.js(isGoingBack));
          await scroll();
          must(`the player scrolls on with ${way}`, await page.until('scrollY>150', 1500), await page.js('scrollY'));
          await fontsCome();
          const now = await page.js('scrollY');
          must(`and stays there, with ${way}`, now > 150, now);
        }
        // Nobody touches this one. What grows above moves the page, and that is no player.
        await page.go(`${GAME}/register`);
        await page.js("(scrollTo({top:100,behavior:'instant'}),1)");
        await page.js(`(document.querySelector('${summary}').click(),document.querySelector('.languages button[lang="de-DE"]').click(),1)`);
        must('the page is in German and at its place', await page.until("document.documentElement.lang==='de-DE'&&Math.round(scrollY)===100", 5000), await page.js('[document.documentElement.lang,scrollY]'));
        must('and still waits for its fonts', await page.js(isGoingBack));
        await page.js("(()=>{const more=document.createElement('div');more.style.height='40px';document.querySelector('main').prepend(more);return 1})()");
        await fontsCome();
        must('it is done after that', !await page.js(isGoingBack));
        must('a page that grows above goes to its place', await page.js('Math.round(scrollY)===100'), await page.js('scrollY'));
      } finally { await page.cdp('Page.removeScriptToEvaluateOnNewDocument', { identifier }); }
      // The same before the page has gone to its place at all: a part of it is still loading.
      const slow = await page.cdp('Page.addScriptToEvaluateOnNewDocument', { source: "document.addEventListener('readystatechange',()=>{const part=document.createElement('i');part.setAttribute('aria-busy','true');part.id='slow-part';document.body.append(part)},{once:true})" });
      try {
        await page.go(`${GAME}/register`);
        await page.js("(scrollTo({top:100,behavior:'instant'}),1)");
        await page.js(`(document.querySelector('${summary}').click(),document.querySelector('.languages button[lang="es-ES"]').click(),1)`);
        must('the page is loading', await page.until("document.documentElement.lang==='es-ES'&&document.readyState==='complete'&&!!document.querySelector('#slow-part')", 5000));
        await page.js("(scrollTo({top:220,behavior:'instant'}),1)");
        must('the player is ahead of it', await page.js("scrollY>150&&!!document.querySelector('#slow-part')"), await page.js('scrollY'));
        await page.js("(document.querySelector('#slow-part').remove(),1)");
        await sleep(800);
        const now = await page.js('scrollY');
        must('and stays where they are', now > 150, now);
      } finally { await page.cdp('Page.removeScriptToEvaluateOnNewDocument', { identifier: slow.identifier }); }
    });

    await scene('on a phone it is a sheet for the thumb', async () => {
      for (const size of ['phone', 'narrow']) {
        await page.size(...SIZES[size]);
        await page.go(`${GAME}/login`);
        await page.click(summary);
        await sleep(350);
        const found = await page.js("(()=>{const l=document.querySelector('.language-list').getBoundingClientRect();return {bottom:Math.round(innerHeight-l.bottom),width:Math.round(l.width)===document.documentElement.clientWidth,small:[...document.querySelectorAll('.languages button')].filter(n=>n.getBoundingClientRect().height<43.5).length,wide:document.documentElement.scrollWidth-document.documentElement.clientWidth}})()");
        must(`${size}: it lies at the bottom, with room for a finger`, found.bottom === 0 && found.width && !found.small && !found.wide, found);
        await shot(page, `open-sign-in-${size}`);
        await page.cdp('Input.dispatchMouseEvent', { type: 'mousePressed', x: 100, y: 60, button: 'left', clickCount: 1 });
        await page.cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 100, y: 60, button: 'left', clickCount: 1 });
        must('a tap on the shade closes it', !await page.js(isOpen));
      }
    });

    await scene('without scripts it is a form', async () => {
      await page.size(...SIZES.desktop);
      await page.cdp('Emulation.setScriptExecutionDisabled', { value: true });
      await page.go(`${GAME}/login`);
      const middle = (selector) => page.js(`(()=>{const r=document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`);
      for (const selector of [summary, '.languages button[lang="fr-FR"]']) {
        const [x, y] = await middle(selector);
        for (const type of ['mousePressed', 'mouseReleased']) await page.cdp('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
        await sleep(300);
      }
      must('the page is French', await page.until("document.documentElement.lang==='fr-FR'&&location.pathname==='/login'"));
      await page.cdp('Emulation.setScriptExecutionDisabled', { value: false });
    });

    await scene('a signed-in player: the account learns it, and other windows follow', async () => {
      const name = `Lang${RUN}`;
      await register(name);
      await page.cdp('Network.setCookie', { name: 'universus_lang', value: 'en-US', url: GAME });
      await comeIn(page, name);
      await page.go(`${GAME}/overview`);
      const other = await chrome.tab();
      await other.go(`${GAME}/buildings`);
      const settings = await chrome.tab();
      await settings.go(`${GAME}/account/settings`);
      await settings.fill({ '#household-name': 'Somebody' });
      await page.cdp('Page.bringToFront');
      await choose(page, 'de-DE');
      must('the focus is where it was', await page.js(`document.activeElement.matches('${summary}')`));
      must('the other window follows', await other.until("document.documentElement.lang==='de-DE'&&document.readyState==='complete'"));
      await other.ready();
      must('it stays at its page', await other.js("location.pathname==='/buildings'"));
      must('a window with something that cannot be kept asks first', await settings.until("document.documentElement.lang==='en-US'&&!!document.querySelector('[data-notice=language]')"));
      await sleep(1500);
      must('no window turns it back', await page.js("document.documentElement.lang==='de-DE'") && await other.js("document.documentElement.lang==='de-DE'"));
      const token = await signIn(name);
      const saved = await call('GET', '/api/account/language', { token });
      must('the account has it', saved.body?.data?.language === 'de-DE', saved.body);
      for (const [size, format] of [['desktop', SIZES.desktop], ['phone', SIZES.phone]]) {
        await page.size(...format);
        await page.js("(document.querySelector('.languages').scrollIntoView({block:'end',behavior:'instant'}),1)");
        await shot(page, `game-${size}`);
        await page.js(`(document.querySelector('${summary}').click(),1)`);
        await sleep(300);
        const inside = await page.js("(()=>{const r=document.querySelector('.language-list').getBoundingClientRect();return r.top>=0&&r.left>=0&&r.right<=innerWidth+1&&r.bottom<=innerHeight+1})()");
        must(`${size}: the whole list is in sight`, inside);
        await shot(page, `open-game-${size}`);
        await page.key('Escape');
      }
      await other.close();
      await settings.close();
    });

    await scene('the admin site has the same menu', async () => {
      const desk = await chrome.tab();
      await desk.size(...SIZES.desktop);
      // The choice counts for both sites; the steps to come in read English.
      await desk.cdp('Network.setCookie', { name: 'universus_lang', value: 'en-US', url: GAME });
      const { base } = await makeStaff(desk, `${STAFF}l`);
      await desk.go(base);
      await choose(desk, 'pt-PT');
      must('the overview is Portuguese', await desk.js("document.querySelector('h1').textContent!=='Overview'"));
      await desk.js(`(document.querySelector('.languages').scrollIntoView({block:'end',behavior:'instant'}),document.querySelector('${summary}').click(),1)`);
      await shot(desk, 'open-admin-desktop');
      must('no script errors', desk.errors.length === 0, desk.errors);
      await desk.close();
    });
  } finally { await chrome.close(); }
}
