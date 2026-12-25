// SEC-015: what players write is shown as text, on every page of both sites:
//
//   cargo build --locked --bins
//   SCRIPT=player-text/run.mjs cargo run --locked -p app-admin-web --example admin-configuration
//
// Every kind of text holds markup that would leave an attribute, make an
// element, and run a script. Where a route takes it, the route is used; names
// with stricter rules are written into the disposable database, because the
// pages must not rely on those rules. Then every page and tab is opened: there
// may be no element from it, no script of it may run, and each kind of text has
// to be seen as it was written at least once, or the walk proves nothing.
import { randomUUID } from 'node:crypto';
import { browser, call, check, counts, one, signIn, sleep, sql, GAME } from '../admin-configuration/driver.mjs';
import { EMPTY, FRIEND, RICH, RIVAL, comeIn, makeStaff, makeWorld } from '../a11y/world.mjs';

/** Short, so that it fits into a name. */
const mark = (what) => `'"><i data-owned>${what}`;
/** For texts with room: also a script and a handler. */
const attack = (what) => `${mark(what)}<script>document.title='owned'</script><img src=x onerror="document.title='owned'">`;
const quote = (text) => `'${text.replaceAll("'", "''")}'`;

/** What has to be seen as text, and on which site. */
const EXPECTED = {
  game: ['player', 'planet', 'moon', 'alliance', 'description', 'subject', 'message', 'circular', 'chat', 'application', 'incident'],
  admin: ['player', 'planet', 'chat', 'message', 'report', 'appeal', 'casenote', 'reason', 'incident', 'assistant']
};
const seen = { game: new Set(), admin: new Set() };

async function must(token, method, path, body) {
  const answer = await call(method, path, { token, body });
  if (answer.status >= 300) throw Error(`${method} ${path}: ${answer.status} ${answer.text.slice(0, 400)}`);
  return answer.body?.data;
}

const world = await makeWorld();
const { ids } = world;
const [rich, rival, friend, empty] = [ids[RICH], ids[RIVAL], ids[FRIEND], ids[EMPTY]];
const token = { rich: await signIn(RICH), rival: await signIn(RIVAL), friend: await signIn(FRIEND), empty: await signIn(EMPTY) };
const order = (body) => ({ commandId: randomUUID(), ...body });

// --- What players write through the routes -----------------------------------------
await must(token.rival, 'POST', '/api/messages/send', order({ to: RICH, subject: mark('subject'), body: attack('message') }));
await must(token.rich, 'PUT', '/api/alliance', { description: `${attack('description')}\n**${mark('description')}** [${mark('description')}](https://example.test/)` });
await must(token.friend, 'POST', '/api/chat/channels/' + await one("SELECT id FROM chat_channels WHERE universe_id = 1 AND channel_type = 'global' LIMIT 1") + '/lines', order({ text: attack('chat') }));
await must(token.rich, 'POST', '/api/alliance/circulars', order({ subject: mark('circular'), text: attack('circular') }));
const allianceId = await one(`SELECT alliance_id FROM users WHERE id = ${rich}`);
await must(token.empty, 'POST', `/api/alliances/${allianceId}/applications`, { message: attack('application') });
const line = await one(`SELECT MAX(id) FROM chat_messages WHERE user_id = ${friend}`);
await must(token.rival, 'POST', `/api/chat/lines/${line}/report`, { reason: 'insult', note: attack('report') });
const message = await one(`SELECT MAX(id) FROM messages WHERE from_user_id = ${rival} AND to_user_id = ${rich}`);
await must(token.rich, 'POST', `/api/messages/${message}/report`, { reason: 'insult', note: attack('report') });
const caseIds = (await sql('SELECT id FROM moderation_cases ORDER BY id')).map(([id]) => id);

// --- Names, whose rules are stricter, and what staff wrote --------------------------
for (const [table, column, where, what] of [
  ['users', 'username', `id IN (${rich}, ${rival}, ${friend}, ${empty})`, 'player'],
  ['planets', 'name', `user_id IN (${rich}, ${rival}, ${friend}, ${empty})`, 'planet'],
  ['moons', 'name', `user_id = ${rich}`, 'moon'],
  ['alliances', 'name', `id = ${allianceId}`, 'alliance']
]) {
  // A name is unique for its kind, so it ends in the number of its row.
  await sql(`UPDATE ${table} SET ${column} = ${quote(mark(what))} || id WHERE ${where}`);
  check(`the ${what} has a hostile name`, Number(await one(`SELECT COUNT(*) FROM ${table} WHERE ${column} LIKE ${quote(`%<i data-owned>${what}%`)}`)) > 0);
}
await sql(`INSERT INTO moderation_case_notes (case_id, note) SELECT id, ${quote(attack('casenote'))} FROM moderation_cases`);
await sql(`INSERT INTO account_suspensions (user_id, reason, suspended_at, is_active, lifted_at, ended_by) VALUES (${rival}, ${quote(attack('reason'))}, now(), FALSE, now(), 'time')`);
await sql(`INSERT INTO ban_appeals (ban_id, user_id, universe_id, appeal_text) SELECT id, ${rival}, 1, ${quote(attack('appeal'))} FROM account_suspensions WHERE user_id = ${rival}`);
await sql(`INSERT INTO status_incidents (title, description) VALUES (${quote(mark('incident'))}, ${quote(attack('incident'))})`);
await must(token.rich, 'POST', '/api/mcp/tokens', { name: mark('assistant'), scopes: ['empire:read'], days: 5 });

// A battle, a report of spies and flights that carry the names of now.
const target = (await sql(`SELECT galaxy, system, position FROM planets WHERE user_id = ${rival} ORDER BY id LIMIT 1`))[0].map(Number);
const before = Number(await one('SELECT COUNT(*) FROM combat_reports'));
for (const [mission, ships] of [['attack', [{ shipType: 'cruiser', count: 900 }]], ['espionage', [{ shipType: 'espionageProbe', count: 9 }]]]) {
  await must(token.rich, 'POST', '/api/fleet/send', order({ originPlanetId: String(world.home), speedPercent: 100, mission, targetKind: 'planet', targetGalaxy: target[0], targetSystem: target[1], targetPosition: target[2], ships }));
  await sql(`UPDATE fleets SET phase_due_at = departed_at WHERE id = (SELECT MAX(id) FROM fleets WHERE user_id = ${rich})`);
}
for (let i = 0; i < 100 && Number(await one('SELECT COUNT(*) FROM combat_reports')) <= before; i += 1) await sleep(300);
check('there is a battle between the hostile names', Number(await one('SELECT COUNT(*) FROM combat_reports')) > before);

// --- Every page of both sites -------------------------------------------------------
/** What a page shows, with what stands in fields, hints and closed parts. */
const SHOWN = "[document.body.textContent,...[...document.querySelectorAll('input,textarea,[title],[aria-label],[alt],[placeholder]')].flatMap(n=>[n.value,n.title,n.getAttribute('aria-label'),n.getAttribute('alt'),n.getAttribute('placeholder')])].join('\\n')";

async function judge(page, site, label) {
  const { owned, title, shown } = await page.js(`({owned:[...document.querySelectorAll('[data-owned],img[src="x"]')].map(n=>n.parentElement.outerHTML.slice(0,300)),title:document.title,shown:${SHOWN}})`);
  check(`${label}: no element from a player's text`, owned.length === 0, owned);
  check(`${label}: no script from a player's text`, title !== 'owned', title);
  for (const what of [...EXPECTED.game, ...EXPECTED.admin]) if (shown.includes(mark(what))) seen[site].add(what);
}

async function look(page, site, url) {
  const label = `${site} ${url.replace(/^https?:\/\/[^/]+/, '').replace(/^\/[a-z2-7]{32}/, '')}`;
  page.errors.length = 0;
  await page.go(url);
  // The gateway limits requests, and this walk is faster than any player.
  for (let turn = 0; turn < 4 && await page.js("!!document.querySelector('.error-state')"); turn += 1) {
    await sleep(15000);
    await page.go(url);
  }
  await judge(page, site, label);
  const tabs = await page.js("[...document.querySelectorAll('main [role=tab]')].map(n=>n.id).filter(Boolean)");
  for (const tab of tabs) {
    await page.js(`(document.getElementById(${JSON.stringify(tab)})?.click(),1)`);
    await sleep(250);
    await page.ready();
    await judge(page, site, `${label} ${tab}`);
  }
  // A reported conversation opens only after staff say why they read it.
  if (site === 'admin' && await page.js("!!document.querySelector('[data-act=\"open-talk\"]')")) {
    await page.click('[data-act="open-talk"]');
    await page.until("!!document.querySelector('dialog[open] [name=\"reason\"]')");
    await page.set('dialog[open] [name="reason"]', 'Reading the report');
    await page.click('dialog[open] form:not([hidden]) [type="submit"]');
    check(`${label}: the conversation opens`, await page.until("!document.querySelector('dialog[open]')&&!!document.querySelector('[data-talk] ol')"), await page.text());
    await judge(page, site, `${label} conversation`);
  }
  // The policy of the page would stop an injected script, and says so here.
  check(`${label}: nothing was stopped by the policy`, !page.errors.some((error) => /Content Security Policy/i.test(error)), page.errors);
}
const named = (page) => page.js("[...document.querySelectorAll('.rail .nav-link, .settings-tabs a')].map(a=>a.getAttribute('href'))");

const chrome = await browser();
try {
  const game = await chrome.tab();
  await comeIn(game, RICH);
  await game.go(GAME + '/account/settings');
  const accountPages = await named(game);
  await game.go(GAME + '/alliance');
  const pages = [...new Set([...accountPages, ...await named(game)])];
  check('the game has its pages', pages.length > 35, pages.length);
  const battle = await one('SELECT MAX(id) FROM combat_reports');
  const spy = await one('SELECT MAX(id) FROM espionage_reports');
  const [mine] = await sql(`SELECT id FROM messages WHERE to_user_id = ${rich} ORDER BY id DESC LIMIT 1`);
  for (const path of [...pages, `/reports?battle=${battle}`, `/reports?spy=${spy}`, `/messages?message=${message}`, `/messages?message=${mine[0]}`,
    '/messages?kind=alliance', `/players?id=${rival}`, `/players?id=${friend}`, `/alliance?id=${allianceId}`, '/alliance/manage?tab=applications', '/status']) {
    await look(game, 'game', GAME + path);
  }

  const admin = await chrome.tab();
  const { base } = await makeStaff(admin);
  const { origin } = new URL(base);
  for (const path of [...await named(admin), ...[rich, rival, friend, empty].map((id) => `${new URL(base).pathname}/players?id=${id}`),
    ...caseIds.map((id) => `${new URL(base).pathname}/reports?case=${id}`)]) await look(admin, 'admin', origin + path);
} finally { await chrome.close(); }

for (const site of ['game', 'admin']) for (const what of EXPECTED[site]) check(`${site}: ${what} was seen as it was written`, seen[site].has(what), [...seen[site]]);
console.log(`${counts.checks} checks, ${counts.failures} failed`);
process.exit(counts.failures ? 1 : 0);
