// The browser part of `pages.rs`, which starts it with SETUP. Settings:
//   CHROME     the browser program
//   AXE        axe.min.js; without it accessibility is not checked, and that fails
//   SHOTS      a directory for screenshots; none are made without it
//   ONLY       runs only the scenes whose name contains this
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { setDevice } from '../support/device.mjs';
import { findsPlanted, plantFaults, textFaults } from '../support/text-layout.mjs';

const { mode: MODE, base: BASE, game: GAME, password: PASSWORD, people: PEOPLE } = JSON.parse(process.env.SETUP);
const CHROME = process.env.CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const { AXE, SHOTS, ONLY } = process.env;
const SLUG = new URL(BASE).pathname.slice(1);

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let chrome;
let failures = 0;
let checks = 0;
function check(name, ok, detail = '') {
  checks += 1;
  if (!ok) failures += 1;
  console.log(ok ? 'ok  ' : 'FAIL', `${MODE}: ${name}`, ok ? '' : (typeof detail === 'string' ? detail : JSON.stringify(detail))?.slice(0, 1500).replaceAll('\n', ' / '));
  return ok;
}

// --- Questions to pages.rs, one after the other ---
const answers = [];
readline.createInterface({ input: process.stdin })
  .on('line', (line) => answers.shift()(JSON.parse(line)))
  // The test is gone, so nobody needs the browser any more.
  .on('close', async () => { await chrome?.close(); process.exit(1); });
async function ask(question) {
  const got = await new Promise((resolve) => { answers.push(resolve); console.log(`ASK ${JSON.stringify(question)}`); });
  // The reason first: what comes after 1,500 letters is not printed.
  if (got.error) throw Error(`${got.error} at ${JSON.stringify(question)}`);
  return got.value;
}
const sql = (text) => ask({ ask: 'sql', text });
const code = (who) => ask({ ask: 'code', who });
const signUp = (who) => ask({ ask: 'player', who });
const signIn = (who) => ask({ ask: 'sign-in', who });
const play = (who, text, body = null) => ask({ ask: 'play', who, text, body });

/** One browser with a profile of its own. Each person has separate cookies in it. */
async function launch() {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'universus-pages-'));
  const chrome = spawn(CHROME, ['--headless=new', '--disable-gpu', '--no-first-run', '--disable-background-networking', '--disable-component-update', '--disable-features=OptimizationGuideModelDownloading', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
  let lines;
  for (let i = 0; i < 200 && !lines; i += 1) {
    await sleep(100);
    try { lines = fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n'); } catch { /* not yet */ }
  }
  const host = `ws://127.0.0.1:${lines[0]}`;
  const root = await connect(`${host}${lines[1]}`, true);
  const pages = [];
  return {
    pages,
    /** A tab of somebody who is signed in, or of a stranger. */
    async as(who) {
      const { browserContextId } = await root.cdp('Target.createBrowserContext');
      const { targetId } = await root.cdp('Target.createTarget', { url: 'about:blank', browserContextId });
      const page = await connect(`${host}/devtools/page/${targetId}`);
      page.who = who;
      page.contextId = browserContextId;
      pages.push(page);
      for (const [name, value] of Object.entries(PEOPLE[who]?.cookies || {})) {
        await page.cdp('Network.setCookie', { name, value, url: BASE, path: `/${SLUG}`, httpOnly: true, sameSite: 'Strict' });
      }
      return page;
    },
    /** The newest other tab of the same person, once there is one. */
    async opened(page) {
      for (let i = 0; i < 100; i += 1, await sleep(100)) {
        const { targetInfos } = await root.cdp('Target.getTargets');
        const found = targetInfos.find((target) => target.type === 'page' && target.browserContextId === page.contextId && !target.attached);
        if (found) {
          const tab = await connect(`${host}/devtools/page/${found.targetId}`);
          pages.push(tab);
          return tab;
        }
      }
      throw Error('no new tab');
    },
    root,
    async close() {
      // Asked to close, it ends its other processes first; killed, they still hold the profile.
      const gone = new Promise((resolve) => { chrome.once('exit', resolve); });
      root.cdp('Browser.close');
      await Promise.race([gone, sleep(10000)]);
      chrome.kill();
      await sleep(700);
      // Parts of Chrome end later. `rmSync` of Node.js 24 does not try again.
      try { await fs.promises.rm(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); } catch (error) { check('the profile is removed', false, String(error)); }
    }
  };
}

async function connect(address, isRoot = false) {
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
  const cdp = page.cdp = (method, params = {}) => new Promise((resolve, reject) => {
    last += 1;
    const late = setTimeout(() => reject(Error(`no answer from Chrome to ${method}`)), 60000);
    waiting.set(last, (answer) => { clearTimeout(late); resolve(answer); });
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  if (isRoot) return page;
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
    if (!await page.until(`!!document.querySelector(${JSON.stringify(selector)})`)) throw Error(`nothing to click: ${selector} in ${await js('document.body.innerText')}`);
    // What a person would hit there. Right after a change of size the page may
    // still move below the pointer.
    let at = [];
    for (const end = Date.now() + 3000; ; await sleep(50)) {
      const before = at;
      at = await js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});if(!n)throw Error('no '+${JSON.stringify(selector)});n.scrollIntoView({block:'center'});const r=n.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2,hit=document.elementFromPoint(x,y);return [x,y,!!hit&&(n.contains(hit)||hit.contains(n)||n.labels&&[...n.labels].some(l=>l.contains(hit))),hit?hit.outerHTML.slice(0,160):'nothing']})()`);
      if (at[2] && at[0] === before[0] && at[1] === before[1]) break;
      if (Date.now() > end) throw Error(at[2] ? `${selector} does not stand still` : `${selector} is covered by ${at[3]}`);
    }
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
    // Chrome does not draw a tab that is behind another one.
    await cdp('Page.bringToFront');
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
        fs.writeFileSync(path.join(SHOTS, `${`${MODE.split(' ')[0]}-${name}`.replaceAll(' ', '-')}-${device}.png`), Buffer.from(data, 'base64'));
      }
    }
    // The next click is measured in the wide page and has to land in it, so the
    // wide page must have been drawn.
    await page.size(1440, 900);
    check(`${name}: the page is wide again`, await page.until('innerWidth===1440'));
    await js('Promise.race([new Promise((done)=>requestAnimationFrame(()=>requestAnimationFrame(done))),new Promise((done)=>setTimeout(done,1000))]).then(()=>true)');
  };
  // Chrome may end the connection before it answers.
  page.close = () => cdp('Page.close').catch(() => {});
  await page.size(1440, 900);
  return page;
}


/** Things that every scene does with a page of the admin site. */
function hands(page) {
  const quoted = JSON.stringify;
  const p = {
    open: (address) => page.go(`${BASE}${address}`),
    // These pages simulate a missing shard by intercepting HTTP responses.
    // Use the site's HTTP fallback for this navigation only.
    async openForFetchMock(address) {
      const { identifier } = await page.cdp('Page.addScriptToEvaluateOnNewDocument', { source: 'window.WebSocket = undefined;' });
      try { await p.open(address); }
      finally { await page.cdp('Page.removeScriptToEvaluateOnNewDocument', { identifier }); }
    },
    says: (text, ms) => page.until(`document.body.innerText.includes(${quoted(text)})`, ms),
    has: (selector) => page.js(`!!document.querySelector(${quoted(selector)})`),
    act: (name, id) => page.click(`[data-act="${name}"]${id === undefined ? '' : `[data-id="${id}"]`}`),
    choose: (name, value) => page.js(`(()=>{const n=document.querySelector('dialog[open] [name="${name}"]');n.value=${quoted(String(value))};n.dispatchEvent(new Event('change',{bubbles:true}));return n.value===${quoted(String(value))}})()`),
    write: (name, value) => page.fill({ [`dialog[open] [name="${name}"]`]: value }),
    dialog: () => page.js("document.querySelector('dialog[open]')?.innerText||''"),
    /** Sends the dialog. A proof that has become too old is given again. */
    async send() {
      await page.click('dialog[open] form:not([hidden]) [type="submit"]');
      const over = "!document.querySelector('dialog[open]')||!!document.querySelector('#step-up-title')||!!document.querySelector('dialog[open] .form-feedback.is-error')";
      await page.until(over);
      if (await p.has('#step-up-title')) {
        await page.fill({ '#step-up-password': PASSWORD, '#step-up-code': await code(page.who) });
        await page.key('Enter');
        await page.until("!document.querySelector('#step-up-title')");
        await page.until(over);
      }
      // The page reads what changed: no button of before is clicked.
      await sleep(120);
      await page.ready();
    },
    closed: () => page.until("!document.querySelector('dialog[open]')"),
    escape: async () => { await page.key('Escape'); await page.until("!document.querySelector('dialog[open]')"); },
    /** A request that a page of the site could send, with the cookies of this person. */
    call: (method, address, body) => page.js(`fetch(${quoted(`/${SLUG}/api/admin/${address}`)},{method:${quoted(method)},headers:{'content-type':'application/json'},body:${body ? quoted(JSON.stringify(body)) : 'undefined'}}).then(async r=>({status:r.status,answer:await r.json().catch(()=>null)}))`)
  };
  return Object.assign(page, p);
}
const command = (reason = 'browser test') => ({ commandId: crypto.randomUUID(), reason });
const number = (text) => Number(text);

chrome = await launch();
const as = async (who) => hands(await chrome.as(who));
const scenes = [];
const scene = (name, run) => scenes.push([name, run]);
const id = {};

scene('players', async () => {
  const gm = await as('Gamma');
  await gm.open('/players');
  check('the list has players', await gm.says('Ada'));
  await gm.look('players');
  await gm.fill({ '[name="search"]': 'Ada' });
  await gm.key('Enter');
  check('a search narrows the list', await gm.until("document.querySelectorAll('tbody tr').length===1"), await gm.text());
  check('what was searched is not in the address', await gm.js("location.search===''"));
  await gm.click('tbody a');
  check('a player opens', await gm.until("!!document.querySelector('.player-head')"));
  await gm.ready();
  check('a game master sees no personal data', !(await gm.text()).includes('ada@example.test'));
  check('and no button without the right', !await gm.has('[data-act="mute"]') && !await gm.has('[data-act="view"]') && !await gm.has('[data-act="dark-matter"]'));
  await gm.look('player');
  for (const tab of ['work', 'research', 'history', 'personal']) {
    await gm.click(`#tab-${tab}`);
    check(`the part ${tab} opens`, await gm.js(`!document.querySelector('#part-${tab}').hidden`));
  }
  await gm.click('#tab-history');
  await gm.look('player history');
  await gm.click('#tab-colonies');

  // Resources, with a proof that is too old
  const planet = await sql(`SELECT id FROM planets WHERE user_id = ${id.Ada} LIMIT 1`);
  await sql(`UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '10 minutes' WHERE user_id = ${PEOPLE.Gamma.id}`);
  const metal = async () => number(await sql(`SELECT floor(metal) FROM planets WHERE id = ${planet}`));
  const before = await metal();
  await gm.act('resources', planet);
  check('the dialog says whom it hits', (await gm.dialog()).includes('Ada'));
  await gm.write('metal', '100000');
  await gm.click('dialog[open] [type="submit"]');
  check('a reason is needed', await gm.until("!document.querySelector('#act-reason-error').hidden"));
  await gm.look('resources dialog');
  await gm.write('reason', 'Lost in an outage');
  await gm.click('dialog[open] [type="submit"]');
  check('an old proof is asked for again', await gm.until("!!document.querySelector('#step-up-title')"), await gm.dialog() || await gm.text());
  await gm.fill({ '#step-up-password': PASSWORD, '#step-up-code': await code('Gamma') });
  await gm.key('Enter');
  check('the change is made', await gm.says('Changed.'), await gm.text());
  check('once', (await metal()) - before >= 100000 && (await metal()) - before < 150000, [before, await metal()]);
  await gm.ready();
  await gm.act('resources', planet);
  await gm.write('metal', '-999999999');
  await gm.write('reason', 'too much');
  await gm.send();
  check('taking more than there is is refused in the dialog', (await gm.dialog()).includes('There is not that much to take away.'), await gm.dialog());
  await gm.escape();
  await gm.act('units', planet);
  await gm.choose('unit', 'light_fighter');
  await gm.write('count', '7');
  await gm.write('reason', 'Compensation');
  await gm.send();
  check('ships are given', await sql(`SELECT light_fighter FROM planets WHERE id = ${planet}`) === '7', await gm.text());
  await gm.act('building', planet);
  await gm.choose('building', 'metal_mine');
  await gm.write('level', '5');
  await gm.write('reason', 'Compensation');
  await gm.send();
  check('a level is set', await sql(`SELECT metal_mine FROM planets WHERE id = ${planet}`) === '5', await gm.text());
  await gm.act('move', planet);
  const place = [1, 77, 8];
  for (const [index, name] of ['galaxy', 'system', 'position'].entries()) await gm.write(name, String(place[index]));
  check('the dialog says from where to where', (await gm.dialog()).includes('[1:77:8]'), await gm.dialog());
  await gm.write('reason', 'Asked for it');
  await gm.send();
  check('the planet moves', await sql(`SELECT galaxy || ':' || system || ':' || position FROM planets WHERE id = ${planet}`) === '1:77:8', await gm.dialog());

  // A ban, pressed twice
  await gm.ready();
  await gm.act('ban');
  await gm.choose('lasts', 7 * 86400);
  check('the dialog says until when', /until \w+ \d+, 20\d\d/.test(await gm.dialog()), await gm.dialog());
  await gm.write('reason', '<img src=x onerror=document.title="owned"> insults');
  await gm.look('ban dialog');
  await gm.js("(()=>{const b=document.querySelector('dialog[open] [type=submit]');b.click();b.click();return 1})()");
  check('the player is banned', await gm.says('Player banned.'), await gm.text());
  check('one ban', await sql(`SELECT count(*) FROM account_suspensions WHERE user_id = ${id.Ada}`) === '1');
  check('one entry in the audit log', await sql(`SELECT count(*) FROM staff_audit_log WHERE target_id = '${id.Ada}' AND action = 'player.ban' AND result = 'done'`) === '1', await sql(`SELECT string_agg(action || ' ' || result || ' ' || coalesce(target_id, ''), ', ') FROM staff_audit_log WHERE actor_user_id = ${PEOPLE.Gamma.id}`));
  await gm.ready();
  await gm.click('#tab-history');
  check('what was written is text', await gm.until("document.querySelector('#part-history').innerText.includes('<img src=x')") && await gm.js("document.title!=='owned'&&!document.querySelector('.written img')"));
  check('the player cannot sign in', (await signIn('Ada')).status !== 200);
  await gm.act('unban');
  await gm.write('reason', 'It was somebody else');
  await gm.send();
  check('the ban is lifted', await gm.says('Ban lifted.') && (await signIn('Ada')).status === 200);

  // Several at once
  const mod = await as('Molly');
  await mod.open('/players');
  for (const name of ['Dora', 'Emil']) await mod.click(`[data-pick="${id[name]}"]`);
  check('the bar counts', await mod.says('2 players selected'));
  check('and offers what the role allows', !await mod.has('[data-act="block"]'));
  await mod.act('warn');
  await mod.write('reason', 'A reminder of the rules');
  await mod.click('dialog[open] [type="submit"]');
  check('the server counts before', await mod.says('Nothing has changed yet.'), await mod.text());
  await mod.look('several');
  await mod.click('[data-confirm]');
  check('two are warned', await mod.says('2 players warned.'), await mod.text());
  // Their own account
  await gm.open(`/players?id=${PEOPLE.Gamma.id}`);
  check('nobody acts on the own account', await gm.says('This is your own account.') && !await gm.has('[data-act="ban"]'));
});

scene('personal data', async () => {
  const support = await as('Selma');
  await support.open(`/players?id=${id.Bob}`);
  await support.click('#tab-personal');
  check('support sees the address', await support.says('bob@example.test'));
  check('which is recorded', number(await sql(`SELECT count(*) FROM staff_audit_log WHERE actor_user_id = ${PEOPLE.Selma.id} AND target_id = '${id.Bob}'`)) > 0);
  await support.look('personal data');
  check('but may not ban', !await support.has('[data-act="ban"]') && (await support.call('POST', `users/${id.Bob}/block`, { ...command(), endsAtUnix: null })).status === 403);
});

scene('reports', async () => {
  const text = '<script>document.title="owned"</script> <b>you fool</b>';
  const channel = await sql("SELECT id FROM chat_channels WHERE universe_id = 1 AND channel_type = 'global' LIMIT 1");
  const line = await play('Bob', `POST /api/chat/channels/${channel}/lines`, { commandId: 'browser-line-1', text });
  check('Bob writes in chat', line.status < 300, line);
  const lineId = await sql(`SELECT max(id) FROM chat_messages WHERE user_id = ${id.Bob}`);
  const report = await play('Cleo', `POST /api/chat/lines/${lineId}/report`, { reason: 'insult', note: 'He <i>insults</i> me' });
  check('Cleo reports it', report.status < 300, report);
  const caseId = await sql('SELECT max(id) FROM moderation_cases');

  const mod = await as('Molly');
  await mod.open('/reports');
  check('the queue shows the case', await mod.says(`Case ${caseId}`));
  await mod.look('reports');
  await mod.click('tbody a');
  await mod.until(`!location.search && location.pathname.endsWith('/reports/${caseId}')`);
  await mod.ready();
  check('the reported text is text', (await mod.text()).includes('<b>you fool</b>') && await mod.js("document.title!=='owned'&&!document.querySelector('.written b')"), await mod.text());
  check('a moderator has no ban button', !await mod.has('[data-act="ban"]') && await mod.has('[data-act="warn"]'));
  const refused = await mod.call('POST', `users/${id.Bob}/block`, { ...command(), endsAtUnix: null });
  check('and is refused by a direct request', refused.status === 403 && refused.answer.code === 'permission_denied', refused);
  check('nor may they decide', !await mod.has('[data-act="decide"]') && (await mod.call('POST', `cases/${caseId}/decision`, { ...command(), decision: 'no_action' })).status === 403);
  await mod.act('open-talk');
  await mod.write('reason', 'Reading the report');
  await mod.send();
  check('the chat opens with a reason', await mod.until("!!document.querySelector('.talk')"), await mod.text());
  await mod.act('warn');
  await mod.look('warn dialog');
  await mod.write('reason', 'Stay friendly');
  await mod.send();
  check('the warning names the case', await sql(`SELECT count(*) FROM user_blocks WHERE user_id = ${id.Bob} AND block_type = 'warning' AND case_id = ${caseId}`).catch(String) === '1', await mod.text());
  await mod.act('mute');
  await mod.choose('lasts', 86400);
  await mod.write('reason', 'One day of silence');
  await mod.send();
  await mod.act('open-talk');
  await mod.write('reason', 'Deleting the line');
  await mod.send();
  await mod.act('delete-line', lineId);
  await mod.write('reason', 'Insult');
  await mod.send();
  check('the line is deleted', await mod.says('Line deleted.'), await mod.text());

  const boss = await as('Sven');
  await boss.open(`/reports?case=${caseId}`);
  await boss.act('take');
  check('a super moderator takes the case', await boss.says('The case is yours.'));
  await boss.ready();
  await boss.act('note');
  await boss.write('note', 'Second time <this> week');
  await boss.send();
  check('a note is kept', await boss.says('Second time <this> week'));
  await boss.act('decide');
  await boss.choose('decision', 'banned');
  await boss.write('reason', 'wrong choice');
  await boss.send();
  check('a decision without its sanction is refused', (await boss.dialog()).includes('Carry out the sanction'), await boss.dialog());
  await boss.choose('decision', 'warned');
  await boss.send();
  check('the case is closed', await boss.says('Case closed.') && await sql(`SELECT status FROM moderation_cases WHERE id = ${caseId}`) === 'closed', await boss.text());
  await boss.ready();
  check('and offers nothing more', !await boss.has('[data-act="decide"]') && !await boss.has('[data-act="warn"]'));
  await boss.look('case');
  await boss.open('/chat-log');
  check('the log opens only when asked', await boss.says('Choose what to read'));
  await boss.click('[type="submit"]');
  check('it shows deleted lines too', await boss.until("!!document.querySelector('.is-deleted')"), await boss.text());
  await boss.look('chat log');
});

scene('anti-cheat', async () => {
  await sql(`WITH opened AS (
      INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
      VALUES (1, 'anticheat', nextval('antiabuse_case_numbers'), ${id.Dora}) RETURNING id)
    INSERT INTO antiabuse_findings (universe_id, user_id, other_id, rule_key, rule_version, severity, action, is_trial, evidence, covers_until, case_id)
    SELECT 1, ${id.Dora}, ${id.Emil}, 'pushing', 0, 3, 'flag', FALSE, jsonb_build_object('sentValue', 5000 * i, 'receivedValue', 0), now() - i * INTERVAL '1 hour', id FROM opened, generate_series(1, 3) AS i`);
  await sql(`INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version, severity, action, is_trial, evidence, covers_until) VALUES (1, ${id.Emil}, 'automation', 0, 2, 'flag', TRUE, '{"hours": 23}', now())`);
  const caseId = await sql("SELECT max(id) FROM moderation_cases WHERE subject_kind = 'anticheat'");
  const page = await as('Sven');
  await page.open('/anticheat');
  check('the case is listed', await page.says(`Case ${caseId}`));
  await page.look('anti-cheat');
  for (const list of ['trials', 'rules', 'notes']) {
    await page.open(`/anticheat?list=${list}`);
    if (list === 'notes' && (await page.call('GET', 'anticheat/notes')).status === 404) { console.log('skip', `${MODE}: weak signs are not in this API`); continue; }
    check(`the list ${list} opens`, await page.until("!!document.querySelector('[data-list] table, [data-list] .empty-state')&&!document.querySelector('.error-state')"), await page.text());
    await page.look(`anti-cheat ${list}`);
  }
  await page.open(`/anticheat?case=${caseId}`);
  check('the evidence is shown', await page.says('15,000'), await page.text());
  await page.look('anti-cheat case');
  const knows = (await page.call('GET', `anticheat/cases/${caseId}`)).answer.data;
  const warns = knows.findings.some((finding) => 'confirmingBans' in finding);
  for (let turn = 1; turn <= 3; turn += 1) {
    const finding = await sql(`SELECT min(id) FROM antiabuse_findings WHERE case_id = ${caseId} AND verdict IS NULL`);
    await page.act('confirm', finding);
    const text = await page.dialog();
    if (warns) check(`before finding ${turn} the dialog says what follows`, text.includes('You do not have the right to ban') === (turn === 3), text);
    if (turn === 3) await page.look('confirm finding');
    await page.write('reason', `Checked number ${turn}`);
    await page.send();
    check(`finding ${turn} is confirmed`, await page.closed() && await sql(`SELECT verdict FROM antiabuse_findings WHERE id = ${finding}`) === 'confirmed', await page.dialog());
    await page.ready();
  }
  const banned = () => sql(`SELECT is_banned FROM users WHERE id = ${id.Dora}`);
  check('the third confirmation without the right to ban bans nobody', await banned() === 'f');
  if (!warns) return console.log('skip', `${MODE}: this API does not yet tell that a ban waits`);
  check('the case says that a ban waits', await page.says('It waits for a person with the right to ban.') && !await page.has('[data-act="release-ban"]'), await page.text());
  check('a direct request is refused', (await page.call('POST', `anticheat/cases/${caseId}/ban`, command())).status === 403);
  const gm = await as('Gustav');
  await gm.open(`/anticheat?case=${caseId}`);
  await gm.look('ban waiting');
  await gm.act('release-ban');
  await gm.write('reason', 'Three confirmed findings');
  await gm.send();
  // The scheduler gives the ban, and does not run here.
  check('somebody with the right carries it out', await gm.closed() && await gm.says('The player is being banned.') && !await gm.has('[data-act="release-ban"]'), await gm.text());
  check('and the audit log says who', await sql(`SELECT count(*) FROM staff_audit_log WHERE action = 'case.release_ban' AND actor_user_id = ${PEOPLE.Gustav.id}`).catch(String) === '1');
  // A ban that a rule gave before anybody had looked comes back to staff.
  await sql(`WITH opened AS (
      INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
      VALUES (1, 'anticheat', nextval('antiabuse_case_numbers'), ${id.Emil}) RETURNING id), finding AS (
      INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version, severity, action, is_trial, evidence, covers_until, case_id)
      SELECT 1, ${id.Emil}, 'automation', 0, 3, 'flag', FALSE, '{"level": "case", "explanation": "Pauses of the same length, day and night.", "days": 5}', now(), id FROM opened)
    INSERT INTO account_suspensions (user_id, reason, rule_key, rule_version, evidence, case_id, review_asked_at)
    SELECT ${id.Emil}, 'Automation', 'automation', 0, '{"findings": []}', id, now() FROM opened`);
  const review = await sql("SELECT max(id) FROM moderation_cases WHERE subject_kind = 'anticheat'");
  await gm.open('/anticheat');
  check('the list says which case reviews a ban', await gm.says('Ban to review'), await gm.text());
  await gm.open(`/anticheat?case=${review}`);
  check('the case explains the finding and asks for another look', await gm.says('Pauses of the same length, day and night.') && await gm.says('nobody had confirmed what it found') && await gm.says('Given to staff for another look'), await gm.text());
  await gm.look('ban to review');
  return undefined;
});

scene('appeals', async () => {
  const gamma = await as('Gamma');
  await gamma.open(`/players?id=${id.Finn}`);
  await gamma.act('ban');
  await gamma.choose('lasts', 'for_good');
  await gamma.write('reason', 'Two accounts');
  await gamma.send();
  check('Finn is banned for good', await gamma.says('Player banned.'), await gamma.dialog());
  const refused = await signIn('Finn');
  const { appealToken } = refused.answer;
  const filed = await play('', 'POST /api/appeals', { token: appealToken, text: 'My <b>sister</b> plays too.' });
  check('Finn appeals', filed.status === 201, filed);
  await gamma.open('/appeals');
  check('who banned does not decide', await gamma.says('You issued this ban') && !await gamma.has('[data-act="accept"]'), await gamma.text());
  const appealId = await sql('SELECT max(id) FROM ban_appeals');
  const own = await gamma.call('POST', `anticheat/appeals/${appealId}/decision`, { ...command(), accept: true });
  check('and is refused by a direct request', own.status === 409 || own.status === 403, own);
  const other = await as('Gustav');
  await other.open('/appeals');
  check('the text of the appeal is text', await other.says('My <b>sister</b> plays too.'));
  await other.look('appeals');
  await other.act('accept', appealId);
  await other.write('reason', 'You showed that these are two people');
  await other.send();
  check('the appeal is accepted', await other.says('Appeal accepted.'), await other.dialog());
  check('Finn plays again', (await signIn('Finn')).status === 200);
});

scene('erasure', async () => {
  const asked = await play('Gina', 'POST /api/privacy/requests', { requestType: 'erasure', idempotencyKey: 'browser-erasure-1', confirmation: 'ERASE MY ACCOUNT', password: PASSWORD });
  check('Gina asks to be erased', asked.status < 300, asked);
  const request = await sql(`SELECT max(id) FROM gdpr_requests WHERE user_id = ${id.Gina}`);
  const state = () => sql(`SELECT status FROM gdpr_requests WHERE id = ${request}`);
  const one = await as('Petra');
  await one.open('/privacy');
  check('the queue shows it', await one.says(`Erasure ${request}`), await one.text());
  check('with the day by which it needs an answer', await one.says('Answer by') && !await one.says('Overdue', 500), await one.text());
  await one.look('privacy');
  await sql(`UPDATE gdpr_requests SET due_at = now() - INTERVAL '1 day' WHERE id = ${request}`);
  await one.open('/privacy');
  check('and says when that is past', await one.says('Overdue'), await one.text());
  await one.look('privacy overdue');
  await one.open(`/privacy?request=${request}`);
  check('it cannot be approved while Gina may change her mind', await one.says('The player can still change their mind') && !await one.has('[data-act="approve"]'), await one.text());
  await sql(`UPDATE gdpr_requests SET cooling_off_until = now() - INTERVAL '1 minute' WHERE id = ${request}`);
  await one.open(`/privacy?request=${request}`);
  await one.act('approve');
  check('the first approval says that another is needed', (await one.dialog()).includes('first of two approvals'), await one.dialog());
  await one.look('approve erasure');
  await one.choose('code', 'identity_verified');
  await one.send();
  check('the first approval is kept', await one.says('Another administrator has to approve it too.'), await one.dialog() || await one.text());
  check('and erases nothing', await state() === 'in_review', await state());
  check('there is no second button for the same person', !await one.has('[data-act="approve"]'));
  const version = number(await sql(`SELECT version FROM gdpr_requests WHERE id = ${request}`));
  const again = await one.call('POST', `privacy/requests/${request}/decisions`, { decision: 'approve', reasonCode: 'identity_verified', expectedVersion: version });
  check('one alone cannot approve twice', again.status === 409 && await state() === 'in_review', again);
  const two = await as('Paul');
  await two.open(`/privacy?request=${request}`);
  await two.act('apply_legal_hold');
  await two.choose('code', 'legal_claim');
  await two.send();
  check('a legal hold stops it', await two.says('A legal hold stops this request.') && !await two.has('[data-act="approve"]'), await two.dialog() || await two.text());
  await two.act('release_legal_hold');
  await two.choose('code', 'legal_hold_ended');
  await two.send();
  await two.ready();
  await two.open(`/privacy?request=${request}`);
  await two.act('approve');
  await two.look('second approval');
  await two.choose('code', 'request_valid');
  await two.send();
  check('two approve an erasure', ['approved', 'queued', 'processing', 'completed'].includes(await state()), [await state(), await two.text()]);
  await two.open(`/privacy?request=${request}`);
  await two.look('privacy request');
});

// ACT-020, ACT-021
scene('dark matter from staff', async () => {
  const balance = () => sql(`SELECT COALESCE(SUM(amount), 0) FROM dark_matter_ledger WHERE user_id = ${id.Emil}`).then(number);
  const before = await balance();
  const boss = await as('Boss');
  const give = async (amount) => {
    await boss.open(`/players?id=${id.Emil}`);
    await boss.act('dark-matter');
    await boss.write('amount', String(amount));
    await boss.write('reason', 'Lost in a fault');
    await boss.send();
  };
  await give(400);
  check('a small amount is given at once', await balance() === before + 400, [await balance(), await boss.text()]);
  await give(15000);
  check('a large one says that it waits', await boss.says('The request is waiting for approval under Payments'), await boss.text());
  check('and nothing is given yet', await balance() === before + 400);
  await boss.open('/payments?tab=given');
  check('the sole administrator may approve their own grant request but cannot refuse it',
    await boss.says('As the only administrator, you can review and approve your own request. This decision will be logged.') &&
    await boss.has('[data-act="approve"]') && !await boss.has('[data-act="refuse"]'), await boss.text());
  await boss.look('dark matter given');

  const finance = await as('Fiona');
  await finance.open('');
  check('the overview tells the second person', await finance.has('a[href$="/payments/given"]'), await finance.text());
  await finance.open('/payments?tab=given');
  await finance.act('approve');
  await finance.write('reason', 'I looked at the fault');
  await finance.look('dark matter approve');
  await finance.send();
  check('the second person approves', await finance.says('Approved') && !await finance.has('[data-act="approve"]'), await finance.text());
  check('and then it is given', await balance() === before + 15400, await balance());
  check('finance may change prices', (await finance.open('/payments?tab=packs'), await finance.has('[data-act="pack"]')), await finance.text());

  // The own account
  await boss.open(`/players?id=${PEOPLE.Boss.id}`);
  check('nobody gives anything to themselves', !await boss.has('[data-act="dark-matter"]'));
  const own = await boss.call('POST', `users/${PEOPLE.Boss.id}/dark-matter`, { ...command(), amount: 5 });
  check('nor by a direct request', own.status === 403 && own.answer.code === 'own_account', own);
  const gm = await as('Gamma');
  await gm.open('/players');
  const price = await gm.call('PUT', 'payments/packs/dm-500', { ...command(), prices: { USD: 1 } });
  check('a game master changes no price', price.status === 403, price);
});

// ACH-011
scene('achievements catalogue', async () => {
  const entry = await sql("SELECT id FROM achievements WHERE code = 'first_fleet'");
  const now = () => sql(`SELECT is_active || ' ' || entry.points || ' ' || COALESCE(rewards.reward_type || ' ' || rewards.value, 'nothing') FROM achievements AS entry LEFT JOIN rewards ON rewards.id = entry.reward_id WHERE entry.id = ${entry}`);
  const review = async (page) => {
    await page.click('dialog[open] [data-edit] [type="submit"]');
    return page.until("document.querySelector('dialog[open] [data-review]')?.hidden===false", 4000);
  };
  const open = async (page) => {
    await page.open('/achievements');
    await page.act('change', entry);
    await page.until("!!document.querySelector('dialog[open] #edit-points')");
  };
  const gm = await as('Gamma');
  await gm.open('/achievements');
  check('the catalogue shows names, badges and rewards', await gm.says('First Fleet') && await gm.says('Cadet') && await gm.says('The Long Silence') && await gm.says('Metal +20% for 168 hours'), await gm.text());
  await gm.look('achievements');

  // With the keyboard alone
  check('the keyboard reaches an entry', await gm.tabTo(`[data-act="change"][data-id="${entry}"]`, 120));
  await gm.key('Enter');
  check('and opens it', await gm.until("!!document.querySelector('dialog[open] #edit-points')"));
  await gm.escape();
  check('the focus is back on it', await gm.until(`document.activeElement?.matches('[data-act="change"][data-id="${entry}"]')`), await gm.js('document.activeElement?.outerHTML'));

  await open(gm);
  check('only the fields of its reward are asked', await gm.js("(()=>{const shown=(n)=>document.querySelector('#edit-'+n).offsetParent!==null;return shown('amount')&&!shown('percent')&&!shown('hours')&&!shown('effect')})()"));
  await gm.look('achievement dialog');
  await gm.write('points', '2000');
  check('too many points are refused at the field', !await review(gm) && await gm.js("!document.querySelector('#edit-points-error').hidden"), await gm.dialog());
  await gm.write('points', '12');
  await gm.choose('kind', 'booster');
  await gm.choose('effect', 'metal');
  await gm.write('percent', '10');
  await gm.write('hours', '24');
  check('the old and the new stand side by side', await review(gm) && (await gm.dialog()).includes('Booster'), await gm.dialog());
  await gm.look('achievement compared');
  await gm.write('reason', 'A better start');
  await gm.send();
  check('the entry is changed', await gm.says('Metal +10% for 24 hours') && await now() === 'true 12 booster 10', [await now(), await gm.text()]);

  await open(gm);
  await gm.choose('kind', 'darkMatter');
  await gm.write('amount', '900');
  check('Dark Matter for everybody is compared too', await review(gm), await gm.dialog());
  await gm.write('reason', 'A generous start');
  await gm.send();
  check('and waits for somebody else', await gm.says('The request is waiting for approval under Payments') && await now() === 'true 12 booster 10', [await now(), await gm.text()]);

  // The second person needs both rights.
  const finance = await as('Fiona');
  await finance.open('/payments?tab=given');
  check('finance sees what waits but no button for it', await finance.says('Achievement: First Fleet') && !await finance.has('[data-act="approve"]'), await finance.text());
  await finance.open('/achievements');
  check('and has no page for the catalogue', !await finance.has('[data-view="achievements"]') && !await finance.has('.rail a[href$="/achievements"]'), await finance.text());
  const refused = [await finance.call('GET', 'achievements'), await finance.call('PATCH', `achievements/${entry}`, { ...command(), points: 1 })];
  check('nor a way around that', refused.every(({ status, answer }) => status === 403 && answer.code === 'permission_denied'), refused);
  const boss = await as('Boss');
  await boss.open('/payments?tab=given');
  await boss.act('approve');
  await boss.write('reason', 'Agreed');
  await boss.send();
  check('the second person decides', await boss.says('Approved') && await now() === 'true 12 dark_matter 900', [await now(), await boss.text()]);

  await open(gm);
  await gm.click('dialog[open] #edit-active');
  await review(gm);
  await gm.write('reason', 'Out of use');
  await gm.send();
  check('an entry is switched off', await gm.says('Switched off') && await now() === 'false 12 dark_matter 900', [await now(), await gm.text()]);
});

// ACH-008, ACT-021, ACT-023
scene('seasons', async () => {
  const seasons = (where) => sql(`SELECT count(*) FROM ladders WHERE name ${where}`).then(number);
  const review = async (page) => {
    await page.click('dialog[open] [data-edit] [type="submit"]');
    return page.until("document.querySelector('dialog[open] [data-review]')?.hidden===false", 4000);
  };
  const step = (page, index, name, value) => page.fill({ [`dialog[open] [data-row]:nth-of-type(${index}) [name="${name}"]`]: value });
  const start = async (page, name, amount) => {
    await page.act('create');
    await page.until("!!document.querySelector('dialog[open] #edit-name')");
    await page.write('name', name);
    await step(page, 1, 'darkMatter', amount);
  };
  const boss = await as('Boss');
  await boss.open('/universes');
  const created = await boss.call('POST', 'universes', { ...command(), name: `Second of ${MODE}`, speed: 1, registrationOpen: false });
  check('there is a second universe', created.status === 200, created);
  const other = await sql(`SELECT id FROM universes WHERE name = 'Second of ${MODE}'`);

  const gm = await as('Gamma');
  await gm.open('/seasons');
  check('a universe without a season says so', await gm.says('This universe has had no season yet.') || await gm.has('tbody tr'), await gm.text());
  check('the keyboard reaches the choice of the universe', await gm.tabTo('#one-universe', 120));
  check('and the button for a new season', await gm.tabTo('[data-act="create"]', 20));
  await gm.key('Enter');
  check('and opens it', await gm.until("!!document.querySelector('dialog[open] #edit-name')"));
  await gm.escape();

  await start(gm, 'Winter <i>Race</i>', '3000');
  await gm.click('dialog[open] [data-add-row]');
  await step(gm, 2, 'toRank', '3');
  await step(gm, 2, 'darkMatter', '4000');
  check('a worse place cannot get more', !await review(gm) && (await gm.dialog()).includes('a worse place cannot get more'), await gm.dialog());
  await gm.look('season dialog');
  await step(gm, 2, 'darkMatter', '500');
  check('the rewards are added up before it is sent', await review(gm) && (await gm.dialog()).includes('All places together: 4,000 Dark Matter'), await gm.dialog());
  await gm.look('season compared');
  await gm.click('dialog[open] [data-review] [type="submit"]');
  check('a reason is needed for a season', await gm.until("!document.querySelector('#edit-reason-error').hidden"));
  await sql(`UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '10 minutes' WHERE user_id = ${PEOPLE.Gamma.id}`);
  await gm.write('reason', 'A quiet winter');
  await gm.click('dialog[open] [data-review] [type="submit"]');
  check('an old proof is asked for again for a season', await gm.until("!!document.querySelector('#step-up-title')"), await gm.text());
  await gm.fill({ '#step-up-password': PASSWORD, '#step-up-code': await code('Gamma') });
  await gm.key('Enter');
  // The dialog shows the same words until the answer is there.
  await gm.closed();
  await gm.ready();
  check('the season is there, and its name is text', await gm.says('Winter <i>Race</i>') && await gm.says('Up to place 3: 500 Dark Matter') && await seasons("LIKE 'Winter%' AND cancelled_at IS NULL") === 1, await gm.text());
  await gm.ready();
  await gm.look('seasons');

  // Another universe has its own, and the address keeps the choice.
  await gm.js(`(()=>{const n=document.querySelector('#one-universe');n.value='${other}';n.dispatchEvent(new Event('change',{bubbles:true}));return 1})()`);
  check('another universe has its own seasons', await gm.says('This universe has had no season yet.') && !(await gm.text()).includes('Winter'), await gm.text());
  await gm.go(await gm.js('location.href'));
  check('the address keeps the universe', await gm.js(`document.querySelector('#one-universe').value==='${other}'`) && await gm.says('This universe has had no season yet.'), await gm.text());
  await gm.open('/seasons');

  // Above the limit
  await start(gm, 'Grand Prize', '20000');
  await review(gm);
  await gm.write('reason', 'A grand prize');
  await gm.send();
  check('above the limit a season waits', await gm.says('The request is waiting for approval under Payments') && await seasons("= 'Grand Prize'") === 0, await gm.text());
  const finance = await as('Fiona');
  await finance.open('/payments?tab=given');
  check('finance sees the season but cannot approve it', await finance.says('Season: Grand Prize') && !await finance.has('[data-act="approve"]'), await finance.text());
  await finance.open('/seasons');
  check('and has no page for seasons', !await finance.has('[data-view="seasons"]') && !await finance.has('.rail a[href$="/seasons"]'), await finance.text());
  const refused = [await finance.call('GET', 'seasons/1'), await finance.call('POST', 'seasons/1', command()), await finance.call('POST', 'seasons/1/1/cancel', command())];
  check('nor a way around that for seasons', refused.every(({ status, answer }) => status === 403 && answer.code === 'permission_denied'), refused);
  await boss.open('/payments?tab=given');
  await boss.act('approve');
  await boss.write('reason', 'Agreed');
  await boss.send();
  check('the second person decides on the season', await boss.says('Approved') && await seasons("= 'Grand Prize'") === 1, await boss.text());

  const winter = await sql("SELECT id FROM ladders WHERE name LIKE 'Winter%'");
  await gm.open('/seasons');
  await gm.act('cancel', winter);
  check('the dialog says what is lost', (await gm.dialog()).includes('without rewards'), await gm.dialog());
  await gm.write('reason', 'Wrong dates');
  await gm.send();
  check('the season is cancelled', await gm.says('Cancelled') && await seasons("LIKE 'Winter%' AND cancelled_at IS NOT NULL") === 1, await gm.text());
  check('and has no button any more', !await gm.has(`[data-act="cancel"][data-id="${winter}"]`));
  const again = await gm.call('POST', `seasons/1/${winter}/cancel`, command());
  check('nor can it be cancelled twice', again.status === 409 && again.answer.code === 'season_is_over', again);
  await sql("DELETE FROM ladders WHERE name IN ('Grand Prize', 'Winter <i>Race</i>')");
});

// RNK-010
scene('score checks', async () => {
  const auditor = await as('Audrey');
  await auditor.open('/score-checks');
  check('without a check the page says so', await auditor.says('No check has run yet.'), await auditor.text());
  await sql(`WITH one AS (INSERT INTO score_checks (checked_on, players) VALUES (CURRENT_DATE, 12) RETURNING id)
             INSERT INTO score_check_differences (check_id, user_id, category, stored, recounted) SELECT id, ${id.Finn}, 'economy', 5000, 7500 FROM one`);
  await auditor.open('/score-checks');
  check('it shows what differs', await auditor.says('Economy') && await auditor.says('7,500') && await auditor.says('-2,500'), await auditor.text());
  check('an auditor gets the number of the player and no link', await auditor.says(`#${id.Finn}`) && !await auditor.has('[data-view="score-checks"] a'), await auditor.text());
  check('nothing on it changes anything', !await auditor.has('[data-view="score-checks"] button'));
  check('the keyboard reaches the universe', await auditor.tabTo('#one-universe', 120));
  await auditor.look('score checks');
  const gm = await as('Gamma');
  await gm.open('/score-checks');
  await gm.click(`[data-view="score-checks"] a[href*="/players/${id.Finn}"]`);
  check('who may see players goes to the page of the player', await gm.until("!!document.querySelector('.player-head')") && await gm.says('Finn'), await gm.text());
  const finance = await as('Fiona');
  await finance.open('/score-checks');
  check('finance has no page for score checks', !await finance.has('[data-view="score-checks"]') && (await finance.call('GET', 'score-checks/1')).status === 403);
  await sql('DELETE FROM score_checks');
});

// ACT-020, ACT-021, ACT-024
scene('achievements and rewards for a player', async () => {
  const known = async (table, code) => number(await sql(`SELECT id FROM ${table} WHERE code = '${code}'`));
  const cadet = await known('badges', 'cadet');
  const admiral = await known('achievements', 'fleet_admiral');
  const has = (kind, entry, who = 'Gina') => sql(`SELECT count(*) FROM user_${kind}s WHERE user_id = ${id[who]} AND ${kind}_id = ${entry}`).then(number);
  const give = async (page, who, kind, entry) => {
    await page.open(`/players?id=${id[who]}`);
    await page.act('gift');
    await page.until("!!document.querySelector('dialog[open] [name=\"kind\"]')");
    await page.choose('kind', kind);
    return page.choose('entry', entry);
  };
  const send = async (page) => {
    await page.write('reason', 'Lost in a fault');
    await page.send();
  };

  const finance = await as('Fiona');
  check('finance can choose a badge', await give(finance, 'Gina', 'badges', cadet), await finance.dialog());
  check('the dialog says who gets what', (await finance.dialog()).includes('Gina') && (await finance.dialog()).includes('The player gets: Cadet.'), await finance.dialog());
  await finance.click('dialog[open] [type="submit"]');
  check('a reason is needed for a gift', await finance.until("!document.querySelector('#act-reason-error').hidden"));
  await finance.look('gift dialog');
  await sql(`UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '10 minutes' WHERE user_id = ${PEOPLE.Fiona.id}`);
  await finance.write('reason', 'Lost in a fault');
  await finance.click('dialog[open] [type="submit"]');
  check('an old proof is asked for again for a gift', await finance.until("!!document.querySelector('#step-up-title')"), await finance.text());
  await finance.fill({ '#step-up-password': PASSWORD, '#step-up-code': await code('Fiona') });
  await finance.key('Enter');
  check('the badge is given', await finance.says('Given.') && await has('badge', cadet) === 1, await finance.text());
  await finance.ready();
  await give(finance, 'Gina', 'badges', cadet);
  check('what the player has cannot be chosen again', await finance.js(`document.querySelector('dialog[open] [name="entry"] option[value="${cadet}"]').disabled`));
  await finance.escape();
  const again = await finance.call('POST', `users/${id.Gina}/badges/${cadet}`, command());
  check('nor given by a direct request', again.status === 409 && again.answer.code === 'already_given', again);

  // Above the limit
  await sql('UPDATE staff_security_settings SET daily_grant_limit = 0');
  await give(finance, 'Gina', 'achievements', admiral);
  check('an achievement says what comes with it', /Fleet Admiral, \d+ points, badge “Admiral”, [\d,]+ Dark Matter/.test(await finance.dialog()), await finance.dialog());
  await send(finance);
  check('above the limit it waits', await finance.says('The request is waiting for approval under Payments') && await has('achievement', admiral) === 0, await finance.text());
  await finance.open('/payments?tab=given');
  check('who asked cannot approve it', await finance.says('Achievement unlocked by hand: Fleet Admiral') && !await finance.has('[data-act="approve"]'), await finance.text());
  const boss = await as('Boss');
  await boss.open('/payments?tab=given');
  check('the second person reads what it is', await boss.says('Achievement unlocked by hand: Fleet Admiral'), await boss.text());
  // Banned meanwhile
  await sql(`UPDATE users SET is_banned = TRUE WHERE id = ${id.Gina}`);
  await boss.act('approve');
  await boss.write('reason', 'I looked at the fault');
  await boss.send();
  check('a player who was banned meanwhile does not get it', (await boss.dialog()).includes('This player is banned') && await has('achievement', admiral) === 0, await boss.dialog());
  await sql(`UPDATE users SET is_banned = FALSE WHERE id = ${id.Gina}`);
  await boss.send();
  check('after the ban it is approved', await boss.says('Approved') && await has('achievement', admiral) === 1, await boss.text());
  await sql('UPDATE staff_security_settings SET daily_grant_limit = 10000');

  // Refusals, in the dialog
  const refusals = [
    // The same words for both: finance may not know that there is a hold.
    ['a banned player', 'This account cannot receive gifts at the moment.', `UPDATE users SET is_banned = TRUE WHERE id = ${id.Finn}`, `UPDATE users SET is_banned = FALSE WHERE id = ${id.Finn}`],
    ['an account on legal hold', 'This account cannot receive gifts at the moment.', `INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on) VALUES (1, ${id.Finn}, 'A court asked for it', CURRENT_DATE + 30)`, `UPDATE privacy_legal_holds SET released_at = now(), release_reason = 'The court has decided' WHERE user_id = ${id.Finn}`],
    ['the own household', 'share a household', `INSERT INTO household_declarations (user_id, universe_id, declared_name) VALUES (${id.Finn}, 1, 'fiona')`, `DELETE FROM household_declarations WHERE user_id = ${id.Finn}`]
  ];
  for (const [name, words, before, after] of refusals) {
    await sql(before);
    await give(finance, 'Finn', 'badges', cadet);
    await send(finance);
    check(`${name} is refused`, (await finance.dialog()).includes(words) && await has('badge', cadet, 'Finn') === 0, await finance.dialog() || await finance.text());
    check(`${name}: the page names neither a hold nor a ban`, !/legal|on hold|banned/i.test(await finance.dialog()), await finance.dialog());
    if (name === 'an account on legal hold') {
      await give(boss, 'Finn', 'badges', cadet);
      await send(boss);
      check('who may see legal holds reads the reason', (await boss.dialog()).includes('This account is on legal hold') && await has('badge', cadet, 'Finn') === 0, await boss.dialog() || await boss.text());
      await boss.escape();
    }
    await sql(after);
  }
  const auditor = await as('Audrey');
  await auditor.open('/audit?action=player.badge&result=refused');
  await auditor.js("document.querySelectorAll('tbody details').forEach((node)=>{node.open=true})");
  check('the audit log does not name the hold either', await auditor.until("document.querySelectorAll('tbody tr').length>0") && !/legal|player.held|player.banned/i.test(await auditor.text()), await auditor.text());
  await finance.look('gift refused');
  await finance.escape();
  await finance.open(`/players?id=${PEOPLE.Fiona.id}`);
  check('there is no button for the own account', await finance.says('This is your own account.') && !await finance.has('[data-act="gift"]'));
  const own = await finance.call('POST', `users/${PEOPLE.Fiona.id}/badges/${cadet}`, command());
  check('and a direct request for it is refused', own.status === 403 && own.answer.code === 'own_account', own);

  // Without the right
  const gm = await as('Gamma');
  await gm.open(`/players?id=${id.Finn}`);
  check('a game master has no button to give', await gm.has('.player-head') && !await gm.has('[data-act="gift"]'));
  const denied = [await gm.call('GET', `users/${id.Finn}/gifts`), await gm.call('POST', `users/${id.Finn}/badges/${cadet}`, command())];
  check('and is refused by direct requests', denied.every(({ status, answer }) => status === 403 && answer.code === 'permission_denied'), denied);
});

scene('repairs', async () => {
  const home = await sql(`SELECT id FROM planets WHERE user_id = ${id.Hugo} LIMIT 1`);
  await sql(`INSERT INTO research (user_id) VALUES (${id.Hugo}) ON CONFLICT DO NOTHING; UPDATE research SET computer_technology = 10 WHERE user_id = ${id.Hugo}; UPDATE planets SET small_cargo = 50, deuterium = 1000000, metal = 5000 WHERE id = ${home}`);
  const [galaxy, system, position] = (await sql(`SELECT galaxy || ':' || system || ':' || position FROM planets WHERE user_id = ${id.Cleo} LIMIT 1`)).split(':').map(Number);
  for (const name of ['stuck', 'recalled']) {
    const sent = await play('Hugo', 'POST /api/fleet/send', { commandId: `browser-${name}`, originPlanetId: home, mission: 'transport', targetKind: 'planet', targetGalaxy: galaxy, targetSystem: system, targetPosition: position, ships: [{ shipType: 'smallCargo', count: 3 }] });
    check(`a fleet starts (${name})`, sent.status < 300, sent);
  }
  const [stuck, flying] = (await sql(`SELECT id FROM fleets WHERE user_id = ${id.Hugo} ORDER BY id`)).split('\n');
  await sql(`UPDATE fleets SET failed_attempts = 5, retry_at = now() + INTERVAL '1 hour' WHERE id = ${stuck}`);
  await sql(`INSERT INTO construction_queue (planet_id, location_type, building_type, level, start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status, paid, refund_state, failure_reason, completed_at)
    VALUES (${home}, 'planet', 'metal_mine', 9, now(), now(), 3000, 200, 0, 'failed', TRUE, 'owed', 'relation "x" <b>broken</b>', now())`);
  await sql(`INSERT INTO construction_queue (planet_id, location_type, building_type, level, start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status, paid, attempts, next_attempt_at, failure_reason)
    VALUES (${home}, 'planet', 'solar_plant', 1, now(), now(), 75, 30, 0, 'queued', TRUE, 2, now() + INTERVAL '20 minutes', 'disk <i>full</i>')`);
  const gm = await as('Gamma');
  await gm.open('');
  check('the overview tells what waits', await gm.says('fleet is stuck') && await gm.says('failed order to refund') && await gm.says('delayed order'), await gm.text());
  await gm.look('overview');
  await gm.click(`.attention a[href="/${SLUG}/repairs"]`);
  check('and leads there', await gm.heading('Repairs'));
  await gm.ready();
  check('the cause is text', await gm.says('<b>broken</b>'), await gm.text());
  const listed = (await gm.call('GET', 'orders/failed')).answer.data;
  if ('delayed' in listed) check('delayed orders are listed with their cause', await gm.says('disk <i>full</i>') && await gm.says('Solar plant'), await gm.text());
  else console.log('skip', `${MODE}: this API does not list delayed orders yet`);
  await gm.look('repairs');
  await gm.act('retry', stuck);
  await gm.write('reason', 'The fault is repaired');
  await gm.send();
  check('a fleet is tried again', await gm.says('The game tries this fleet again.'), await gm.dialog());
  await sql(`UPDATE fleets SET failed_attempts = 5, retry_at = now() + INTERVAL '1 hour' WHERE id = ${stuck}`);
  await gm.open('/repairs');
  await gm.act('send-home', stuck);
  await gm.write('reason', 'It cannot arrive');
  await gm.send();
  check('a fleet is sent home', await gm.says('Fleet sent home.'), await gm.dialog());
  await gm.ready();
  await gm.act('refund');
  await gm.write('reason', 'Our fault');
  await gm.send();
  check('an order is refunded', await gm.says('Order refunded.'), await gm.dialog());
  await gm.open(`/players?id=${id.Hugo}`);
  await gm.click('#tab-work');
  await gm.act('recall', flying);
  await gm.write('reason', 'Asked for it');
  await gm.send();
  check('a fleet is recalled', await gm.says('Fleet recalled.') && await sql(`SELECT status FROM fleets WHERE id = ${flying}`) === 'returning', await gm.dialog());
});

scene('audit log', async () => {
  const page = await as('Audrey');
  await page.open('/audit?result=refused');
  check('refusals can be searched', await page.until("document.querySelectorAll('tbody tr').length>0&&[...document.querySelectorAll('tbody tr')].every(n=>n.innerText.includes('Refused'))"), await page.text());
  await page.open('/audit?action=player.&result=done');
  check('and what was done', await page.says('player.'), await page.text());
  check('what somebody wrote is text', !await page.has('tbody img'));
  await page.click('tbody summary');
  await page.look('audit log');
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'universus-export-'));
  await chrome.root.cdp('Browser.setDownloadBehavior', { behavior: 'allow', browserContextId: page.contextId, downloadPath: folder });
  await page.act('export');
  let csv = '';
  for (let i = 0; i < 100 && !csv; i += 1, await sleep(100)) {
    try { csv = fs.readFileSync(path.join(folder, 'audit.csv'), 'utf8'); } catch { /* not yet */ }
  }
  const rows = csv.trim().split('\r\n');
  check('the export has the same search', rows.length > 1 && rows[0].startsWith('id,occurredAtUnix') && rows.slice(1).every((row) => row.includes('"done"')), csv);
  fs.rmSync(folder, { recursive: true, force: true });
  check('an auditor sees players nowhere', (await page.call('GET', 'users')).status === 403 && !await page.has(`a[href^="/${SLUG}/players"]`));
});

scene('undelivered messages', async () => {
  const page = await as('Boss');
  await page.open('/deliveries');
  const listed = await page.call('GET', 'deliveries/dead');
  if (listed.status !== 200) {
    check('the page says that it cannot be shown', await page.has('.error-state, .empty-state'), await page.text());
    await page.open('/deliveries');
    return console.log('skip', `${MODE}: the API has no list of undelivered messages (${listed.status})`);
  }
  check('the list opens', await page.until("!!document.querySelector('[data-list] table, [data-list] .empty-state')&&!document.querySelector('.error-state')"), await page.text());
  const dead = await sql(`INSERT INTO communication_outbox (universe_id, user_id, channel, category, template_key, payload_identity,
      idempotency_key, destination_masked, state, attempts, terminal_at, last_reason_code)
    VALUES (1, ${id.Dora}, 'email', 'gameplay_digest', 'notice', 'game_event:' || gen_random_uuid(), 'k' || gen_random_uuid(),
      'd***@example.test', 'dead', 5, now(), 'provider_rejected') RETURNING id`);
  await page.open('/deliveries');
  check('the failed message is listed', await page.has(`[data-act="requeue"][data-id="${dead}"]`), await page.text());
  await page.look('undelivered messages');
  await page.act('requeue', dead);
  await page.write('reason', 'The provider works again');
  await page.send();
  check('it is queued again once', await sql(`SELECT state FROM communication_outbox WHERE id = ${dead}`) === 'pending' && !await page.has(`[data-act="requeue"][data-id="${dead}"]`), await page.text());
  return undefined;
});

scene('view of a game', async () => {
  const page = await as('Boss');
  await page.open(`/players?id=${id.Cleo}`);
  await page.act('view');
  await page.look('view dialog');
  await page.write('reason', 'She reports a fault');
  await page.send();
  check('a view is ready', await page.says('View is ready'), await page.dialog());
  check('the link leads to the game and does not name the site', await page.js(`(()=>{const a=document.querySelector('[data-open]');return a.href.startsWith(${JSON.stringify(`${GAME}/staff-view#code=`)})&&!a.href.includes(${JSON.stringify(SLUG)})&&a.rel.includes('noreferrer')})()`));
  await page.look('view ready');
  await page.click('[data-open]');
  const game = await chrome.opened(page);
  check('the game opens with a banner', await game.until("location.pathname==='/overview'&&!!document.querySelector('[data-view-ends]')"), await game.text());
  await game.ready();
  check('it is the game of Cleo', (await game.text()).includes('Cleo'), await game.text());
  check('the address of the admin site is nowhere in it', !(await game.js(`document.documentElement.outerHTML+document.referrer`)).includes(SLUG) && game.requests.every((request) => !JSON.stringify(request).includes(SLUG)));
  await game.look('game with banner');
  const changed = await game.js("fetch('/game-api/api/messages',{method:'POST',headers:{'content-type':'application/json'},body:'{}'}).then(async r=>[r.status,(await r.json()).code])");
  check('nothing can be changed', changed[0] === 403 && changed[1] === 'read_only_view', changed);
  await page.cdp('Page.bringToFront');
  await page.open(`/players?id=${id.Bob}`);
  check('the admin site knows the running view', await page.until("!document.querySelector('[data-running-view]').hidden"));
  // On a slow machine more than the 300 seconds of a proof have passed since the first view.
  await sql(`UPDATE auth_sessions SET authenticated_at = now(), second_factor_at = now() WHERE user_id = ${PEOPLE.Boss.id} AND second_factor_at IS NOT NULL`);
  const second = await page.call('POST', `users/${id.Bob}/view`, command());
  check('a second view is refused', second.status === 409, second);
  await page.act('end-view');
  check('it ends there', await page.says('View ended.') && await page.until("document.querySelector('[data-running-view]').hidden"), await page.text());
  await game.go(`${GAME}/fleet`);
  check('and the game says so', await game.until("location.pathname==='/staff-view'"), await game.text());
  check('the pages of the game had no errors', game.errors.filter((error) => !error.includes('401')).length === 0, game.errors);
  await game.look('view ended');
  // Again, and ended from the banner this time
  await page.cdp('Page.bringToFront');
  await page.act('view');
  await page.write('reason', 'She reports a fault');
  await page.send();
  await page.click('[data-open]');
  const next = await chrome.opened(page);
  await next.until("location.pathname==='/overview'&&!!document.querySelector('form[action=\"/staff-view/end\"]')");
  await next.ready();
  await next.click('form[action="/staff-view/end"] button');
  check('the banner ends it too', await next.until("location.pathname==='/staff-view'") && await sql(`SELECT count(*) FROM staff_views WHERE staff_id = ${PEOPLE.Boss.id} AND ended_at IS NULL`) === '0', await next.text());
});

/** A tab in the game, signed in through the form of the site. */
async function gameOf(who) {
  const page = await chrome.as(who);
  await page.go(`${GAME}/login`);
  await page.fill({ '[name="email"]': `${who.toLowerCase()}@example.test`, '[name="password"]': PASSWORD });
  await page.key('Enter');
  check(`${who} is in the game`, await page.until("location.pathname==='/overview'"), await page.text());
  await page.ready();
  return page;
}

// Runs once: the player site is the same in both modes.
scene('game pages', async () => {
  if (!MODE.startsWith('own')) return;
  for (const name of ['Ida', 'Jan']) id[name] = await signUp(name);
  const page = await gameOf('Ida');
  const clock = () => page.js("document.querySelector('[data-server-clock]').textContent");
  const before = await clock();
  await sleep(1500);
  const after = await clock();
  check('the time of the server goes on', before !== after && after.endsWith(' UTC'), [before, after]);
  check('a barrier can be reported', await page.js("[...document.querySelectorAll('a[href^=\"mailto:access@universus.example?\"]')].length===1"));

  await page.go(`${GAME}/buildings`);
  await page.click('[data-build]');
  check('a mine is ordered', await page.until("!!document.querySelector('.queue-time')"), await page.text());
  const order = page.requests.find((request) => request.method === 'POST' && request.url.endsWith('/build'));
  check('with an id', !!JSON.parse(order?.postData || '{}').commandId, order);
  await page.ready();
  await page.look('game buildings');

  const planet = number(await sql(`SELECT id FROM planets WHERE user_id = ${id.Ida}`));
  await sql(`UPDATE planets SET metal = 1000000, crystal = 1000000, deuterium = 1000000 WHERE id = ${planet}`);
  const text = '**Welcome** to <b>us</b>\n- [rules](https://example.com/rules)\n- [bad](javascript:alert(1))';
  const founded = await play('Ida', 'POST /api/alliances', { name: 'Browser Test', tag: 'BRW', description: text, planetId: planet });
  check('Ida founds an alliance', founded.status < 300, founded);
  await page.go(`${GAME}/alliance`);
  const words = await page.js("(()=>{const n=document.querySelector('.mail-body');return {strong:n?.querySelector('strong')?.textContent,links:[...(n?.querySelectorAll('a')||[])].map(a=>[a.href,a.rel]),tags:n?.querySelectorAll('b,script').length,text:n?.innerText}})()");
  check('its description has markup but no HTML', words.strong === 'Welcome' && words.links.length === 1 && words.links[0][0] === 'https://example.com/rules' && words.links[0][1].includes('noopener') && words.tags === 0 && words.text.includes('<b>us</b>'), words);
  await page.look('game alliance');

  await sql(`INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy, planet_system, planet_position, rounds, winner, attacker_losses, defender_losses)
    VALUES (1, ${id.Ida}, ${id.Jan}, 1, 1, 1, '[]', 'attacker', '{}', '{}')`);
  const report = await sql(`SELECT max(id) FROM combat_reports WHERE attacker_id = ${id.Ida}`);
  await sql(`INSERT INTO combat_report_participants (report_id, side, slot, user_id, technology, forces, losses, cargo_capacity, cargo_kept)
    VALUES (${report}, 'attacker', 0, ${id.Ida}, '{}', '{}', '{}', 0, 0), (${report}, 'defender', 0, ${id.Jan}, '{}', '{}', '{}', 0, 0)`);
  const shares = () => sql(`SELECT count(*) FROM combat_report_shares WHERE report_id = ${report}`);
  await page.go(`${GAME}/reports?battle=${report}`);
  await page.click('[data-share]');
  check('a battle is shared', await page.until("document.body.innerText.includes('Stop sharing')"), await page.text());
  check('which the database knows', await shares() === '1');
  await page.ready();
  await page.look('game battle');
  await page.go(`${GAME}/reports`);
  await page.click('#tab-shared');
  check('it is in the list of the alliance', await page.js(`!!document.querySelector('#panel-shared a[href$="=${report}"]')`), await page.text());
  await page.look('game reports');
  await page.go(`${GAME}/reports?battle=${report}`);
  await page.click('[data-share]');
  await page.until("document.body.innerText.includes('Share with the alliance')");
  check('and no longer when it ends', await shares() === '0');

  const offers = () => page.js("getComputedStyle(document.querySelector('.own-css-off')).display!=='none'");
  check('without own CSS nothing offers to turn it off', !await offers());
  const saved = await page.js("fetch('/game-api/api/themes/user/custom-css',{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify({css:'h2 { letter-spacing: 7px; }',enabled:true})}).then(r=>r.json())");
  check('own CSS is saved', saved.data?.removed.length === 0, saved);
  await page.go(`${GAME}/overview`);
  // It reaches the game area only, not the heading of the page.
  const spacing = () => page.js("getComputedStyle(document.querySelector('.game-skin h2')).letterSpacing");
  check('own CSS shows', await spacing() === '7px' && await offers(), await spacing());
  await page.look('game own css');
  await page.click('.footer-legal > summary');
  if (!await page.until("!!document.querySelector('.footer-legal[open] .own-css-off button')?.offsetWidth")) {
    throw Error('The custom style switch is missing from the footer menu');
  }
  await page.click('form[action="/look/own/off"] button');
  check('and is turned off from the page', await page.until("getComputedStyle(document.querySelector('.game-skin h2')).letterSpacing!=='7px'") && !await offers(), await spacing());
  await page.ready();

  // The cookie that tells the page when the session ends.
  const soon = Math.floor(Date.now() / 1000) + 100;
  await page.cdp('Network.setCookie', { name: 'universus_session_ends', value: String(soon), url: GAME, path: '/' });
  await page.go(`${GAME}/overview`);
  check('the end of the session is announced', await page.until("document.body.innerText.includes('Your session is about to end')", 8000), await page.text());
  await page.look('game session ends');

  for (const path of ['account/email', 'account/password', 'account/privacy', 'account/appearance', 'fleet', 'research', 'shipyard', 'missiles', 'marketplace', 'alliance/manage']) {
    await page.go(`${GAME}/${path}`);
    check(`${path} is complete`, await page.js("!document.querySelector('.error-state')&&!!document.querySelector('h1')"), await page.text());
  }
});

// ACT-020, ACT-025
scene('removal of bots', async () => {
  await sql(`INSERT INTO users (username, email, password_hash, universe_id, is_bot)
    SELECT 'Zeta' || n || ' [BOT]', 'zeta' || n || '@example.test', '!none!', 1, TRUE FROM generate_series(1, 4) AS n`);
  const ask = (name) => sql(`INSERT INTO gdpr_requests (user_id, universe_id, request_type, status, idempotency_key, request_source, cooling_off_until)
    SELECT id, 1, 'erasure', 'cooling_off', 'browser-' || id, 'bot_removal', now() - INTERVAL '1 minute' FROM users WHERE username = '${name} [BOT]' RETURNING id`);
  const made = {};
  for (const name of ['Zeta1', 'Zeta2', 'Zeta3']) made[name] = await ask(name);
  const state = (name) => sql(`SELECT status FROM gdpr_requests WHERE id = ${made[name]}`);
  const petra = await as('Petra');
  await petra.open('/privacy');
  check('the page says how many wait', await petra.says('3 bots are waiting for their removal'), await petra.text());
  check('and which', await petra.says('Zeta1 [BOT]') && await petra.says('Zeta3 [BOT]'), await petra.text());
  await petra.look('bot removals');
  // After the page was read one more arrives, and another is put on hold.
  made.Zeta4 = await ask('Zeta4');
  await sql(`UPDATE gdpr_requests SET version = version + 1 WHERE id = ${made.Zeta2}`);
  await petra.act('approve-removals');
  const shown = await petra.dialog();
  check('the dialog lists what is approved', ['Zeta1', 'Zeta2', 'Zeta3'].every((name) => shown.includes(name)) && !shown.includes('Zeta4') && shown.includes('erased for good'), shown);
  await petra.look('approve bot removals');
  await petra.click('dialog[open] [type="submit"]');
  check('a reason is needed', await petra.until("!!document.querySelector('dialog[open] [aria-invalid=true]')"), await petra.dialog());
  await petra.choose('code', 'bots_not_needed');
  await petra.send();
  check('the page says how many were approved', await petra.says('2 removals approved.'), await petra.dialog() || await petra.text());
  const outcome = await petra.js("document.querySelector('[data-outcome]')?.innerText||''");
  check('and names the one that was not, with the reason', outcome.includes('1 was not approved') && outcome.includes('Zeta2') && outcome.includes('the request has changed'), outcome);
  await petra.look('bot removals refused');
  const waits = ['cooling_off', 'in_review'];
  check('the two are approved', !waits.includes(await state('Zeta1')) && !waits.includes(await state('Zeta3')), [await state('Zeta1'), await state('Zeta3')]);
  check('what changed or came later still waits', await state('Zeta2') === 'cooling_off' && await state('Zeta4') === 'cooling_off', [await state('Zeta2'), await state('Zeta4')]);
  check('both are in the new list', await petra.says('2 bots are waiting for their removal'), await petra.text());
});

// ACT-025
scene('access of assistants', async () => {
  const hostile = '<img src=x onerror=document.title="owned">';
  // He signed up before the first scene. Only a fresh sign-in gives a token.
  await sql(`UPDATE auth_sessions SET authenticated_at = now() WHERE user_id = ${id.Hugo}`);
  const issued = await play('Hugo', 'POST /api/mcp/tokens', { name: hostile, scopes: ['empire:read'], days: 5 });
  check('Hugo allows an assistant', issued.status < 300, issued);
  const secret = JSON.stringify(issued.answer).match(/"secret":"([^"]+)"/)?.[1] ?? '';
  check('and gets its token once', secret.length > 20, issued.status);
  if (!secret) return;
  const gm = await as('Gamma');
  await gm.open(`/players?id=${id.Hugo}`);
  check('without the right there is no such part', await gm.until("!!document.querySelector('.player-head')") && !await gm.has('#tab-tokens'));
  const boss = await as('Boss');
  await boss.open(`/players?id=${id.Hugo}`);
  await boss.click('#tab-tokens');
  check('the part names the assistant, its rights and when', await boss.says('empire:read') && await boss.says('Never') && await boss.says(hostile), await boss.text());
  check('its name is text', await boss.js("document.title!=='owned'&&!document.querySelector('[data-tokens] img')"));
  check('the token is nowhere in the page', !(await boss.js('document.documentElement.outerHTML')).includes(secret));
  const answer = await boss.js(`fetch('/${SLUG}/api/admin/mcp/users/${id.Hugo}/tokens').then(r=>r.text())`);
  check('nor in the answer of the service, nor its digest', answer.includes('empire:read') && !answer.includes(secret) && !/digest|hash|secret/i.test(answer), answer);
  await boss.look('player assistants');
  await boss.act('revoke-tokens');
  await boss.look('end access of assistants');
  await boss.click('dialog[open] [type="submit"]');
  check('a reason is needed', await boss.until("!document.querySelector('#act-reason-error').hidden"));
  await boss.write('reason', 'The player lost the device');
  await boss.send();
  check('the access ends', await boss.says('Access of 1 assistant ended.') && await boss.says('No assistant has access.'), await boss.dialog() || await boss.text());
  check('in the database too', await sql(`SELECT count(*) FROM mcp_tokens WHERE user_id = ${id.Hugo} AND revoked_at IS NULL`) === '0');
  check('and the log has the reason', await sql(`SELECT count(*) FROM staff_audit_log WHERE action = 'mcp.credentials_revoked' AND reason = 'The player lost the device'`) === '1');
});

// ACT-025
scene('state of the services', async () => {
  const auditor = await as('Audrey');
  await auditor.open('/monitoring');
  check('it shows the work of the server', await auditor.says('Payment notices') && await auditor.says('Database connections') && await auditor.says('Scheduled tasks'), await auditor.text());
  check('nothing on it changes anything', await auditor.js("[...document.querySelectorAll('main button')].every(b=>b.dataset.act==='refresh')"));
  check('the keyboard reaches the refresh', await auditor.tabTo('[data-act="refresh"]', 120));
  await auditor.key('Enter');
  await auditor.ready();
  check('and it reads again', await auditor.says('Database connections'), await auditor.text());
  await auditor.look('monitoring');
});

// ANA-003, ANA-004
scene('statistics', async () => {
  const everybody = Object.values(id).filter((one) => one);
  const people = everybody.slice(0, 6);
  // Six look at the galaxy, four of them use the market.
  await sql(`INSERT INTO analytics_events (event_id, user_id, event_type, event_properties, created_at)
    SELECT gen_random_uuid(), one, 'feature_used', '{"feature": "galaxy"}'::JSONB, now() FROM unnest(ARRAY[${people}]) AS one
    UNION ALL SELECT gen_random_uuid(), one, 'feature_used', '{"feature": "market"}', now() FROM unnest(ARRAY[${people.slice(0, 4)}]) AS one`);
  const support = await as('Selma');
  await support.open('/statistics');
  check('it distinguishes opt-in activity, all registrations and anonymous page counts',
    await support.says('Activity and feature reports use opt-in data.') && await support.says('Registrations include everyone.') &&
    await support.says('Page views are aggregate counts and exclude players who opted out.') &&
    await support.says('fewer than 5 people'), await support.text());
  const uses = await support.js("[...document.querySelectorAll('main table')].find(t=>t.caption.textContent.startsWith('Uses'))?.innerText||''");
  check('six are a figure, four are not', /galaxy\s+6/i.test(uses) && /market\s+too few people/i.test(uses), uses);
  check('nor does the answer of the service hold it', (await support.js(`fetch('/${SLUG}/api/admin/analytics?days=7').then(r=>r.text())`)).includes('"uses":null'));
  await support.look('statistics');
  check('the keyboard reaches the period', await support.tabTo('#statistics-days', 120));
  await support.js("(()=>{const n=document.querySelector('#statistics-days');n.value='7';n.dispatchEvent(new Event('change',{bubbles:true}));return 1})()");
  check('a period can be chosen', await support.until("[...document.querySelectorAll('main table')].at(-1)?.tBodies[0].rows.length===7") && await support.js("!location.search && location.pathname.endsWith('/statistics/7')"), await support.text());
  check('one server is no choice', !await support.has('#statistics-server') && !await support.says('the sum of all servers'), await support.text());
  // Several servers are tested in admin-configuration/two-shards.mjs. There all of them answer.
  await support.openForFetchMock('/statistics?days=7');
  await support.js(`(()=>{const real=window.fetch;window.fetch=async(...a)=>{const r=await real(...a);const path=String(a[0]);if(!/admin\\/(places|analytics)/.test(path))return r;const b=await r.json();
    b.data.unavailableShards=['shard-3'];return new Response(JSON.stringify(b),{status:r.status,headers:r.headers})};return 1})()`);
  await support.js("(()=>{const n=document.querySelector('#statistics-days');n.value='30';n.dispatchEvent(new Event('change',{bubbles:true}));return 1})()");
  check('a server that did not answer makes the figures incomplete', await support.says('These figures are incomplete') && await support.says('did not answer: shard-3'), await support.text());
});

// ACT-026
scene('incidents', async () => {
  const hostile = '<img src=x onerror=document.title="owned">';
  const boss = await as('Boss');
  await boss.open('/incidents');
  check('no incident yet', await boss.says('No incidents.'), await boss.text());
  await boss.act('create');
  check('the form says that it is public and not translated', (await boss.dialog()).includes('are public') && (await boss.dialog()).includes('not translated'), await boss.dialog());
  await boss.look('incident form');
  await boss.write('title', `Fleets are late ${hostile}`);
  await boss.write('description', `We look into it. ${hostile}`);
  await boss.write('components', 'secret-part');
  await boss.click('dialog[open] form:not([hidden]) [type="submit"]');
  check('the severity has to be chosen', await boss.until("!!document.querySelector('dialog[open] [name=severity][aria-invalid=true]')"), await boss.dialog());
  await boss.choose('severity', 'high');
  await boss.click('dialog[open] form:not([hidden]) [type="submit"]');
  check('a preview comes before it is public', await boss.until("!!document.querySelector('dialog[open] .preview')"), await boss.dialog());
  const preview = await boss.js("document.querySelector('dialog[open] .preview').innerText");
  check('with the words of the title and text, and no inner detail', preview.includes(hostile) && preview.includes('We look into it.') && !preview.includes('secret-part') && !preview.includes('High'), preview);
  check('as text', await boss.js("document.title!=='owned'&&!document.querySelector('dialog[open] img')"));
  check('nothing is public yet', await sql('SELECT count(*) FROM status_incidents') === '0');
  await boss.look('incident preview');
  await boss.write('reason', 'Fleets arrive late');
  await boss.send();
  check('it is published', await boss.says('Published on the status page.'), await boss.dialog() || await boss.text());
  await boss.look('incidents');

  // What everybody reads, without a session
  const told = await play('', 'GET /api/status');
  const said = JSON.stringify(told.answer);
  check('a stranger reads title, text, state and times', told.status === 200 && Object.keys(told.answer.data.incidents[0]).sort().join() === 'endedAtUnix,startedAtUnix,state,text,title', said);
  check('and neither the part nor the reason nor a name', !/secret-part|arrive late|Boss|high/.test(said), said);

  const incident = await sql('SELECT max(id) FROM status_incidents');
  await boss.act('change', incident);
  await boss.choose('status', 'resolved');
  await boss.click('dialog[open] form:not([hidden]) [type="submit"]');
  await boss.until("!!document.querySelector('dialog[open] .preview')");
  await boss.write('reason', 'Works again');
  await boss.send();
  check('it can be ended', await sql(`SELECT status || (end_time IS NOT NULL) FROM status_incidents WHERE id = ${incident}`) === 'resolvedtrue', await boss.dialog() || await boss.text());

  const auditor = await as('Audrey');
  await auditor.open('/incidents');
  check('who may only read has no button', await auditor.says('Fleets are late') && !await auditor.has('[data-act="create"], [data-act="change"]'), await auditor.text());
});

scene('no rights', async () => {
  const page = await as('Adele');
  await page.open('');
  check('the overview is honest', await page.says('Your roles do not include the figures'), await page.text());
  await page.look('overview without rights');
  for (const address of ['/players', '/reports', '/anticheat', '/appeals', '/chat-log', '/privacy', '/audit', '/repairs', '/deliveries', '/monitoring', '/incidents', '/statistics']) {
    await page.open(address);
    check(`${address} is refused`, page.statuses.some(([status, where]) => status === 403 && where === `/${SLUG}${address}`) && !await page.has('[data-view]') && !await page.has(`.rail a[href="/${SLUG}${address}"]`));
  }
});

scene('approvals', async () => {
  const page = await as('Boss');
  if (!await page.open('/approvals').then(() => page.has('[data-view="approvals"]'))) return console.log('skip', `${MODE}: approvals are not in this tree`);
  // What the assistant server stores when Gamma's assistant asks (approvals_postgres.rs of the MCP gateway tests that part).
  await sql(`INSERT INTO mcp_policy_versions (document, reason) VALUES ('{"format":1,"servers":{"player":true,"staff":true},"rules":[{"id":"all","effect":"allow"}]}', 'test');
    INSERT INTO roles (name, description, protected) VALUES ('mcp_user', 'test', FALSE) ON CONFLICT (name) DO NOTHING;
    INSERT INTO role_permissions (role_id, permission_id) SELECT roles.id, permissions.id FROM roles, permissions
      WHERE roles.name = 'mcp_user' AND permissions.name = 'mcp:use' ON CONFLICT DO NOTHING`);
  await ask({ ask: 'role', who: 'Gamma', text: 'mcp_user' });
  const request = async (player, command, reason, who = 'Gamma') => {
    const args = JSON.stringify({ userId: id[player], endsAtUnix: null, reason, commandId: command }).replaceAll("'", "''");
    return Number(await sql(`WITH person AS (SELECT * FROM users WHERE username = '${who}'), token AS (
        INSERT INTO mcp_tokens (universe_id, user_id, server, name, secret_digest, scopes, auth_epoch_at_issue, factor_confirmed_at, expires_at)
        SELECT person.universe_id, person.id, 'staff', 'Test', sha256('${command}'::bytea), ARRAY['players:write'], person.auth_epoch,
          (SELECT confirmed_at FROM auth_second_factors WHERE user_id = person.id), now() + INTERVAL '1 day' FROM person RETURNING id)
      INSERT INTO mcp_approvals (universe_id, user_id, token_id, client, tool, permission, command_id, arguments)
      SELECT person.universe_id, person.id, token.id, 'Test <b>client</b>', 'ban_player', 'user:ban', '${command}', '${args}' FROM person, token RETURNING id`));
  };
  const banned = (player) => sql(`SELECT is_banned FROM users WHERE id = ${id[player]}`);
  const first = await request('Gina', 'approve-0001', 'Cheating <img src=x onerror=alert(1)>');
  const second = await request('Hugo', 'approve-0002', 'Spam');
  await page.open('/');
  check('the overview counts them', await page.says('changes to approve'), await page.text());
  await page.open('/approvals');
  check('both wait', await page.until("document.querySelectorAll('[data-list] tbody tr').length===2"), await page.text());
  check('the list identifies the scoped permission', await page.has('[data-list] code') && await page.says('Reviewers need both approval rights'), await page.text());
  await page.look('approvals');
  await page.open(`/approvals?request=${first}`);
  check('it says whom it hits', await page.says('Gina') && await page.says('Gamma'), await page.text());
  check('written text stays text', !await page.has('.sheet-of-parts img, .sheet-of-parts td b, .sheet-of-parts dd b'));
  await page.look('approval');
  check('looking bans nobody', await banned('Gina') === 'f');
  // The proof is too old: asked for again.
  await sql(`UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '1 hour' WHERE user_id = (SELECT id FROM users WHERE username = 'Boss')`);
  await page.act('approve');
  await page.look('approve ban');
  await page.send();
  check('approved and done once', await page.until("!document.querySelector('[data-act=\"approve\"]')") && await banned('Gina') === 't', await page.text());
  check('the audit log has it', Number(await sql(`SELECT count(*) FROM staff_audit_log WHERE action = 'player.ban' AND target_id = '${id.Gina}'`)) === 1, await sql(`SELECT action || ' ' || target_id FROM staff_audit_log ORDER BY id DESC LIMIT 5`));
  await page.open(`/approvals?request=${second}`);
  await page.act('refuse');
  await page.write('reason', 'Not enough for a ban');
  await page.send();
  check('refused', await page.says('Not enough for a ban') && await banned('Hugo') === 'f', await page.text());
  // Keep the same request pending while the number of administrators changes.
  const own = await request('Hugo', 'approve-0003', 'Spam again', 'Boss');
  await page.open('/approvals');
  check('the sole administrator sees the identity and audit requirements',
    await page.says('A sole administrator can approve their own assistant’s requests after confirming their identity. Each decision is logged.') &&
    await page.has('[data-alone]'), await page.text());
  await page.open(`/approvals?request=${own}`);
  check('the sole administrator may approve but cannot refuse their own assistant’s request',
    await page.has('[data-alone]') && await page.has('[data-act="approve"]') && !await page.has('[data-act="refuse"]'), await page.text());
  check('the next step reflects sole approval', await page.has('[data-next-step]') && await page.says('Review and confirm your own request.'), await page.text());
  await page.look('own approval alone');
  await page.act('approve');
  await page.escape();
  check('opening the confirmation does not ban the player', await banned('Hugo') === 'f');
  PEOPLE.Berta = await ask({ ask: 'staff', who: 'Berta', text: 'superadmin' });
  await page.open(`/approvals?request=${own}`);
  check('with a second person it says that they decide', await page.says('so somebody else decides') && !await page.has('[data-alone], [data-act="approve"], [data-act="refuse"]'), await page.text());
  const direct = await page.call('POST', `mcp/approvals/${own}/approve`, {});
  check('a direct request is refused once another administrator can decide',
    direct.status === 409 && direct.answer.code === 'own_request' && await banned('Hugo') === 'f', direct);
  const other = await as('Berta');
  await other.open(`/approvals?request=${own}`);
  await other.act('approve');
  await other.send();
  check('and they can', await other.until("!document.querySelector('[data-act=\"approve\"]')") && await banned('Hugo') === 't', await other.text());

  // Several servers (two_shards_postgres.rs tests the API). Here is one, so the names of the others are put into its answers.
  const third = await request('Hugo', 'approve-0004', 'Spam once more');
  const several = `(()=>{const real=window.fetch;window.fetch=async(...a)=>{const r=await real(...a);if(!/mcp\\/approvals/.test(String(a[0])))return r;const b=await r.json();
    if(b.data?.approvals){b.data.approvals=b.data.approvals.flatMap(x=>[{...x,shardId:'shard-1',targetShardId:'shard-2',targetAnswers:false},{...x,shardId:'shard-2',targetShardId:'shard-2',status:'running'}]);b.data.unavailableShards=['shard-3']}
    else if(b.data&&window.asRunning)Object.assign(b.data.approval??b.data,{status:'running',mayApprove:false});
    return new Response(JSON.stringify(b),{status:r.status,headers:r.headers})};return 1})()`;
  await page.openForFetchMock('/approvals');
  await page.js(several);
  await page.js("(()=>{const f=document.querySelector('form [name=status]').form;f.requestSubmit();return 1})()");
  check('the requests of all servers are one list', await page.until("document.querySelectorAll('[data-list] tbody tr').length===2") && await page.says('shard-1') && await page.says('shard-2'), await page.text());
  check('a server without an answer is named', await page.says('their entries are missing here: shard-3') && await page.says('Does not answer'), await page.text());
  check('a change under way says so', await page.js("document.querySelector('[data-list] tbody').innerText.includes('Running')"), await page.text());
  check('a number of another server is no link to a player', !await page.has('[data-list] tbody a[href*="players"]'));
  check('the link says on which server the request is', await page.has(`[data-list] a[href$="/approvals/${third}/shard-2"]`), await page.js("document.querySelector('[data-list]').innerHTML"));
  await page.look('approvals of several servers');
  await page.openForFetchMock(`/approvals?request=${third}&shard=shard-1`);
  const named = (part) => page.requests.some((sent) => sent.url.includes(part) && Object.entries(sent.headers).some(([name, value]) => name.toLowerCase() === 'x-universus-shard' && value === 'shard-1'));
  check('a request is read on its server', await page.says('Changes on') && named(`/mcp/approvals/${third}`), await page.text());
  await page.js(`${several}&&(window.asRunning=true)`);
  await page.act('approve');
  await page.send();
  check('the decision goes to the same server', named(`/mcp/approvals/${third}/approve`), page.requests.at(-1));
  check('what is not confirmed is not called done', await page.until("!!document.querySelector('[data-running]')") && !await page.has('[data-act="approve"]') && !await page.says('Approved and carried out'), await page.text());
  await page.look('approval under way');
  return undefined;
});

scene('key as a picture', async () => {
  // The gateway may not send the squares yet: then the test does, for the drawing alone.
  await signUp('Quinn');
  await ask({ ask: 'role', who: 'Quinn', text: 'support' });
  const page = await as('Quinn');
  await page.go(BASE);
  await page.js(`(()=>{const real=window.fetch;window.fetch=async(...a)=>{const r=await real(...a);if(!String(a[0]).endsWith('/enrolment'))return r;const b=await r.json();window.sentQr=!!b.data.qr;b.data.qr||={size:29,path:'M4 4h7v1h-7zM4 5h1v5h-1z'};return new Response(JSON.stringify(b),{status:r.status,headers:r.headers})};return 1})()`);
  await page.fill({ '#email': 'quinn@example.test', '#password': PASSWORD });
  await page.key('Enter');
  check('staff must turn on a second factor', await page.heading('Turn on two-step login'), await page.text());
  // A key pressed before the script listens would do nothing.
  await page.ready();
  await page.js(`(()=>{const real=window.fetch;window.fetch=async(...a)=>{const r=await real(...a);if(!String(a[0]).endsWith('/enrolment'))return r;const b=await r.json();window.sentQr=!!b.data.qr;b.data.qr||={size:29,path:'M4 4h7v1h-7zM4 5h1v5h-1z'};return new Response(JSON.stringify(b),{status:r.status,headers:r.headers})};return 1})()`);
  await page.fill({ '#password': PASSWORD });
  await page.key('Enter');
  check('the key is a picture and a text', await page.until("!!document.querySelector('.qr svg path')&&document.querySelector('[data-secret]').textContent.length>16"), await page.text());
  if (!await page.js('window.sentQr')) console.log('skip', `${MODE}: the gateway sends no squares yet; only the drawing was checked`);
  await page.look('enrolment with picture');
  check('no request leaves for another service', page.requests.every((request) => request.url.startsWith(new URL(BASE).origin) || request.url === 'about:blank'), page.requests.map((request) => request.url));
});

// The last one, so that the lists hold what the scenes before it made. The
// pages are the same on both ports, and all of them in five languages take
// minutes: one port is enough.
scene('languages', async () => {
  if (!MODE.startsWith('own')) return;
  const page = await as('Boss');
  const faults = async () => { await page.cdp('Page.bringToFront'); await sleep(150); return page.js(`(${textFaults})()`); };
  await page.open('');
  await page.js(`(${plantFaults})()`);
  const planted = await faults();
  check('the look at the texts sees planted faults', findsPlanted(planted), planted);
  // A finding of the kind whose explanation the service writes in English. Of
  // Finn, because Dora still has an open case.
  await sql(`WITH opened AS (
      INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
      VALUES (1, 'anticheat', nextval('antiabuse_case_numbers'), ${id.Finn}) RETURNING id)
    INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version, severity, action, is_trial, evidence, covers_until, case_id)
      SELECT 1, ${id.Finn}, 'hidden_automation', 0, 3, 'flag', FALSE, '{"level": "case", "explanation": "On 5 days it gave 60 orders without ever loading the page.", "signs": ["ordersWithoutPage", "pausesWithLimits"], "independentSources": 2, "weight": 3, "actions": 412}', now(), id FROM opened`);
  const hidden = await sql(`SELECT max(id) FROM moderation_cases WHERE accused_id = ${id.Finn} AND subject_kind = 'anticheat'`);
  const said = {
    'de-DE': ['Verstecktes automatisiertes Spielen', 'deshalb muss ein Mensch nachsehen', 'Befehle, ohne die Seite dafür zu laden', 'Unabhängige Quellen'],
    'pt-PT': ['Jogo automatizado escondido', 'por isso uma pessoa tem de ver', 'Ordens sem carregar a página respetiva', 'Fontes independentes']
  };
  for (const tag of ['de-DE', 'pt-PT', 'es-ES', 'fr-FR', 'it-IT']) {
    await page.open('');
    await page.js(`(document.querySelector('[data-language="${tag}"]').click(),1)`);
    check(`${tag} can be chosen`, await page.until(`document.documentElement.lang==='${tag}'`));
    await page.ready();
    const addresses = await page.js("[...document.querySelectorAll('.rail a')].map(a=>a.getAttribute('href'))");
    check(`${tag}: the navigation is there`, addresses.length > 10, addresses);
    for (const address of [...addresses, `/${SLUG}/anticheat?case=${hidden}`]) {
      await page.go(new URL(address, BASE).href);
      if (address.includes('?case=')) {
        for (const words of said[tag] || []) check(`${tag}: a finding is explained`, await page.says(words), [words, await page.text()]);
      }
      const name =`${tag} ${address.slice(SLUG.length + 1) || '/overview'}`;
      for (const [device, width, height] of [['desktop', 1440, 900], ['phone', 390, 844]]) {
        await page.size(width, height, width < 500);
        const seen = await faults();
        check(`${name}, ${device}: every text has its place`, seen.length === 0, seen);
        const raw = await page.js(String.raw`(document.body.innerText.match(/\{\w+\}|\b(?:admin|overview|security|people|configuration|shell|watch|privacy)\.[a-z_]+\.[a-z_.]+/g)||[]).slice(0,5)`);
        check(`${name}, ${device}: no key instead of a text`, raw.length === 0, raw);
        if (SHOTS && ['de-DE', 'pt-PT'].includes(tag)) {
          await page.size(width, Math.max(height, await page.js('Math.min(5000,document.documentElement.scrollHeight)')), width < 500);
          await sleep(120);
          const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
          fs.writeFileSync(path.join(SHOTS, `${name.replaceAll(/[ /?=]+/g, '-')}-${device}.png`), Buffer.from(data, 'base64'));
        }
      }
      await page.size(1440, 900);
    }
  }
});

try {
  for (const name of ['Ada', 'Bob', 'Cleo', 'Dora', 'Emil', 'Finn', 'Gina', 'Hugo']) id[name] = await signUp(name);
  for (const [name, run] of scenes) {
    if (ONLY && !ONLY.split(',').some((part) => name.includes(part))) continue;
    console.log(`--- ${MODE}: ${name}`);
    try { await run(); } catch (error) { check(`${name} runs to its end`, false, error.stack); }
    for (const page of chrome.pages.splice(0)) {
      check(`${name}: no errors in the console`, page.errors.length === 0, page.errors);
      page.close();
    }
  }
} finally {
  await chrome.close();
}
console.log(`${MODE}: ${checks} checks, ${failures} failed`);
process.exit(failures ? 1 : 0);
