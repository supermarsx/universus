// What the steps share: the people of the journey, their pages at both sites, the
// databases (only read) and the mail that arrived.
import { createHmac, randomUUID } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { CONTROL, SITE, ADMIN_SITE, SHARDS, sleep } from './stack.mjs';

const quoted = JSON.stringify;
export const REASON = 'Final journey';
const shorten = (value) => (typeof value === 'string' ? value : quoted(value) ?? '').replace(/\s+/g, ' ').slice(0, 700);

export class World {
  constructor(stack, saved) {
    this.stack = stack;
    this.saved = saved || { passed: [], people: {}, facts: {} };
    this.pages = new Map();
    this.begin();
  }

  /** Where the imitated advertising network is, as browser.mjs maps it. */
  get adAddress() { return 'https://ads.example.test'; }
  get facts() { return this.saved.facts; }
  get people() { return this.saved.people; }
  save() { return this.saved; }

  // --- Proofs ---
  begin() { this.problems = []; this.notes = []; this.checks = 0; this.usable = false; }
  problem(text) { this.problems.push(text); console.log(`         FAILED ${text}`); }
  check(what, ok, found = '') {
    this.checks += 1;
    if (!ok) this.problem(`${what}${found === '' ? '' : `; found ${shorten(found)}`}`);
    return Boolean(ok);
  }
  /** Something that cannot be reached without cheating, and why. */
  note(text) { this.notes.push(text); }
  /** Asks until the answer is right; fails with the last answer. */
  async soon(what, ask, right = Boolean, ms = 30_000, pause = 400) {
    let answer;
    for (const end = Date.now() + ms; ;) {
      try { answer = await ask(); if (right(answer)) { this.checks += 1; return answer; } } catch (error) { answer = `error: ${error.message}`; }
      if (Date.now() > end) break;
      await sleep(pause);
    }
    this.check(what, false, answer);
    return undefined;
  }
  /** Like `soon`, for what the rest of the step needs. */
  async need(...words) {
    const before = this.problems.length;
    const answer = await this.soon(...words);
    if (this.problems.length > before) throw Error('the step cannot go on without that');
    return answer;
  }

  // --- Databases ---
  rows(shard, query) { return this.stack.rows(shard, query); }
  one(shard, query) { return this.stack.one(shard, query); }
  /** The answers of both game databases, by name. */
  async both(query) {
    const names = Object.keys(SHARDS);
    const answers = await Promise.all(names.map((name) => this.one(name, query)));
    return Object.fromEntries(names.map((name, index) => [name, answers[index]]));
  }
  /** Where a universe lives now, as the directory says. */
  shardOf(universe) { return this.one('shard-1', `SELECT shard_id FROM directory_universes WHERE universe_id = ${Number(universe)}`); }
  async homeOf(name) { return this.shardOf(this.people[name].universe); }
  /** Reads in the database where this person plays. */
  async ofPerson(name, query) { return this.rows(await this.homeOf(name), query); }
  async planet(name, index = 0) { return (await this.ofPerson(name, `SELECT * FROM planets WHERE user_id = ${this.people[name].id} ORDER BY id`))[index]; }

  // --- Outside ---
  async outside(name, body) {
    const answer = await fetch(`${CONTROL}/${name}`, body === undefined ? {} : { method: 'POST', body });
    return answer.json();
  }
  /** Readable text of the mails to an address, the oldest first. */
  async mails(to, after = 0) {
    return (await this.outside(`mails?to=${encodeURIComponent(to)}&after=${after}`)).map((mail) => ({ ...mail, text: readable(mail.raw) }));
  }
  mail(to, pattern, after = 0, ms = 40_000) {
    return this.need(`a mail to ${to} with ${pattern}`, async () => (await this.mails(to, after)).find(({ text }) => pattern.test(text)), Boolean, ms);
  }

  // --- People ---
  invent(name, more = {}) {
    this.people[name] = { name, email: `${name.toLowerCase()}@example.test`, password: 'Str0ng-Commander-Password', step: 0, ...more };
    return this.people[name];
  }

  /** The code of the authenticator app of this person. Each works once. */
  async code(name) {
    const person = this.people[name];
    const now = () => Math.floor(Date.now() / 30_000);
    // The server accepts the code before and after the present one too.
    const step = Math.max(person.step + 1, now() - 1);
    while (step > now() + 1) await sleep(500);
    person.step = step;
    return totp(person.secret, step);
  }

  /** A page at the game in a browser of its own, without signing in. */
  async visitor(name, which = '') {
    const key = `player ${name}${which && ` ${which}`}`;
    if (!this.pages.has(key)) this.pages.set(key, player(this, name, await this.browser.person()));
    return this.pages.get(key);
  }

  /** The page of a player at the game, signed in. */
  async player(name) {
    const page = await this.visitor(name);
    if (!page.signedIn) await page.signIn();
    return page;
  }

  /** Closes a page; its cookies are gone. */
  async forget(name, which = '') {
    const key = `player ${name}${which && ` ${which}`}`;
    await this.pages.get(key)?.close();
    this.pages.delete(key);
  }

  /** The page of a member of staff at the admin site, signed in. */
  async staff(name) {
    const key = `staff ${name}`;
    if (!this.pages.has(key)) this.pages.set(key, staff(this, name, await this.browser.person()));
    const page = this.pages.get(key);
    if (!page.signedIn) await page.signIn();
    return page;
  }

  /** Everybody has to sign in again. */
  signedOut() { for (const page of this.pages.values()) page.signedIn = false; }

  async pictures(directory) {
    fs.mkdirSync(directory, { recursive: true });
    for (const [name, page] of this.pages) {
      await page.picture(path.join(directory, `${name.replaceAll(' ', '-')}.png`)).catch(() => {});
      fs.writeFileSync(path.join(directory, `${name.replaceAll(' ', '-')}.txt`), `${await page.js('location.href').catch(() => '')}\n${await page.text().catch(String)}\n\n${page.answers.slice(-40).join('\n')}\n${page.errors.slice(-10).join('\n')}`);
    }
  }

  async close() { await this.browser?.close(); }
}

function totp(secret, step) {
  const bits = [...secret.replace(/[\s=]/g, '')].map((letter) => 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'.indexOf(letter).toString(2).padStart(5, '0')).join('');
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(step));
  const digest = createHmac('sha1', Buffer.from(bits.match(/.{8}/g).map((byte) => parseInt(byte, 2)))).update(counter).digest();
  return String((digest.readUInt32BE(digest[19] & 15) & 0x7fffffff) % 1e6).padStart(6, '0');
}

function readable(raw) {
  const part = (text) => {
    const cut = text.search(/\r?\n\r?\n/);
    if (cut < 0) return '';
    const head = text.slice(0, cut);
    const body = text.slice(cut).trimStart();
    const boundary = head.match(/boundary="?([^";\r\n]+)/i);
    if (boundary) return body.split(`--${boundary[1]}`).map(part).join('\n');
    if (/base64/i.test(head)) return Buffer.from(body, 'base64').toString('utf8');
    if (/quoted-printable/i.test(head)) return Buffer.from(body.replace(/=\r?\n/g, '').replace(/=([0-9A-F]{2})/gi, (_, byte) => String.fromCharCode(parseInt(byte, 16))), 'latin1').toString('utf8');
    return body;
  };
  return `${raw.split(/\r?\n\r?\n/)[0]}\n\n${part(raw)}`;
}
/** The first address in a mail whose path has `word`. */
export const linkIn = (text, word) => text.match(new RegExp(`https?://\\S*${word}\\S*`))[0].replace(/[>).,"]+$/, '');

// --- A player at the game ---
function player(world, name, page) {
  const me = world.people[name];
  Object.assign(page, {
    who: name,
    open: (address) => page.go(`${SITE}${address}`),
    async signIn() {
      await page.open('/login');
      await page.fill({ '#login-form [name=email]': me.email, '#login-form [name=password]': me.password });
      await page.submit('#login-form');
      if (me.secret) {
        await page.expect("document.querySelector('[data-step=code]')?.hidden===false", 'no question for the code of the app');
        await page.set('#login-form [name=code]', await world.code(name));
        await page.submit('#login-form');
      }
      await page.expect("location.pathname==='/overview'", `${name} cannot sign in`, 30_000);
      await page.ready();
      page.signedIn = true;
    },
    /** Gives password and code if the page asks who it is. */
    async prove() {
      if (!await page.has('#proof-title')) return false;
      if (await page.has('#proof-password')) await page.set('#proof-password', me.password);
      await page.submit('dialog:has(#proof-title) form');
      // The code is asked for once the password is right, if the account has one.
      if (await page.until("!!document.querySelector('[data-code]:not([hidden]) #proof-code')", 2000)) {
        await page.set('#proof-code', await world.code(name));
        await page.submit('dialog:has(#proof-title) form');
      }
      return page.until("!document.querySelector('#proof-title')");
    },
    /** Answers the question of the page whether to go on. */
    async agree() {
      await page.expect("!!document.querySelector('dialog[open] [data-confirm]')", 'no question');
      await page.click('dialog[open] [data-confirm]');
      await page.expect("!document.querySelector('dialog[open] [data-confirm]')", 'the question stays');
    },
    /** A request as the page sends it, for what nobody would click. */
    async ask(method, address, body) {
      return page.js(`fetch(${quoted(`/game-api${address}`)},{method:${quoted(method)},headers:{'content-type':'application/json'},body:${body === undefined ? 'undefined' : quoted(JSON.stringify(body))}}).then(async r=>{const text=await r.text();let v=null;try{v=JSON.parse(text)}catch{}return {status:r.status,data:v?.data,code:v?.code,text:text.slice(0,2000)}})`);
    },
    async get(address) {
      const answer = await page.ask('GET', address);
      if (answer.status !== 200) throw Error(`${address}: ${answer.status} ${answer.text}`);
      return answer.data;
    },
    /** Sends a fleet with the form. Resolves to its row in the database. */
    async fly({ mission, to, ships, cargo = {}, from, kind, speed, join }) {
      const search = new URLSearchParams(join ? { join } : { mission, to });
      if (from) search.set('from', from);
      if (kind) search.set('kind', kind);
      await page.open(`/fleet?${search}`);
      for (const [ship, count] of Object.entries(ships)) await page.set(`[data-ship=${ship}]`, count);
      for (const [resource, amount] of Object.entries(cargo)) await page.set(`#fleet-${resource}`, amount);
      if (speed) await page.set('#fleet-speed', speed);
      const newest = `SELECT id::text, status, mission_type, arrives_at, returns_at, extract(epoch FROM arrives_at - departed_at) AS seconds FROM fleets WHERE user_id = ${me.id} ORDER BY fleets.id DESC LIMIT 1`;
      const [before] = await world.ofPerson(name, newest);
      await page.expect("document.querySelector('#flight-plan')?.dataset.ready==='true'&&document.querySelector('#flight-plan').getAttribute('aria-busy')!=='true'", `the flight (${mission || 'join'}) cannot be planned`);
      await sleep(400);
      await page.expect("document.querySelector('#flight-plan')?.dataset.ready==='true'", 'the plan is gone again');
      await page.click('#fleet-form [type=submit]');
      const sent = await page.until(`document.body.innerText.includes('Fleet sent')||!!document.querySelector('.fleet-summary .form-feedback.is-error')`);
      const [after] = await world.ofPerson(name, newest);
      if (!sent || !after || after.id === before?.id) throw Error(`the fleet (${mission || 'join'}) does not leave: ${shorten(await page.text('.fleet-summary'))}`);
      return after;
    }
  });
  return page;
}

// --- A member of staff at the admin site ---
function staff(world, name, page) {
  const me = world.people[name];
  const own = (address) => `${world.facts.adminAddress}${address}`;
  Object.assign(page, {
    who: name,
    async open(address) {
      await page.go(own(address));
      // Staff who did nothing for a while have to say that it is still them.
      if (!page.signedIn || !await page.has('form[data-step-form=confirm]')) return;
      await page.set('form[data-step-form=confirm] [name=password]', me.password);
      await page.set('form[data-step-form=confirm] [name=code]', await world.code(name));
      await page.submit('form[data-step-form=confirm]');
      await page.expect("!document.querySelector('form[data-step-form=confirm]')", `${name} cannot go on`);
      await page.go(own(address));
    },
    async signIn() {
      await page.open('');
      await page.fill({ '#email': me.email, '#password': me.password });
      await page.submit('form[data-step-form=sign-in]');
      if (!me.secret) return page.enrol();
      await page.expect("document.querySelector('form[data-step-form=sign-in] [data-step=code]')?.hidden===false", 'no question for the code');
      await page.set('form[data-step-form=sign-in] [name=code]', await world.code(name));
      await page.submit('form[data-step-form=sign-in]');
      if (me.activation) await page.activate();
      await page.expect("document.querySelector('h1')?.textContent==='Overview'", `${name} does not get in`, 30_000);
      await page.ready();
      page.signedIn = true;
      return undefined;
    },
    /** The first sign-in: an authenticator app, and the code from the server. */
    async enrol() {
      await page.expect("document.querySelector('h1')?.textContent==='Turn on two-step login'", 'no way to turn on two-step login');
      await page.ready();
      await page.set('form[data-step-form=enrol] [name=password]', me.password);
      await page.submit('form[data-step-form=enrol]');
      await page.expect("document.querySelector('[data-step-form=enrol-code]')?.hidden===false&&!!document.querySelector('[data-secret]').textContent", 'no key for the app');
      me.secret = (await page.js("document.querySelector('[data-secret]').textContent")).replace(/\s/g, '');
      await page.set('[data-step-form=enrol-code] [name=code]', await world.code(name));
      await page.submit('[data-step-form=enrol-code]');
      await page.click('[data-recovery] [data-continue]');
      await page.activate();
      if (await page.until("document.querySelector('h1')?.textContent!=='Overview'&&!!document.querySelector('form[data-step-form=confirm]')", 3000)) {
        await page.set('form[data-step-form=confirm] [name=password]', me.password);
        await page.set('form[data-step-form=confirm] [name=code]', await world.code(name));
        await page.submit('form[data-step-form=confirm]');
      }
      await page.expect("document.querySelector('h1')?.textContent==='Overview'", `${name} does not get in`, 30_000);
      await page.ready();
      page.signedIn = true;
    },
    async activate() {
      await page.expect("document.querySelector('h1')?.textContent==='Approve your two-step login'", 'no question for the approval');
      await page.ready();
      await page.set('#activation', me.activation);
      await page.submit('form[data-step-form=approve]');
      await page.until("document.querySelector('h1')?.textContent!=='Approve your two-step login'");
      delete me.activation;
    },
    async prove() {
      if (!await page.has('#step-up-title')) return false;
      await page.set('#step-up-password', me.password);
      await page.set('#step-up-code', await world.code(name));
      await page.submit('dialog:has(#step-up-title) form');
      await page.expect("!document.querySelector('#step-up-title')", 'the proof is not taken');
      return true;
    },
    /** Opens a page, or one of its tabs. */
    async show(address, tab) {
      await page.open(`/${address}${tab ? `${address.includes('?') ? '&' : '?'}tab=${tab}` : ''}`);
      if (tab) await page.expect(`document.querySelector('#tab-${tab}')?.getAttribute('aria-selected')==='true'`, `the tab ${tab} does not open`);
      await page.ready();
    },
    /** Open the directory entry before using controls on a universe's own page. */
    async openUniverse(id) {
      await page.show('universes', 'list');
      await page.click(`main table a[data-universe="${Number(id)}"]`);
      await page.expect(`new URLSearchParams(location.search).get('id')===${quoted(String(id))} && !!document.querySelector('[data-universe-list]')`, `universe ${id} does not open`);
      await page.ready();
    },
    /** Presses the button of an action, in the open dialog, the open tab or the page. */
    async act(action, id) {
      const button = `[data-act="${action}"]${id === undefined ? '' : `[data-id="${id}"]`}`;
      const inside = await page.has(`dialog[open] ${button}`) ? 'dialog[open]' : 'main';
      const seen = `[...document.querySelectorAll(${quoted(`${inside} ${button}`)})].find(n=>n.getClientRects().length&&!n.disabled&&n.ariaDisabled!=='true')`;
      await page.expect(`!!(${seen})`, `no button ${button}`);
      await page.js(`(${seen}.setAttribute('data-e2e',''),1)`);
      await page.click('[data-e2e]');
      await page.js("(document.querySelector('[data-e2e]')?.removeAttribute('data-e2e'),1)").catch(() => {});
    },
    dialog: () => page.expect("!!document.querySelector('dialog[open]')", 'no dialog'),
    dialogText: () => page.text('dialog[open]'),
    /** Waits until a dialog is gone, and gives the proof that it asks for. */
    async done(what) {
      const over = "!document.querySelector('dialog[open]')||!!document.querySelector('#step-up-title')||!!document.querySelector('dialog[open] .form-feedback.is-error,dialog[open] [data-conflict]:not([hidden])')||[...document.querySelectorAll('dialog[open] .field-error')].some(n=>!n.hidden)";
      for (let round = 0; round < 3; round += 1) {
        await page.until(over, 30_000);
        if (!await page.prove()) break;
        await sleep(200);
      }
      await sleep(150);
      if (await page.has('dialog[open]')) {
        const text = shorten(await page.dialogText());
        await page.js("(document.querySelectorAll('dialog[open]').forEach(d=>d.close()),1)");
        throw Error(`refused: ${what}: ${text}; ${page.answers.filter((line) => /^[45]/.test(line)).slice(-2).join(', ')}`);
      }
      await page.ready();
    },
    /** One change from the pages about people: button, fields, reason, done. */
    async order(action, id, values = {}, reason = REASON) {
      await page.act(action, id);
      await page.dialog();
      for (const [field, value] of Object.entries(values)) await page.set(`dialog[open] [name="${field}"]`, value);
      if (reason && await page.has('dialog[open] [name=reason]')) await page.set('dialog[open] [name=reason]', reason);
      await page.submit('dialog[open] form');
      await page.done(`${action} ${id ?? ''}`);
    },
    /** Gifts and other changes on the page of a player, one after the other:
        ['resources'|'units'|'building', planet or moon, 'planet'|'moon', values]. */
    async give(player, changes) {
      await page.show(`players?id=${world.people[player].id}`);
      for (const [action, id, kind, values] of changes) {
        const button = `main [data-act="${action}"][data-id="${id}"][data-value="${kind}"]`;
        await page.expect(`!!document.querySelector(${quoted(button)})`, `no button ${button}`);
        await page.click(button);
        await page.dialog();
        for (const [field, value] of Object.entries(values)) await page.set(`dialog[open] [name="${field}"]`, value);
        // The level is there already, from an attempt before.
        if (values.level && await page.js(`Number(document.querySelector('dialog[open] [name=building]').selectedOptions[0].textContent.match(/\\((\\d+)\\)$/)[1])>=${values.level}`)) {
          await page.press('Cancel', 'dialog[open]');
          continue;
        }
        await page.set('dialog[open] [name=reason]', REASON);
        await page.submit('dialog[open] form');
        await page.done(`${action} for ${player}`);
        // The page loads the player again.
        await sleep(300);
        await page.ready();
      }
    },
    /** Changes a setting of the game, or gives the default back when no value is named. */
    async setting(key, value) {
      if (!page.categories) {
        // The global response already includes the settings from every topic.
        const { settings } = (await page.ask('GET', 'settings')).data;
        page.categories = Object.fromEntries(settings.map(({ key, category }) => [key, category]));
      }
      const category = page.categories[key];
      if (!category) throw Error(`no setting ${key} at the admin site`);
      const address = new URL(await page.js('location.href'));
      if (!address.pathname.endsWith('/settings') || address.search !== `?tab=${category}`) await page.show('settings', category);
      await page.expect("document.querySelector('#settings-scope')?.value===''", `expected global defaults for ${key}`);
      await page.change(value === undefined ? 'reset' : 'edit', key, value === undefined ? undefined : { value });
      await sleep(300);
      await page.ready();
    },
    /** One change from the pages about the game: button, fields, comparison, reason, done. */
    async change(action, id, values) {
      if (action) await page.act(action, id);
      await page.dialog();
      if (values) {
        for (const [field, value] of Object.entries(values)) await page.set(/^[#[]/.test(field) ? field : `#edit-${field}`, value);
        await page.submit('dialog[open] [data-edit]');
        // It is so already, from an attempt before. Steps prove the value themselves.
        if (await page.until("document.querySelector('dialog[open]')?.innerText.includes('You have not changed anything')", 400)) return page.press('Cancel', 'dialog[open]');
      }
      await page.expect("document.querySelector('dialog[open] [data-review]')?.hidden===false", `the change ${action} ${id ?? ''} is not taken`);
      const codes = await page.js("document.querySelector('#edit-reason').tagName==='SELECT'");
      await page.set('#edit-reason', codes ? 'policy_change' : REASON);
      await page.submit('dialog[open] [data-review]');
      await page.done(`${action} ${id ?? ''}`);
    },
    /** A request as the page sends it, for what nobody would click. */
    async ask(method, address, body, headers = {}) {
      const request = `fetch(${quoted(own(`/api/admin/${address}`))},{method:${quoted(method)},headers:${quoted({ 'content-type': 'application/json', ...headers })},body:${body === undefined ? 'undefined' : quoted(JSON.stringify(body))}}).then(async r=>{const text=await r.text();let v=null;try{v=JSON.parse(text)}catch{}return {status:r.status,data:v?.data,code:v?.code,text:text.slice(0,3000)}})`;
      let answer = await page.js(request);
      if (answer.code === 'step_up_required') {
        await page.proveNow();
        answer = await page.js(request);
      }
      return answer;
    },
    async proveNow() {
      const body = { password: me.password, code: await world.code(name) };
      await page.js(`fetch(${quoted(own('/api/auth/step-up'))},{method:'POST',headers:{'content-type':'application/json'},body:${quoted(JSON.stringify(body))}}).then(r=>r.status)`);
    },
    ticket: (body = {}) => ({ commandId: randomUUID(), reason: REASON, ...body })
  });
  return page;
}

export { sleep, SITE, ADMIN_SITE };
