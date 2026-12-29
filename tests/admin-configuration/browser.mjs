// The configuration, commerce, platform and access pages in a real browser,
// against the real services. `stack.rs` starts those and runs this. Settings
// from the environment, besides the addresses that it gives:
//   CHROME  the browser program
//   AXE     axe.min.js; without it accessibility is not checked, and that fails
//   SHOTS   a directory for screenshots; none are made without it
//   ONLY    names of parts to run, separated by commas
import { randomUUID } from 'node:crypto';
import {
  ADMIN, API, MCP, MCP_STAFF, PASSWORD, RUN, agree, browser, call, check, codeIn, counts, enter, one, pay, refunded, register, report, signIn, slug, sleep, sql, staffCommand, texts, totp
}from './driver.mjs';

const ONLY = process.env.ONLY?.split(',');
const chrome = await browser();
const page = await chrome.tab();
const base = `${ADMIN}/${await slug()}`;
const boss = `Boss${RUN}`;
const bossId = await register(boss);
const secret = await enter(page, base, boss, codeIn(await staffCommand('superadmin', boss)));
const buyer = `Buyer${RUN}`;
const buyerId = await register(buyer);
let token = await signIn(buyer);
const REASON = 'browser test';
const OPEN = '[role=tabpanel]:not([hidden])';

/** Gives password and code if the site asks for them. */
async function prove(on = page) {
  if (!await on.js("!!document.querySelector('#step-up-title')")) return false;
  await on.set('#step-up-password', PASSWORD);
  await on.set('#step-up-code', await totp(secret));
  await on.click('dialog:has(#step-up-title) button[type=submit]');
  await on.until("!document.querySelector('#step-up-title')");
  return true;
}
/** Opens a page, or one of its tabs. */
async function show(path, tab, on = page) {
  await on.go(`${base}/${path}${tab ? `?tab=${tab}` : ''}`);
  if (tab) await on.until(`document.querySelector('#tab-${tab}')?.getAttribute('aria-selected')==='true'`);
  await on.ready();
}
const act = async (name, id, on = page) => {
  const button = `[data-act="${name}"]${id === undefined ? '' : `[data-id="${id}"]`}`;
  const inside = await on.js(`!!document.querySelector(${JSON.stringify(`dialog[open] ${button}`)})`) ? 'dialog[open]' : await on.js("!!document.querySelector('[role=tabpanel]')") ? OPEN : 'main';
  // A button is locked until what it did last has ended, reading anew included.
  if (!await on.until(`!!document.querySelector(${JSON.stringify(`${inside} ${button}:not([aria-disabled=true])`)})`, 8000)) throw Error(`no button ${button}: ${(await on.text()).slice(0, 900)}`);
  await on.click(`${inside} ${button}`);
};
const dialogOpen = (on = page) => on.until("!!document.querySelector('dialog[open]')");
/** Fills the open editor and shows the comparison. */
async function fill(values, on = page) {
  await dialogOpen(on);
  for (const [name, value] of Object.entries(values)) await on.set(name.startsWith('#') || name.startsWith('[') ? name : `#edit-${name}`, value);
  await on.click('dialog [data-edit] button[type=submit]');
  if (!await on.until("!document.querySelector('dialog [data-review]').hidden", 4000)) throw Error(`not accepted: ${await on.js("document.querySelector('dialog[open]').innerText")}`);
}
/** Gives the reason and saves. Resolves to the text of the dialog if it stays. */
async function save(on = page) {
  // Another dialog may still be open while this one is being made.
  if (!await on.until("!!document.querySelector('#edit-reason')")) throw Error(`no dialog opened: ${await on.js("JSON.stringify([document.activeElement?.outerHTML.slice(0,200),document.querySelector('.notices')?.innerText,scrollY])")} ${JSON.stringify(on.statuses.slice(-6))}`);
  const isCode = await on.js("document.querySelector('#edit-reason').tagName==='SELECT'");
  if (isCode) check('no reason is chosen beforehand', await on.js("document.querySelector('#edit-reason').value") === '');
  await on.set('#edit-reason', isCode ? 'policy_change' : REASON);
  await on.click('dialog [data-review] button[type=submit]');
  for (let i = 0; i < 200; i += 1) {
    await sleep(60);
    if (await prove(on)) continue;
    if (!await on.js("!!document.querySelector('dialog.editor')")) { await sleep(150); await on.ready(); return ''; }
    const stays = await on.js("(()=>{const d=document.querySelector('dialog.editor');if(!d)return '';const e=d.querySelector('[data-conflict]:not([hidden]),.form-feedback.is-error,.field-error:not([hidden])');return e?d.innerText:''})()");
    if (stays) return stays;
  }
  // Too slow. The last answers of the server tell what it was waiting for.
  return `${await on.js("document.querySelector('dialog.editor').innerText")} ${JSON.stringify(on.statuses.slice(-6))}`;
}
async function change(name, id, values) {
  await act(name, id);
  await dialogOpen();
  if (values) await fill(values);
  const refused = await save();
  if (refused) throw Error(`${name} ${id}: ${refused}`);
}
const comparison = () => page.js("[...document.querySelectorAll('dialog [data-review] tbody tr')].map(r=>[...r.children].map(c=>c.innerText))");
/** The buyer asks the game. A token lasts a quarter of an hour. */
async function game(method, path, body) {
  const answer = await call(method, path, { token, body });
  if (answer.status !== 401) return answer;
  token = await signIn(buyer);
  return call(method, path, { token, body });
}

/** The buyer sends metal to a planet. Resolves to the number of the fleet. */
async function send(target, metal = 1000) {
  const { id } = (await game('GET', '/api/planets')).body.data[0];
  await sql(`INSERT INTO research (user_id) VALUES (${buyerId}) ON CONFLICT DO NOTHING;
    UPDATE research SET computer_technology = 10 WHERE user_id = ${buyerId};
    UPDATE planets SET large_cargo = 100, metal = 1000000, deuterium = 1000000, metal_storage = 10, deuterium_tank = 10 WHERE id = ${id}`);
  const [galaxy, system, position] = (await sql(`SELECT galaxy, system, position FROM planets WHERE id = ${target}`))[0].map(Number);
  const sent = await game('POST', '/api/fleet/send', { commandId: randomUUID(), mission: 'transport', originPlanetId: String(id), targetKind: 'planet', targetGalaxy: galaxy, targetSystem: system, targetPosition: position, ships: [{ shipType: 'largeCargo', count: 50 }], cargo: { metal } });
  if (sent.status !== 200) throw Error(sent.text);
  return one(`SELECT MAX(id) FROM fleets WHERE user_id = ${buyerId}`);
}
/** A flight whose time is over; `more` is set as well. */
const overdue = (fleet, more = '') => sql(`UPDATE fleets SET phase_due_at = departed_at${more} WHERE id = ${fleet}`);
const homeOf = (user) => one(`SELECT MIN(id) FROM planets WHERE user_id = ${user}`);
/** Selects that must be answered and hold nothing yet. */
const unanswered = (names) => page.js(`${JSON.stringify(names)}.every(name=>{const n=document.querySelector('dialog [name="'+name+'"]');return n.value===''&&n.required})`);

/** Tries until the answer is right,for services that look every few seconds. */
async function soon(name, ask, right, ms = 20000, pause = 250) {
  let answer;
  for (const end = Date.now() + ms; Date.now() < end; await sleep(pause)) {
    answer = await ask();
    if (right(answer)) return check(name, true);
  }
  return check(name, false, answer?.body ?? answer);
}

async function part(name, run) {
  if (ONLY && !ONLY.includes(name)) return;
  console.log(`--- ${name}`);
  page.errors.length = 0;
  try { await run(); } catch (error) {
    check(`${name}: runs to its end`, false, `${error.stack}`);
    await page.js("(document.querySelectorAll('dialog[open]').forEach(d=>d.close()),1)");
  }
  check(`${name}: no script errors`, page.errors.length === 0, page.errors);
}

await part('settings', async () => {
  const key = 'resources.metal_multiplier';
  const planet = (await game('GET', '/api/planets')).body.data[0].id;
  const production = async () => JSON.stringify((await game('GET', `/api/planets/${planet}/resources`)).body);
  await sql(`UPDATE planets SET metal_mine = 10, solar_plant = 20 WHERE id = ${planet}`);
  await sql(`UPDATE config_parameters SET current_value = default_value WHERE parameter_key = '${key}'`);
  const before = await production();
  await show('settings', 'resources');
  await act('edit', key);
  await dialogOpen();
  await page.look('setting-edit');
  await page.set('#edit-value', '1000000');
  await page.click('dialog [data-edit] button[type=submit]');
  check('settings: a value outside its limits is refused at the field', await page.until("!document.querySelector('#edit-value-error').hidden"));
  await fill({ value: '3' });
  check('settings: old and new value are shown', JSON.stringify(await comparison()).includes('"1","3"'), await comparison());
  await page.look('setting-review');
  await page.click('dialog [data-review] button[type=submit]');
  check('settings: a reason is asked for', await page.until("!document.querySelector('#edit-reason-error').hidden"));
  check('settings: saved', await save() === '');
  await soon('settings: the game produces more', production, (now) => now !== before && now.length > 50);

  // Somebody else is faster.
  const other = await chrome.tab();
  await show('settings', 'resources', other);
  await act('edit', key, other);
  await fill({ value: '4' }, other);
  await act('edit', key);
  await fill({ value: '5' });
  check('settings: the first saves', await save(other) === '');
  // A tab in the background gets no frames, and Chrome closes dialogs with one.
  await page.cdp('Page.bringToFront');
  await save();
  await page.until("!!document.querySelector('dialog [data-now] table')");
  const conflict = await page.js("document.querySelector('dialog.editor').innerText");
  check('settings: the second sees the conflict', conflict.includes('Somebody else changed this meanwhile') && conflict.includes('4') && conflict.includes('5'), conflict);
  check('settings: and overwrites nothing', await one(`SELECT current_value FROM config_parameters WHERE parameter_key = '${key}'`) === '4');
  await page.look('setting-conflict');
  await page.press('Apply mine on top', 'dialog');
  check('settings: unless the person wants to', JSON.stringify(await comparison()).includes('"4","5"'), await comparison());
  const onTop = await save();
  check('settings: saved on top', onTop === '', onTop);
  check('settings: with the new value', await one(`SELECT current_value FROM config_parameters WHERE parameter_key = '${key}'`) === '5');
  await other.close();

  await act('history', key);
  check('settings: history names who and why', await page.until(`[...document.querySelectorAll('dialog[open] td')].some(n=>n.innerText.includes('${REASON}'))`));
  await page.look('setting-history');
  await page.press('Close', 'dialog');
  await change('reset', key);
  await soon('settings: "Use default" brings the old production back', production, (now) => Number(JSON.parse(now).data?.production?.metal ?? 0) === Number(JSON.parse(before).data?.production?.metal ?? 0));
  check('settings: the default is stored', await one(`SELECT current_value FROM config_parameters WHERE parameter_key = '${key}'`) === '1');
});

await part('universe-settings', async () => {
  const key = 'resources.metal_multiplier';
  const global = () => one(`SELECT current_value FROM config_parameters WHERE parameter_key = '${key}'`);
  const before = await global();
  const local = Number(before) === 2 ? '3' : '2';
  const universe = await one(`SELECT universe_id FROM users WHERE id = ${buyerId}`);
  const row = `document.querySelector('#panel-resources [data-act="edit"][data-id="${key}"]')?.closest('tr')`;
  const visible = (source, value) => page.until(`${row}?.querySelector('.status-chip')?.innerText==='${source}' && ${row}.querySelector('strong').innerText==='${Number(value)}'`);
  await show('settings', 'resources');
  await page.set('#settings-scope', universe);
  check('universe settings: inherit from the global value', await visible('Inherited', before));
  check('universe settings: no global history or restore in local mode', await page.js("!document.querySelector('#tab-recent,[data-act=history],[data-act=reset]')"));
  await act('edit', key);
  await fill({ value: local });
  check('universe settings: the confirmation names the universe', await page.js(`document.querySelector('#editor-title').textContent.includes('(#${universe})')`));
  check('universe settings: save an override', await save() === '' && await visible('Override', local));
  check('universe settings: global value stays put', await global() === before);
  await page.click('#tab-buildings');
  check('universe settings: tab keeps scope', await page.js(`location.pathname.endsWith('/settings/${universe}/buildings') && !location.search`));
  await page.click('#tab-resources');
  await page.go(await page.js('location.href'));
  check('universe settings: link opens on the saved override', await visible('Override', local));
  await change('reset', key);
  check('universe settings: removing the override resumes inheritance', await visible('Inherited', before));
  await change('edit', key, { value: before });
  check('universe settings: may pin the current global value', await visible('Override', before));
  await change('reset-all');
  check('universe settings: category reset removes a pin', await visible('Inherited', before) && await global() === before);
  await page.set('#settings-scope', '');
  check('universe settings: back to global history', await page.until("!!document.querySelector('#tab-recent') && !location.search && location.pathname.endsWith('/settings/resources')"));
  await page.go(`${base}/settings?universe=missing&tab=resources`);
  check('universe settings: a missing universe never opens global controls', await page.until("document.querySelector('#settings-scope option:checked')?.disabled && !document.querySelector('[data-act=edit]')"));
});

await part('universes', async () => {
  await show('universes', 'list');
  check('universes: the directory links to each world without inline editors',
    await page.js("!!document.querySelector('main table a[data-universe=\"1\"]') && !document.querySelector('[data-act=registration]')"));
  await page.click('[data-universe="1"]');
  check('universes: opening a world gives it a separate address', await page.until("!location.search && location.pathname.endsWith('/universes/1') && !!document.querySelector('[data-act=rename]')"));
  await page.js('history.back()');
  check('universes: back restores the table', await page.until("!!document.querySelector('main table a[data-universe=\"1\"]')"));
  await page.js('history.forward()');
  check('universes: forward restores that world', await page.until("!location.search && location.pathname.endsWith('/universes/1') && !!document.querySelector('[data-act=rename]')"));
  await change('registration', 1);
  await register(`Late${RUN}`).then(
    () => check('universes: closed to new players', false),
    (error) => check('universes: closed to new players', /registration|universe/i.test(error.message), error.message)
  );
  await change('registration', 1);
  await register(`Later${RUN}`);
  check('universes: open to new players again', true);
  await act('state-maintenance', 1);
  await dialogOpen();
  await page.look('universe-maintenance');
  await fill({});
  check('universes: maintenance starts', await save() === '');
  await soon('universes: play stops', () => game('GET', '/api/planets'), ({ status, body }) => status === 503 && body.code === 'universe_maintenance');
  await change('state-online', 1);
  await soon('universes: play goes on', () => game('GET', '/api/planets'), ({ status }) => status === 200);
  await page.click('[data-universe-list]');
  await page.until("!!document.querySelector('[data-act=create]')");
  await page.press('Create universe', OPEN);
  await dialogOpen();
  const next = () => page.click('dialog [data-edit] button[type=submit]');
  await next();
  check('universes: name is required before proceeding', await page.js("document.querySelector('#edit-name').getAttribute('aria-invalid')==='true'"));
  await page.set('#edit-name', `Second ${RUN}`);
  await next();
  check('universes: normal speed and random seed by default', await page.js("document.querySelector('#edit-speed').value==='1' && !document.querySelector('#edit-seed').value"));
  await page.set('#edit-speed', '2');
  await next();
  await page.click('dialog [data-previous]');
  check('universes: back keeps the speed', await page.js("document.querySelector('#edit-speed').value==='2'"));
  await next();
  await fill({});
  check('universes: a second one is created', await save() === '');
  const second = await one(`SELECT id FROM universes WHERE name = 'Second ${RUN}'`);
  check('universes: creation links to launch and registrations', await page.until(`!!document.querySelector('[data-created] a[href$="/universes/${second}"]') && !!document.querySelector('[data-created] a[href$="/registrations/${second}"]')`));
  await page.click(`[data-universe="${second}"]`);
  await page.until("!!document.querySelector('[data-universe-list]')");
  await change('state-online', second, null);
  check('universes: and opened', (await page.js(`[...document.querySelectorAll('main .panel')].find(n=>n.querySelector('h2').textContent==='Second ${RUN}').innerText`)).includes('Open'));
  await change('rename', second, { name: `Renamed ${RUN}` });
  await show(`universes?id=${second}`);
  check('universes: renaming preserves the link and only this world is editable',
    await page.js(`[...document.querySelectorAll('main h2')].some(n=>n.textContent==='Renamed ${RUN}') && !document.querySelector('[data-act=rename][data-id="1"]')`));
  await page.look('universes-two');
  await show('universes?id=missing');
  check('universes: an unavailable ID opens no editor', await page.js("!!document.querySelector('main [role=alert]') && !document.querySelector('[data-act=rename]')"));
  await show('universes', 'merge');
  await page.look('universes-merge');
});

// Runs with the announcement or, on a gateway without it, with the plan alone.
await part('merge', async () => {
  const [from, into] = [`Old ${RUN}`, 'Universus Prime'];
  await show('universes', 'list');
  await page.press('Create universe', OPEN);
  await dialogOpen();
  await page.set('#edit-name', from);
  await page.click('dialog [data-edit] button[type=submit]');
  await page.click('dialog [data-edit] button[type=submit]');
  check('merge: a new universe takes no players until somebody says so', await page.js("!document.querySelector('#edit-registrationOpen').checked"));
  await fill({ registrationOpen: true });
  await save();
  const source = await one(`SELECT id FROM universes WHERE name = '${from}'`);
  await page.click(`[data-universe="${source}"]`);
  await page.until("!!document.querySelector('[data-universe-list]')");
  await change('state-online', source);
  const mover = `Mover${RUN}`;
  const moverId = await register(mover, Number(source));
  const universeOf = () => one(`SELECT universe_id FROM users WHERE id = ${moverId}`);
  check('merge: a player lives in the universe that ends', await universeOf() === source, await universeOf());
  await show('universes', 'merge');
  await page.set('#merge-source', source);
  await page.set('#merge-target', '1');
  await page.press('Check', OPEN);
  check('merge: the check shows what would happen', await page.has('Planets that get new coordinates', 3000) || await page.has('Players moving'), await page.text());
  await page.look('merge-plan');
  if (!await page.js("!!document.querySelector('[data-announce]')")) {
    check('merge: without announcements (FX4) both must be in maintenance first', await page.has('not in maintenance') && !await page.js("!!document.querySelector('[data-run]')"), await page.text());
    return;
  }
  // A flight in the air: the merge waits for it, so that there is time to cancel.
  const flight = await send(await homeOf(await register(`Wait${RUN}`)));
  await page.set('#announce-landingHours', '1');
  await page.press('Announce merge', `${OPEN} form`);
  await dialogOpen();
  await page.press('Announce merge', 'dialog');
  await sleep(300); await prove();
  check('merge: announced', await page.has('Announced') && await page.has('Still under way'), await page.text());
  await page.look('merge-announced');
  // Cancel, and both go on; then announce again without a flight, so that the
  // scheduler begins at its next look.
  await act('cancel');
  await dialogOpen();
  await page.press('Cancel merge', 'dialog');
  await sleep(300); await prove();
  check('merge: cancelled', await page.has('Canceled'), await page.text());
  check('merge: both universes are open again', await one(`SELECT COUNT(*) FROM universes WHERE id IN (1, ${source}) AND landing_until IS NULL`) === '2');
  await soon('merge: the flight is home again', async () => { await overdue(flight); return one(`SELECT status FROM fleets WHERE id = ${flight}`); }, (status) => !['outbound', 'holding', 'returning'].includes(status), 60000, 1000);
  await page.set('#merge-source', source);
  await page.set('#merge-target', '1');
  await page.press('Check', OPEN);
  await page.until("!!document.querySelector('[data-announce]')");
  await page.set('#announce-landingHours', '1');
  await page.press('Announce merge', `${OPEN} form`);
  await dialogOpen();
  await page.press('Announce merge', 'dialog');
  await sleep(300); await prove();
  await page.has('Announced');
  await soon('merge: the scheduler carries it out by itself', () => one('SELECT phase FROM universe_merges ORDER BY requested_at DESC LIMIT 1'), (phase) => phase === 'done', 90000, 1000);
  check('merge: the player has moved', await universeOf() === '1', await universeOf());
  await show('universes', 'merge');
  check('merge: the page says so', await page.has('Done') && await page.has('Finished'), await page.text());
  await page.look('merge-done');
});

await part('fleets', async () => {
  // Three flights that the game gave up five times, the next try in an hour.
  const target = await homeOf(await register(`Port${RUN}`));
  const flights = [await send(target), await send(target), await send(target)];
  const stuck = ", failed_attempts = 5, retry_at = now() + INTERVAL '1 hour'";
  for (const flight of flights) await overdue(flight, stuck);
  const state = async (flight) => (await sql(`SELECT status, failed_attempts FROM fleets WHERE id = ${flight}`))[0];
  await sleep(3000);
  check('fleets: they wait for staff', (await state(flights[0])).join() === 'outbound,5', await state(flights[0]));
  await show('universes', 'stuck');
  check('fleets: all are listed', await page.until(`document.querySelectorAll('${OPEN} tbody tr').length===3`), await page.text());
  await page.look('fleets-stuck');
  await act('retry', flights[0]);
  await dialogOpen();
  await page.look('fleets-retry');
  check('fleets: tried again', await save() === '', await page.text());
  await soon('fleets: and the game finishes it', () => state(flights[0]), ([status]) => status !== 'outbound');
  await change('send-home', flights[1]);
  check('fleets: one is on its way home', (await state(flights[1]))[0] === 'returning', await state(flights[1]));
  // A flight that is no longer stuck when staff press the button.
  await act('retry', flights[2]);
  await dialogOpen();
  await sql(`UPDATE fleets SET failed_attempts = 0, retry_at = NULL, phase_due_at = now() + INTERVAL '1 hour' WHERE id = ${flights[2]}`);
  const late = await save();
  check('fleets: a flight that goes on by itself is left alone', late !== '' && (await state(flights[2])).join() === 'outbound,0', late);
  await page.look('fleets-late');
  await page.js("(document.querySelectorAll('dialog[open]').forEach(d=>d.close()),1)");
  await show('universes', 'stuck');
  check('fleets: none is stuck any more', await page.has('No fleet is stuck.'), await page.text());
});

await part('bots', async () => {
  await show('bots');
  await act('create', undefined);
  await dialogOpen();
  await page.look('bot-create');
  await fill({ count: '2' });
  check('bots: added', await save() === '');
  check('bots: two accounts play', await one('SELECT COUNT(*) FROM bots') === '2', await sql('SELECT * FROM bots').catch(String));
  await page.look('bots-list');
  const id = await page.js("document.querySelector('[data-act=pause]')?.dataset.id");
  await change('pause', id);
  check('bots: one is paused', (await page.text()).includes('Paused'));
  await change('resume', id);
});

let order;
await part('payments', async () => {
  // Prices, first with a wrong and then with the right number of decimals.
  await show('payments', 'packs');
  const price = async () => (await game('GET', '/api/payments/offer')).body.data.packs.find(({ code }) => code === 'dm-500').prices[0].amountMinor;
  await act('pack', 'dm-500');
  await dialogOpen();
  await page.look('pack-edit');
  await page.set('#edit-USD', '0.295');
  await page.click('dialog [data-edit] button[type=submit]');
  check('payments: a price has as many decimals as its currency', (await page.js("document.querySelector('#edit-USD-error').innerText")).includes('2 decimals'));
  await fill({ USD: '4.35' });
  check('payments: price saved', await save() === '' && await price() === 435, await price());

  const command = randomUUID();
  const placed = await game('POST', '/api/payments/orders', { commandId: command, pack: 'dm-500', currency: 'USD', provider: 'stripe', country: 'PT', acceptTerms: true, acceptImmediateDelivery: true, confirmAge: true, locale: 'pt-PT' });
  check('payments: a player orders', placed.status === 200, placed.body);
  order = placed.body.data.order;
  check('payments: the provider confirms', await pay('cs_test_1') === 200);
  await soon('payments: the order is paid', () => game('GET', `/api/payments/orders/${order.id}`), ({ body }) => body.data.status === 'paid');

  await show('payments', 'orders');
  check('payments: staff see the order', await page.has('$4.35'), await page.text());
  check('payments: with name and number of the player', await page.has(`${buyer}`) && await page.has(`#${buyerId}`), await page.text());
  await page.look('payments-orders-one');
  await act('open', order.id);
  check('payments: with its Dark Matter', await page.has('Dark Matter of this order'));
  await page.look('payment-order');
  await act('refund', undefined);
  await dialogOpen();
  await page.look('payment-refund');
  check('payments: no amount is suggested', await unanswered(['amountMinor']));
  await page.set('#edit-amountMinor', '4.36');
  await page.click('dialog [data-edit] button[type=submit]');
  check('payments: no more than was paid', await page.until("!document.querySelector('#edit-amountMinor-error').hidden"));
  await fill({ amountMinor: '1.74' });
  check('payments: refund ordered', await save() === '', await page.text());
  check('payments: nothing is taken back before the bank has done it', !(await page.text()).includes('-200'));
  check('payments: the bank carries it out', await refunded('pi_1 re_1') === 200);
  await soon('payments: the order shows the refund', async () => { await show('payments', 'orders'); await act('open', order.id); await page.has('Refunds'); return page.text(); }, (text) => text.includes('Partly refunded') && text.includes('$1.74') && text.includes('-200'), 40000);
  await page.look('payment-order-refunded');
  const ledger = (await game('GET', '/api/shop/dark-matter')).body.data;
  check('payments: the player ledger agrees: 40 % of 500', JSON.stringify(ledger).includes('-200'), ledger);

  await show('payments', 'packs');
  await change('pack', 'dm-500', { USD: '2.99' });
  check('payments: old price is back', await price() === 299);
  await show('payments', 'seller');
  await page.press('Change', OPEN);
  await fill({ sellerName: 'Test Seller' });
  check('payments: seller saved', await save() === '');
  check('payments: what is missing gets shorter', !(await page.js(`document.querySelector('${OPEN} .missing-list').innerText`)).includes('Name of the seller'));
});

await part('reviews', async () => {
  const place = async (provider, name = 'dm-500') => {
    const placed = await game('POST', '/api/payments/orders', { commandId: randomUUID(), pack: name, currency: 'USD', provider, country: 'PT', acceptTerms: true, acceptImmediateDelivery: true, confirmAge: true, locale: 'pt-PT' });
    if (placed.status !== 200) throw Error(placed.text);
    return placed.body.data.order;
  };
  const review = (id) => one(`SELECT review FROM payment_orders WHERE id = ${id}`);
  const waiting = async () => {
    await show('payments', 'orders');
    await page.set('#orders-which', 'review');
    await page.press('Search', OPEN);
    await page.ready();
  };
  await show('payments', 'packs');
  const usual = (await sql("SELECT review_above_minor FROM payment_limits WHERE currency = 'USD'"))[0][0];
  await change('limit', 'USD', { reviewAboveMinor: '1.00' });
  const [good, bad] = [await place('stripe'), await place('stripe')];
  check('reviews: an order above the limit waits', await review(good.id) === 'waiting' && await review(bad.id) === 'waiting', good);
  await waiting();
  check('reviews: both are listed', await page.until(`document.querySelectorAll('${OPEN} tbody tr').length===2`), await page.text());
  await act('open', good.id);
  await page.has('Approve');
  await page.look('payments-review');
  await change('approve', good.id);
  check('reviews: approved', await review(good.id) === 'approved', await page.text());
  const checkout = await game('POST', `/api/payments/orders/${good.id}/checkout`, { locale: 'pt-PT' });
  check('reviews: the player can pay it', checkout.status === 200 && checkout.text.includes('http'), checkout.body);
  await waiting();
  await act('open', bad.id);
  await act('reject', bad.id);
  await dialogOpen();
  await page.look('payments-reject');
  check('reviews: refused', await save() === '' && await review(bad.id) === 'refused', await page.text());
  const refusedCheckout = await game('POST', `/api/payments/orders/${bad.id}/checkout`, { locale: 'pt-PT' });
  check('reviews: a refused order cannot be paid', refusedCheckout.status === 409, refusedCheckout.body);
  await show('payments', 'packs');
  await change('limit', 'USD', { reviewAboveMinor: String(Number(usual) / 100) });

  // Adyen took the money and its notice was lost. The report says so.
  const lost = await place('adyen');
  const name = `payments_accounting_report_2026_12_${String(10 + (Date.now() % 18))}.csv`;
  await report(`${name} ${lost.reference} 2.99 USD`);
  await show('payments', 'reconciliation');
  await page.look('payments-reconciliation');
  await page.set('#report-provider', 'adyen');
  await page.set('#report-name', name);
  await page.press('Fetch report', OPEN);
  await sleep(300); await prove();
  check('reviews: the report is read', await page.until(`document.querySelector('${OPEN}').innerText.includes('${name}')`), await page.text());
  check('reviews: the order is paid now', await one(`SELECT status FROM payment_orders WHERE id = ${lost.id}`) === 'paid', lost);
  check('reviews: and the difference is listed', await page.has('Still open') || await page.js(`!!document.querySelector('${OPEN} [data-act=resolve]')`), await page.text());
  await page.look('payments-difference');
  const difference = await page.js(`document.querySelector('${OPEN} [data-act=resolve]').dataset.id`);
  await change('resolve', difference);
  check('reviews: settled with a reason', (await one(`SELECT resolution FROM payment_differences WHERE id = ${difference}`) || '').includes(REASON), await sql(`SELECT * FROM payment_differences WHERE id = ${difference}`));
  await page.set('#report-provider', 'adyen');
  await page.set('#report-name', 'settlement_detail_report_batch_12.csv');
  await page.press('Fetch report', OPEN);
  await sleep(300); await prove();
  check('reviews: another kind of report is refused in words', await page.until(`(document.querySelector('${OPEN} [data-report] .form-feedback').innerText||'').length>5`), await page.text());
  await page.look('payments-report-refused');
});

await part('shop', async () => {
  const shop = async () => (await game('GET', '/api/shop')).body.data;
  const priceOf = async (code) => String((await shop()).items.find((one) => one.code === code).price);
  const item = 'booster-research';
  await show('shop', 'items');
  await act('edit', item);
  await dialogOpen();
  await page.look('shop-item-edit');
  await fill({ price: '900' });
  check('shop: price saved', await save() === '');
  check('shop: players see it', await priceOf(item) === '900', (await game('GET', '/api/shop')).text.slice(0, 900));
  await change('edit', item, { price: '1000' });
  check('shop: and the old one again', await priceOf(item) === '1000');

  await show('shop', 'codes');
  await act('create');
  await page.until("!!document.querySelector('#choose-key')");
  await page.set('#choose-key', 'dark_matter');
  await page.click('dialog button[type=submit]');
  await page.until("!!document.querySelector('#edit-code')");
  await page.look('shop-code-new');
  const code = `GIFT-${RUN.toUpperCase()}`;
  check('shop: a new code is off until somebody says so', await page.js("!document.querySelector('#edit-active').checked"));
  // Without an end to its uses it could give any amount (ACT-021).
  await fill({ code: `ANY-${RUN.toUpperCase()}`, amount: '77', active: true });
  await save();
  check('shop: a code for any number of players waits for a second person', await page.has('The request is waiting for approval under Payments') && await one(`SELECT COUNT(*) FROM promotion_codes WHERE code = 'ANY-${RUN.toUpperCase()}'`) === '0', await page.text());
  await show('shop', 'codes');
  await act('create');
  await page.until("!!document.querySelector('#choose-key')");
  await page.set('#choose-key', 'dark_matter');
  await page.click('dialog button[type=submit]');
  await page.until("!!document.querySelector('#edit-code')");
  await fill({ code, amount: '77', maxUses: '10', active: true });
  check('shop: code created', await save() === '');
  const balance = (await shop()).balance;
  const redeem = () => game('POST', '/api/shop-enhanced/promotions/redeem', { commandId: randomUUID(), promoCode: code });
  const redeemed = await redeem();
  check('shop: a player redeems it', redeemed.status === 200 && (await shop()).balance === balance + 77, redeemed.body);
  await change('edit', code, { active: false });
  check('shop: switched off, it works no more', (await redeem()).status >= 400);

  await show('shop', 'sales');
  await act('create');
  await page.until("!!document.querySelector('#choose-key')");
  await page.set('#choose-key', `item:${item}:`);
  await page.click('dialog button[type=submit]');
  await page.until("!!document.querySelector('#edit-price')");
  await fill({ price: '500', active: true });
  check('shop: sale created', await save() === '');
  const sales = await game('GET', '/api/shop-enhanced/flash-sales');
  check('shop: players see the sale', sales.text.includes(item) && sales.text.includes('500'), sales.body);
  await page.look('shop-sales-one');
  await change('edit', await page.js(`document.querySelector('${OPEN} [data-act=edit]').dataset.id`), { active: false });
  check('shop: and its end', !(await game('GET', '/api/shop-enhanced/flash-sales')).text.includes(item));

  await show('shop', 'cosmetics');
  await change('edit', 'comet-avatar', { price: '333' });
  check('shop: cosmetic has a new price', /comet-avatar[^}]*333|333[^}]*comet-avatar/.test((await game('GET', '/api/shop-enhanced/cosmetics')).text));
  await change('edit', 'comet-avatar', { price: '300' });
  await show('shop', 'matrix');
  await page.press('Change', OPEN);
  await dialogOpen();
  await page.look('shop-matrix-edit');
  const points = "[...document.querySelectorAll('dialog [name=points]')]";
  const visit = await page.js(`${points}.findIndex(n=>n.value==='10')`);
  await page.js(`(${points}[${visit}].id='visit-points',1)`);
  await fill({ '#visit-points': '20' });
  check('shop: Matrix saved', await save() === '');
  await game('POST', '/api/shop-enhanced/matrix/visit', {});
  const progress = await game('GET', '/api/shop-enhanced/matrix/progress');
  check('shop: a visit gives the new points', /"points":\s*20|:20[,}]/.test(progress.text), progress.body);

  // A purchase that staff take back.
  await sql(`INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind, reason) VALUES (1, ${buyerId}, 1000, 0, 'staff_adjustment', 'browser test')`);
  const rich = (await shop()).balance;
  const bought = await game('POST', '/api/shop-enhanced/purchases', { commandId: randomUUID(), cosmetic: 'comet-avatar', price: 300 });
  check('shop: a player buys an avatar', bought.status === 200 && (await shop()).balance === rich - 300, bought.body);
  await show('shop', 'purchases');
  await page.set('#purchases-user', String(buyerId));
  await page.press('Search', OPEN);
  check('shop: staff find the purchase', await page.has('comet-avatar'), await page.text());
  await page.look('shop-purchases');
  await act('refund');
  await dialogOpen();
  await page.look('shop-take-back');
  check('shop: taken back', await save() === '' && await page.has('Refunded'), await page.text());
  check('shop: the player has the Dark Matter again', (await shop()).balance === rich, (await shop()).balance);
  const owned = await one(`SELECT COUNT(*) FROM player_cosmetics WHERE cosmetic_code = 'comet-avatar' AND user_id = ${buyerId}`);
  check('shop: and no longer the avatar', owned === '0', owned);
  await page.look('shop-purchases-taken-back');
});

await part('ads', async () => {
  // Somebody who has bought nothing: buyers see no ads.
  const viewer = `Viewer${RUN}`;
  await register(viewer);
  const theirs = await signIn(viewer);
  const slot = () => call('POST', '/api/ads/slots', { token: theirs, body: { page: 'overview', placement: 'sidebar', language: 'en-US' } });
  check('ads: none at first', (await slot()).body.data === null);
  await show('ads', 'pictures');
  // A real picture, drawn by the browser.
  await page.js("(async()=>{const c=document.createElement('canvas');c.width=300;c.height=150;const x=c.getContext('2d');x.fillStyle='#246';x.fillRect(0,0,300,150);x.fillStyle='#fc6';x.fillRect(90,40,120,70);const b=await new Promise(r=>c.toBlob(r,'image/png'));const d=new DataTransfer();d.items.add(new File([b],'ad.png',{type:'image/png'}));const f=document.querySelector('input[type=file]');f.files=d.files;f.dispatchEvent(new Event('change',{bubbles:true}));return 1})()");
  await page.js("(document.querySelector('form:has(input[type=file]) [name=reason]')&&(document.querySelector('form:has(input[type=file]) [name=reason]').value='browser test'),1)");
  await page.press('Upload picture', OPEN);
  await sleep(300); await prove();
  check('ads: picture uploaded and shown', await page.until("(()=>{const i=document.querySelector('.picture-list img');return !!i&&i.naturalWidth===300})()", 10000), await page.text());
  await page.look('ads-pictures-one');
  await show('ads', 'campaigns');
  await page.press('Change', OPEN);
  await fill({ enabled: true, linkHosts: 'example.com' });
  check('ads: turned on', await save() === '', await page.text());
  await change('placement', 'sidebar');
  await act('create-house').catch(() => page.press('New own ad', OPEN));
  await dialogOpen();
  await page.look('ads-campaign-new');
  const image = await page.js("[...document.querySelector('#edit-imageId').options].map(o=>o.value).filter(Boolean)[0]");
  await fill({ name: 'Test ad', title: `Hello ${RUN}`, action: 'Look', linkUrl: 'https://example.com/x', imageId: image, imageText: 'A box', '#edit-placements-0': true, enabled: true });
  check('ads: campaign created', await save() === '', await page.text());
  await soon('ads: players see it without a restart', slot, ({ body }) => body.data?.title === `Hello ${RUN}`, 20000, 1500);
  check('ads: with its picture', (await fetch(`${API}/api/ads/images/${image}`, { headers: { authorization: `Bearer ${token}` } })).headers.get('content-type')?.startsWith('image/'));
  await page.look('ads-campaigns-one');
  await show('ads', 'counts');
  await page.look('ads-counts-one');

  // Ads of others: only from the hosts of a network, only with consent.
  await show('ads', 'networks');
  await act('create');
  await dialogOpen();
  await page.look('ads-network-new');
  await fill({ name: 'Sample Network', privacyUrl: 'https://ads.example.net/privacy', hosts: 'ads.example.net' });
  check('ads: network created, still off', await save() === '' && (await page.js(`document.querySelector('${OPEN} tbody').innerText`)).includes('Off'), await page.text());
  await change('edit', await page.js(`document.querySelector('${OPEN} [data-act=edit]').dataset.id`), { enabled: true });
  await page.look('ads-networks-one');
  await show('ads', 'campaigns');
  const old = await page.js(`document.querySelector('${OPEN} [data-act=edit]').dataset.id`);
  await change('edit', old, { enabled: false });
  await act('settings');
  await fill({ thirdPartyEnabled: true });
  check('ads: networks allowed', await save() === '', await page.text());
  await act('create-network');
  await dialogOpen();
  check('ads: no network is chosen beforehand', await unanswered(['networkId']));
  await page.look('ads-frame-new');
  const network = await page.js("[...document.querySelector('#edit-networkId').options].map(o=>o.value).filter(Boolean)[0]");
  await fill({ name: 'Frame ad', networkId: network, frameUrl: 'https://elsewhere.example.org/f', '#edit-placements-0': true, enabled: true });
  const elsewhere = await save();
  check('ads: a frame from another host is refused', elsewhere !== '', elsewhere);
  await page.look('ads-frame-refused');
  await fill({ frameUrl: 'https://ads.example.net/f?slot=1' });
  check('ads: from its own host it is taken', await save() === '', await page.text());
  await sleep(3000);
  check('ads: nobody sees it without consent', (await slot()).body.data === null, (await slot()).body);
  const { data: question } = (await call('GET', '/api/privacy/advertising', { token: theirs })).body;
  check('ads: the player is asked about this network', JSON.stringify(question.networks).includes('Sample Network'), question);
  const agreed = await call('PUT', '/api/privacy/advertising', { token: theirs, body: { allow: true, version: question.version, adultAge: question.adultAge } });
  check('ads: the player agrees', agreed.status === 200, agreed.body);
  await soon('ads: then the frame is shown', slot, ({ body }) => body.data?.frameUrl === 'https://ads.example.net/f?slot=1', 20000, 1500);
  await call('PUT', '/api/privacy/advertising', { token: theirs, body: { allow: false } });
  check('ads: and gone when the consent is withdrawn', (await slot()).body.data === null);
  await show('ads', 'campaigns');
  await page.look('ads-campaigns-network');
  await act('settings');
  await fill({ thirdPartyEnabled: false });
  await save();
  await change('edit', old, { enabled: true });
  await change('placement', 'sidebar');
  await soon('ads: gone when the place is off', slot, ({ body }) => body?.success === true && body.data === null, 20000, 1500);
});

await part('delivery', async () => {
  await show('delivery', 'kinds');
  const kind = 'achievement_unlocked';
  const allowed = async () => (await sql(`SELECT email_allowed, sms_allowed FROM notification_types WHERE type_name = '${kind}'`))[0];
  await act('kind', kind);
  await dialogOpen();
  await page.look('delivery-kind');
  await fill({ email: false });
  check('delivery: e-mail of one kind is off', await save() === '' && (await allowed())[0] === 'f', await allowed());
  // The function that writes a notice asks the same column; a new notice makes no e-mail.
  await change('kind', kind, { email: true });
  check('delivery: and on again', (await allowed())[0] === 't');
  await show('delivery', 'channels');
  await page.press('Stop game emails', OPEN);
  check('delivery: all game e-mails stop', await save() === '' && await page.has('Send game emails again'), await page.text());
  await page.press('Send game emails again', OPEN);
  check('delivery: and go again', await save() === '' && await page.has('Stop game emails'));
  await show('delivery', 'sms');
  await page.press('Change', OPEN);
  await dialogOpen();
  await page.look('delivery-sms-edit');
  const number = { number: '+351 912 345 678' };
  const phone = (path = '', body = number) => game('POST', `/api/account/phone${path}`, body);
  check('delivery: no number is taken while SMS is off', (await phone()).body.code === 'sms_off');
  await fill({ enabled: true, partPriceMicros: '0.1', playerDailyMicros: '1', playerMonthlyMicros: '3', totalDailyMicros: '10', totalMonthlyMicros: '100', allowedPrefixes: '+351' });
  await page.look('delivery-sms-review');
  check('delivery: SMS settings saved', await save() === '', await page.text());
  await page.look('delivery-sms-on');
  check('delivery: another country is still refused', (await phone('', { number: '+12065550123' })).status === 422);
  await soon('delivery: the number is taken', () => phone(), ({ status }) => status === 202);
  await soon('delivery: the code reaches the SMS provider', texts, (all) => all.some((form) => form.startsWith('To=%2B351912345678&From=%2B12065550100&Body=')), 20000);
  const digits = (await texts()).at(-1)?.split('Body=')[1].split(/\D+/).find((word) => word.length === 6);
  const verified = await phone('/verify', { code: digits });
  check('delivery: and verifies the number', verified.status === 200, verified.body);
  await show('delivery', 'channels');
  await page.look('delivery-channels-sms');
  await show('delivery', 'sms');
  await page.press('Change', OPEN);
  await fill({ enabled: false });
  check('delivery: SMS is off again', await save() === '' && (await phone()).body.code === 'sms_off');
  // A password that an old version left behind.
  await sql("UPDATE config_parameters SET current_value = 'old-password-value' WHERE parameter_key = 'notifications.smtp_password'");
  await show('delivery', 'old-secrets');
  await page.look('delivery-old');
  check('delivery: the old password is never shown', !(await page.js('document.documentElement.outerHTML')).includes('old-password-value') && await page.has('Still stored'), await page.text());
  await page.press('Erase old passwords', OPEN);
  check('delivery: erased', await save() === '' && await one("SELECT COUNT(*) FROM config_parameters WHERE current_value = 'old-password-value'") === '0', await page.text());
});

await part('assistants', async () => {
  const issued = await game('POST', '/api/mcp/tokens', { name: 'Test', scopes: ['empire:read'], days: 5 });
  check('assistants: a player has a token', issued.status < 300, issued.body);
  const key = JSON.stringify(issued.body).match(/"(?:token|secret|value)":"([^"]+)"/)?.[1];
  const ask = async (url = MCP, as = key, tool = 'list_planets', args = {}) => (await call('POST', `${url}/mcp`, { token: as, headers: { accept: 'application/json, text/event-stream' }, body: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: tool, arguments: args } } })).text;
  const works = (text) => text.includes('coordinates') || text.includes('planets');
  const tryIt = async (draft) => {
    await show('assistants', 'test');
    await page.set('#mcp-test-tool, [name=tool]', await page.js("[...document.querySelector('[name=tool]').options].find(o=>o.textContent.startsWith('list_planets')).value"));
    await page.set('[name=userId]', String(buyerId));
    if (draft) await page.set('[name=useDraft]', true);
    await page.press('Test', `${OPEN} form`);
    await page.until(`document.querySelector('${OPEN} [data-verdict]').innerText.length>10`, 8000);
    return page.js(`document.querySelector('${OPEN}').innerText`);
  };
  await soon('assistants: a call works', () => ask(), works);
  check('assistants: the test tool says so too', /Result\s+Allowed/.test(await tryIt()), await page.text());
  await show('assistants', 'policy');
  // The table of tools: closed, then searched and filtered.
  const rows = () => page.js("document.querySelectorAll('[data-tools-table] tbody tr').length");
  check('assistants: the tools are closed at first', await page.js("!document.querySelector('[data-tool-list]').open"));
  await page.look('assistants-tools-closed');
  await page.click('[data-tool-list] > summary');
  const all = await rows();
  check('assistants: open, all are there', all > 30 && await page.has(`${all} tools`), all);
  await page.look('assistants-tools');
  await page.set('#tools-server', 'staff');
  const ofStaff = await rows();
  check('assistants: filtered by server', ofStaff > 0 && ofStaff < all && await page.js("[...document.querySelectorAll('[data-tools-table] tbody tr')].every(r=>r.children[1].innerText.includes('taff'))"), [ofStaff, all]);
  await page.set('#tools-server', '');
  await page.set('#tools-text', 'list planets');
  check('assistants: found by words', await rows() >= 1 && await rows() < all && await page.has('list_planets'), await rows());
  if (await page.js("!!document.querySelector('#tools-access')")) {
    await page.set('#tools-text', '');
    await page.set('#tools-access', 'approval');
    check('assistants: filtered by access', await rows() > 0 && await rows() < all, await rows());
    await page.look('assistants-tools-approval');
    await page.set('#tools-access', '');
  }
  await page.set('#tools-text', 'no such tool');
  check('assistants: or nothing', await page.has('No tool matches.'));
  await page.set('#tools-text', '');
  await page.press('New rule', OPEN);
  await dialogOpen();
  check('assistants: a new rule has no effect chosen', await unanswered(['effect']));
  await page.look('assistants-rule-new');
  const form ={ id: 'no-planets', description: 'Test', effect: 'deny', tools: 'list_planets' };
  for (const [name, value] of Object.entries(form)) await page.set(`dialog [name=${name}]`, value);
  await page.press('Keep in draft', 'dialog');
  check('assistants: the rule is a draft', await page.has('not saved yet'), await page.text());
  await page.look('assistants-draft');
  const tested = await tryDraft();
  async function tryDraft() {
    await page.click('#tab-test');
    await page.ready();
    await page.set('[name=tool]', await page.js("[...document.querySelector('[name=tool]').options].find(o=>o.textContent.startsWith('list_planets')).value"));
    await page.set('[name=userId]', String(buyerId));
    if (await page.js("!!document.querySelector('[name=useDraft]')")) await page.set('[name=useDraft]', true);
    await page.press('Test', `${OPEN} form`);
    await page.until(`document.querySelector('${OPEN} [data-verdict]').innerText.length>10`, 8000);
    return page.js(`document.querySelector('${OPEN}').innerText`);
  }
  check('assistants: the draft would refuse', /Result\s+Refused/.test(tested) && tested.includes('no-planets'), tested);
  await page.look('assistants-tested');
  check('assistants: real calls still work', works(await ask()));
  await page.click('#tab-policy');
  await act('save');
  await dialogOpen();
  await page.look('assistants-save');
  check('assistants: policy saved', await save() === '', await page.text());
  let refused = '';
  await soon('assistants: the real call is refused as tested', async () => { refused = await ask(); return refused; }, (text) => !works(text) && text.includes('tool_not_available'));
  await show('assistants', 'calls');
  check('assistants: the call log names the rule', await page.has('no-planets') || (await page.text()).includes('list_planets'), await page.text());
  await page.look('assistants-calls-some');
  await show('assistants', 'versions');
  await page.look('assistants-versions-some');
  const first = await page.js(`[...document.querySelectorAll('${OPEN} [data-act=restore]')].at(-1).dataset.id`);
  await act('changes', await page.js(`document.querySelector('${OPEN} [data-act=changes]').dataset.id`));
  check('assistants: two versions side by side', await page.has('Compare with version'));
  await page.look('assistants-compare');
  await change('restore', first);
  await soon('assistants: the restored version allows it again', () => ask(), works);

  await show('assistants', 'policy');
  await change('switch', 'player');
  await soon('assistants: switched off, nothing answers', () => ask(), (text) => !works(text));
  await change('switch', 'player');
  await soon('assistants: and on again', () => ask(), works);
  await change('switch', 'staff');
  await show('assistants', 'tokens');
  await page.set(`${OPEN} form [name=name]`, 'Laptop');
  await page.js(`(document.querySelectorAll('${OPEN} form input[type=checkbox]').forEach(n=>n.checked||n.click()),1)`);
  await page.look('assistants-token-new');
  await page.press('Create token', OPEN);
  await sleep(300); await prove();
  check('assistants: the token is shown once', await page.until("!!document.querySelector('code.secret')", 8000), await page.text());
  check('assistants: no progress word stays behind', !(await page.js("document.querySelector('#notices')?.innerText || ''")).includes('Creating'));
  const own = await page.js("document.querySelector('code.secret').textContent");
  const list = await call('POST', `${MCP_STAFF}/mcp`, { token: own, headers: { accept: 'application/json, text/event-stream' }, body: { jsonrpc: '2.0', id: 1, method: 'tools/list' } });
  check('assistants: it opens the staff server', list.text.includes('"tools"'), list.text.slice(0, 400));
  await show('assistants', 'tokens');
  check('assistants: and never again', !(await page.js('document.documentElement.outerHTML')).includes(own));
  await act('revoke');
  await dialogOpen();
  await page.press('Revoke', 'dialog');
  await sleep(300); await prove();
  await soon('assistants: a revoked token opens nothing', () => call('POST', `${MCP_STAFF}/mcp`, { token: own, headers: { accept: 'application/json, text/event-stream' }, body: { jsonrpc: '2.0', id: 1, method: 'tools/list' } }), ({ status }) => status === 401);
  await show('assistants', 'policy');
  await change('switch', 'staff');
});

/** Budgets and approval, once the servers have tools that change something. */
if (await one("SELECT to_regclass('mcp_approvals') IS NOT NULL") === 't') await part('acting', async () => {
  const use = async (url, as, tool, args) => (await call('POST', `${url}/mcp`, { token: as, headers: { accept: 'application/json, text/event-stream' }, body: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: tool, arguments: args } } })).text;
  await show('assistants', 'policy');
  await page.press('New rule', OPEN);
  await dialogOpen();
  for (const [name, value] of Object.entries({ id: `few-units-${RUN}`, description: 'Test', effect: 'allow', tools: 'build_units' })) await page.set(`dialog [name=${name}]`, value);
  await page.click('dialog [data-add-row=budgets]');
  check('acting: a new budget has no measure and no amount', await page.js("document.querySelector('dialog [name=measure]').value===''&&document.querySelector('dialog [name=amount]').value===''"));
  await page.set('dialog [name=measure]', 'ships');
  await page.set('dialog [name=amount]', '5');
  await page.look('acting-budget');
  await page.press('Keep in draft', 'dialog');
  check('acting: the rule with a budget is a draft', await page.has(`few-units-${RUN}`) && await page.has('not saved yet'), await page.text());
  await page.press('New rule', OPEN);
  await dialogOpen();
  for (const [name, value] of Object.entries({ id: `staff-ban-${RUN}`, description: 'Test', effect: 'allow', tools: 'ban_player' })) await page.set(`dialog [name=${name}]`, value);
  await page.press('Keep in draft', 'dialog');
  await act('save');
  await dialogOpen();
  await page.look('acting-save');
  check('acting: policy saved', await save() === '', await page.text());

  // The budget holds for a real call.
  const issued = await game('POST', '/api/mcp/tokens', { name: 'Acts', scopes: ['empire:write'], days: 5 });
  const key = JSON.stringify(issued.body).match(/"(?:token|secret|value)":"([^"]+)"/)?.[1];
  const planetId = Number(await homeOf(buyerId));
  await sql(`INSERT INTO research (user_id) VALUES (${buyerId}) ON CONFLICT DO NOTHING;
    UPDATE research SET combustion_drive = 2 WHERE user_id = ${buyerId};
    UPDATE planets SET shipyard = 2, metal = 1000000, crystal = 1000000, metal_storage = 10, crystal_storage = 10 WHERE id = ${planetId}`);
  const build = (quantity) => use(MCP, key, 'build_units', { planetId, unitType: 'small_cargo', quantity, commandId: randomUUID() });
  await soon('acting: ten units are more than the budget ever allows', () => build(10), (text) => text.includes('more than the policy ever allows at once'));
  const within = await build(5);
  check('acting: five are built', JSON.parse(within).result?.isError !== true && !within.includes('"error"'), within);
  const further = await build(1);
  check('acting: one more has to wait', further.includes('more than the policy allows for now. Try again in'), further);

  // Staff: the tool only asks.
  await change('switch', 'staff');
  await show('assistants', 'tokens');
  const writes = "[...document.querySelectorAll('[role=tabpanel]:not([hidden]) form input[type=checkbox]')]";
  check('acting: no access is ticked beforehand', await page.js(`${writes}.length>6&&${writes}.every(n=>!n.checked)`));
  check('acting: what changes something says so', await page.has('(Changes something)'), await page.text());
  await page.set(`${OPEN} form [name=name]`, 'Acts');
  await page.js(`(document.querySelector('${OPEN} form input[value="players:write"]').click(),1)`);
  await page.look('acting-token');
  await page.press('Create token', OPEN);
  await sleep(300); await prove();
  await page.until("!!document.querySelector('code.secret')", 8000);
  const own = await page.js("document.querySelector('code.secret').textContent");
  const target = await register(`Target${RUN}`);
  const asked = await use(MCP_STAFF, own, 'ban_player', { userId: Number(target), endsAtUnix: null, reason: 'browser test', commandId: randomUUID() });
  check('acting: a ban waits for approval', asked.includes('waiting'), asked);
  check('acting: and nobody is banned', await one(`SELECT is_banned FROM users WHERE id = ${target}`) === 'f');
  await show('assistants', 'calls');
  check('acting: the call log says so', await page.has('Asked for approval') && await page.has('Request ') && await page.has('More than a rule allows for now'), await page.text());
  await page.look('acting-calls');

  // The right to approve can be put into a role.
  await show('staff', 'roles');
  await page.press('New role', OPEN);
  await dialogOpen();
  check('acting: the right to approve has words', await page.has('Approve what assistants of staff ask for') && !await page.js("document.querySelector('dialog input[value=\"mcp:approve\"]').checked"));
  await page.js("(document.querySelector('dialog input[value=\"mcp:approve\"]').click(),1)");
  await fill({ name: `approver_${RUN}`, description: 'Approves' });
  await page.look('acting-role');
  check('acting: the role with it is created', await save() === '', await page.text());
  check('acting: and holds it', await one(`SELECT COUNT(*) FROM role_permissions JOIN roles ON roles.id = role_id JOIN permissions ON permissions.id = permission_id WHERE roles.name = 'approver_${RUN}' AND permissions.name = 'mcp:approve'`).catch(String) === '1');
  await show('assistants', 'policy');
  await change('switch', 'staff');
});

await part('anticheat', async () => {
  await show('anticheat-rules', 'rules');
  await act('edit', 'pushing');
  await dialogOpen();
  const choices = () => page.js("[...document.querySelectorAll('#edit-action option:not([disabled])')].map(n=>n.value).join()");
  check('anticheat: gifts are never offered a ban', await choices() === 'note,flag' && await page.js("!document.querySelector('#edit-strongEvidence')&&!document.querySelector('#edit-banHours')"), await choices());
  await page.look('anticheat-edit');
  await fill({ mode: 'observe', severity: '4' });
  check('anticheat: the rule observes', await save() === '', await page.text());
  await page.look('anticheat-rules-changed');
  check('anticheat: stored with a version', (await one("SELECT MAX(version) FROM antiabuse_rule_versions WHERE rule_key = 'pushing'").catch(String)) === '1');
  await act('history', 'pushing');
  await dialogOpen();
  await page.look('anticheat-history');
  await page.press('Close', 'dialog');

  // Three gifts to stronger players. The rule only writes down what it saw.
  const names = [`Rich${RUN}`, `Richer${RUN}`];
  const friends = [await register(names[0]), await register(names[1])];
  for (const [user, points] of [[buyerId, 2000], [friends[0], 9000], [friends[1], 9000]]) await sql(`INSERT INTO player_scores (user_id, total_score) VALUES (${user}, ${points}) ON CONFLICT (user_id) DO UPDATE SET total_score = ${points}`);
  for (const user of [friends[0], friends[1], friends[0]]) {
    const flight = await send(await homeOf(user), 100000);
    await sleep(1000);
    await overdue(flight);
    await soon('anticheat: a gift arrives', () => one(`SELECT status FROM fleets WHERE id = ${flight}`), (status) => status !== 'outbound');
  }
  await soon('anticheat: the trial finds them', () => one("SELECT COUNT(*) FROM antiabuse_findings WHERE is_trial AND rule_key = 'pushing'"), (count) => Number(count) > 0, 30000);
  check('anticheat: and opens no case', await one("SELECT COUNT(*) FROM antiabuse_findings WHERE rule_key = 'pushing' AND case_id IS NOT NULL") === '0');
  await show('anticheat-rules', 'trials');
  check('anticheat: the page names both players', await page.has(buyer) && (await page.has(names[0]) || await page.has(names[1])), await page.text());
  await page.look('anticheat-trials-some');
  await show('anticheat-rules', 'rules');
  await change('reset', 'pushing');
  check('anticheat: the default is back', (await page.js(`[...document.querySelectorAll('${OPEN} tbody tr')].find(r=>r.innerText.includes('One-sided transfers')).innerText`)).includes('Active'));
});

await part('staff', async () => {
  await show('staff', 'grants');
  await page.look('staff-grants-some');
  await sql(`DELETE FROM staff_role_grants WHERE user_id <> ${bossId}`);
  await show('staff', 'grants');
  await act('revoke');
  await dialogOpen();
  const refused = await save();
  check('staff: the last superadmin stays', refused.includes('The last superadmin cannot be removed.'), refused);
  await page.look('staff-last-superadmin');
  await page.press('Cancel', 'dialog');

  await show('staff', 'roles');
  await page.press('New role', OPEN);
  await dialogOpen();
  await page.look('staff-role-new');
  const box = (right) => page.js(`(()=>{const n=document.querySelector('dialog input[value="${right}"]');n.click();return 1})()`);
  await box('shop:analytics');
  await page.set('dialog [data-find-right]', 'user:read');
  check('staff: a filtered permission remains selected', await page.js(`document.querySelector('dialog input[value="shop:analytics"]').checked &&
    document.querySelector('dialog input[value="shop:analytics"]').closest('.field-check').hidden &&
    !document.querySelector('dialog input[value="user:read"]').closest('.field-check').hidden &&
    document.querySelector('dialog [data-right-total]').textContent.includes('1 selected')`));
  await fill({ name: `shop_viewer_${RUN}`, description: 'Sees the shop' });
  check('staff: role created', await save() === '', await page.text());
  const helper = `Helper${RUN}`;
  const helperId = await register(helper);
  await show('staff', 'grants');
  await page.press('Give role', OPEN);
  await dialogOpen();
  await page.look('staff-give');
  const role = await one(`SELECT id FROM roles WHERE name = 'shop_viewer_${RUN}'`);
  check('staff: "Give role" chooses nothing beforehand', await unanswered(['roleId', 'where', 'length']));
  await page.set('#edit-userId', String(helperId));
  await page.click('dialog [data-edit] button[type=submit]');
  check('staff: and accepts no missing answer', await page.js("['roleId','where','length'].every(name=>!document.querySelector('#edit-'+name+'-error').hidden)&&document.querySelector('dialog [data-review]').hidden"));
  check('staff: number and date are asked only when needed', await page.js("document.querySelector('#edit-universeId').closest('.field').hidden&&document.querySelector('#edit-expiresAtUnix').closest('.field').hidden"));
  await page.set('#edit-where', 'one');
  await page.set('#edit-length', 'limited');
  await page.set('#edit-roleId', role);
  check('staff: the role preview lists the rights and the scope offers named universes',
    await page.js(`document.querySelector('dialog [data-rights-preview] code')?.textContent === 'shop:analytics' &&
      [...document.querySelectorAll('dialog #edit-universeId option')].some(option => option.value && option.textContent.includes('(#' + option.value + ')'))`));
  await page.click('dialog [data-edit] button[type=submit]');
  check('staff: one universe needs its number, an end its date', await page.js("['universeId','expiresAtUnix'].every(name=>!document.querySelector('#edit-'+name+'-error').hidden)"));
  await page.look('staff-give-missing');
  await fill({ userId: String(helperId), roleId: role, where: 'everywhere', length: 'no_end' });
  await page.look('staff-give-review');
  check('staff: role given', await save() === '', await page.text());
  const grant = await page.js(`[...document.querySelectorAll('${OPEN} tbody tr')].find(r=>r.innerText.includes('${helper}')).querySelector('[data-act=code]').dataset.id`);
  await act('code', grant);
  await dialogOpen();
  await save();
  await page.until("!!document.querySelector('[data-code] code, code.secret')");
  const activation = await page.js("document.querySelector('[data-code] code, code.secret').textContent.trim()");

  // The new member of staff sees what the role covers and nothing else.
  const second = await browser();
  try {
    const theirs = await second.tab();
    await enter(theirs, base, helper, activation);
    const menu = await theirs.js("[...document.querySelectorAll('.rail a')].map(a=>a.textContent.trim())");
    check('staff: the menu follows the rights', menu.includes('Shop') && !menu.some((name) => ['Game settings', 'Universes', 'Payments', 'Ads', 'Staff and roles', 'Assistants', 'Retention', 'Cheating rules', 'Email and SMS', 'Bots', 'Database servers'].includes(name)), menu);
    await theirs.go(`${base}/shop`);
    await theirs.ready();
    check('staff: no buttons that would be refused', !(await theirs.js("[...document.querySelectorAll('main button')].map(b=>b.textContent.trim())")).some((name) => /Change|New|Take/.test(name)));
    await theirs.look('shop-viewer');
    await theirs.go(`${base}/settings`);
    check('staff: a page without its right is not there', (await theirs.js("document.querySelector('h1').textContent")) !== 'Game settings');
    const prefix = new URL(base).pathname;
    const requests = [['GET', 'settings'], ['PATCH', 'settings'], ['GET', 'universes'], ['POST', 'universes'], ['GET', 'payments/orders'], ['GET', 'ads'], ['GET', 'communications'], ['PUT', 'communications/email'], ['GET', 'settings/old-secrets'], ['POST', 'settings/old-secrets/erasure'], ['GET', 'sign-in-providers'], ['GET', 'mcp/policy'], ['POST', 'mcp/policy'], ['GET', 'anticheat/rules'], ['GET', 'staff'], ['GET', 'roles'], ['POST', 'roles'], ['GET', 'bots'], ['PUT', 'promotions/matrix']];
    for (const [method, path] of requests) {
      const status = await theirs.js(`fetch('${prefix}/api/admin/${path}',{method:'${method}',headers:{'content-type':'application/json'}${method === 'GET' ? '' : ",body:'{}'"}}).then(r=>r.status)`);
      check(`staff: ${method} ${path} is refused`, status === 403, status);
    }
  } finally { await second.close(); }
  await show('staff', 'grants');
  await change('revoke', await page.js(`[...document.querySelectorAll('${OPEN} tbody tr')].find(r=>r.innerText.includes('${helper}')).querySelector('[data-act=revoke]').dataset.id`));
  await show('staff', 'roles');
  await act('delete', role);
  await dialogOpen();
  check('staff: role deleted', await save() === '', await page.text());
});

await part('providers', async () => {
  // A player who has linked the account of the sign-in provider.
  const guest = `Guest${RUN}`;
  const guestId = await register(guest);
  // The stand-in knows one person only; an earlier run may have linked them.
  await sql('DELETE FROM auth_external_identities');
  const travel = async (path, groups, as) => {
    const started = await fetch(`${API}${path}`, { method: 'POST', headers: { 'content-type': 'application/json', ...(as ? { authorization: `Bearer ${as}` } : {}) }, body: JSON.stringify({ provider: 'authentik', next: '/fleet' }) });
    const { data } = await started.json();
    const back = await agree(data.url, groups);
    return call('POST', '/api/auth/oauth/callback', { body: { provider: 'authentik', ...back }, headers: { 'x-universus-oauth-browser': started.headers.get('x-universus-oauth-browser') } });
  };
  const linked = await travel('/api/auth/oauth/link', [], await signIn(guest));
  check('providers: a player links the account', linked.body?.data?.step === 'linked', linked.body);
  const held = async () => (await sql(`SELECT roles.name FROM staff_role_grants JOIN roles ON roles.id = role_id WHERE user_id = ${guestId}`)).map(([name]) => name).join();
  const enterAs = (groups) => travel('/api/auth/oauth/start', groups);
  await enterAs(['helpers']);
  check('providers: a group gives nothing at first', await held() === '', await held());

  await show('staff', 'providers');
  check('providers: the provider is offered', await page.has('authentik'), await page.text());
  await act('edit', 'authentik');
  await dialogOpen();
  await page.click('dialog [data-add-row]');
  check('providers: no role is chosen beforehand', await unanswered(['role']));
  check('providers: superadmin cannot be chosen', await page.js("![...document.querySelector('dialog [name=role]').options].some(o=>o.value==='superadmin')"));
  await page.look('staff-mapping-new');
  await fill({ '[name=group]': 'helpers', '[name=role]': 'support' });
  check('providers: mapping saved', await save() === '' && await page.has('helpers'), await page.text());
  await page.look('staff-providers-some');
  await soon('providers: the next sign-in gives the role', async () => { await enterAs(['helpers', 'others']); return held(); }, (roles) => roles === 'support', 20000, 1000);
  check('providers: with an end', await one(`SELECT expires_at > now() AND expires_at <= now() + INTERVAL '24 hours 1 minute' FROM staff_role_grants WHERE user_id = ${guestId}`) === 't');
  await show('staff', 'grants');
  check('providers: staff see it', await page.has(guest), await page.text());
  await page.look('staff-grants-provider');
  await enterAs(['others']);
  check('providers: without the group the role is gone', await held() === '', await held());
  await show('staff', 'providers');
  await change('reset', 'authentik');
  check('providers: the settings of the server count again', await page.has('No roles'), await page.text());
  await enterAs(['helpers']);
  check('providers: and the group gives nothing', await held() === '', await held());
});

await part('retention', async () => {
  await show('retention');
  // The first deletion waits for a person who has seen what it would take.
  if (await one('SELECT COUNT(*) FROM retention_approvals') === '0') {
    check('retention: nothing is deleted before an approval', await page.has('Nothing is deleted yet.') && !await page.has('Approve deletion'));
    const old = await register(`Old${RUN}`);
    const kept = await register(`Kept${RUN}`);
    for (const id of [old, kept]) await sql(`INSERT INTO notifications (user_id, notification_type_id, title, message, created_at) VALUES (${id}, (SELECT MIN(id) FROM notification_types), 'Old', 'browser test', now() - INTERVAL '7 months')`);
    const left = async () => (await sql(`SELECT user_id FROM notifications WHERE user_id IN (${old}, ${kept}) AND message = 'browser test' ORDER BY 1`)).join();

    await act('place');
    await dialogOpen();
    check('holds: no day is suggested', await page.js("document.querySelector('#edit-reviewOn').value===''"));
    const day = (days) => new Date(Date.now() + days * 86400000).toISOString().slice(0, 10);
    await page.set('#edit-userId', String(kept));
    await page.set('#edit-reviewOn', day(-1));
    await page.click('dialog [data-edit] button[type=submit]');
    check('holds: a day that is over is refused', await page.has('Choose a day from'), await page.text());
    await fill({ userId: String(kept), reviewOn: day(30) });
    await page.set('#edit-reason', 'short');
    check('holds: the reason has to be long enough', await page.js("document.querySelector('#edit-reason').minLength===10") && await page.has('At least 10 characters'));
    await page.look('holds-place');
    check('holds: placed', await save() === '', await page.text());
    check('holds: listed with its person', await page.has(`Kept${RUN}`) && await page.has('browser test'), await page.text());
    await page.look('holds');

    await act('count');
    await page.until("document.querySelector('main').innerText.includes('would be deleted now')", 15000);
    const row = await page.js("[...document.querySelectorAll('[data-deletion] tbody tr')].find(r=>r.innerText.startsWith('Notifications')).innerText");
    check('retention: the dry run counts, the hold apart', /\b1\s+1\b/.test(row), row);
    check('retention: money without a period is never deleted', await page.has('Never deleted until set'));
    check('retention: counting deletes nothing', await left() === [old, kept].join(), await left());
    await page.look('retention-counted');
    await change('change', 'chat', { months: '3' });
    check('retention: a period is changed', await one("SELECT months FROM retention_settings WHERE category = 'chat' ORDER BY id DESC LIMIT 1") === '3');
    await act('change', 'chat');
    await fill({ months: '12' });
    check('retention: longer than usual wants a longer reason', await page.has('At least 20 characters'), await page.text());
    await page.look('retention-longer');
    await page.press('Back', 'dialog');
    await page.press('Cancel', 'dialog');
    await act('approve');
    await dialogOpen();
    await page.look('retention-approve');
    check('retention: approved', await save() === '', await page.text());
    check('retention: and never asked again', !await page.has('Approve deletion') && await page.has('Approved'), await page.text());
    check('retention: the numbers are kept with the approval', (await one("SELECT counted->>'notifications' FROM retention_approvals")) === '1');
    await soon('retention: the old record goes, the one on hold stays', left, (ids) => ids === String(kept), 100000, 1000);
    // Late, or given up for today: the tables that the job has closed tell.
    console.log(`     closed tables: ${await one("SELECT string_agg(rule || ' ' || COALESCE(last_error, 'done'), ', ' ORDER BY finished_at) FROM retention_run_counts WHERE finished_at IS NOT NULL")}`);
    await show('retention');
    await page.look('retention-approved');

    const hold = await page.js("document.querySelector('[data-holds] [data-act=review]').dataset.id");
    await change('review', hold, { reviewOn: day(60) });
    check('holds: looked at again', await one(`SELECT review_on::TEXT FROM privacy_legal_holds WHERE user_id = ${kept} AND released_at IS NULL`) === day(60));
    await change('release', hold);
    check('holds: lifted', await page.has('No account is on hold.'), await page.text());
  }
  await page.js("([...document.querySelectorAll('[data-evidence] button')].find(b=>b.textContent.trim().startsWith('Change'))?.setAttribute('data-first',''),1)");
  await page.click('[data-first]');
  await dialogOpen();
  await page.look('retention-edit');
  await fill({ evidenceRetentionMonths: '3' });
  check('retention: saved', await save() === '', await page.text());
  check('retention: the page shows it', await page.has('3 months'), await page.text());

  // The clean-up: a finished message of 40 days ago goes, one of today stays.
  for (const who of ['Early', 'Today']) {
    const id = await register(`${who}${RUN}`);
    const asked = await call('POST', '/api/privacy/requests', { token: await signIn(`${who}${RUN}`), body: { requestType: 'export', idempotencyKey: randomUUID() } });
    if (asked.status >= 300) throw Error(asked.text);
    await sql(`UPDATE privacy_outbox SET status = 'cancelled', lease_owner = NULL, lease_expires_at = NULL${who === 'Early' ? ", updated_at = now() - INTERVAL '40 days'" : ''} WHERE user_id = ${id}`);
  }
  const left = async () => (await sql(`SELECT username FROM privacy_outbox JOIN users ON users.id = user_id WHERE username IN ('Early${RUN}', 'Today${RUN}') ORDER BY 1`)).join();
  check('retention: two messages before', await left() === `Early${RUN},Today${RUN}`, await left());
  await act('run');
  await dialogOpen();
  check('retention: no number of days is suggested', await page.js("document.querySelector('#ask-outboxRetentionDays').value===''"));
  await page.look('retention-run');
  await page.set('#ask-outboxRetentionDays', '30');
  await page.click('dialog button[type=submit]');
  await sleep(300); await prove();
  await soon('retention: only the old message is gone', left, (names) => names === `Today${RUN}`);
  check('retention: the page says what it did', await page.until("(document.querySelector('#notices')?.innerText||'').length>10"), await page.text());
  await page.look('retention-done');
});

// Every page and every tab as it is at the end, with what the parts left there.
await part('pages', async () => {
  const servers = await page.js("fetch(location.pathname.split('/').slice(0,2).join('/')+'/api/admin/shards').then(r=>r.status)");
  if (servers === 404) console.log('NOT DRIVEN: the page of the database servers, its route is not built');
  for (const view of ['settings', 'universes', 'bots', 'shards', 'payments', 'shop', 'ads', 'delivery', 'assistants', 'anticheat-rules', 'staff', 'retention']) {
    if (view === 'shards' && servers === 404) continue;
    await show(view);
    const tabs =await page.js("[...document.querySelectorAll('main [role=tab]')].map(n=>n.id)");
    for (const tab of tabs.length ? tabs : ['']) {
      if (tab) await page.click(`#${tab}`);
      await page.ready();
      check(`pages: ${view} ${tab} has no fault`, await page.js("!document.querySelector('main .error-state, main [data-retry]')"), await page.text());
      await page.look(`all-${view}${tab.replace('tab', '')}`);
    }
  }
});

check('every change is in the audit log', Number(await one('SELECT COUNT(*) FROM staff_audit_log')) > 10);
await chrome.close();
console.log(`${counts.checks} checks, ${counts.failures} failures`);
process.exit(counts.failures ? 1 : 0);
