// Drives a real Chrome over its debugging protocol; nothing has to be installed for
// it. Each person gets a browser context of their own, so cookies are not shared.
import { spawn } from 'node:child_process';
import { createHash, X509Certificate } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { setDevice } from '../support/device.mjs';
import { PORTS, sleep } from './stack.mjs';

const PLACES = [
  'C:/Program Files/Google/Chrome/Application/chrome.exe', '/usr/bin/google-chrome', '/usr/bin/chromium',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
];
const quoted = JSON.stringify;

/** `certificate` is the file of the imitations; Chrome trusts that key alone. */
export async function browser(certificate) {
  const program = process.env.CHROME || PLACES.find((file) => fs.existsSync(file));
  if (!program) throw Error('no Chrome found; name it in CHROME');
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'universus-e2e-'));
  const key = new X509Certificate(fs.readFileSync(certificate)).publicKey.export({ type: 'spki', format: 'der' });
  // The names of the outside lead to the imitations and every other one nowhere.
  const rules = [
    `MAP outside:80 127.0.0.1:${PORTS.E2E_PAY}`, `MAP ads.example.test:443 127.0.0.1:${PORTS.E2E_ADS}`,
    `MAP signin.localhost:9000 127.0.0.1:${PORTS.E2E_SIGN_IN}`, 'MAP * ~NOTFOUND', 'EXCLUDE localhost', 'EXCLUDE 127.0.0.1'
  ];
  const chrome = spawn(program, [
    '--headless=new', '--disable-gpu', '--no-first-run', '--disable-background-networking', '--disable-extensions', '--lang=en-US', '--accept-lang=en-US',
    '--disable-background-timer-throttling', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding',
    ...(process.env.CI ? ['--no-sandbox'] : []), '--remote-debugging-port=0', `--user-data-dir=${profile}`, `--host-resolver-rules=${rules.join(', ')}`,
    `--ignore-certificate-errors-spki-list=${createHash('sha256').update(key).digest('base64')}`, 'about:blank'
  ], { stdio: 'ignore' });
  let lines;
  for (let i = 0; i < 200 && !lines; i += 1) {
    await sleep(100);
    try { lines = fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n'); } catch { /* not yet */ }
  }
  if (!lines) throw Error('Chrome does not start');
  const host = `ws://127.0.0.1:${lines[0]}`;
  const root = await connect(`${host}${lines[1]}`);
  return {
    /** A new person, whose first page this is. */
    async person() {
      const { browserContextId } = await root.cdp('Target.createBrowserContext');
      return this.tab(browserContextId);
    },
    /** Another tab of the same person. */
    async tab(context) {
      const { targetId } = await root.cdp('Target.createTarget', { url: 'about:blank', browserContextId: context });
      const page = await openPage(`${host}/devtools/page/${targetId}`);
      page.context = context;
      page.close = () => root.cdp('Target.closeTarget', { targetId });
      return page;
    },
    async close() {
      await Promise.race([root.cdp('Browser.close').catch(() => {}), sleep(3000)]);
      chrome.kill();
      await sleep(500);
      try { fs.rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); } catch { /* Chrome lets go later */ }
    }
  };
}

async function connect(address, listen = () => {}) {
  const socket = new WebSocket(address);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = () => reject(Error('no connection to Chrome')); });
  const waiting = new Map();
  let last = 0;
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (!id) return listen(method, params);
    const one = waiting.get(id);
    waiting.delete(id);
    clearTimeout(one.late);
    return error ? one.reject(Error(`${one.method}: ${error.message}`)) : one.resolve(result);
  };
  return {
    cdp: (method, params = {}) => new Promise((resolve, reject) => {
      last += 1;
      const late = setTimeout(() => reject(Error(`no answer from Chrome to ${method}`)), 90_000);
      waiting.set(last, { method, resolve, reject, late });
      socket.send(JSON.stringify({ id: last, method, params }));
    })
  };
}

async function openPage(address) {
  const page = { errors: [], answers: [], requests: [] };
  const { cdp } = await connect(address, (method, params) => {
    if (method === 'Runtime.exceptionThrown') page.errors.push(params.exceptionDetails.exception?.description || params.exceptionDetails.text);
    if (method === 'Network.requestWillBeSent') page.requests.push(params.request.url);
    if (method === 'Network.responseReceived') page.answers.push(`${params.response.status} ${params.response.url.slice(0, 120)}`);
    if (method === 'Page.javascriptDialogOpening') cdp('Page.handleJavaScriptDialog', { accept: true });
  });
  page.cdp = cdp;
  for (const domain of ['Page', 'Runtime', 'Network']) await cdp(`${domain}.enable`);
  await setDevice(cdp);
  await cdp('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await cdp('Emulation.setFocusEmulationEnabled', { enabled: true });

  const js = page.js = async (expression) => {
    const answer = await cdp('Runtime.evaluate', { expression: `(async()=>(${expression}))()`, awaitPromise: true, returnByValue: true });
    if (answer.exceptionDetails) throw Error(answer.exceptionDetails.exception?.description || answer.exceptionDetails.text);
    return answer.result?.value;
  };
  page.until = async (expression, ms = 15_000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(80)) {
      try { if (await js(expression) === true) return true; } catch { /* between two pages */ }
    }
    return false;
  };
  page.text = (selector = 'body') => js(`document.querySelector(${quoted(selector)})?.innerText||''`);
  /** Waits, and says what the page shows if it is in vain. */
  page.expect = async (expression, what, ms) => {
    if (await page.until(expression, ms)) return;
    const text = (await page.text('dialog[open]').catch(() => '')) || (await page.text('main').catch(() => '')) || await page.text().catch(() => '');
    throw Error(`${what}; the page ${await js('location.pathname').catch(() => '?')} shows: ${text.replace(/\s+/g, ' ').slice(0, 900)}`);
  };
  page.ready = () => page.until("document.readyState==='complete'&&!document.documentElement.hasAttribute('data-crossfade')&&[...document.querySelectorAll('[aria-busy]')].every(n=>n.getAttribute('aria-busy')==='false')", 20_000);
  page.go = async (url) => { await cdp('Page.navigate', { url }); await sleep(120); await page.ready(); await sleep(120); };
  page.at = (pathname, ms) => page.expect(`location.pathname===${quoted(pathname)}`, `the page ${pathname} does not open`, ms);
  page.says = (text, ms) => page.until(`document.body.innerText.includes(${quoted(text)})`, ms);
  page.shows = (text, ms) => page.expect(`document.body.innerText.includes(${quoted(text)})`, `"${text}" is not shown`, ms);
  page.has = (selector) => js(`!!document.querySelector(${quoted(selector)})`);
  /** Presses what is there, with the mouse. */
  page.click = async (selector, ms) => {
    await page.expect(`(()=>{const n=document.querySelector(${quoted(selector)});return !!n&&!n.disabled&&n.ariaDisabled!=='true'&&n.getClientRects().length>0})()`, `nothing to press: ${selector}`, ms);
    // During a view transition the destination is already in the DOM but
    // the browser can still deliver pointer events to the old snapshot.
    const point = `(()=>{const n=document.querySelector(${quoted(selector)});
      if(!n||document.documentElement.hasAttribute('data-crossfade'))return null;
      n.scrollIntoView({block:'center',behavior:'instant'});
      // A wrapped link can have empty space at the centre of its bounding box.
      for(const r of n.getClientRects()){
        const x=r.x+r.width/2,y=r.y+r.height/2;
        if(r.width&&r.height&&n.contains(document.elementFromPoint(x,y)))return [x,y];
      }
      return null})()`;
    await page.expect(`!!${point}`, `button covered: ${selector}`, ms);
    const at = await js(point);
    if (!at) throw Error(`button moved before click: ${selector}`);
    for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await cdp('Input.dispatchMouseEvent', { type, x: at[0], y: at[1], button: 'left', clickCount: 1 });
  };
  /** Presses the first visible button, tab or link of that name. */
  page.press = async (name, inside = 'body', ms = 10_000) => {
    const found = `[...document.querySelectorAll(${quoted(inside)})].flatMap(n=>[...n.querySelectorAll('button,a')]).filter(n=>n.getClientRects().length&&!n.disabled&&n.ariaDisabled!=='true').find(n=>n.textContent.replace(/\\s+/g,' ').trim()===${quoted(name)})`;
    await page.expect(`!!(${found})`, `no button "${name}" in ${inside}`, ms);
    await js(`(${found}).setAttribute('data-e2e','')`);
    await page.click('[data-e2e]');
    await js("(document.querySelector('[data-e2e]')?.removeAttribute('data-e2e'),1)").catch(() => { /* it led to another page */ });
  };
  /** Fills one field, whatever it held, and tells the page as typing does. */
  page.set = async (selector, value) => {
    await page.expect(`!!document.querySelector(${quoted(selector)})`, `no field ${selector}`, 10_000);
    await js(`(()=>{const n=document.querySelector(${quoted(selector)});n.focus();
      if(n.type==='checkbox'||n.type==='radio'){if(n.checked!==${quoted(value)})n.click();return 1}
      const set=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(n),'value').set;set.call(n,${quoted(String(value))});
      n.dispatchEvent(new Event('input',{bubbles:true}));n.dispatchEvent(new Event('change',{bubbles:true}));return 1})()`);
  };
  page.fill = async (values) => { for (const [selector, value] of Object.entries(values)) await page.set(selector, value); };
  /** Sends a form as Enter in one of its fields does. */
  page.submit = (selector) => js(`(document.querySelector(${quoted(selector)}).requestSubmit(),1)`);
  page.picture = async (file) => {
    const { data } = await cdp('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(file, Buffer.from(data, 'base64'));
  };
  return page;
}
