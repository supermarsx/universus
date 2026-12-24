// The admin site in a real browser, against services that run in Compose.
//
//   node tests/admin-security/browser.mjs
//
// Needs Chrome, Node.js 22 and the stack with ADMIN_SITE_SHARED_PORT=true.
// Settings, all from the environment:
//   COMPOSE    command that runs `docker compose` for the stack, by default that
//   GAME_URL   the player site           http://localhost:8080
//   ADMIN_URL  the admin site's own port  http://localhost:4305
//   API_URL    the API gateway           http://localhost:3300
//   CHROME     the browser program
//   AXE        axe.min.js; without it accessibility is not checked, and that fails
//   SHOTS      a directory for screenshots; none are made without it
import { createHash, createHmac, randomBytes } from 'node:crypto';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { setDevice } from '../support/device.mjs';

const GAME = process.env.GAME_URL || 'http://localhost:8080';
const ADMIN = process.env.ADMIN_URL || 'http://localhost:4305';
const API = process.env.API_URL || 'http://localhost:3300';
const COMPOSE = (process.env.COMPOSE || 'docker compose').split(' ');
const CHROME = process.env.CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const { AXE, SHOTS } = process.env;
const PASSWORD = 'Str0ng-Commander-Password';
const RUN = randomBytes(3).toString('hex');

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let failures = 0;
let checks = 0;
function check(name, ok, detail = '') {
  checks += 1;
  if (!ok) failures += 1;
  console.log(ok ? 'ok  ' : 'FAIL', name, ok ? '' : JSON.stringify(detail)?.slice(0, 900));
  return ok;
}

const compose = (args, input) => execFileSync(COMPOSE[0], [...COMPOSE.slice(1), ...args], { encoding: 'utf8', input, stdio: ['pipe', 'pipe', 'pipe'] });
const staffCommand = (...args) => compose(['exec', '-T', 'rust-admin-api', 'service', 'staff', ...args]);
const sql = (query) => compose(['exec', '-T', 'database', 'sh', '-c', 'psql -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB" -qAt'], query).trim();
const slugIn = (output) => output.match(/\b[a-z2-7]{32}\b/)[0];
const codeIn = (output) => output.split('once:')[1].trim().split(/\s/)[0];
const emailOf = (name) => `${name.toLowerCase()}@example.test`;

/** The code of an authenticator app. The last one may be used again. */
function totp(secret) {
  sql('UPDATE auth_second_factors SET last_used_step = 0');
  const bits = [...secret.replace(/\s/g, '')].map((letter) => 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'.indexOf(letter).toString(2).padStart(5, '0')).join('');
  const key = Buffer.from(bits.match(/.{8}/g).map((byte) => parseInt(byte, 2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30000)));
  const digest = createHmac('sha1', key).update(counter).digest();
  const number = digest.readUInt32BE(digest[19] & 15) & 0x7fffffff;
  return String(number % 1e6).padStart(6, '0');
}

async function register(name) {
  // Few accounts may come from one address in an hour.
  sql('DELETE FROM auth_login_throttles');
  const body = { username: name, email: emailOf(name), password: PASSWORD, acceptTerms: true, confirmAge: true };
  for (;;) {
    const response = await fetch(`${API}/api/auth/register`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    const answer = await response.json();
    if (response.ok) return;
    if (answer.code !== 'challenge_required') throw Error(JSON.stringify(answer));
    const { token, difficulty } = answer.challenge;
    for (let nonce = 0; ; nonce += 1) {
      const digest = createHash('sha256').update(`${token}:${nonce}`).digest();
      if (Math.clz32(digest.readUInt32BE(0)) >= difficulty) { body.challenge = { token, nonce: String(nonce) }; break; }
    }
  }
}

/** A browser with a profile of its own, driven over its debugging port. */
async function browser() {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'universus-admin-'));
  const process_ = spawn(CHROME, ['--headless=new', '--disable-gpu', '--no-first-run', '--disable-background-networking', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
  let port;
  for (let i = 0; i < 100 && !port; i += 1) {
    await sleep(100);
    try { port = fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0]; } catch { /* not yet */ }
  }
  const b = {
    /** Another tab with the same cookies. */
    async tab() {
      const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json();
      return connect(target.webSocketDebuggerUrl);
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
  const page = { errors: [], requests: [], statuses: [] };
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (id) return waiting.get(id)(result || { error });
    if (method === 'Runtime.exceptionThrown') page.errors.push(params.exceptionDetails.exception?.description || params.exceptionDetails.text);
    if (method === 'Runtime.consoleAPICalled' && params.type === 'error') page.errors.push(params.args.map((arg) => arg.value || arg.description).join(' '));
    // Chrome logs every answer from 400 on. Those are checked one by one.
    if (method === 'Log.entryAdded' && params.entry.level === 'error' && params.entry.source !== 'network') page.errors.push(`${params.entry.source}: ${params.entry.text}`);
    if (method === 'Network.requestWillBeSent') page.requests.push(params.request);
    if (method === 'Network.responseReceived') page.statuses.push([params.response.status, new URL(params.response.url).pathname]);
    return undefined;
  };
  const cdp = page.cdp = (method, params = {}) => new Promise((resolve) => {
    last += 1;
    waiting.set(last, resolve);
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  for (const domain of ['Page', 'Runtime', 'Log', 'Network']) await cdp(`${domain}.enable`);
  await setDevice(cdp);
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
  page.click = async (selector) => {
    const at = await js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});n.scrollIntoView({block:'center'});const r=n.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`);
    for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await cdp('Input.dispatchMouseEvent', { type, x: at[0], y: at[1], button: 'left', clickCount: 1 });
  };
  page.fill = async (values) => {
    for (const [selector, value] of Object.entries(values)) {
      await js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});n.focus();n.select?.();return 1})()`);
      await page.type(value);
    }
  };
  page.size = (width, height, mobile = false) => cdp('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile });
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
    await page.size(1440, 900);
  };
  // Chrome may end the connection before it answers.
  page.close = () => cdp('Page.close').catch(() => {});
  await page.size(1440, 900);
  return page;
}

/** Another site, on another origin, that tries to use the admin site. */
function evilSite() {
  const server = http.createServer((request, response) => {
    response.setHeader('content-type', 'text/html');
    response.end(`<!doctype html><title>evil</title>${request.url === '/link' ? `<a id="link" href="${evilSite.target}">open</a>` : ''}`);
  });
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve({ url: `http://127.0.0.1:${server.address().port}`, close: () => server.close() })));
}

async function journey(mode, origin) {
  const name = `Ada${mode}${RUN}`;
  const helper = `Grace${mode}${RUN}`;
  await register(name);
  await register(helper);
  const slug = slugIn(staffCommand('address'));
  const base = `${origin}/${slug}`;
  const chrome = await browser();
  const page = await chrome.tab();

  // --- The way in, with the keyboard alone ---
  await page.go(base);
  check(`${mode}: sign-in page`, await page.heading('Staff login'));
  check(`${mode}: the first field has the focus`, await page.js("document.activeElement.id==='email'"));
  await page.look(`${mode} sign-in`);
  await page.key('Enter');
  check(`${mode}: an empty form names its fields`, await page.until("!document.querySelector('#email-error').hidden&&!document.querySelector('#password-error').hidden"));
  await page.fill({ '#email': emailOf(name) });
  await page.key('Tab');
  await page.type(PASSWORD);
  await page.key('Enter');
  check(`${mode}: a player is refused`, await page.until("document.querySelector('.form-feedback').textContent==='This account has no staff role.'"), await page.text());
  check(`${mode}: and gets no cookie`, (await page.cdp('Network.getCookies', { urls: [base] })).cookies.every((cookie) => cookie.name !== 'universus_staff'));

  const activation = codeIn(staffCommand('superadmin', name));
  await page.key('Enter');
  check(`${mode}: staff must turn on a second factor`, await page.heading('Turn on two-step login'), await page.text());
  await page.look(`${mode} enrolment`);
  await page.type(PASSWORD);
  await page.key('Enter');
  check(`${mode}: the key is shown`, await page.until("!document.querySelector('[data-step-form=enrol-code]').hidden"), await page.text());
  await page.look(`${mode} enrolment-key`);
  const secret = await page.js("document.querySelector('[data-secret]').textContent");
  check(`${mode}: link for an app on this device`, (await page.js("document.querySelector('[data-secret-link]').href")).startsWith('otpauth://totp/'));
  await page.js("(document.querySelector('[data-step-form=enrol-code] [name=code]').focus(),1)");
  await page.type('000000');
  await page.key('Enter');
  check(`${mode}: a wrong code is named at its field`, await page.until("!document.querySelector('#code-error').hidden"), await page.text());
  await page.fill({ '[data-step-form=enrol-code] [name=code]': totp(secret) });
  await page.key('Enter');
  check(`${mode}: recovery codes`, await page.until("!document.querySelector('[data-recovery]').hidden&&document.querySelectorAll('[data-codes] li').length>5"), await page.text());
  await page.look(`${mode} recovery-codes`);
  await page.tabTo('[data-continue]');
  await page.key('Enter');
  check(`${mode}: the factor needs an approval`, await page.heading('Approve your two-step login'), await page.text());
  await page.look(`${mode} approval`);
  await page.fill({ '#activation': 'WRONG-CODE' });
  await page.key('Enter');
  check(`${mode}: a wrong approval is refused`, await page.until("!document.querySelector('#activation-error').hidden"), await page.text());
  await page.fill({ '#activation': activation });
  await page.key('Enter');
  await page.until("['Overview','Open the admin site'].includes(document.querySelector('h1').textContent)");
  if (await page.js("document.querySelector('h1').textContent!=='Overview'")) {
    await page.look(`${mode} confirm`);
    await page.fill({ '#password': PASSWORD, '#code': totp(secret) });
    await page.key('Enter');
  }
  check(`${mode}: the admin site is open`, await page.heading('Overview'), await page.text());
  await page.ready();

  // --- Overview and the frame ---
  await page.look(`${mode} overview`);
  const accounts = await page.js("[...document.querySelectorAll('.figures div')].find(n=>n.firstChild.textContent==='Accounts').lastChild.textContent");
  // The dashboard counts what it counts; it must not be a canned number.
  const before = Number(accounts.replace(/\D/g, ''));
  await register(`Extra${mode}${RUN}`);
  await page.tabTo('[data-refresh]');
  await page.key('Enter');
  const grown = `Number([...document.querySelectorAll('.figures div')].find(n=>n.firstChild.textContent==='Accounts').lastChild.textContent.replace(/\\D/g,''))===${before + 1}`;
  check(`${mode}: refresh shows a new account`, await page.until(grown), await page.text());
  await page.go(`${base}/nowhere`);
  check(`${mode}: unknown page inside the frame`, await page.heading('There is nothing here') && await page.js("!!document.querySelector('.rail')"));
  await page.go(base);
  await page.size(390, 844, true);
  await page.click('#menu-button');
  check(`${mode}: menu on a phone`, await page.until("document.querySelector('#menu-dialog').open"));
  await page.key('Escape');
  check(`${mode}: Escape closes it and returns the focus`, await page.until("!document.querySelector('#menu-dialog').open&&document.activeElement.id==='menu-button'"));
  await page.size(1440, 900);
  await page.js("(document.activeElement.blur(),1)");
  check(`${mode}: the keyboard reaches the security page`, await page.tabTo(`.rail a[href="/${slug}/security"]`));
  const ring = await page.js("(()=>{const s=getComputedStyle(document.activeElement);return s.outlineStyle!=='none'||s.boxShadow!=='none'})()");
  check(`${mode}: the focus is visible`, ring);
  await page.key('Enter');
  check(`${mode}: security page`, await page.heading('Security'));
  await page.ready();
  await page.look(`${mode} security`);

  // --- Step-up ---
  sql(`UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '10 minutes' WHERE user_id = (SELECT id FROM users WHERE username = '${name}')`);
  await page.fill({ '#limit-idleMinutes': mode === 'own' ? '20' : '25', '#limits-reason': 'browser test' });
  await page.key('Enter');
  check(`${mode}: a dangerous change asks for password and code`, await page.until("!!document.querySelector('#step-up-title')"), await page.text());
  await page.look(`${mode} step-up`);
  await page.fill({ '#step-up-password': 'wrong-password', '#step-up-code': totp(secret) });
  await page.key('Enter');
  check(`${mode}: a wrong password is refused there`, await page.until("!document.querySelector('#step-up-password-error').hidden"), await page.text());
  await page.fill({ '#step-up-password': PASSWORD, '#step-up-code': totp(secret) });
  await page.key('Enter');
  check(`${mode}: then the change is made`, await page.until("document.querySelector('#notices').textContent.includes('Limits saved')&&!document.querySelector('dialog[open]')"), await page.text());
  check(`${mode}: and stored`, sql('SELECT idle_minutes FROM staff_security_settings') === (mode === 'own' ? '20' : '25'));

  // --- Lock, and ending the session elsewhere ---
  await page.click('#lock-button');
  check(`${mode}: locked`, await page.heading('Open the admin site') || await page.heading('Admin session ended'), await page.text());
  await page.fill({ '#password': PASSWORD, '#code': totp(secret) });
  await page.key('Enter');
  check(`${mode}: unlocked on the same page`, await page.heading('Security'), await page.text());
  sql(`UPDATE staff_sessions SET last_used_at = now() - INTERVAL '2 hours' WHERE user_id = (SELECT id FROM users WHERE username = '${name}')`);
  await page.go(`${base}/security`);
  check(`${mode}: a session ends without use`, await page.heading('Admin session ended'), await page.text());
  await page.look(`${mode} session-ended`);
  await page.fill({ '#password': PASSWORD, '#code': totp(secret) });
  await page.key('Enter');
  await page.heading('Security');
  await page.ready();

  // --- A role without the figures, in a browser of its own ---
  sql(`INSERT INTO staff_role_grants (user_id, role_id, reason) SELECT u.id, r.id, 'test' FROM users u, roles r WHERE u.username = '${helper}' AND r.name = 'support'`);
  const second = await browser();
  const other = await second.tab();
  await other.go(base);
  await other.fill({ '#email': emailOf(helper), '#password': PASSWORD });
  await other.key('Enter');
  check(`${mode}: second person`, await other.heading('Turn on two-step login'), await other.text());
  // The script puts the focus into the field and sends the form.
  await other.ready();
  await other.type(PASSWORD);
  await other.key('Enter');
  check(`${mode}: the second person gets a key`, await other.until("!document.querySelector('[data-step-form=enrol-code]').hidden"), await other.text());
  const otherSecret = await other.js("document.querySelector('[data-secret]').textContent");
  await other.fill({ '[data-step-form=enrol-code] [name=code]': totp(otherSecret) });
  await other.key('Enter');
  await other.until("!document.querySelector('[data-recovery]').hidden");
  await other.click('[data-continue]');
  await other.heading('Approve your two-step login');
  await other.fill({ '#activation': codeIn(staffCommand('code', helper)) });
  await other.key('Enter');
  await other.until("['Overview','Open the admin site'].includes(document.querySelector('h1').textContent)");
  if (await other.js("document.querySelector('h1').textContent!=='Overview'")) {
    await other.fill({ '#password': PASSWORD, '#code': totp(otherSecret) });
    await other.key('Enter');
  }
  check(`${mode}: support gets in`, await other.heading('Overview'), await other.text());
  await other.ready();
  const mayRead = await other.js("document.querySelector('meta[name=permissions]').content.split(' ').some(p=>p==='*'||p==='monitoring:read')");
  check(`${mode}: figures only with the right to them`, await other.js("!!document.querySelector('.figures')") === mayRead);
  await other.go(`${base}/security`);
  check(`${mode}: no settings for support`, await other.js("!document.querySelector('[data-rotate]')&&!document.querySelector('[data-limits]')"));

  // --- Other sites ---
  const evil = await evilSite();
  evilSite.target = base;
  const attack = await chrome.tab();
  await attack.go(evil.url);
  const framed = await attack.js(`new Promise(done=>{const f=document.createElement('iframe');f.onload=()=>done(1);setTimeout(()=>done(0),3000);f.src=${JSON.stringify(base)};document.body.append(f)})`);
  await sleep(300);
  const frames = (await attack.cdp('Page.getFrameTree')).frameTree.childFrames || [];
  check(`${mode}: not shown inside another page`, frames.every(({ frame }) => !frame.url.startsWith(base) || frame.unreachableUrl) , [framed, frames.map(({ frame }) => frame.url)]);
  const forged = await attack.js(`fetch(${JSON.stringify(`${base}/api/admin/security/site-address/rotation`)},{method:'POST',mode:'no-cors',credentials:'include',headers:{'content-type':'text/plain'},body:'{"reason":"forged"}'}).then(r=>r.type,e=>String(e))`);
  await sleep(300);
  check(`${mode}: a forged request changes nothing`, slugIn(staffCommand('address')) === slug, forged);
  const readable = await attack.js(`fetch(${JSON.stringify(base)},{credentials:'include'}).then(()=>true,()=>false)`);
  check(`${mode}: another site reads nothing`, readable === false);
  await attack.go(`${evil.url}/link`);
  await attack.click('#link');
  // `localhost` and `127.0.0.1` are different sites, so the cookie stays out.
  check(`${mode}: a link from another site opens without the session`, await attack.heading('Staff login'), await attack.text());
  await attack.close();
  evil.close();

  // --- What the pages asked for ---
  const foreign = page.requests.filter(({ url }) => !url.startsWith(`${base}/`) && url !== base && !url.startsWith('data:') && url !== 'about:blank');
  check(`${mode}: pages ask this address only`, foreign.length === 0, foreign.slice(0, 5).map(({ url }) => url));
  const referred = page.requests.filter(({ headers }) => Object.entries(headers).some(([header, value]) => header.toLowerCase() === 'referer' && value));
  check(`${mode}: and send no referrer`, referred.length === 0, referred.slice(0, 3));

  // --- A new address: open pages of everybody ---
  const idle = page.requests.filter(({ url }) => url.includes('/api/')).length;
  await sleep(6500);
  check(`${mode}: an open page does not keep the session in use`, page.requests.filter(({ url }) => url.includes('/api/')).length === idle);
  await page.click('[data-rotate]');
  await page.until("!!document.querySelector('#change-reason')");
  await page.look(`${mode} new-address`);
  await page.fill({ '#change-reason': 'browser test' });
  await page.key('Enter');
  await Promise.race([page.until("!!document.querySelector('#step-up-title')", 3000), page.heading('This address no longer works')]);
  if (await page.js("!!document.querySelector('#step-up-title')")) {
    await page.fill({ '#step-up-password': PASSWORD, '#step-up-code': totp(secret) });
    await page.key('Enter');
  }
  check(`${mode}: this page ends`, await page.heading('This address no longer works'), await page.text());
  await page.look(`${mode} address-gone`);
  check(`${mode}: the other person's page ends by itself`, await other.heading('This address no longer works'), await other.text());
  check(`${mode}: and is empty`, !(await other.text()).includes(helper) && await other.js("!document.querySelector('.rail')"));
  await other.go(`${base}/security`);
  check(`${mode}: the old link is an unknown page`, other.statuses.some(([status, at]) => status === 404 && at === `/${slug}/security`) && !(await other.text()).includes('admin'), await other.text());
  const next = slugIn(staffCommand('address'));
  check(`${mode}: there is a new address`, next !== slug);
  await sleep(1500);
  await page.go(`${origin}/${next}`);
  await page.fill({ '#email': emailOf(name), '#password': PASSWORD });
  await page.key('Enter');
  check(`${mode}: sign-in asks for the code`, await page.until("!document.querySelector('[data-step=code]').hidden&&document.activeElement.id==='code'"), await page.text());
  await page.look(`${mode} sign-in-code`);
  await page.type(totp(secret));
  await page.key('Enter');
  check(`${mode}: and opens the site at once`, await page.heading('Overview'), await page.text());

  // --- Signing out ---
  // The heading is there before the script that opens the menu.
  await page.ready();
  await page.click('[data-popover]');
  check(`${mode}: the account menu opens`, await page.until("!document.querySelector('#account-menu').hidden"), await page.text());
  await page.click('#account-menu [data-sign-out]');
  check(`${mode}: signed out`, await page.heading('Staff login'), await page.text());
  await page.js('(history.back(),1)');
  await sleep(1000);
  check(`${mode}: Back shows nothing`, await page.js("!document.querySelector('.rail')") && !(await page.text()).includes(name), await page.text());
  check(`${mode}: no script errors`, page.errors.length + other.errors.length === 0, [...page.errors, ...other.errors]);
  await second.close();
  await chrome.close();
}

await journey('own', ADMIN);
await journey('shared', GAME);
console.log(`${checks} checks, ${failures} failed`);
process.exit(failures ? 1 : 0);
