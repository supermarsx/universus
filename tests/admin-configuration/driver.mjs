// Drives the admin site in a real browser with a profile of its own. See
// browser.mjs for the settings.
import { createHash, createHmac, randomBytes } from 'node:crypto';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { setDevice } from '../support/device.mjs';

const { AXE, SHOTS, CONTROL_URL, DENSITY } = process.env;
export const API = process.env.API_URL;
export const ADMIN = process.env.ADMIN_URL;
export const GAME = process.env.GAME_URL;
export const MCP = process.env.MCP_URL;
export const MCP_STAFF = process.env.MCP_STAFF_URL;
const CHROME = process.env.CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
export const PASSWORD = 'Str0ng-Commander-Password';
export const RUN = randomBytes(3).toString('hex');

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
export const counts = { checks: 0, failures: 0 };
/** The page starts with its menu; what matters is at the end. */
const shorten = (text = '') => text.length > 1600 ? `${text.slice(0, 300)} ... ${text.slice(-1300)}` : text;
export function check(name, ok, detail = '') {
  counts.checks += 1;
  if (!ok) counts.failures += 1;
  console.log(ok ? 'ok  ' : 'FAIL', name, ok ? '' : shorten(JSON.stringify(detail)));
  return ok;
}

async function control(name, body) {
  const response = await fetch(`${CONTROL_URL}/${name}`, { method: 'POST', headers: { 'content-type': ['staff', 'provider'].includes(name) ?'application/json' : 'text/plain' }, body });
  const answer = await response.json();
  if (!response.ok) throw Error(`${name}: ${answer}`);
  return answer;
}
/** Rows of a query, each value as text or null. */
export const sql = (query) => control('sql', query);
/** The same at one shard: 1 or 2. */
export const sqlOn = (shard, query) => control(`sql/${shard}`, query);
export const one = async (query) => (await sql(query))[0]?.[0];
export const staffCommand = (...words) => control('staff', JSON.stringify(words));
/** Pays a checkout at the stand-in for Stripe. */
export const pay = (session) => control('pay', session);
/** The bank carries out a refund: `<payment> <refund>`. */
export const refunded = (names) => control('refunded', names);
/** Adyen puts up a report: `<name> <order> <amount> <currency>`. */
export const report = (words) => control('report', words);
/** Agrees at the sign-in provider as a member of these groups. */
export const agree = (address, groups) => control('provider', JSON.stringify([address, groups]));
/** What the SMS provider was asked to send. */
export const texts = () => control('texts', '');
export const emailOf =(name) => `${name.toLowerCase()}@example.test`;
export const slug = async () => (await staffCommand('address')).match(/\b[a-z2-7]{32}\b/)[0];

/** The code of an authenticator app. The last one may be used again. */
export async function totp(secret) {
  await sql('UPDATE auth_second_factors SET last_used_step = 0');
  const bits = [...secret.replace(/\s/g, '')].map((letter) => 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'.indexOf(letter).toString(2).padStart(5, '0')).join('');
  const key = Buffer.from(bits.match(/.{8}/g).map((byte) => parseInt(byte, 2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30000)));
  const digest = createHmac('sha1', key).update(counter).digest();
  const number = digest.readUInt32BE(digest[19] & 15) & 0x7fffffff;
  return String(number % 1e6).padStart(6, '0');
}

/** A request to the game API. The answer has its status. */
export async function call(method, address, { token, body, headers = {} } = {}) {
  const response = await fetch(address.startsWith('http') ? address : `${API}${address}`, {
    method,
    headers: { ...(body ? { 'content-type': 'application/json' } : {}), ...(token ? { authorization: `Bearer ${token}` } : {}), ...headers },
    body: body ? JSON.stringify(body) : undefined
  });
  const text = await response.text();
  let data = null;
  try { data = JSON.parse(text); } catch { /* not every answer is JSON */ }
  return { status: response.status, body: data, text };
}

/** `on` asks the database that has the universe. */
export async function register(name, universeId, on = sql) {
  // Few accounts may come from one address in an hour.
  await sql('DELETE FROM auth_login_throttles');
  if (on !== sql) await on('DELETE FROM auth_login_throttles');
  const body = { username: name, email: emailOf(name), password: PASSWORD, acceptTerms: true, confirmAge: true, ...(universeId ? { universeId } : {}) };
  for (;;) {
    const answer = await call('POST', '/api/auth/register', { body });
    if (answer.status < 300) break;
    if (answer.body.code !== 'challenge_required') throw Error(answer.text);
    const { token, difficulty } = answer.body.challenge;
    for (let nonce = 0; ; nonce += 1) {
      const digest = createHash('sha256').update(`${token}:${nonce}`).digest();
      if (Math.clz32(digest.readUInt32BE(0)) >= difficulty) { body.challenge = { token, nonce: String(nonce) }; break; }
    }
  }
  await on(`UPDATE users SET email_verified = TRUE WHERE username = '${name}'`);
  return Number((await on(`SELECT id FROM users WHERE username = '${name}'`))[0]?.[0]);
}

/** A player's token for the game API. */
export async function signIn(name) {
  await sql('DELETE FROM auth_login_throttles');
  const response = await fetch(`${API}/api/auth/login`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ email: emailOf(name), password: PASSWORD }) });
  // The sites keep it in a cookie; the gateway hands it to them like this.
  const token = response.headers.get('x-universus-access-token');
  if (!token) throw Error(`no token: ${response.status} ${await response.text()}`);
  return token;
}

/** A browser with a profile of its own, driven over its debugging port. */
export async function browser() {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'universus-w5b-'));
  const process_ = spawn(CHROME, ['--headless=new', '--disable-gpu', '--no-first-run', '--disable-background-networking', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
  let port;
  const began = Date.now();
  while (!port) {
    if (process_.exitCode !== null) throw Error(`the browser ended at its start with ${process_.exitCode}`);
    if (Date.now() - began > 60000) { process_.kill(); throw Error('the browser opened no port within a minute'); }
    await sleep(100);
    try { port = fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0]; } catch { /* not yet */ }
  }
  if (Date.now() - began > 5000) console.log(`     the browser took ${Date.now() - began} ms to start`);
  const b = {
    tabs: [],
    /** Another tab with the same cookies. */
    async tab() {
      const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json();
      const page = await connect(target.webSocketDebuggerUrl);
      b.tabs.push(page);
      return page;
    },
    async close() {
      process_.kill();
      await sleep(700);
      try { fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* Chrome lets go later */ }
    }
  };
  return b;
}

async function connect(address) {
  const socket = new WebSocket(address);
  await new Promise((resolve) => { socket.onopen = resolve; });
  const waiting = new Map();
  let last = 0;
  const page = { errors: [], requests: [], statuses: [], isClosed: false };
  /** The last commands and events, and the requests without an answer yet. */
  const trace = [];
  const open = new Map();
  const note = (...what) => { trace.push([new Date().toISOString().slice(11, 23), ...what]); if (trace.length > 400) trace.shift(); };
  // Chrome may close a tab without an answer to the last command (2 of 400).
  socket.onclose = () => {
    page.isClosed = true;
    waiting.forEach(({ reject, method }) => reject(Error(`the tab closed before it answered ${method}`)));
    waiting.clear();
  };
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (id) {
      const asked = waiting.get(id);
      waiting.delete(id);
      return asked?.resolve(result || { error });
    }
    if (method !== 'Debugger.scriptParsed') note('<', method, params.request?.url || params.response?.url || params.frame?.url || params.entry?.text || params.name || params.message || '');
    if (method === 'Network.requestWillBeSent') open.set(params.requestId, { method: params.request.method, url: params.request.url, since: new Date().toISOString() });
    if (method === 'Network.loadingFinished' || method === 'Network.loadingFailed') open.delete(params.requestId);
    page.heard?.(method, params);
    if (method === 'Runtime.exceptionThrown') page.errors.push(params.exceptionDetails.exception?.description || params.exceptionDetails.text);
    if (method === 'Runtime.consoleAPICalled' && params.type === 'error') page.errors.push(params.args.map((arg) => arg.value || arg.description).join(' '));
    // Chrome logs every answer from 400 on. Those are checked one by one.
    if (method === 'Log.entryAdded' && params.entry.level === 'error' && params.entry.source !== 'network') page.errors.push(`${params.entry.source}: ${params.entry.text}`);
    if (method === 'Network.requestWillBeSent') page.requests.push(params.request);
    if (method === 'Network.responseReceived') page.statuses.push([params.response.status, new URL(params.response.url).pathname]);
    return undefined;
  };
  const cdp = page.cdp = (method, params = {}) => new Promise((resolve, reject) => {
    if (page.isClosed) return reject(Error(`the tab is closed: ${method}`));
    last += 1;
    // Never what is typed: it may be a password.
    const what = method === 'Runtime.evaluate' ? params.expression.slice(0, 300) : params.url || params.type || '';
    note('>', last, method, what);
    waiting.set(last, { resolve, reject, method, what, since: new Date().toISOString() });
    return socket.send(JSON.stringify({ id: last, method, params }));
  });
  for (const domain of ['Page', 'Runtime', 'Log', 'Network']) await cdp(`${domain}.enable`);
  /** What the device asks for from now on; without wishes the usual again. */
  page.device = (wishes, media) => setDevice(cdp, wishes, media);
  await page.device();
  const js = page.js = async (expression) => {
    const answer = await cdp('Runtime.evaluate', { expression: `(async()=>(${expression}))()`, awaitPromise: true, returnByValue: true });
    if (answer.exceptionDetails) throw Error(answer.exceptionDetails.exception?.description);
    return answer.result?.value;
  };
  page.until = async (expression, ms = 15000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(60)) {
      try { if (await js(expression) === true) return true; } catch { /* between two pages */ }
    }
    return false;
  };
  page.ready = () => page.until("document.readyState==='complete'&&[...document.querySelectorAll('[aria-busy]')].every(n=>n.getAttribute('aria-busy')==='false')");
  page.go = async (url) => { await cdp('Page.navigate', { url }); await sleep(120); await page.ready(); await sleep(120); };
  page.heading = (text) => page.until(`document.querySelector('h1')?.textContent===${JSON.stringify(text)}`);
  page.text = () => js('document.body.innerText');
  page.type = (text) => cdp('Input.insertText', { text });
  page.key = async (key, modifiers = 0) => {
    const extra = { Enter: { windowsVirtualKeyCode: 13, text: '\r' }, Tab: { windowsVirtualKeyCode: 9 }, Escape: { windowsVirtualKeyCode: 27 }, ' ': { windowsVirtualKeyCode: 32, text: ' ' } }[key] || {};
    await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key, code: key === ' ' ? 'Space' : key, modifiers, ...extra });
    await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key, code: key === ' ' ? 'Space' : key, modifiers, ...extra, text: undefined });
  };
  /** Tab until the focus is on a match, so only what the keyboard reaches counts. */
  page.tabTo = async (selector, limit = 60) => {
    for (let i = 0; i < limit; i += 1) {
      if (await js(`document.activeElement?.matches(${JSON.stringify(selector)})`)) return true;
      await page.key('Tab');
    }
    return false;
  };
  page.click = async (selector, holdMs = 0) => {
    // What a person would hit there. Right after a change of size the page may
    // still move below the pointer.
    let at = [];
    for (const end = Date.now() + 3000; ; await sleep(50)) {
      const before = at;
      at = await js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});if(!n)throw Error('no '+${JSON.stringify(selector)});n.scrollIntoView({block:'center'});const r=n.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2,hit=document.elementFromPoint(x,y);return [x,y,!!hit&&(n.contains(hit)||hit.contains(n)||n.labels&&[...n.labels].some(l=>l.contains(hit))),hit?hit.outerHTML.slice(0,160):'nothing']})()`);
      if (at[2] && at[0] === before[0] && at[1] === before[1]) break;
      if (Date.now() > end) throw Error(at[2] ? `${selector} does not stand still` : `${selector} is covered by ${at[3]}`);
    }
    await js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});window.clickSeen=false;addEventListener('click',(e)=>{window.clickSeen=true;if(!n.contains(e.target)&&!e.target.contains(n))console.log('elsewhere')},{capture:true,once:true});return 1})()`);
    const mouse = (type) => cdp('Input.dispatchMouseEvent', { type, x: at[0], y: at[1], button: 'left', clickCount: 1 });
    // Right after the page changed its size, the mouse still meets the old one.
    // Where the pointer rests on the element, the click will land on it too.
    for (let i = 0; i < 20; i += 1) {
      await mouse('mouseMoved');
      if (await js(`document.querySelector(${JSON.stringify(selector)})?.matches(':hover')!==false`)) break;
      await sleep(50);
    }
    await mouse('mousePressed');
    if (holdMs) await sleep(holdMs);
    await mouse('mouseReleased');
    // A page that moves between press and release swallows the click.
    if (await js('window.clickSeen').catch(() => true) === false) console.log(`     the click on ${selector} was lost`);
  };
  page.fill = async (values) => {
    for (const [selector, value] of Object.entries(values)) {
      await js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});n.focus();n.select?.();return 1})()`);
      await page.type(value);
    }
  };
  page.size = (width, height, mobile = false) => cdp('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: Number(DENSITY || 1), mobile });
  page.axe = async () => {
    if (!AXE) return ['axe is missing'];
    // The policy of the site allows no scripts but its own; the debugger may.
    await cdp('Runtime.evaluate', { expression: fs.readFileSync(AXE, 'utf8') });
    return js("axe.run(document,{resultTypes:['violations']}).then(r=>r.violations.map(v=>v.id+': '+v.nodes.slice(0,3).map(n=>n.target.join(' ')+' '+(n.any[0]?.message||n.failureSummary)).join(' | ')))");
  };
  /** Looks at the page as desktop, tablet and phone. */
  page.look = async (name) => {
    for (const [device, width, height] of [['desktop', 1440, 900], ['tablet', 820, 1180], ['phone', 390, 844]]) {
      await page.size(width, height, width < 500);
      await sleep(200);
      const violations = await page.axe();
      check(`${name}, ${device}: axe finds nothing`, violations.length === 0, violations);
      const wide = await js('[...document.querySelectorAll("body *")].filter(n=>n.getBoundingClientRect().right>innerWidth+1&&!n.closest(".table-scroll,.sr-only")&&getComputedStyle(n).position!=="fixed").slice(0,3).map(n=>n.tagName+"."+n.className)');
      const overflow = await js('document.documentElement.scrollWidth-innerWidth');
      check(`${name}, ${device}: fits the width`, overflow <= 0, [overflow, wide]);
      if (SHOTS) {
        const tall = await js('Math.min(5000,document.documentElement.scrollHeight)');
        const dialog = await js('!!document.querySelector("dialog[open]")');
        if (!dialog) await page.size(width, Math.max(tall, height), width < 500);
        await sleep(150);
        const { data } = await cdp('Page.captureScreenshot', { format: 'png' });
        fs.writeFileSync(path.join(SHOTS, `${name.replaceAll(' ', '-')}-${device}.png`), Buffer.from(data, 'base64'));
      }
    }
    // The next click is measured in the wide page and has to land in it, so the
    // wide page must have been drawn.
    await page.size(1440, 900);
    check(`${name}: the page is wide again`, await page.until('innerWidth===1440'));
    await page.js('Promise.race([new Promise((done)=>requestAnimationFrame(()=>requestAnimationFrame(done))),new Promise((done)=>setTimeout(done,1000))]).then(()=>true)');
  };
  /** Fills one field, whatever it held. */
  page.set = async (selector, value) => {
    await js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});if(!n)throw Error('no '+${JSON.stringify(selector)});n.focus();
      if(n.type==='checkbox'){if(n.checked!==${JSON.stringify(value)})n.click();return 1}
      const set=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(n),'value').set;set.call(n,${JSON.stringify(String(value))});
      n.dispatchEvent(new Event('input',{bubbles:true}));n.dispatchEvent(new Event('change',{bubbles:true}));return 1})()`);
  };
  /** Clicks the first visible button, tab or link of that name. `inside` narrows it down. */
  page.press = async (name, inside = 'body') => {
    const found = `[...document.querySelectorAll(${JSON.stringify(inside)}+' button,'+${JSON.stringify(inside)}+' a')].filter(n=>n.getClientRects().length&&!n.disabled&&n.ariaDisabled!=='true').find(n=>n.textContent.replace(/\\s+/g,' ').trim()===${JSON.stringify(name)})`;
    if (!await page.until(`!!(${found})`, 8000)) throw Error(`no button "${name}" in ${inside}: ${(await page.text()).slice(0, 700)}`);
    await js(`(${found}).setAttribute('data-test-target','')`);
    await page.click('[data-test-target]');
    await js("(document.querySelector('[data-test-target]')?.removeAttribute('data-test-target'),1)");
  };
  page.has = (text, ms) => page.until(`document.body.innerText.includes(${JSON.stringify(text)})`, ms);
  /** What the tab is doing, for a step that does not end. The page itself may not answer any more. */
  page.explain = async (file) => {
    const soon = (work) => Promise.race([work, sleep(5000).then(() => 'no answer in 5 s')]).catch(String);
    const [unanswered, requests, before] = [[...waiting.values()].map(({ method, what, since }) => ({ method, what, since })), [...open.values()], [...trace]];
    const found = { isClosed: page.isClosed, unanswered, requests, answers: await soon(js("[location.href,document.readyState,document.visibilityState,[...document.querySelectorAll('[aria-busy=true]')].map(n=>n.outerHTML.slice(0,200))]")) };
    // Where its script is, if one does not come to an end. Chrome stops a busy
    // page only if `Debugger.enable` was sent before.
    let paused;
    const heard = page.heard;
    page.heard = (method, params) => { heard?.(method, params); if (method === 'Debugger.paused') paused = params.callFrames.map(({ functionName, url, location }) => `${functionName} ${url}:${location.lineNumber + 1}`); };
    const stopped = await soon(cdp('Debugger.pause'));
    await sleep(1000);
    found.script = paused || (stopped === 'no answer in 5 s' || stopped.error ? `not known: ${JSON.stringify(stopped)}` : 'none is running');
    if (paused) await soon(cdp('Debugger.resume'));
    page.heard = heard;
    const picture = await soon(cdp('Page.captureScreenshot', { format: 'png' }));
    if (picture.data) fs.writeFileSync(`${file}.png`, Buffer.from(picture.data, 'base64'));
    fs.writeFileSync(`${file}.json`, JSON.stringify({ ...found, picture: picture.data ? 'saved' : picture, trace: before }, null, 1));
    return { unanswered, requests, answers: found.answers, script: found.script };
  };
  // Chrome may end the connection before it answers.
  page.close = () => cdp('Page.close').catch(() => {});
  await page.size(1440, 900);
  return page;
}


/** Signs a member of staff in and sets up the second factor. */
export async function enter(page, base, name, activation) {
  await sql('DELETE FROM auth_login_throttles');
  await page.go(base);
  await page.fill({ '#email': emailOf(name), '#password': PASSWORD });
  await page.key('Enter');
  if (!await page.heading('Turn on two-step login')) throw Error(await page.text());
  await page.ready();
  await page.until("document.activeElement?.type==='password'");
  await page.type(PASSWORD);
  await page.key('Enter');
  if (!await page.until("!document.querySelector('[data-step-form=enrol-code]').hidden&&!!document.querySelector('[data-secret]').textContent")) throw Error(await page.text());
  const secret = await page.js("document.querySelector('[data-secret]').textContent");
  await page.fill({ '[data-step-form=enrol-code] [name=code]': await totp(secret) });
  await page.key('Enter');
  await page.until("!document.querySelector('[data-recovery]').hidden");
  await page.click('[data-continue]');
  await page.heading('Approve your two-step login');
  // The script puts the focus here once it listens to the form.
  await page.until("document.activeElement?.id==='activation'");
  await page.fill({ '#activation': activation });
  await page.key('Enter');
  await page.until("['Overview','Open the admin site'].includes(document.querySelector('h1').textContent)");
  if (await page.js("document.querySelector('h1').textContent!=='Overview'")) {
    if (!await page.until("!!document.querySelector('#password')", 5000)) throw Error(await page.text());
    await page.ready();
    await page.fill({ '#password': PASSWORD, '#code': await totp(secret) });
    await page.key('Enter');
  }
  if (!await page.heading('Overview')) throw Error(await page.text());
  await page.ready();
  return secret;
}
export const codeIn = (output) => output.split('once:')[1].trim().split(/\s/)[0];
