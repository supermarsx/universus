// Every form that a server puts into a page, on both sites, while the script of
// the page is late, does not come, or is switched off. People type and press
// Enter anyway. Nothing of it may reach an address, and nothing may get lost.
//
// `crates/app-web-frontend/tests/forms.rs` starts it with SETUP. Settings:
//   CHROME     the browser program
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { setDevice } from '../support/device.mjs';

const { base: BASE, pages: PAGES } = JSON.parse(process.env.SETUP);
const CHROME = process.env.CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let failures = 0;
let checks = 0;
function check(name, ok, detail = '') {
  checks += 1;
  if (!ok) failures += 1;
  console.log(ok ? 'ok  ' : 'FAIL', name, ok ? '' : JSON.stringify(detail)?.slice(0, 1200));
  return ok;
}

const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'universus-forms-'));
const chrome = spawn(CHROME, ['--headless=new', '--disable-gpu', '--no-first-run', '--disable-background-networking', '--disable-component-update', '--disable-features=OptimizationGuideModelDownloading', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });

async function connect() {
  let port;
  for (let i = 0; i < 200 && !port; i += 1) {
    await sleep(100);
    try { [port] = fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n'); } catch { /* not yet */ }
  }
  const { webSocketDebuggerUrl } = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json();
  const socket = new WebSocket(webSocketDebuggerUrl);
  await new Promise((resolve) => { socket.onopen = resolve; });
  const waiting = new Map();
  let last = 0;
  const page = { requests: [], loading: new Map(), held: [], scripts: 'pass' };
  const cdp = page.cdp = (method, params = {}) => new Promise((resolve) => {
    last += 1;
    waiting.set(last, resolve);
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  const settle = (requestId) => (page.scripts === 'block'
    ? cdp('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' })
    : cdp('Fetch.continueRequest', { requestId }));
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (id) return waiting.get(id)(result || { error });
    if (method === 'Network.requestWillBeSent') {
      page.requests.push({ type: params.type, ...params.request });
      page.loading.set(params.requestId, params.request.url);
    }
    if (method === 'Network.loadingFinished' || method === 'Network.loadingFailed') page.loading.delete(params.requestId);
    if (method === 'Fetch.requestPaused') {
      if (page.scripts === 'hold') page.held.push(params.requestId);
      else settle(params.requestId);
    }
    return undefined;
  };
  /** Lets the scripts come that were held back. */
  page.release = async () => {
    page.scripts = 'pass';
    for (const requestId of page.held.splice(0)) await settle(requestId);
  };
  for (const domain of ['Page', 'Runtime', 'Network']) await cdp(`${domain}.enable`);
  // The service worker would give the page the very script that is held back here.
  await cdp('Network.setBypassServiceWorker', { bypass: true });
  await setDevice(cdp);
  await cdp('Fetch.enable', { patterns: [{ urlPattern: '*', resourceType: 'Script' }] });
  page.js = async (expression) => {
    const answer = await cdp('Runtime.evaluate', { expression: `(()=>(${expression}))()`, returnByValue: true });
    if (answer.exceptionDetails) throw Error(answer.exceptionDetails.exception?.description);
    return answer.result?.value;
  };
  page.until = async (expression, ms = 10000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) {
      try { if (await page.js(expression) === true) return true; } catch { /* between two pages */ }
    }
    return false;
  };
  page.enter = async () => {
    const key = { key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 };
    await cdp('Input.dispatchKeyEvent', { type: 'keyDown', text: '\r', ...key });
    await cdp('Input.dispatchKeyEvent', { type: 'keyUp', ...key });
  };
  return page;
}

// Forms with an address of their own work without a script: the language, and
// the end of a staff view.
const FORMS = "[...document.querySelectorAll('form:not([action])')]";
const FIELDS = `${FORMS}.flatMap((form)=>[...form.elements]).filter((node)=>node.matches('input:not([type=hidden]),textarea')&&!node.disabled)`;
const HINT = "document.querySelector('[data-still-loading]')";
const shown = (node) => `${node}?.checkVisibility({visibilityProperty:true})===true`;

/** A page that is slow on a busy computer is no fault here; one that never comes is. */
const PATIENCE = 90000;

/** What somebody would write there, easy to find again in an address. */
const word = (index) => `Sicher${index}wort`;

async function open(page, { path: address, cookie }, scripts) {
  page.scripts = 'pass';
  await page.cdp('Page.navigate', { url: 'about:blank' });
  await page.until("location.href==='about:blank'");
  await page.cdp('Network.clearBrowserCookies');
  if (cookie) await page.cdp('Network.setCookie', { url: BASE, httpOnly: true, sameSite: 'Strict', ...cookie });
  page.requests.length = 0;
  page.loading.clear();
  page.held.length = 0;
  page.scripts = scripts;
  await page.cdp('Page.navigate', { url: BASE + address });
  // Nothing is drawn before the style sheet is there, and the first request for
  // one on the admin site waits until all files are packed.
  const ready = scripts === 'hold' ? "document.readyState==='interactive'&&document.styleSheets.length>0" : "document.readyState==='complete'";
  const start = Date.now();
  const there = await page.until(`location.href!=='about:blank'&&${ready}`, PATIENCE);
  const seconds = (Date.now() - start) / 1000;
  if (there && seconds > 10) console.log(`slow: ${address} took ${seconds} s`);
  page.missing = there ? '' : { seconds, state: await page.js('[location.href,document.readyState]').catch(String), loading: [...page.loading.values()] };
  return there;
}

/** Types into every field of every form and presses Enter in each. */
async function typeAndSend(page) {
  // Forms that come later are part of the page as well.
  await page.js(`${FORMS}.forEach((form)=>{form.hidden=false})`);
  const count = await page.js(`${FIELDS}.length`);
  for (let index = 0; index < count; index += 1) {
    const isBox = await page.js(`(()=>{const node=${FIELDS}[${index}];node.focus();if(node.type==='checkbox')node.click();return node.type==='checkbox'})()`);
    if (!isBox) await page.cdp('Input.insertText', { text: word(index) });
    await page.enter();
    await sleep(40);
  }
  await sleep(150);
  return count;
}

const contents = (page) => page.js(`${FIELDS}.map((node)=>node.type==='checkbox'?String(node.checked):node.value)`);
const documents = (page) => page.requests.filter(({ type }) => type === 'Document').length;
const inAddress = (page) => page.requests.filter(({ url }) => /Sicher|password=|email=|code=/i.test(url)).map(({ url }) => url);

async function holdsStill(page, name, address, count) {
  const values = await contents(page);
  const kept = values.length === count && values.every((value, index) => value === 'true' || value === word(index));
  check(`${name}: what was typed is still there`, kept, values);
  check(`${name}: the address is the same`, await page.js('location.href') === BASE + address, await page.js('location.href'));
  check(`${name}: nothing was sent`, documents(page) === 1 && page.requests.every(({ method }) => method === 'GET'), page.requests.map(({ method, url }) => [method, url]));
}

async function walk(page, target) {
  const { path: address, name } = target;

  // --- The script is late ---
  if (!check(`${name}: the page is there before its script`, await open(page, target, 'hold'), page.missing)) return;
  const forms = await page.js(`${FORMS}.length`);
  check(`${name}: it has the forms that are expected`, forms === target.forms, forms);
  check(`${name}: every form names post`, await page.js(`${FORMS}.every((form)=>form.method==='post')`));
  check(`${name}: every button to send is off`, await page.js(`${FORMS}.every((form)=>[...form.querySelectorAll('button')].filter((node)=>node.type==='submit').every((node)=>node.disabled))`));
  const count = await typeAndSend(page);
  await holdsStill(page, `${name}, script late`, address, count);
  // Typing can take longer than the hint waits. Its own clock says whether it is due.
  const hint = await page.js(`(()=>{const node=${HINT};const run=node.getAnimations()[0];return {waits:run?.effect.getTiming().delay,passed:run?.currentTime,shown:${shown('node')},styles:document.styleSheets.length,files:performance.getEntriesByType('resource').map((file)=>[file.name.split('/').pop(),Math.round(file.startTime),Math.round(file.responseEnd)])}})()`);
  check(`${name}: a script that is a little late is not mentioned`, hint.waits >= 4000 && hint.shown === (hint.passed >= hint.waits), hint);
  // Somebody is in the last field while the script starts.
  const place = "document.activeElement?.id||''";
  const before = await page.js(place);
  await page.release();
  check(`${name}: with the script the forms can be sent`, await page.until("document.readyState==='complete'&&!document.querySelector('button[data-held]')"));
  if (count && !target.changes) {
    const after = await contents(page);
    check(`${name}: the script keeps what was typed`, after.slice(0, count).every((value, index) => value === 'true' || value === word(index)), after);
    check(`${name}: and leaves the cursor where it was`, await page.js(place) === before, [before, await page.js(place)]);
  }
  check(`${name}: the notice is gone`, await page.js(`${HINT}===null`));
  if (target.sends) {
    // The words above are no address and no good password.
    await page.js(`(()=>{const values=${JSON.stringify(target.sends.fields)};for(const [id,value] of Object.entries(values))document.getElementById(id).value=value;document.getElementById(Object.keys(values)[0]).focus()})()`);
    await page.enter();
    const sent = () => page.requests.find(({ method, url }) => method === 'POST' && url.endsWith(target.sends.to));
    for (let i = 0; i < 100 && !sent(); i += 1) await sleep(50);
    check(`${name}: Enter now sends it`, Boolean(sent()), page.requests.map(({ method, url }) => [method, url]));
  }
  // A form that no script takes care of, by mistake.
  const here = await page.js('location.href');
  const loaded = documents(page);
  await page.js("(()=>{const form=document.createElement('form');form.innerHTML='<input name=\"password\" value=\"Sicher\">';document.body.append(form);form.requestSubmit()})()");
  await sleep(200);
  check(`${name}: a form without a listener goes nowhere`, await page.js('location.href') === here && documents(page) === loaded, await page.js('location.href'));
  check(`${name}: nothing typed was in an address`, inAddress(page).length === 0, inAddress(page));

  // --- The script never comes ---
  check(`${name}: the page is there without its script`, await open(page, target, 'block'), page.missing);
  await holdsStill(page, `${name}, script blocked`, address, await typeAndSend(page));
  check(`${name}: after a while the page says why`, await page.until(shown(HINT), 8000));
  check(`${name}: nothing typed was in an address then`, inAddress(page).length === 0, inAddress(page));

  // --- Scripts are switched off ---
  await page.cdp('Emulation.setScriptExecutionDisabled', { value: true });
  check(`${name}: the page is there with scripts off`, await open(page, target, 'pass'), page.missing);
  check(`${name}: it says that it needs them`, await page.js("[...document.querySelectorAll('noscript')].some((node)=>node.checkVisibility()&&node.innerText.includes('JavaScript'))"));
  await sleep(4300);
  check(`${name}: and does not say that it is loading`, !await page.js(shown(HINT)));
  await holdsStill(page, `${name}, scripts off`, address, await typeAndSend(page));
  await page.cdp('Emulation.setScriptExecutionDisabled', { value: false });
}

const gone = new Promise((resolve) => { chrome.once('exit', resolve); });
let page;
try {
  page = await connect();
  for (const target of PAGES) await walk(page, target);
} catch (error) {
  check('the script came to its end', false, String(error.stack));
} finally {
  // Asked to close, it ends its other processes first; killed, they still hold the profile.
  page?.cdp('Browser.close').catch(() => {});
  await Promise.race([gone, sleep(10000)]);
  chrome.kill();
  await sleep(700);
  try { await fs.promises.rm(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); } catch (error) { check('the profile is removed', false, String(error)); }
}
console.log(`${checks} checks, ${failures} failed`);
process.exit(failures ? 1 : 0);
