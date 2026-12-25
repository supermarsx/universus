// The player site as an installed app (UIX-020 to UIX-023), in a real browser on
// the real services:
//
//   cargo build --locked --bins
//   SCRIPT=app/run.mjs AXE=.../axe.min.js cargo run --locked -p app-admin-web --example admin-configuration
//
// A proxy of this script stands before the site. It takes the connection away,
// asks for a password, or plays another build. Not here, because they need a
// device: the installation itself, icons on a home screen, safe areas.
import { readFileSync } from 'node:fs';
import http from 'node:http';
import { ADMIN, GAME, browser, check, counts, one, slug, sleep, sql } from '../admin-configuration/driver.mjs';
import { RICH, RIVAL, comeIn, makeWorld, sameWorld } from '../a11y/world.mjs';
import { press, pressLanguage } from '../speed/watch.mjs';

const { home } = await (process.env.RUN ? sameWorld() : makeWorld());
await sql(`UPDATE config_parameters SET current_value = '100000' WHERE parameter_key = 'limits.requests_per_minute'`);

const site = new URL(GAME);
const LANGUAGES = ['en-US', 'pt-PT', 'es-ES', 'fr-FR', 'de-DE', 'it-IT'];
const OFF = readFileSync(new URL('../../crates/app-web-frontend/src/client/worker_off.js', import.meta.url));
/** What the proxy does at the moment. */
const mode = { isDown: false, password: '', build: '', isOff: false, isSaveSlow: false, dueFor: 0 };
const seen = [];
/** Orders to build while an attack lands for `dueFor` ms from the first of them. Only those that reach the game are `isGiven`. */
let builds = [];
const DUE = { success: false, code: 'attack_due', retryAfterSeconds: 1, error: 'An attack is due here.' };
async function isRefused(request, response) {
  if (request.method !== 'POST' || !request.url.endsWith('/build')) return false;
  const parts = [];
  request.on('data', (part) => parts.push(part));
  await new Promise((resolve) => request.on('end', resolve));
  request.whole = Buffer.concat(parts);
  const at = Date.now();
  const isGiven = at - (builds[0]?.at ?? at) >= mode.dueFor;
  builds.push({ at, isGiven, body: String(request.whole) });
  if (isGiven) return false;
  response.writeHead(503, { 'content-type': 'application/json', 'retry-after': '1' });
  response.end(JSON.stringify(DUE));
  return true;
}
/** With `isSaveSlow` the account learns a language only while the next is being chosen. */
const saving = { next: null, isDone: false };
const proxy = http.createServer(async (request, response) => {
  if (mode.isSaveSlow && request.method === 'PUT' && request.url === '/game-api/api/account/language') {
    saving.next = new Promise((resolve) => { saving.go = resolve; });
    await saving.next;
    response.on('finish', () => { saving.isDone = true; });
  }
  if (mode.isSaveSlow && request.method === 'POST' && request.url === '/language' && saving.next) {
    saving.go();
    for (let step = 0; step < 100 && !saving.isDone; step += 1) await sleep(50);
    // Time for the page that is being left to read the answer.
    await sleep(500);
    mode.isSaveSlow = false;
  }
  seen.push({ method: request.method, url: request.url, mode: request.headers['sec-fetch-mode'], dest: request.headers['sec-fetch-dest'] });
  if (mode.isDown) { request.socket.destroy(); return; }
  if (mode.dueFor && await isRefused(request, response)) return;
  if (mode.password && request.headers.authorization !== `Basic ${Buffer.from(mode.password).toString('base64')}`) {
    response.writeHead(401, { 'www-authenticate': 'Basic realm="closed"' });
    response.end('A password, please');
    return;
  }
  const passed = http.request({ host: '127.0.0.1', port: site.port, path: request.url, method: request.method, headers: { ...request.headers, 'accept-encoding': 'identity' } }, (answer) => {
    const parts = [];
    answer.on('data', (part) => parts.push(part));
    answer.on('end', () => {
      let body = Buffer.concat(parts);
      const headers = { ...answer.headers };
      delete headers['transfer-encoding'];
      if (mode.build) {
        if (headers['x-site-version']) headers['x-site-version'] = mode.build;
        // As from a version that did not know the header yet.
        if (mode.build === 'unnamed') delete headers['x-site-version'];
        else if (request.url === '/sw.js') body = Buffer.from(body.toString().replace(/^const BUILD="[^"]*"/, `const BUILD="${mode.build}"`));
      }
      if (mode.isOff && request.url === '/sw.js') body = OFF;
      if (mode.isOff) body = Buffer.from(body.toString('latin1').replace('name="service-worker" content="on"', 'name="service-worker" content="off"'), 'latin1');
      if (body.length) headers['content-length'] = body.length;
      response.writeHead(answer.statusCode, headers);
      response.end(body);
    });
  });
  passed.on('error', () => response.destroy());
  if (request.whole) passed.end(request.whole); else request.pipe(passed);
});
// Without the live connection, as behind a proxy that does not know it.
proxy.on('upgrade', (_, socket) => socket.destroy());
await new Promise((resolve) => proxy.listen(0, '127.0.0.1', resolve));
const HERE = `http://localhost:${proxy.address().port}`;

const chrome = await browser();
const page = await chrome.tab();
const hasWorker = (tab = page) => tab.until('!!navigator.serviceWorker.controller', 15000);
const cacheNames = () => page.js('caches.keys()');
const cached = () => page.js(`(async()=>{const all=[];for(const name of await caches.keys())for(const request of await(await caches.open(name)).keys())all.push(new URL(request.url).pathname+new URL(request.url).search);return all})()`);
const cachedText = () => page.js(`(async()=>{let all='';for(const name of await caches.keys()){const kept=await caches.open(name);for(const request of await kept.keys())if(!/\\.(woff2|webp|png|js|css|svg)$/.test(request.url))all+=await(await kept.match(request)).text()}return all})()`);

// --- What a browser needs to install it ----------------------------------------------

await page.go(`${HERE}/login`);
const { url: manifestUrl, errors, data } = await page.cdp('Page.getAppManifest');
check('the browser finds the manifest and no fault in it', manifestUrl === `${HERE}/app/manifest/en-US.webmanifest` && errors.length === 0, [manifestUrl, errors]);
const { installabilityErrors } = await page.cdp('Page.getInstallabilityErrors');
check('nothing stands against installing', installabilityErrors.every(({ errorId }) => errorId === 'in-incognito'), installabilityErrors);
const manifest = JSON.parse(data);
for (const { src, sizes } of [...manifest.icons, ...manifest.screenshots]) {
  const size = await page.js(`(async()=>{const i=new Image();i.src=${JSON.stringify(src)};await i.decode();return i.naturalWidth+'x'+i.naturalHeight})()`);
  check(`${src} is there with its size`, size === sizes, size);
}
for (const tag of LANGUAGES) {
  const other = await page.js(`fetch('/app/manifest/${tag}.webmanifest').then(r=>r.json())`);
  check(`${tag}: a manifest with its own words`, other.lang === tag && other.id === '/' && other.shortcuts.every(({ name }) => name) && (tag === 'en-US' || other.description !== manifest.description), other);
}

// --- The worker ---------------------------------------------------------------------------

check('the worker takes over', await hasWorker());
const first = seen.findIndex(({ url }) => url === '/sw.js');
check('but asks for nothing before the first page has its files', ['/static/public.', '/static/site.'].every((start) => seen.findIndex(({ url }) => url.startsWith(start)) < first), seen.slice(0, first + 1).map(({ url }) => url));
check('it is asked for past the cache of the browser', await page.js("navigator.serviceWorker.getRegistration().then(r=>r.updateViaCache)") === 'none');

// --- What a player sees of it ---------------------------------------------------------------

const isShown = (selector) => page.js(`document.querySelector('${selector}')?.checkVisibility()===true`);
const like = async (script) => (await page.cdp('Page.addScriptToEvaluateOnNewDocument', { source: script })).identifier;
// Chrome sends the event when it likes. Here only the one of this script counts.
await like("window.addEventListener('beforeinstallprompt',(event)=>{if(event.isTrusted){event.preventDefault();event.stopImmediatePropagation()}},true)");
await page.go(`${HERE}/login`);
check('nothing offers to install where the browser does not', !await isShown('[data-install]'));
await page.js(`(()=>{const e=new Event('beforeinstallprompt',{cancelable:true});e.prompt=()=>{window.asked=(window.asked||0)+1};e.userChoice=Promise.resolve({outcome:'dismissed'});window.dispatchEvent(e);window.held=e.defaultPrevented;return 1})()`);
check('where it does, the page offers it', await isShown('[data-install]') && await page.js('window.held'));
await page.js("(document.querySelector('[data-install]').click(),1)");
check('and asks once', await page.until('window.asked===1') && await page.until("!document.querySelector('[data-install]').checkVisibility()"));

const phone = await like("Object.defineProperty(navigator,'standalone',{value:false});Object.defineProperty(navigator,'maxTouchPoints',{value:5})");
await page.go(`${HERE}/login`);
check('an iPhone gets the offer too', await isShown('[data-install]'));
await page.js("(document.querySelector('[data-install]').click(),1)");
check('with the steps', await page.has('Add to Home Screen') && await page.js("document.querySelectorAll('.install-steps li').length") === 3);
await page.look('steps to install');
await page.js("(document.querySelector('dialog[open] [data-close]').click(),1)");
check('the steps go away', await page.until("!document.querySelector('dialog')"));
await page.cdp('Page.removeScriptToEvaluateOnNewDocument', { identifier: phone });

const app = await like("const real=window.matchMedia.bind(window);window.matchMedia=(query)=>query.includes('display-mode: standalone')?{...real(query),matches:true}:real(query)");
await page.go(`${HERE}/login`);
await page.go(`${HERE}/register`);
check('the window of the app has a way back', await isShown('[data-back]'));
check('and no offer to install', !await isShown('[data-install]'));
await page.look('window of the app');
// A phone zooms out until everything fits, so its own width says nothing.
const fits = async (name) => {
  for (const width of [390, 320]) {
    await page.size(width, 700, true);
    await sleep(200);
    const [content, room] = await page.js('[document.documentElement.scrollWidth,document.documentElement.clientWidth]');
    check(`${name}: nothing leaves a window of ${width}`, content <= room && room === width, [content, room]);
  }
  await page.size(1440, 900);
};
await fits('window of the app');
await page.cdp('Network.setCookie', { url: HERE, name: 'universus_lang', value: 'de-DE' });
await page.go(`${HERE}/register`);
check('the page is German now', await page.js('document.documentElement.lang') === 'de-DE');
await fits('window of the app in German');
await page.cdp('Network.deleteCookies', { url: HERE, name: 'universus_lang' });
await page.go(`${HERE}/login`);
await page.go(`${HERE}/register`);
await page.click('[data-back]');
check('which leads back', await page.until("location.pathname==='/login'"));
await page.cdp('Page.removeScriptToEvaluateOnNewDocument', { identifier: app });
await page.size(1440, 900);
await page.go(`${HERE}/login`);
check('a tab has none', !await isShown('[data-back]'));

const byWorker = [];
page.heard = (method, params) => {
  if (method === 'Network.responseReceived') byWorker.push([new URL(params.response.url).pathname, params.response.fromServiceWorker]);
};
await comeIn(page, RICH);
await page.go(`${HERE}/overview`);
for (const path of ['/buildings', '/fleet', '/galaxy', '/messages', '/shop']) { await press(page, path); await page.ready(); }
await page.go(`${HERE}/account/security`);
await page.go(`${HERE}/overview`);
const colony = await one(`SELECT name FROM planets WHERE id = ${home}`);
const names = await cached();
check('it keeps files of the site and the offline pages, nothing else', names.length > 10 && names.every((name) => /^\/(static\/|app\/offline\/|language$)/.test(name)), names.filter((name) => !/^\/(static|app)\//.test(name)));
const text = await cachedText();
check('and no page or answer with the player in it', !text.includes(RICH) && !text.includes(colony) && !text.includes('session-mark'), text.slice(0, 300));
page.heard = undefined;
const personal = byWorker.filter(([path]) => /^\/(game-api|assets)\//.test(path));
check('no answer of the game comes from it', personal.length > 5 && personal.every(([, isWorker]) => !isWorker), personal.filter(([, isWorker]) => isWorker));
check('while files of the site do', byWorker.some(([path, isWorker]) => path.startsWith('/static/') && isWorker), byWorker.length);

for (const path of ['/fleet', '/oauth/callback?code=once', '/staff-view']) {
  const from = seen.length;
  await page.cdp('Page.navigate', { url: `${HERE}${path}` });
  await sleep(1500);
  const times = seen.slice(from).filter(({ url }) => url === path).length;
  check(`${path} is asked for once`, times === 1, times);
}
await page.go(`${HERE}/overview`);
await page.ready();
// Seen in this document, and old enough to be asked for again.
await press(page, '/buildings');
await page.ready();
await press(page, '/overview');
await page.ready();
await sleep(3500);

// --- Without a connection -------------------------------------------------------------------

mode.isDown = true;
await press(page, '/buildings');
check('a page that is open says how old it is', await page.has('The game cannot be reached. You see the state of', 8000));
const orders = seen.length;
await page.js("(document.querySelector('[data-view] button.primary, [data-build], [data-view] form button[type=submit], [data-view] .order-card button')?.click(),1)");
await sleep(1500);
await page.cdp('Page.navigate', { url: `${HERE}/fleet` });
check('another address shows the offline page', await page.heading('You are offline'), await page.js('document.body.innerText').catch(String));
check('which has its style and nothing of the player', await page.js("getComputedStyle(document.body).backgroundColor") !== 'rgba(0, 0, 0, 0)' && !(await page.text()).includes(RICH));
await page.look('offline page');
await page.size(1440, 900);
await page.cdp('Page.navigate', { url: `${HERE}/login` });
check('so does the sign-in page', await page.heading('You are offline'));
await page.cdp('Page.navigate', { url: `${HERE}/fleet` });
await page.heading('You are offline');
mode.isDown = false;
await page.click('[data-retry]');
check('trying again opens the page that was wanted', await page.heading('Fleet'));
await page.ready();
await sleep(1500);
check('and no order is sent later', !seen.slice(orders).some(({ method, url }) => method !== 'GET' && !url.includes('/language')), seen.slice(orders).filter(({ method }) => method !== 'GET'));
mode.isDown = true;
await page.cdp('Page.navigate', { url: `${HERE}/research` });
await page.heading('You are offline');
mode.isDown = false;
await page.js("(window.dispatchEvent(new Event('online')),1)");
check('a connection that comes back opens it by itself', await page.heading('Research'));

// --- Another language ------------------------------------------------------------------------

await page.ready();
await pressLanguage(page, 'de-DE');
await page.until("document.documentElement.lang==='de-DE'");
await page.ready();
await page.until("caches.match('/language').then(r=>r.text()).then(t=>t==='de-DE')");
mode.isDown = true;
await page.cdp('Page.navigate', { url: `${HERE}/fleet` });
check('the offline page speaks the language chosen last', await page.heading('Du bist offline'));
mode.isDown = false;
await page.click('[data-retry]');
await page.heading('Flotte');
await page.ready();
await page.until("sessionStorage.getItem('universus.language-synced')==='de-DE'");
mode.isSaveSlow = true;
await pressLanguage(page, 'fr-FR');
check('the page is French now', await page.until("document.documentElement.lang==='fr-FR'"));
for (let step = 0; step < 200 && !saving.next; step += 1) await sleep(50);
await pressLanguage(page, 'en-US');
check('a language chosen while the one before is still being saved stays', saving.next !== null && await page.until("document.documentElement.lang==='en-US'&&sessionStorage.getItem('universus.language-synced')==='en-US'") && saving.isDone, [saving.next !== null, saving.isDone, await page.js("[document.documentElement.lang,{...sessionStorage}]").catch(String)]);
await page.ready();

// --- An order while an attack lands ----------------------------------------------------------

const refusals = JSON.parse(readFileSync(new URL('../../crates/app-web-frontend/locales/en-US/refusals.json', import.meta.url)));
const queued = () => one(`SELECT COUNT(*) FROM construction_queue WHERE planet_id = ${home}`).then(Number);
const notices = () => page.js("[...document.querySelectorAll('#notices .notice')].map(n=>[n.className,n.dataset.notice,n.textContent])");
const orderBuilding = async (dueFor) => {
  await page.go(`${HERE}/buildings`);
  await page.ready();
  Object.assign(mode, { dueFor });
  builds = [];
  await page.js("(document.querySelector('[data-build]:not(.secondary):not([disabled])').setAttribute('data-mine',''),1)");
  await page.click('[data-mine]');
};
const first_queue = await queued();
await orderBuilding(1800);
await sleep(700);
check('an order while an attack lands waits', await page.js("document.querySelector('[data-mine]')?.getAttribute('aria-disabled')==='true'") && (await notices()).every(([, id]) => id !== 'order'), await notices());
check('and is given by itself once it is over', await page.until("!!document.querySelector('#notices .notice.good[data-notice=order]')", 8000), await notices());
await sleep(1500);
check('exactly once, each time with the same id', builds.length >= 3 && builds.filter(({ isGiven }) => isGiven).length === 1 && new Set(builds.map(({ body }) => body)).size === 1 && !!JSON.parse(builds[0].body).commandId && await queued() === first_queue + 1, [builds, first_queue, await queued()]);
check('and the player sees no error', (await notices()).every(([look]) => !look.includes('danger')), await notices());

await orderBuilding(60000);
const why = refusals['refusals.attack_due'] ?? DUE.error;
check('after five seconds the player reads why it was not given', await page.until("!!document.querySelector('#notices .notice.danger[data-notice=order]')", 12000) && (await notices()).some(([, id, words]) => id === 'order' && words.includes(why)), await notices());
const tried = builds.length;
check('not much earlier, and the button is free again', Date.now() - builds[0].at >= 4900 && await page.js("document.querySelector('[data-mine]').getAttribute('aria-disabled')===null"), Date.now() - builds[0].at);
await sleep(2500);
check('nothing was ordered, and nothing is sent later', builds.length === tried && builds.every(({ isGiven }) => !isGiven) && await queued() === first_queue + 1, builds);

await orderBuilding(60000);
// The page itself notes when it sends an order and when it is left: that has to be while the order is still repeated.
await page.js("(()=>{const push=history.pushState;history.pushState=function(...to){window.leftAt??=Date.now();return push.apply(this,to)};const ask=window.fetch;window.sentAt=[];window.fetch=(...to)=>{if(to[1]?.method==='POST'&&String(to[0]).endsWith('/build'))window.sentAt.push(Date.now());return ask(...to)};return 1})()");
await press(page, '/fleet');
await page.heading('Fleet');
const leftAt = await page.js('window.leftAt');
const early = leftAt - builds[0].at;
check('the page is left while the order is still repeated', early > 0 && early < 3500, early);
await sleep(3000);
const sentAt = await page.js('window.sentAt');
// The first was sent before the page began to note them.
check('and not from another page', sentAt.every((at) => at <= leftAt) && builds.length === sentAt.length + 1, { leftAt, sentAt, builds });
mode.dueFor = 0;

// --- A new version of the app --------------------------------------------------------------------

const updateNotice = 'An app update is ready. Save your changes before reloading.';
const before = await cacheNames();
await page.go(`${HERE}/overview`);
await page.js('(window.stillHere=true,1)');
mode.build = 'second';
// The pointer over a link makes the page read ahead, and that answer names the
// version. A click could be faster or slower than it and is tried afterwards.
const pointAt = async (path) => {
  await page.js("(document.querySelectorAll('.rail details').forEach(n=>{n.open=true}),document.querySelector('.rail a[href=\"" + path + "\"]').scrollIntoView({block:'center'}),1)");
  const [x, y] = await page.js(`(()=>{const r=document.querySelector('.rail a[href="${path}"]').getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`);
  await page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 700, y: 500 });
  await page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
};
await pointAt('/marketplace');
check('a new version is announced', await page.has(updateNotice, 8000));
await sleep(4000);
check('and nothing is loaded again by itself', await page.js("window.stillHere===true&&location.pathname==='/overview'"));
await page.js("([...document.querySelectorAll('.notice-action')].find(n=>n.textContent==='Reload to update').click(),1)");
check('until the player says so', await page.until('window.stillHere===undefined') && await page.heading('Overview'));
await page.ready();
await page.js('(window.stillHere=true,1)');
await pointAt('/marketplace');
await page.has(updateNotice, 8000);
await press(page, '/buildings');
check('or goes to another page, which comes as a new document', await page.until('window.stillHere===undefined') && await page.heading('Buildings'));
check('the new worker brings its own files', await page.until("caches.keys().then(names=>names.includes('universus-files-second'))"), await cacheNames());
const [first_] = before.filter((name) => name.includes('-files-'));
const both = (await cacheNames()).filter((name) => name.includes('-files-'));
check('while pages of the version before still have theirs', both.length === 2 && both.includes(first_), [before, both]);
await page.ready();
mode.build = 'third';
await page.go(`${HERE}/overview`);
check('two versions later they are gone', await page.until("caches.keys().then(names=>{const files=names.filter(n=>n.includes('-files-'));return files.length===2&&files.includes('universus-files-third')&&files.includes('universus-files-second')})"), await cacheNames());
mode.build = '';
await page.go(`${HERE}/overview`);
await page.js('(window.stillHere=true,1)');
mode.build = 'unnamed';
await pointAt('/marketplace');
check('a server that goes back to a version without a name is noticed', await page.has(updateNotice, 8000));
await press(page, '/buildings');
check('and the next page comes from it whole', await page.until('window.stillHere===undefined') && await page.heading('Buildings'));
mode.build = '';

// --- One after the other in one browser ---------------------------------------------------------------

await page.go(`${HERE}/overview`);
await page.click('[aria-controls="account-menu"]');
await page.click('#logout-button');
check('signing out leads to the sign-in page', await page.until("location.pathname==='/login'"));
mode.isDown = true;
for (let step = 1; step <= 2; step += 1) {
  await page.js('(history.back(),1)').catch(() => {});
  await sleep(1500);
  const shown = await page.js('document.body.innerText').catch(() => '');
  check(`back after signing out shows nothing of the player, without a connection either (${step})`, !shown.includes(colony) && !shown.includes(RICH), shown.slice(0, 200));
}
mode.isDown = false;
await comeIn(page, RIVAL);
await page.go(`${HERE}/overview`);
const shown = `${await page.text()}${await page.js("document.querySelector('.menu-name').textContent")}`;
check('the next player sees only what is theirs', shown.includes(RIVAL) && !shown.includes(RICH) && !shown.includes(colony), shown.slice(0, 300));

// --- A password in front of the whole site ---------------------------------------------------------------

mode.password = 'guest:friend';
const asked = [];
page.heard = (method, params) => {
  if (method === 'Fetch.requestPaused') page.cdp('Fetch.continueRequest', { requestId: params.requestId });
  if (method === 'Fetch.authRequired') {
    asked.push(new URL(params.request.url).pathname);
    page.cdp('Fetch.continueWithAuth', { requestId: params.requestId, authChallengeResponse: { response: 'ProvideCredentials', username: 'guest', password: 'friend' } });
  }
};
await page.cdp('Fetch.enable', { handleAuthRequests: true });
await page.cdp('Page.navigate', { url: `${HERE}/fleet` });
check('the browser can ask for the password in spite of the worker', await page.heading('Fleet') && asked.length > 0, [asked, await page.js('document.body.innerText').catch(String)]);
await page.ready();
check('the manifest comes through it as well', (await page.cdp('Page.getAppManifest')).data?.includes('"id":"/"'));
await page.cdp('Fetch.disable');
page.heard = undefined;
mode.password = '';

// --- Switched off ---------------------------------------------------------------------------------------------

check('the worker is still there', await page.js('navigator.serviceWorker.getRegistrations().then(r=>r.length)') === 1);
// When the server gives which answer is in the tests of install.rs.
mode.isOff = true;
await page.cdp('Page.navigate', { url: `${HERE}/buildings` });
check('a worker that is switched off leaves', await page.until("navigator.serviceWorker.getRegistrations().then(r=>r.length===0)", 15000));
check('with everything it kept', await page.until("caches.keys().then(names=>names.filter(n=>n.startsWith('universus-')).length===0)", 8000), await cacheNames());
check('and the site works without it', await page.heading('Buildings') && await page.until("!!document.querySelector('[data-view]').children.length&&!document.querySelector('.loading-state')"));

// --- Not for staff ----------------------------------------------------------------------------------------------

const staff = await fetch(`${ADMIN}/${await slug()}`);
const html = await staff.text();
check('the admin site is no app and has no worker', !html.includes('manifest') && !html.includes('service-worker') && !/worker-src|manifest-src/.test(staff.headers.get('content-security-policy')), staff.headers.get('content-security-policy'));

check('no script failed', page.errors.length === 0, page.errors);
await chrome.close();
proxy.close();
console.log(`${counts.checks} checks, ${counts.failures} failures`);
process.exit(counts.failures ? 1 : 0);
