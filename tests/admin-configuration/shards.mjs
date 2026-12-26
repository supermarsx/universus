// The page of the database servers in a real browser, against a Compose stack
// with two of them: a universe moves to the other one and back while its player
// goes on. Settings from the environment, besides those of driver.mjs:
//   COMPOSE    command that runs `docker compose` for the stack
//   GAME_URL, ADMIN_URL, API_URL  the addresses of the stack
//   TLS        1 if every connection to the databases must be encrypted
import { execFileSync } from 'node:child_process';
import http from 'node:http';

const COMPOSE = (process.env.COMPOSE || 'docker compose').split(' ');
const compose = (args, input) => execFileSync(COMPOSE[0], [...COMPOSE.slice(1), ...args], { encoding: 'utf8', input, stdio: ['pipe', 'pipe', 'pipe'], maxBuffer: 1e8 });
const CONTAINERS = { 'shard-1': 'database', 'shard-2': 'database-shard-2' };
const NULL = '<null>';
/** Rows of a query at one of the servers, each value as text or null. */
function on(shard, query) {
  const answer = compose(['exec', '-T', CONTAINERS[shard], 'sh', '-c', `psql -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB" -qAt -F '\t' -P 'null=${NULL}'`], query);
  return answer.split('\n').filter(Boolean).map((line) => line.split('\t').map((value) => value === NULL ? null : value));
}
// The driver asks here for what the services do not offer.
const server = http.createServer(async (request, response) => {
  let body = '';
  for await (const part of request) body += part;
  try {
    const answer = request.url === '/sql' ? on('shard-1', body) : compose(['exec', '-T', 'rust-admin-api', 'service', 'staff', ...JSON.parse(body)]);
    response.end(JSON.stringify(answer));
  } catch (error) {
    response.statusCode = 500;
    response.end(JSON.stringify(String(error.stderr || error)));
  }
});
await new Promise((resolve) => { server.listen(0, '127.0.0.1', resolve); });
process.env.CONTROL_URL = `http://127.0.0.1:${server.address().port}`;
const { ADMIN, PASSWORD, RUN, browser, call, check, codeIn, counts, enter, register, signIn, sleep, slug, sql, staffCommand, totp } = await import('./driver.mjs');

const chrome = await browser();
const page = await chrome.tab();
const base = `${ADMIN}/${await slug()}`;
const boss = `Boss${RUN}`;
await register(boss);
const secret = await enter(page, base, boss, codeIn(await staffCommand('superadmin', boss)));

async function prove() {
  if (!await page.js("!!document.querySelector('#step-up-title')")) return;
  await page.set('#step-up-password', PASSWORD);
  await page.set('#step-up-code', await totp(secret));
  await page.click('dialog:has(#step-up-title) button[type=submit]');
  await page.until("!document.querySelector('#step-up-title')");
}
async function show(view) {
  await page.go(`${base}/${view}`);
  await page.ready();
}
const dialogOpen = () => page.until("!!document.querySelector('dialog[open]')");
async function act(name, id) {
  const button = `main [data-act="${name}"]${id === undefined ? '' : `[data-id="${id}"]`}`;
  if (!await page.until(`!!document.querySelector(${JSON.stringify(button)})`, 8000)) throw Error(`no button ${button}: ${await page.text()}`);
  await page.click(button);
  await dialogOpen();
}
/** Gives the reason, saves and proves who it is. The dialog must close. */
async function save() {
  const choice = await page.js("document.querySelector('#edit-reason').tagName==='SELECT'");
  await page.set('#edit-reason', choice ? 'policy_change' : 'browser test');
  await page.click('dialog [data-review] button[type=submit]');
  await sleep(300);
  await prove();
  if (!await page.until("!document.querySelector('dialog[open]')", 20000)) throw Error(`not saved: ${await page.js("document.querySelector('dialog[open]').innerText")}`);
  await page.ready();
}
const moves = () => page.js("fetch(location.pathname.split('/').slice(0,2).join('/')+'/api/admin/shards').then(r=>r.json())").then((answer) => answer.moves);

// A universe with a player who has something to lose.
const name = `Wander ${RUN}`;
await show('universes?tab=list');
await page.press('Create universe', 'main');
await dialogOpen();
await page.set('#edit-name', name);
await page.set('#edit-shardId', 'shard-2');
await page.click('dialog [data-edit] button[type=submit]');
await page.click('dialog [data-edit] button[type=submit]');
await page.set('#edit-registrationOpen', true);
await page.click('dialog [data-edit] button[type=submit]');
await page.until("!document.querySelector('dialog [data-review]').hidden");
await save();
const home = Object.keys(CONTAINERS).find((shard) => on(shard, `SELECT id FROM universes WHERE name = '${name}'`).length);
const universe = on(home, `SELECT id FROM universes WHERE name = '${name}'`)[0][0];
await page.click(`[data-universe="${universe}"]`);
await act('state-online', universe);
await save();
const player = `Mover${RUN}`;
await register(player, Number(universe));
let token = await signIn(player);
const planets = async () => {
  const answer = await call('GET', '/api/planets', { token });
  if (answer.status !== 401) return answer;
  token = await signIn(player);
  return call('GET', '/api/planets', { token });
};
const [planet] = (await planets()).body.data;
const other = Object.keys(CONTAINERS).find((shard) => shard !== home);
const metal = 7_000_000_000_001;
on(home, `UPDATE planets SET metal = ${metal}, metal_storage = 40 WHERE id = ${planet.id}`);

/** Orders the move at the page and follows it to its end. */
async function move(from, to) {
  await show('shards');
  await act('move');
  // It asks for the universes there are now before it opens.
  await page.until("!!document.querySelector('dialog[open] #ask-universeId')");
  await page.set('#ask-universeId', universe);
  await page.set('#ask-targetShardId', to);
  await page.click('dialog button[type=submit]');
  if (!await page.until("!!document.querySelector('dialog [data-review]')", 20000)) throw Error(await page.js("document.querySelector('dialog[open]')?.innerText"));
  check(`${to}: the page says what will move`, await page.js(`document.querySelector('dialog[open]').innerText.includes(${JSON.stringify(name)})`));
  await page.look(`move-to-${to}`);
  await save();
  check(`${to}: the page says that it has started`, await page.has('The move has started.', 8000), await page.text());
  const seen = new Set();
  const answers = {};
  let last;
  for (const end = Date.now() + 240000; Date.now() < end; await sleep(300)) {
    last = (await moves()).find((one) => String(one.universeId) === universe && one.targetShardId === to);
    seen.add(last?.phase);
    const { status } = await planets();
    answers[status] = (answers[status] || 0) + 1;
    if (['done', 'cancelled'].includes(last?.phase)) break;
  }
  console.log(`     phases ${[...seen].join(', ')}; answers to the player ${JSON.stringify(answers)}; maintenance ${last?.maintenanceSeconds} s; rows ${last?.rowsCopied} of ${last?.rowsTotal}`);
  check(`${to}: the move is done`, last?.phase === 'done', last);
  check(`${to}: the player got the planets or a word about the maintenance`, Object.keys(answers).every((status) => ['200', '503'].includes(status)), answers);
  check(`${to}: the player's planet is there alone`, on(to, `SELECT id FROM planets WHERE id = ${planet.id}`).length === 1 && on(from, `SELECT id FROM planets WHERE id = ${planet.id}`).length === 0);
  let after;
  for (const end = Date.now() + 40000; Date.now() < end; await sleep(500)) { after = await planets(); if (after.status === 200) break; }
  check(`${to}: the player goes on with what was there`, after.status === 200 && String(after.body.data[0].id) === String(planet.id) && Number(on(to, `SELECT floor(metal) FROM planets WHERE id = ${planet.id}`)[0][0]) >= metal, after.text?.slice(0, 500));
  check(`${to}: the player can sign in again`, !!await signIn(player));
  await show('shards');
  check(`${to}: the page shows the move`, await page.has(`${from} → ${to}`) && await page.has('Done'), await page.text());
}

try {
  await show('shards');
  const text = await page.text();
  check('both servers answer', text.includes('shard-1') && text.includes('shard-2') && !text.includes('Does not answer'), text);
  check('every step has run at both', !text.includes(' waiting'), text);
  await page.look('servers');
  await page.click('main [data-act="schema"][data-id="shard-2"]');
  check('the steps of the second server', await page.has('Database steps of shard-2') && await page.has('Every step has run.'), await page.text());
  await page.look('steps');
  await move(home, other);

  // A server that takes nothing new is no longer offered.
  await act('drain', home);
  await save();
  check('the server takes nothing new', await page.has('Takes nothing new'), await page.text());
  await act('move');
  check('it is not offered for a move', !await page.js(`[...document.querySelector('#ask-targetShardId').options].some(o=>o.value===${JSON.stringify(home)})`));
  await page.key('Escape');
  await page.until("!document.querySelector('dialog[open]')");
  await act('drain', home);
  await save();
  check('the server is used again', await page.until("!document.querySelector('main').innerText.includes('Takes nothing new')"), await page.text());
  await move(other, home);
  await page.look('moved');
} catch (error) { check('it runs to its end', false, error.stack); }

for (const shard of Object.keys(CONTAINERS)) {
  const plain = on(shard, "SELECT usename, application_name, client_addr, COUNT(*) FROM pg_stat_ssl JOIN pg_stat_activity USING (pid) WHERE client_addr IS NOT NULL AND NOT ssl GROUP BY 1, 2, 3");
  const encrypted = on(shard, "SELECT COUNT(*) FROM pg_stat_ssl JOIN pg_stat_activity USING (pid) WHERE client_addr IS NOT NULL AND ssl")[0][0];
  console.log(`     ${shard}: ${encrypted} encrypted connections, others ${JSON.stringify(plain)}`);
  if (process.env.TLS === '1') check(`${shard}: every connection is encrypted`, plain.length === 0 && Number(encrypted) > 0, plain);
}
check('no script errors', page.errors.length === 0, page.errors);
await sql(`UPDATE universes SET registration_open = FALSE WHERE id = ${universe}`);
await chrome.close();
server.close();
console.log(`${counts.checks} checks, ${counts.failures} failures`);
process.exit(counts.failures ? 1 : 0);
