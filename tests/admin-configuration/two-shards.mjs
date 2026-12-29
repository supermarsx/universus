// The admin site in a real browser with two databases. Everything that staff do
// here is about a universe on the second one, and about players, cases and
// requests that only the second one knows. The staff live on the first one.
//
//   cargo build --locked --bins
//   TWO_SHARDS=1 SCRIPT=admin-configuration/two-shards.mjs \
//     cargo run --locked -p app-admin-web --example admin-configuration
//
// Settings as for browser.mjs.
import { randomUUID } from 'node:crypto';
import {
  ADMIN, API, GAME, PASSWORD, RUN, browser, call, check, codeIn, counts, emailOf, enter, one, register, signIn, sleep, slug, sql, sqlOn, staffCommand, totp
} from './driver.mjs';

const ONLY = process.env.ONLY?.split(',');
const REASON = 'browser test';
const OPEN = '[role=tabpanel]:not([hidden])';
const there = (query) => sqlOn(2, query);
const oneThere = async (query) => (await there(query))[0]?.[0];

const chrome = await browser();
const base = `${ADMIN}/${await slug()}`;
/** Staff with a tab of their own profile, and what they do at the site. */
async function staff(name, universe, on) {
  const profile = await browser();
  const page = await profile.tab();
  const id = await register(name, universe, on);
  const secret = await enter(page, base, name, codeIn(await staffCommand('superadmin', name)));
  const quoted = JSON.stringify;
  const p = {
    id, profile,
    /** Password and code, when the site asks for them. */
    async prove() {
      if (!await page.js("!!document.querySelector('#step-up-title')")) return false;
      // The site asks only after a 403 that says so. That one was no refusal.
      const asked = page.statuses.findLastIndex(([status]) => status === 403);
      if (asked >= 0) page.statuses.splice(asked, 1);
      await page.set('#step-up-password', PASSWORD);
      await page.set('#step-up-code', await totp(secret));
      await page.click('dialog:has(#step-up-title) button[type=submit]');
      await page.until("!document.querySelector('#step-up-title')");
      return true;
    },
    async show(path) {
      await page.go(`${base}/${path}`);
      const tab = new URLSearchParams(path.split('?')[1]).get('tab');
      if (tab) await page.until(`document.querySelector('#tab-${tab}')?.getAttribute('aria-selected')==='true'`);
      await page.ready();
    },
    /** Follows a link of the page, as staff do: no address is made up here. */
    async follow(selector) {
      if (!await page.until(`!!document.querySelector(${quoted(selector)})`, 8000)) throw Error(`no link ${selector}: ${await page.text()}`);
      await page.go(await page.js(`document.querySelector(${quoted(selector)}).href`));
      await page.ready();
    },
    async act(name_, item) {
      const button = `[data-act="${name_}"]${item === undefined ? '' : `[data-id="${item}"]`}`;
      const found = `[...document.querySelectorAll(${quoted(button)})].find(n=>n.getClientRects().length)`;
      if (!await page.until(`!!(${found})`, 8000)) throw Error(`no button ${button}: ${(await page.text()).slice(0, 900)}`);
      await page.js(`(${found}).setAttribute('data-test-target','')`);
      await page.click('[data-test-target]');
      await page.js("(document.querySelector('[data-test-target]')?.removeAttribute('data-test-target'),1)");
      await sleep(150);
    },
    dialog: () => page.js("[...document.querySelectorAll('dialog[open]')].at(-1)?.innerText||''"),
    /** The dialogs of the pages about people: one form with a reason. */
    async send(values = {}) {
      if (!await page.until("!!document.querySelector('dialog[open] form')", 8000)) throw Error(`no dialog: ${await page.text()}`);
      for (const [field, value] of Object.entries(values)) await page.set(`dialog[open] [name="${field}"]`, value);
      await page.click('dialog[open] form [type="submit"]');
      const over = "!document.querySelector('dialog[open]')||!!document.querySelector('#step-up-title')||!!document.querySelector('dialog[open] .form-feedback.is-error')";
      await page.until(over);
      if (await p.prove()) await page.until(over);
      await sleep(150);
      await page.ready();
      return p.dialog();
    },
    /** The editors of the configuration: values, a comparison, a reason. */
    async edit(values = {}) {
      if (!await page.until("!!document.querySelector('dialog.editor[open]')", 8000)) throw Error(`no editor: ${await page.text()}`);
      for (const [field, value] of Object.entries(values)) await page.set(`#edit-${field}`, value);
      if (await page.js("!!document.querySelector('dialog [data-edit] button[type=submit]')?.getClientRects().length")) await page.click('dialog [data-edit] button[type=submit]');
      if (!await page.until("!document.querySelector('dialog [data-review]').hidden", 4000)) throw Error(`not accepted: ${await p.dialog()}`);
      const isCode = await page.js("document.querySelector('#edit-reason').tagName==='SELECT'");
      await page.set('#edit-reason', isCode ? 'policy_change' : REASON);
      await page.click('dialog [data-review] button[type=submit]');
      for (let i = 0; i < 200; i += 1) {
        await sleep(60);
        if (await p.prove()) continue;
        if (!await page.js("!!document.querySelector('dialog.editor')")) { await sleep(150); await page.ready(); return ''; }
        const refused = await page.js("(()=>{const d=document.querySelector('dialog.editor');const e=d?.querySelector('[data-conflict]:not([hidden]),.form-feedback.is-error,.field-error:not([hidden])');return e?d.innerText:''})()");
        if (refused) return refused;
      }
      return `too slow: ${JSON.stringify(page.statuses.slice(-6))}`;
    }
  };
  return Object.assign(page, p);
}

const boss = await staff(`Boss${RUN}`);
/** What was refused. Without a merge or an alliance, 404 is the answer that says so. */
const refusals = (statuses) => statuses.filter(([status, address]) => status >= 400 && status !== 401
  && !(status === 404 && /\/api\/(universe\/\d+\/merge|alliance)$/.test(address)));
async function part(name, run) {
  if (ONLY && !ONLY.includes(name)) return;
  console.log(`--- ${name}`);
  boss.errors.length = 0;
  boss.statuses.length = 0;
  try { await run(); } catch (error) {
    check(`${name}: runs to its end`, false, `${error.stack}`);
    await boss.js("(document.querySelectorAll('dialog[open]').forEach(d=>d.close()),1)");
  }
  check(`${name}: no script errors`, boss.errors.length === 0, boss.errors);
  const failed = refusals(boss.statuses);
  check(`${name}: no request was refused`, failed.length === 0, failed);
}
async function soon(name, ask, right, ms = 60000) {
  let answer;
  for (const end = Date.now() + ms; Date.now() < end; await sleep(400)) {
    answer = await ask();
    if (right(answer)) return check(name, true);
  }
  return check(name, false, answer);
}

/** Creates a universe at the page and opens it. Resolves to its number. */
async function create(name, shard) {
  await boss.show('universes?tab=list');
  await boss.press('Create universe', OPEN);
  await boss.until("!!document.querySelector('#edit-shardId')");
  const suggested = await boss.js("document.querySelector('#edit-shardId').value");
  if (shard === 'shard-2') await boss.look('create-universe');
  if (shard) await boss.set('#edit-shardId', shard);
  await boss.set('#edit-name', name);
  await boss.click('dialog [data-edit] button[type=submit]');
  await boss.click('dialog [data-edit] button[type=submit]');
  const refused = await boss.edit({ registrationOpen: true });
  if (refused) throw Error(refused);
  const [first, second] = [await one(`SELECT id FROM universes WHERE name = '${name}'`), await oneThere(`SELECT id FROM universes WHERE name = '${name}'`)];
  await boss.follow(`[data-universe="${first || second}"]`);
  await boss.act('state-online', first || second);
  const late = await boss.edit();
  if (late) throw Error(late);
  return { id: Number(first || second), shard: first ? 'shard-1' : 'shard-2', suggested };
}

// --- The world: a universe on the second database, and its people --------------

const far = await create(`Far ${RUN}`, 'shard-2');
check('a universe is created on the database that staff choose', far.shard === 'shard-2', far);
check('and one is suggested', ['shard-1', 'shard-2'].includes(far.suggested), far);
check('it is open', await oneThere(`SELECT state FROM universes WHERE id = ${far.id}`) === 'online');
const id = {};
for (const name of ['Ada', 'Bob', 'Cleo', 'Dora', 'Finn', 'Gina', 'Hugo']) id[name] = await register(`${name}${RUN}`, far.id, there);
/** A request of a player to the game. */
async function play(name, method, path, body) {
  const token = await signIn(`${name}${RUN}`);
  return call(method, path, { token, body });
}
const home = (name) => oneThere(`SELECT id FROM planets WHERE user_id = ${id[name]} ORDER BY created_at LIMIT 1`);
/** The other person with every right, for what one alone may not do. */
const second = await staff(`Second${RUN}`);

await part('players', async () => {
  await boss.show('players');
  check('players: the list has those of both databases', await boss.has(`Ada${RUN}`) && await boss.has(`Boss${RUN}`), await boss.text());
  await boss.set('[name="search"]', `Ada${RUN}`);
  await boss.press('Search', 'main form').catch(() => boss.key('Enter'));
  await boss.until("document.querySelectorAll('tbody tr').length===1");
  await boss.follow('tbody a[href*="players"]');
  check('players: one opens from the list', await boss.until("!!document.querySelector('.player-head')"), await boss.text());
  await boss.look('player-on-shard-2');
  const planet = await home('Ada');
  const metal = async () => Number(await oneThere(`SELECT floor(metal) FROM planets WHERE id = ${planet}`));
  const before = await metal();
  await boss.act('resources', planet);
  check('players: resources are given', await boss.send({ metal: '100000', reason: REASON }) === '' && await metal() - before >= 100000, [before, await metal(), await boss.dialog()]);
  await boss.act('units', planet);
  check('players: ships are given', await boss.send({ unit: 'light_fighter', count: '7', reason: REASON }) === '' && await oneThere(`SELECT light_fighter FROM planets WHERE id = ${planet}`) === '7', await boss.dialog());
  await boss.act('building', planet);
  check('players: a level is set', await boss.send({ building: 'metal_mine', level: '5', reason: REASON }) === '' && await oneThere(`SELECT metal_mine FROM planets WHERE id = ${planet}`) === '5', await boss.dialog());
  await boss.act('move', planet);
  check('players: a planet is moved', await boss.send({ galaxy: '1', system: '77', position: '8', reason: REASON }) === '' && await oneThere(`SELECT system || ':' || position FROM planets WHERE id = ${planet}`) === '77:8', await boss.dialog());
  await boss.act('dark-matter');
  check('players: dark matter is given', await boss.send({ amount: '500', reason: REASON }) === '' && Number(await oneThere(`SELECT COUNT(*) FROM dark_matter_ledger WHERE user_id = ${id.Ada} AND amount = 500`)) === 1, await boss.dialog());
  await boss.act('warn');
  check('players: warned', await boss.send({ reason: REASON }) === '' && await oneThere(`SELECT COUNT(*) FROM user_blocks WHERE user_id = ${id.Ada} AND block_type = 'warning'`) === '1', await boss.dialog());
  await boss.act('mute');
  check('players: muted', await boss.send({ lasts: '86400', reason: REASON }) === '' && await oneThere(`SELECT COUNT(*) FROM chat_restrictions WHERE user_id = ${id.Ada}`) === '1', await boss.dialog());
  await boss.press('History', '[role=tablist]');
  await boss.act('unmute');
  check('players: and may write again', await boss.send({ reason: REASON }) === '' && await oneThere(`SELECT COUNT(*) FROM chat_restrictions WHERE user_id = ${id.Ada} AND (expires_at IS NULL OR expires_at > now())`) === '0', await boss.dialog());
  await boss.act('ban');
  check('players: banned', await boss.send({ lasts: '86400', reason: REASON }) === '' && await oneThere(`SELECT is_banned FROM users WHERE id = ${id.Ada}`) === 't', await boss.dialog());
  await boss.act('unban');
  check('players: and free again', await boss.send({ reason: REASON }) === '' && await oneThere(`SELECT is_banned FROM users WHERE id = ${id.Ada}`) === 'f', await boss.dialog());
  // A look at the game as the player.
  await boss.act('view');
  await boss.send({ reason: REASON });
  check('players: staff look at the game of a player there', Number(await oneThere(`SELECT COUNT(*) FROM staff_views WHERE user_id = ${id.Ada}`)) === 1, await boss.text());
  const link = await boss.js("document.querySelector('dialog[open] [data-open]')?.href");
  check('players: with a link into the game', String(link).startsWith(`${GAME}/staff-view#`), link);
  if (link) {
    const look = await (await browser()).tab();
    await look.go(link);
    check('players: which shows it as the player sees it', await look.until(`document.body.innerText.includes('Ada${RUN}')`, 15000), await look.text());
    const before = look.statuses.length;
    await look.go(`${GAME}/overview`);
    check('players: and goes on doing so', refusals(look.statuses.slice(before)).filter(([status]) => status !== 403).length === 0 && !await look.js("location.pathname.includes('login')"), [look.statuses.slice(-8), await look.text()]);
  }
  await boss.act('end-view').catch(() => boss.js("document.querySelector('dialog[open] [data-end]').click()"));
  await soon('players: until staff end it', () => oneThere(`SELECT COUNT(*) FROM staff_views WHERE user_id = ${id.Ada} AND ended_at IS NULL`), (open) => open === '0', 8000);
  await boss.show('audit');
  check('players: the audit log has it', await boss.has('player.ban') || await boss.has('Banned') || await boss.has('banned'), await boss.text());
});

await part('reports', async () => {
  const channel = await oneThere(`SELECT id FROM chat_channels WHERE universe_id = ${far.id} AND channel_type = 'global'`);
  const line = await play('Bob', 'POST', `/api/chat/channels/${channel}/lines`, { commandId: randomUUID(), text: 'you fool' });
  check('reports: Bob writes', line.status < 300, line.text);
  const lineId = await oneThere(`SELECT MAX(id) FROM chat_messages WHERE user_id = ${id.Bob}`);
  const report = await play('Cleo', 'POST', `/api/chat/lines/${lineId}/report`, { reason: 'insult', note: 'He insults me' });
  check('reports: Cleo reports it', report.status < 300, report.text);
  const caseId = await oneThere("SELECT MAX(id) FROM moderation_cases WHERE subject_kind = 'chat_line'");
  await boss.show('reports');
  await boss.follow(`main a[href$="/reports/${caseId}/shard-2"]`);
  check('reports: the case opens from the list', await boss.has('you fool'), await boss.text());
  await boss.act('open-talk');
  await boss.send({ reason: REASON });
  check('reports: the talk is shown', await boss.until("!!document.querySelector('.talk')"), await boss.text());
  await boss.act('delete-line', lineId);
  await boss.send({ reason: REASON });
  check('reports: the line is deleted', await oneThere(`SELECT is_deleted FROM chat_messages WHERE id = ${lineId}`) === 't', await boss.text());
  await boss.show(`reports?case=${caseId}&shard=shard-2`);
  await boss.act('take');
  await boss.until("document.body.innerText.includes('The case is yours.')");
  await boss.ready();
  await boss.act('note');
  await boss.send({ note: 'Second time' });
  await boss.act('warn');
  await boss.send({ reason: REASON });
  await boss.act('decide');
  check('reports: decided', await boss.send({ decision: 'warned', reason: REASON }) === '' && await oneThere(`SELECT status FROM moderation_cases WHERE id = ${caseId}`) === 'closed', await boss.dialog());
  await boss.look('case-on-shard-2');
  await boss.show('chat-log');
  await play('Cleo', 'POST', `/api/chat/channels/${channel}/lines`, { commandId: randomUUID(), text: 'peace now' });
  await boss.set('main form [name="universe"]', far.id);
  await boss.click('main [type="submit"]');
  check('reports: the chat log of that universe', await boss.until("document.body.innerText.includes('peace now')"), await boss.text());
});

await part('anticheat', async () => {
  await there(`WITH opened AS (
      INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
      VALUES (${far.id}, 'anticheat', nextval('antiabuse_case_numbers'), ${id.Dora}) RETURNING id)
    INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version, severity, action, is_trial, evidence, covers_until, case_id)
    SELECT ${far.id}, ${id.Dora}, 'automation', 0, 3, 'flag', FALSE, '{"hours": 23}', now(), id FROM opened`);
  await there(`INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version, severity, action, is_trial, evidence, covers_until) VALUES (${far.id}, ${id.Cleo}, 'automation', 0, 2, 'flag', TRUE, '{"hours": 23}', now())`);
  const caseId = await oneThere("SELECT MAX(id) FROM moderation_cases WHERE subject_kind = 'anticheat'");
  await boss.show('anticheat');
  await boss.follow(`main a[href$="/anticheat/${caseId}/shard-2"]`);
  check('anticheat: the case opens from the list', await boss.has(`Dora${RUN}`), await boss.text());
  await boss.act('dismiss');
  await boss.send({ reason: REASON });
  check('anticheat: the finding is judged', await boss.has('Dismissed'), await boss.text());
  await boss.act('decide');
  await boss.send({ decision: 'no_action', reason: REASON });
  check('anticheat: decided', await oneThere(`SELECT status FROM moderation_cases WHERE id = ${caseId}`) === 'closed', [await boss.dialog(), await boss.text()]);
  await boss.show('anticheat?list=trials');
  check('anticheat: what a rule on trial found there', await boss.has(`Cleo${RUN}`), await boss.text());
});

await part('appeals', async () => {
  await second.show(`players?id=${id.Finn}&shard=shard-2`);
  await second.act('ban');
  await second.send({ lasts: 'for_good', reason: 'Two accounts' });
  const refused = await fetch(`${API}/api/auth/login`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ email: emailOf(`Finn${RUN}`), password: PASSWORD }) });
  const { appealToken } = await refused.json();
  const filed = await call('POST', '/api/appeals', { body: { token: appealToken, text: 'My sister plays too.' } });
  check('appeals: Finn appeals', filed.status === 201, filed.text);
  const appeal = await oneThere('SELECT MAX(id) FROM ban_appeals');
  await boss.show('appeals');
  await boss.act('accept', appeal);
  await boss.send({ reason: REASON });
  check('appeals: accepted by somebody else', await oneThere(`SELECT status FROM ban_appeals WHERE id = ${appeal}`) === 'accepted', [await boss.dialog(), await boss.text()]);
  check('appeals: Finn plays again', !!await signIn(`Finn${RUN}`));
});

await part('privacy', async () => {
  const asked = await play('Gina', 'POST', '/api/privacy/requests', { requestType: 'erasure', idempotencyKey: `erase-${RUN}`, confirmation: 'ERASE MY ACCOUNT', password: PASSWORD });
  check('privacy: Gina asks to be erased', asked.status < 300, asked.text);
  const request = await oneThere(`SELECT MAX(id) FROM gdpr_requests WHERE user_id = ${id.Gina}`);
  const state = () => oneThere(`SELECT status FROM gdpr_requests WHERE id = ${request}`);
  await there(`UPDATE gdpr_requests SET cooling_off_until = now() - INTERVAL '1 minute' WHERE id = ${request}`);
  await boss.show('privacy');
  await boss.follow(`main a[href$="/privacy/${request}/shard-2"]`);
  await boss.act('approve');
  await boss.send({ code: 'identity_verified' });
  check('privacy: the first of two approvals', await state() === 'in_review', [await state(), await boss.dialog(), await boss.text()]);
  check('privacy: one alone has no second button', !await boss.js("!!document.querySelector('[data-act=approve]')"));
  await boss.look('privacy-request-on-shard-2');
  await second.show('privacy');
  await second.follow(`main a[href$="/privacy/${request}/shard-2"]`);
  await second.act('approve');
  await second.send({ code: 'request_valid' });
  check('privacy: two approve it', ['approved', 'queued', 'processing', 'completed'].includes(await state()), [await state(), await second.dialog(), await second.text()]);
});

await part('statistics', async () => {
  for (const [on, universe, people] of [[sql, 1, 6], [there, far.id, 5]]) {
    await on(`INSERT INTO users (username, email, password_hash, universe_id) SELECT 'Stat' || n || 'u${universe}', 'stat' || n || 'u${universe}@example.test', '!none!', ${universe} FROM generate_series(1, ${people}) AS n;
      INSERT INTO analytics_events (event_id, user_id, event_type, event_properties, created_at)
      SELECT gen_random_uuid(), id, 'feature_used', '{"feature": "galaxy"}'::JSONB, now() FROM users WHERE username LIKE 'Stat%u${universe}'`);
  }
  const uses = async () => (await boss.js("[...document.querySelectorAll('main table')].find(t=>t.caption.textContent.startsWith('Uses'))?.innerText||''")).replace(/\s+/g, ' ');
  const shows = async (name, wanted) => {
    for (let i = 0; i < 100 && !wanted.test(await uses()); i += 1) await sleep(80);
    check(`statistics: ${name}`, wanted.test(await uses()), await uses());
  };
  await boss.show('statistics');
  await shows('all servers together come first', /galaxy 11/i);
  await boss.set('#statistics-server', 'shard-2');
  await shows('one of them alone', /galaxy 5/i);
  check('statistics: the address keeps the choice', (await boss.js('location.pathname')).endsWith('/shard-2'));
  await boss.set('#statistics-server', 'shard-1');
  await shows('and the other one', /galaxy 6/i);
  // One less there: its part is withheld, and so is the sum.
  await there("DELETE FROM analytics_events WHERE id = (SELECT MAX(id) FROM analytics_events)");
  await boss.set('#statistics-server', '');
  await shows('a withheld part withholds the sum', /galaxy too few people/i);
  check('statistics: and the page says why', await boss.has('the sum of all servers is withheld as well'), await boss.text());
  check('statistics: nobody is missing', !await boss.has('These figures are incomplete'));
  await boss.look('statistics-of-two');
});

await part('repairs', async () => {
  const planet = await home('Hugo');
  await there(`INSERT INTO research (user_id) VALUES (${id.Hugo}) ON CONFLICT DO NOTHING; UPDATE research SET computer_technology = 10 WHERE user_id = ${id.Hugo}; UPDATE planets SET small_cargo = 50, deuterium = 1000000, metal = 5000 WHERE id = ${planet}`);
  const [[galaxy, system, position]] = await there(`SELECT galaxy, system, position FROM planets WHERE id = ${await home('Cleo')}`);
  const sent = await play('Hugo', 'POST', '/api/fleet/send', { commandId: randomUUID(), originPlanetId: planet, mission: 'transport', targetKind: 'planet', targetGalaxy: Number(galaxy), targetSystem: Number(system), targetPosition: Number(position), ships: [{ shipType: 'smallCargo', count: 3 }] });
  check('repairs: a fleet starts', sent.status < 300, sent.text);
  const fleet = await oneThere(`SELECT MAX(id) FROM fleets WHERE user_id = ${id.Hugo}`);
  await there(`UPDATE fleets SET failed_attempts = 5, retry_at = now() + INTERVAL '1 hour' WHERE id = ${fleet}`);
  await there(`INSERT INTO construction_queue (planet_id, location_type, building_type, level, start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status, paid, refund_state, failure_reason, completed_at, next_attempt_at)
    VALUES (${planet}, 'planet', 'metal_mine', 9, now(), now(), 3000, 200, 0, 'failed', TRUE, 'owed', 'broken', now(), now() + INTERVAL '1 hour')`);
  await boss.show('');
  check('repairs: the overview tells of them', await boss.has('fleet is stuck') && await boss.has('failed order to refund'), await boss.text());
  await boss.look('overview-of-two');
  await boss.show('repairs');
  await boss.act('retry', fleet);
  await boss.send({ reason: REASON });
  check('repairs: tried again', await oneThere(`SELECT COALESCE(retry_at, now()) <= now() FROM fleets WHERE id = ${fleet}`) === 't', [await boss.dialog(), await boss.text()]);
  const order = await oneThere(`SELECT id FROM construction_queue WHERE planet_id = ${planet} AND refund_state = 'owed'`);
  await boss.act('refund', order);
  await boss.send({ reason: REASON });
  check('repairs: refunded', await oneThere(`SELECT refund_state FROM construction_queue WHERE id = ${order}`) !== 'owed', [await boss.dialog(), await boss.text()]);
  // The same list, at the page of the universes.
  await there(`UPDATE fleets SET failed_attempts = 5, retry_at = now() + INTERVAL '1 hour' WHERE id = ${fleet} AND status = 'outbound'`);
  await boss.show('universes?tab=stuck');
  await boss.act('send-home', fleet);
  check('repairs: sent home from the other page', await boss.edit() === '' && await oneThere(`SELECT status FROM fleets WHERE id = ${fleet}`) === 'returning', [await oneThere(`SELECT status FROM fleets WHERE id = ${fleet}`), await boss.dialog()]);
});

await part('deliveries', async () => {
  const [[dead]] = await there(`INSERT INTO communication_outbox (universe_id, user_id, channel, category, template_key, payload_identity,
      idempotency_key, destination_masked, state, attempts, terminal_at, last_reason_code)
    VALUES (${far.id}, ${id.Dora}, 'email', 'gameplay_digest', 'notice', 'game_event:' || gen_random_uuid(), 'k' || gen_random_uuid(),
      'd***@example.test', 'dead', 5, now(), 'provider_rejected') RETURNING id`);
  await boss.show('deliveries');
  await boss.act('requeue', dead);
  await boss.send({ reason: REASON });
  check('deliveries: queued again', await oneThere(`SELECT requeued_at IS NOT NULL FROM communication_outbox WHERE id = ${dead}`) === 't', [await boss.dialog(), await boss.text()]);
});

await part('approvals', async () => {
  // What the assistant server stores when the assistant of somebody on the
  // second database asks to ban a player there.
  const asker = `Asker${RUN}`;
  const askerId = await register(asker, far.id, there);
  await staffCommand('superadmin', asker);
  // The server for assistants of staff is off until somebody switches it on.
  await sql(`INSERT INTO mcp_policy_versions (document, reason)
    SELECT jsonb_set(jsonb_set(document, '{servers,staff}', 'true'), '{rules}', document->'rules' ||
      '[{"id": "ask", "effect": "needsApproval", "enabled": true, "servers": ["staff"], "tools": ["ban_player"], "description": "Bans need a second person"}]'), 'browser test' FROM mcp_policy_versions ORDER BY version DESC LIMIT 1`);
  // Whoever has an assistant for staff has an approved second factor.
  await there(`INSERT INTO auth_second_factors (user_id, secret_key_id, secret_nonce, secret_ciphertext, confirmed_at)
    VALUES (${askerId}, 'test', decode(repeat('00', 12), 'hex'), decode(repeat('00', 36), 'hex'), now())`);
  await there(`INSERT INTO staff_factor_approvals (user_id, factor_confirmed_at) SELECT user_id, confirmed_at FROM auth_second_factors WHERE user_id = ${askerId}`);
  const command = randomUUID();
  const args = JSON.stringify({ userId: id.Hugo, endsAtUnix: null, reason: 'Spam', commandId: command });
  const [[request]] = await there(`WITH person AS (SELECT * FROM users WHERE id = ${askerId}), token AS (
      INSERT INTO mcp_tokens (universe_id, user_id, server, name, secret_digest, scopes, auth_epoch_at_issue, factor_confirmed_at, expires_at)
      SELECT person.universe_id, person.id, 'staff', 'Test', sha256('${command}'::bytea), ARRAY['players:write'], person.auth_epoch, factor.confirmed_at, now() + INTERVAL '1 day' FROM person JOIN auth_second_factors AS factor ON factor.user_id = person.id RETURNING id)
    INSERT INTO mcp_approvals (universe_id, user_id, token_id, client, tool, permission, command_id, arguments)
    SELECT person.universe_id, person.id, token.id, 'Test client', 'ban_player', 'user:ban', '${command}', '${args}' FROM person, token RETURNING id`);
  await boss.show('approvals');
  await boss.follow(`main a[href$="/approvals/${request}/shard-2"]`);
  check('approvals: it says whom it is about', await boss.has(`Hugo${RUN}`) && await boss.has(asker), await boss.text());
  await boss.act('approve');
  const left = await boss.send();
  check('approvals: a request made on the second database is approved and carried out', left === '' && await oneThere(`SELECT is_banned FROM users WHERE id = ${id.Hugo}`) === 't', [left, await boss.text(), await there(`SELECT status, outcome, answer FROM mcp_approvals WHERE id = ${request}`)]);
  await boss.look('approved-on-shard-2');
});

await part('staff', async () => {
  // A role for a universe on the second database, for somebody on the first.
  const name = `Helper${RUN}`;
  const helper = await register(name);
  await boss.show('staff?tab=grants');
  await boss.act('grant');
  await boss.until("!!document.querySelector('#edit-userId')");
  const role = await one("SELECT id FROM roles WHERE name = 'mod'");
  const refused = await boss.edit({ userId: helper, shardId: 'shard-1', roleId: role, where: 'one', universeId: far.id, length: 'no_end' });
  check('staff: a role for a universe of the other database', refused === '' && Number(await one(`SELECT COUNT(*) FROM staff_role_grants WHERE user_id = ${helper} AND universe_id = ${far.id}`)) === 1, [refused, await one(`SELECT COUNT(*) FROM staff_role_grants WHERE user_id = ${helper}`)]);
  await boss.look('grants-of-two');
  // And one for somebody on the second.
  const farHelper = await register(`Farhelper${RUN}`, far.id, there);
  await boss.act('grant');
  await boss.until("!!document.querySelector('#edit-userId')");
  const late = await boss.edit({ userId: farHelper, shardId: 'shard-2', roleId: role, where: 'one', universeId: far.id, length: 'no_end' });
  check('staff: a role for somebody on the other database', late === '' && Number(await oneThere(`SELECT COUNT(*) FROM staff_role_grants WHERE user_id = ${farHelper} AND universe_id = ${far.id}`)) === 1, late);
});

await part('gifts', async () => {
  const entry = (table, code) => oneThere(`SELECT id FROM ${table} WHERE code = '${code}'`);
  const has = (kind, item, name) => oneThere(`SELECT COUNT(*) FROM user_${kind}s WHERE user_id = ${id[name]} AND ${kind}_id = ${item}`);
  const cadet = await entry('badges', 'cadet');
  await boss.show(`players?id=${id.Cleo}&shard=shard-2`);
  await boss.act('gift');
  check('gifts: a badge reaches a player there', await boss.send({ kind: 'badges', entry: cadet, reason: REASON }) === '' && await has('badge', cadet, 'Cleo') === '1', [await has('badge', cadet, 'Cleo'), await boss.dialog(), await boss.text()]);
  // Above the limit it waits. Asked for there, approved by somebody from here.
  const giver = await staff(`Giver${RUN}`, far.id, there);
  const admiral = await entry('achievements', 'fleet_admiral');
  // The settings of the first database are copied to the others.
  const limit = async (amount) => {
    await sql(`UPDATE staff_security_settings SET daily_grant_limit = ${amount}`);
    await soon(`gifts: the limit ${amount} is known there`, () => oneThere('SELECT daily_grant_limit FROM staff_security_settings'), (now) => now === String(amount));
  };
  await limit(0);
  await giver.show(`players?id=${id.Cleo}&shard=shard-2`);
  await giver.act('gift');
  const left = await giver.send({ kind: 'achievements', entry: admiral, reason: REASON });
  const state = () => oneThere(`SELECT status FROM staff_grants WHERE requested_by = ${giver.id}`);
  check('gifts: a large one waits', left === '' && await state() === 'waiting' && await has('achievement', admiral, 'Cleo') === '0', [left, await state(), await giver.text()]);
  await boss.show('payments?tab=given');
  check('gifts: which is shown on the first database', await boss.has('Fleet Admiral') && await boss.has(`Giver${RUN}`), await boss.text());
  await boss.look('gift-waiting-on-shard-2');
  await boss.act('approve');
  const refused = await boss.edit();
  check('gifts: and approved from there', refused === '' && await state() === 'approved' && await has('achievement', admiral, 'Cleo') === '1', [refused, await state(), await boss.text()]);
  await limit(10000);
  await giver.profile.close();
});

await part('seasons', async () => {
  const name = `Winter ${RUN}`;
  const count = (rows) => Number(rows[0][0]);
  await boss.show(`seasons?universe=${far.id}`);
  await boss.act('create');
  await boss.until("!!document.querySelector('#edit-name')");
  const refused = await boss.edit({ name });
  const query = `SELECT COUNT(*) FROM ladders WHERE name = '${name}'`;
  check('seasons: one is made for a universe there', refused === '' && count(await there(`${query} AND universe_id = ${far.id}`)) === 1 && count(await sql(query)) === 0, refused.slice(-600));
  if (refused) throw Error('no season');
  check('seasons: and the page shows it', await boss.has(name), await boss.text());
  await boss.look('season-on-shard-2');
  await boss.act('cancel');
  const late = await boss.edit();
  check('seasons: and cancels it', late === '' && count(await there(`${query} AND cancelled_at IS NOT NULL`)) === 1, [late, await boss.text()]);
  await boss.show(`score-checks?universe=${far.id}`);
  check('seasons: the score checks of that universe open', await boss.js("document.querySelector('#one-universe')?.value") === String(far.id) && !await boss.js("!!document.querySelector('.error-state')"), await boss.text());
});

await part('announcement', async () => {
  const text = `Storm over ${RUN}`;
  await boss.show('universes?tab=list');
  await boss.follow(`[data-universe="${far.id}"]`);
  await boss.act('announce', far.id);
  await boss.until("!!document.querySelector('#edit-text-0')");
  const refused = await boss.edit({ 'text-0': text });
  check('announcement: made for a universe there', refused === '' && await oneThere(`SELECT announcement->>'en-US' FROM universes WHERE id = ${far.id}`) === text, [refused, await boss.text()]);
  const page = await play('Cleo', 'GET', `/api/universe/${far.id}`);
  check('announcement: its players can read it', page.status === 200 && page.text.includes(text), page.text);
});

await part('merge', async () => {
  const other = await create(`Near ${RUN}`, 'shard-2');
  await boss.show('universes?tab=merge');
  await boss.set('#merge-source', other.id);
  await boss.set('#merge-target', '1');
  await boss.press('Check', OPEN);
  check('merge: two databases are explained, with a way out', await boss.has('Only universes on the same server can merge.') && await boss.has(`Move Near ${RUN} first`), await boss.text());
  await boss.look('merge-apart');
  await boss.follow('[data-planned] a');
  check('merge: which leads to the move', await boss.until("!!document.querySelector('dialog[open] #ask-universeId')") && await boss.js("document.querySelector('#ask-universeId').value") === String(other.id) && await boss.js("document.querySelector('#ask-targetShardId').value") === 'shard-1', await boss.dialog());
  await boss.js("(document.querySelectorAll('dialog[open]').forEach(d=>d.close()),1)");
  const settler = await register(`Settler${RUN}`, other.id, there);
  await boss.show('universes?tab=merge');
  await boss.set('#merge-source', other.id);
  await boss.set('#merge-target', far.id);
  await boss.press('Check', OPEN);
  check('merge: two on the second database can be checked', await boss.until("!!document.querySelector('[data-announce]')"), await boss.text());
  await boss.set('#announce-landingHours', '1');
  await boss.press('Announce merge', `${OPEN} form`);
  await boss.until("!!document.querySelector('dialog[open]')");
  await boss.press('Announce merge', 'dialog');
  await sleep(300); await boss.prove();
  check('merge: announced', await boss.has('Announced'), await boss.text());
  // It begins in an hour. Called off, it is no obstacle to the move below.
  const phase = () => oneThere('SELECT phase FROM universe_merges ORDER BY requested_at DESC LIMIT 1');
  check('merge: the second database has it', await phase() === 'announced', await phase());
  await boss.act('cancel');
  await boss.until("!!document.querySelector('dialog[open]')");
  await boss.press('Cancel merge', 'dialog[open]');
  await sleep(300); await boss.prove();
  await soon('merge: called off', phase, (now) => now === 'cancelled', 10000);
  check('merge: the player has stayed', await oneThere(`SELECT universe_id FROM users WHERE id = ${settler}`) === String(other.id));
});

await part('every page', async () => {
  for (const path of ['', 'players', 'reports', 'chat-log', 'anticheat', 'anticheat?list=rules', 'anticheat?list=notes', 'appeals', 'approvals', 'privacy', 'repairs', 'audit', 'deliveries', 'security', 'settings', 'universes?tab=list', 'universes?tab=merge', 'universes?tab=stuck', 'achievements', 'seasons', 'score-checks', 'bots', 'payments?tab=given', 'payments?tab=orders', 'payments?tab=reconciliation', 'payments?tab=packs', 'payments?tab=seller', 'shop?tab=items', 'shop?tab=cosmetics', 'shop?tab=codes', 'shop?tab=sales', 'shop?tab=matrix', 'shop?tab=purchases', 'ads', 'delivery', 'assistants', 'anticheat-rules', 'shards', 'staff?tab=grants', 'staff?tab=roles', 'staff?tab=providers', 'retention']) {
    const before = boss.statuses.length;
    await boss.show(path);
    const wrong = refusals(boss.statuses.slice(before));
    check(`page ${path || 'overview'}: opens`, wrong.length === 0 && !await boss.js("!!document.querySelector('.error-state')"), [wrong, (await boss.text()).slice(0, 700)]);
  }
});

await part('the game', async () => {
  const page = await chrome.tab();
  await sql('DELETE FROM auth_login_throttles');
  await there('DELETE FROM auth_login_throttles');
  await page.go(`${GAME}/login`);
  await page.fill({ '[name="email"]': emailOf(`Cleo${RUN}`), '[name="password"]': PASSWORD });
  await page.key('Enter');
  await page.until("!location.pathname.startsWith('/login')");
  await page.ready();
  for (const path of ['overview', 'buildings', 'research', 'shipyard', 'defences', 'moons', 'missiles', 'fleet', 'galaxy', 'simulator', 'players', 'reports', 'messages', 'notifications', 'chat', 'alliance', 'marketplace', 'leaderboard', 'achievements', 'shop', 'matrix-shop', 'vacation', 'account/privacy']) {
    const before = page.statuses.length;
    await page.go(`${GAME}/${path}`);
    const wrong = refusals(page.statuses.slice(before));
    check(`game page ${path}: opens for a player on the second database`, wrong.length === 0 && !await page.js("!!document.querySelector('.error-state')"), [wrong, (await page.text()).slice(0, 500)]);
  }
  check('the game: no script errors', page.errors.length === 0, page.errors);
});

// Last, because it takes the universe away: there and back, while it is used.
await part('move', async () => {
  const [[before]] = await there(`SELECT COUNT(*) FROM planets WHERE universe_id = ${far.id}`);
  const written = async (on, text) => {
    const answer = await play('Bob', 'POST', '/api/messages/send', { commandId: randomUUID(), to: `Cleo${RUN}`, subject: text, body: text });
    check(`move: a mail "${text}"`, answer.status < 300, answer.text);
    return on;
  };
  await written(there, 'one');
  for (const [to, on, text] of [['shard-1', sql, 'two'], ['shard-2', there, 'three']]) {
    await boss.show('shards');
    await boss.act('move');
    // It asks for the universes there are now before it opens.
    await boss.until("!!document.querySelector('dialog[open] #ask-universeId')");
    await boss.set('#ask-universeId', far.id);
    await boss.set('#ask-targetShardId', to);
    await boss.click('dialog button[type=submit]');
    if (!await boss.until("!!document.querySelector('dialog [data-review]')", 20000)) throw Error(await boss.dialog());
    const refused = await boss.edit();
    if (refused) throw Error(refused);
    await soon(`move: to ${to}`, () => one(`SELECT phase FROM shard_moves WHERE target_shard_id = '${to}' ORDER BY id DESC LIMIT 1`), (phase) => ['done', 'cancelled'].includes(phase), 240000);
    check(`move: everything is on ${to}`, (await on(`SELECT COUNT(*) FROM planets WHERE universe_id = ${far.id}`))[0][0] === before);
    await soon(`move: ${to} plays`, async () => (await play('Bob', 'GET', '/api/planets').catch(() => ({ status: 0 }))).status, (status) => status === 200);
    await written(on, text);
  }
  const mail = await play('Cleo', 'GET', '/api/messages?box=inbox');
  const subjects = mail.body.data.map(({ subject }) => subject).filter((subject) => ['one', 'two', 'three'].includes(subject));
  check('move: the newest mail is first', subjects.join() === 'three,two,one', subjects);
});

// After the move: two requests with one number are in the way of one.
await part('bot removals', async () => {
  // A bot on each, with a request of the same number. Each database hands out
  // numbers of its own, so this one is given by hand and lies ahead of both.
  const number = 500 + Math.max(...await Promise.all([sql, there].map(async (on) => Number((await on('SELECT COALESCE(MAX(id), 0) FROM gdpr_requests'))[0][0]))));
  for (const [on, universe, name] of [[sql, 1, 'Heretic'], [there, far.id, 'Farabot']]) {
    await on(`INSERT INTO users (username, email, password_hash, universe_id, is_bot) VALUES ('${name}${RUN} [BOT]', '${name}${RUN}@example.test', '!none!', ${universe}, TRUE);
      INSERT INTO gdpr_requests (id, user_id, universe_id, request_type, status, idempotency_key, request_source, cooling_off_until)
      SELECT ${number}, id, universe_id, 'erasure', 'cooling_off', 'browser-' || id, 'bot_removal', now() - INTERVAL '1 minute' FROM users WHERE username = '${name}${RUN} [BOT]'`);
  }
  const state = async (on) => (await on(`SELECT status FROM gdpr_requests WHERE id = ${number}`))[0]?.[0];
  check('bot removals: both have one number', await state(sql) === 'cooling_off' && await state(there) === 'cooling_off');
  const shown = (name) => boss.until(`document.querySelector('[data-removals] table')?.innerText.includes('${name}${RUN}')`);
  await boss.show('privacy');
  check('bot removals: the first server is shown first', await shown('Heretic') && !(await boss.text()).includes(`Farabot${RUN} `), await boss.text());
  check('bot removals: and says that there are two', await boss.js("[...document.querySelector('#removals-server').options].map(o=>o.value).join()") === 'shard-1,shard-2');
  await boss.set('#removals-server', 'shard-2');
  check('bot removals: the other one has its own list', await shown('Farabot') && !await boss.js(`document.querySelector('[data-removals]').innerText.includes('Heretic${RUN}')`), await boss.text());
  await boss.look('bot-removals-on-shard-2');
  await boss.act('approve-removals');
  const dialog = await boss.dialog();
  check('bot removals: the dialog names the server and the bot', dialog.includes('shard-2') && dialog.includes(`Farabot${RUN}`) && !dialog.includes(`Heretic${RUN}`), dialog);
  await boss.send({ code: 'bots_not_needed' });
  check('bot removals: approved there', await boss.until("!!document.querySelector('[data-outcome]')") && !['cooling_off', 'in_review'].includes(await state(there)), [await state(there), await boss.text()]);
  check('bot removals: and nothing on the first server', await state(sql) === 'cooling_off' && await one(`SELECT COUNT(*) FROM privacy_admin_decisions WHERE request_id = ${number}`) === '0', await state(sql));
});

await second.profile.close();
await boss.profile.close();
await chrome.close();
console.log(`${counts.checks} checks, ${counts.failures} failed`);
process.exit(counts.failures ? 1 : 0);
