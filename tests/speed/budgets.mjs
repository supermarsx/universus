// Fails when the player site gets slow by its structure (UIX-017 to UIX-019):
// a new document for a page change, a question to the server before anything is
// shown, more blocking files, more bytes, contents that jump. And it checks that
// nothing shown early is wrong: orders, sign-out, another player, back.
//
//   cargo build --locked --bins
//   SCRIPT=speed/budgets.mjs cargo run --locked -p app-admin-web --example admin-configuration
//
// No check depends on how fast the machine is. measure.mjs measures times.
import { GAME, browser, check, counts, one, sleep, sql } from '../admin-configuration/driver.mjs';
import { RICH, RIVAL, comeIn, makeWorld, sameWorld } from '../a11y/world.mjs';
import { PAGES, press, pressLanguage, watch } from './watch.mjs';

const { home } = await (process.env.RUN ? sameWorld() : makeWorld());
await sql(`UPDATE config_parameters SET current_value = '100000' WHERE parameter_key = 'limits.requests_per_minute'`);
const chrome = await browser();
const page = await chrome.tab();
const spy = await watch(page);
const KIB = 1024;
const paths = (cost, part) => cost.sent.map(({ url }) => url.replace(GAME, '')).filter((url) => url.includes(part));
const shownPage = () => page.js(`({path:location.pathname,title:document.title,h1:document.querySelector('h1').textContent,focus:document.activeElement?.tagName,route:document.querySelector('#content').dataset.route,meta:document.querySelector('meta[name="route-path"]').content,current:[...document.querySelectorAll('.rail [aria-current="page"]')].map(n=>n.getAttribute('href')),next:document.querySelector('.languages input[name="next"]').value,view:!!document.querySelector('[data-view]')?.children.length})`);
/** What every page asks for, as in `page_changes.rs`. */
const SHELL = ['/api/planets', '/api/account/resources', '/api/notifications/unread-count', '/api/planets/{planet}/resources'];
/**
 * Never in a document, or known only from another answer: the first channel, moon or player.
 * Nor what a page does not wait for: `status` is asked once for each document, not for each page.
 */
const LATER = /^\/api\/(auth|account\/language|status$|ads|payments|planet-images|page-ads|moons\/\d|chat\/channels\/\d|achievements\/user\/\d)/;
/** Goes to a page as a player does, and waits until it is drawn and renewed. */
const visit = async (path) => {
  await press(page, path);
  await page.until(`document.querySelector('#content')?.dataset.route===${JSON.stringify(path)}`);
  await page.ready();
  await spy.quiet();
};
const tabNow =() => page.js('performance.timeOrigin');

// --- The first visit -----------------------------------------------------------

/** Everything a visitor without a session needs before a page can be used. */
for (const [path, limit] of [['/', 330], ['/login', 230], ['/register', 230]]) {
  await page.cdp('Network.clearBrowserCache');
  const cost = await spy.run(() => page.cdp('Page.navigate', { url: GAME + path }), path);
  const before = cost.sent.filter(({ url }) => !/\/site\.|text-[\w-]+\.[0-9a-f]+\.js/.test(url));
  const bytes = before.reduce((sum, { bytes: size }) => sum + size, 0);
  check(`${path}: first visit below ${limit} KiB`, cost.time !== null && bytes < limit * KIB, `${Math.round(bytes / KIB)} KiB: ${before.map(({ url, bytes: size }) => `${url.replace(GAME, '')} ${size}`).join(', ')}`);
  check(`${path}: only the style sheet holds up the first picture`, cost.blocking.length === 1 && /^\/static\/site\.[0-9a-f]+\.css$/.test(cost.blocking[0]), cost.blocking);
  check(`${path}: nothing jumps`, cost.shift < .05, [cost.shift, cost.shifted]);
}

await comeIn(page, RICH);
for (const path of PAGES) {
  const cost = await spy.run(() => page.cdp('Page.navigate', { url: GAME + path }), path);
  const [document_] = cost.sent.filter(({ type }) => type === 'Document');
  check(`${path}: the document is packed and kept by nobody`, document_.headers['content-encoding'] === 'gzip' && document_.headers['cache-control'] === 'no-store', document_.headers);
  // The server puts the first answers into it. A late one is asked for by the
  // browser, so this compares with what the server asks for, not with what came.
  const needs = await page.js(`universusPages[${JSON.stringify(path)}].needs`);
  const known = [...SHELL, ...needs].map((need) => RegExp(`^${need.replace('{planet}', home).replace('{galaxy}/{system}', '\\d+/\\d+').replace(/[?]/g, '\\?')}$`));
  const asked = paths(cost, '/game-api/').map((url) => url.replace('/game-api', '')).filter((url) => !LATER.test(url) && !known.some((need) => need.test(url)));
  check(`${path}: the server knows its first questions`, cost.time !== null && asked.length === 0, asked);
  check(`${path}: style sheets alone hold up the first picture`, cost.blocking.length <= 2 && cost.blocking.every((url) => url.endsWith('.css')), cost.blocking);
  check(`${path}: every file comes from the browser's memory the second time`, paths(cost, '/static/').length === cost.sent.filter(({ url, isCached }) => url.includes('/static/') && isCached).length, paths(cost, '/static/'));
  check(`${path}: nothing jumps on arrival`, cost.shift < .05, [cost.shift, cost.shifted]);
}

// --- From page to page ------------------------------------------------------------

await page.go(`${GAME}/overview`);
await spy.quiet();
const document_ = await tabNow();
for (const path of [...PAGES.slice(1), '/overview']) {
  const cost = await spy.run(() => press(page, path), path);
  const shown = await shownPage();
  check(`to ${path}: no new document and no script`, cost.time !== null && cost.documents === 0 && cost.sent.every(({ type }) => !['Document', 'Script', 'Stylesheet'].includes(type)), cost.sent.map(({ type, url }) => `${type} ${url}`));
  check(`to ${path}: address, title, heading and marks are those of the page`, shown.path === path && shown.route === path && shown.meta === path && shown.next === path && shown.title === `${shown.h1} - Universus` && shown.current.join() === path && shown.view, shown);
  check(`to ${path}: the focus is on the heading`, shown.focus === 'H1', shown.focus);
  check(`to ${path}: nothing jumps`, cost.shift < .05, [cost.shift, cost.shifted]);
}
check('it was one document all the time', await tabNow() === document_);

// A page seen before does not wait for the server.
await spy.offline(true);
for (const path of PAGES.slice(0, -1)) {
  await press(page, path);
  const isThere = await page.until(`document.querySelector('#content').dataset.route===${JSON.stringify(path)}&&!document.querySelector('#content .loading-state')&&!!document.querySelector('[data-view]').children.length&&!document.querySelector('#content .error-state')`, 5000);
  check(`${path}: shown again without the server`, isThere, isThere ? '' : (await page.text()).slice(0, 300));
}
await press(page, '/buildings');
check('what cannot be asked again is marked as old', await page.has('The game cannot be reached. You see the state of', 5000));
const before = page.requests.length;
await page.click('#content [data-build], #content form button[type="submit"], #content .panel button:not([disabled])').catch(() => {});
check('nothing can be ordered from it', await page.has('Nothing was sent', 4000) && !page.requests.slice(before).some(({ method }) => method !== 'GET'), page.requests.slice(before).map(({ method, url }) => `${method} ${url}`));
await spy.offline(false);
await page.js("(window.dispatchEvent(new Event('online')),1)");
check('the mark goes with the first new answer', await page.until("!document.querySelector('.old-state')", 8000));

// Back and forward.
await visit('/leaderboard');
await visit('/fleet');
await page.js('(window.scrollTo(0,300),1)');
await sleep(100);
// Not `press`: that scrolls to the link first.
await page.js(`(document.querySelector('.rail a[href="/research"]').click(),1)`);
await page.until("document.querySelector('#content').dataset.route==='/research'");
await page.ready();
await spy.quiet();
await page.js('(history.back(),1)');
check('back shows the page before at its place', await page.until("location.pathname==='/fleet'&&document.querySelector('h1').textContent==='Fleet'&&Math.abs(scrollY-300)<60", 5000), await page.js('[location.pathname,scrollY]'));
await page.js('(history.forward(),1)');
check('forward the one after it', await page.until("location.pathname==='/research'&&document.querySelector('#content').dataset.route==='/research'", 5000));
// Whoever goes on reading is not thrown back to that place by a late answer.
await sleep(3500);
await spy.delay(1500);
await page.js('(history.back(),1)');
await page.until("location.pathname==='/fleet'&&document.querySelector('#content').dataset.route==='/fleet'&&scrollY>200", 5000);
await page.cdp('Input.dispatchMouseEvent', { type: 'mouseWheel', x: 900, y: 500, deltaX: 0, deltaY: -200 });
await page.until('scrollY<200', 2000);
await sleep(3500);
check('a late answer leaves the player where they scrolled to', await page.js("location.pathname==='/fleet'&&scrollY<200"), await page.js('[location.pathname,scrollY]'));
await spy.delay(0);
check('still in the same document', await tabNow() === document_);

// --- Between down and up of a press ----------------------------------------------

// Something is told at any moment, above the page. The press still counts for what was under it.
await page.js('(scrollTo(0,0),1)');
const [x, y] = await page.js("(()=>{const n=[...document.querySelectorAll('#content button, #content a[href]')].find(n=>{const r=n.getBoundingClientRect();return r.width&&r.top>200&&r.bottom<innerHeight-60&&r.height<60&&n.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))});n.setAttribute('data-pressed','');const r=n.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()");
await page.js("(window.addEventListener('click',(e)=>{window.pressed=!!e.target.closest('[data-pressed]');e.preventDefault();e.stopImmediatePropagation()},{capture:true,once:true}),1)");
await page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
await page.cdp('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
await page.js("(document.dispatchEvent(new Event('universus:version')),1)");
await sleep(150);
await page.cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
check('a notice does not take a button away under the finger', await page.until('window.pressed===true', 1000), await page.js('window.pressed'));
check('and is there after it', await page.until("!!document.querySelector('[data-notice=version]')", 2000));
await page.js("(document.querySelector('[data-notice=version] [data-dismiss]').click(),1)");

// --- Nothing shown early is used for an order -------------------------------------

await visit('/buildings');
await visit('/research');
// Everything is gone meanwhile, and the server takes its time to say so.
const [stock] = await sql(`SELECT metal, crystal, deuterium FROM planets WHERE id = ${home}`);
await sql(`UPDATE planets SET metal = 0, crystal = 0, deuterium = 0, last_resource_update = now() WHERE id = ${home}`);
await sleep(3500);
// No answer arrives before the press, however long that takes.
const heardBefore = page.heard;
const waiting = [];
page.heard = (method, params) => {
  if (method === 'Fetch.requestPaused') waiting.push(params.requestId);
  heardBefore(method, params);
};
await page.cdp('Fetch.enable', { patterns: [{ urlPattern: '*/game-api/*' }] });
const orders = page.requests.length;
await press(page, '/buildings');
await page.until("location.pathname==='/buildings'&&!!document.querySelector('[data-view] button')", 5000);
const order = await page.js(`(()=>{const b=[...document.querySelectorAll('[data-view] [data-build]:not(.secondary)')].find(n=>!n.disabled&&n.getAttribute('aria-disabled')!=='true');if(!b)return '';b.setAttribute('data-early','');return b.outerHTML.slice(0,200)})()`);
await page.click('[data-early]');
await sleep(300);
check('a press on old numbers waits', order !== '' && waiting.length > 0 && !page.requests.slice(orders).some(({ method }) => method !== 'GET'), order);
await page.cdp('Fetch.disable');
page.heard = heardBefore;
check('and is not carried out when they were wrong', await page.has('nothing was sent', 15000) && !page.requests.slice(orders).some(({ method }) => method !== 'GET'), page.requests.slice(orders).map(({ method, url }) => `${method} ${url}`));
await spy.delay(0);
await sql(`UPDATE planets SET metal = ${stock[0]}, crystal = ${stock[1]}, deuterium = ${stock[2]}, last_resource_update = now() WHERE id = ${home}`);

// --- Another version of the site -----------------------------------------------------

await page.js(`(document.querySelector('meta[name="site-version"]').content='old',1)`);
await press(page, '/fleet');
await page.until("location.pathname==='/fleet'");
await page.ready();
check('after an update of the site the next page is a new document', await tabNow() !== document_);

// --- Whoever comes next sees nothing of the player before -------------------------------

const other = await chrome.tab();
await other.go(`${GAME}/messages`);
await visit('/overview');
const colony = await one(`SELECT name FROM planets WHERE id = ${home}`);
check('the overview names the colony', (await page.text()).includes(colony));
await page.click('[aria-controls="account-menu"]');
await page.click('#logout-button');
check('signing out leads to the sign-in page', await page.until("location.pathname==='/login'"));
check('in every tab', await other.until("location.pathname==='/login'"));
await page.ready();
for (let step = 1; step <= 2; step += 1) {
  await page.js('(history.back(),1)').catch(() => {});
  await sleep(1200);
  const text = await page.text();
  check(`back after signing out shows nothing of the player (${step})`, !text.includes(colony) && !text.includes(RICH), [await page.js('location.href'), text.slice(0, 200)]);
}
const kept = await page.js(`(async()=>JSON.stringify([Object.entries(localStorage),Object.entries(sessionStorage),await caches.keys().catch(()=>[])]))()`);
check('and nothing of the player is stored', !kept.includes(colony) && !kept.includes(RICH), kept);

await comeIn(page, RICH);
await page.go(`${GAME}/overview`);
await comeIn(other, RIVAL);
await other.go(`${GAME}/overview`);
// The first tab still shows the first player when it comes back to the front.
await page.js("(window.dispatchEvent(new Event('focus')),1)").catch(() => {});
await page.until(`document.querySelector('.menu-name')?.textContent.includes(${JSON.stringify(RIVAL)})`, 8000);
await page.ready();
const text = `${await page.text()}${await page.js("document.querySelector('.menu-name').textContent")}`;
check('another player in another tab replaces what this one shows', text.includes(RIVAL) && !text.includes(colony), text.slice(0, 300));

// --- Another language -------------------------------------------------------------------

// The tab of the other player lies in front. Nobody presses anything in a hidden
// tab, whose clocks tick once in a second.
await page.cdp('Page.bringToFront');
check('the tab is the one in front', await page.until("document.visibilityState==='visible'"));
await visit('/fleet');
await pressLanguage(page, 'de-DE');
check('a new language keeps the page', await page.until("document.documentElement.lang==='de-DE'&&location.pathname==='/fleet'"));
await page.ready();
await press(page, '/research');
check('and the pages after it have it too', await page.heading('Forschung'), await page.js("document.querySelector('h1').textContent"));

check('no script failed', page.errors.length === 0 && other.errors.length === 0, [...page.errors, ...other.errors]);
await chrome.close();
console.log(`${counts.checks} checks, ${counts.failures} failures`);
process.exit(counts.failures ? 1 : 0);
