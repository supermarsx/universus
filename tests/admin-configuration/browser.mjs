// The configuration, commerce, platform and access pages in a real browser,
// against the real services. `stack.rs` starts those and runs this. Settings
// from the environment, besides the addresses that it gives:
//   CHROME  the browser program
//   AXE     axe.min.js; without it accessibility is not checked, and that fails
//   SHOTS   a directory for screenshots; none are made without it
//   ONLY    names of parts to run, separated by commas
import { randomUUID } from 'node:crypto';
import {
  ADMIN, API, MCP, MCP_STAFF, PASSWORD, RUN, browser, call, check, codeIn, counts, enter, one, pay, refunded, register, signIn, slug, sleep, sql, staffCommand, totp
} from './driver.mjs';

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
  if (!await on.until(`!!document.querySelector(${JSON.stringify(`${inside} ${button}`)})`, 8000)) throw Error(`no button ${button}: ${(await on.text()).slice(0, 900)}`);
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
  if (await on.js("document.querySelector('#edit-reason').tagName!=='SELECT'")) await on.set('#edit-reason', REASON);
  await on.click('dialog [data-review] button[type=submit]');
  for (let i = 0; i < 200; i += 1) {
    await sleep(60);
    if (await prove(on)) continue;
    if (!await on.js("!!document.querySelector('dialog.editor')")) { await sleep(150); await on.ready(); return ''; }
    const stays = await on.js("(()=>{const d=document.querySelector('dialog.editor');if(!d)return '';const e=d.querySelector('[data-conflict]:not([hidden]),.form-feedback.is-error,.field-error:not([hidden])');return e?d.innerText:''})()");
    if (stays) return stays;
  }
  return on.js("document.querySelector('dialog.editor').innerText");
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

/** Tries until the answer is right, for services that look every few seconds. */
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

await part('universes', async () => {
  await show('universes', 'list');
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
  await page.press('Create universe', OPEN);
  await fill({ name: `Second ${RUN}`, speed: '2' });
  check('universes: a second one is created', await save() === '');
  const second = await one(`SELECT id FROM universes WHERE name = 'Second ${RUN}'`);
  await change('state-online', second, null);
  check('universes: and opened', (await page.js(`[...document.querySelectorAll('${OPEN} .panel')].find(n=>n.querySelector('h2').textContent==='Second ${RUN}').innerText`)).includes('Open'));
  await page.look('universes-two');
  await show('universes', 'merge');
  await page.look('universes-merge');
});

// Runs with the announcement or, on a gateway without it, with the plan alone.
await part('merge', async () => {
  const [from, into] = [`Old ${RUN}`, 'Universus Prime'];
  await show('universes', 'list');
  await page.press('Create universe', OPEN);
  await fill({ name: from, speed: '1' });
  await save();
  const source = await one(`SELECT id FROM universes WHERE name = '${from}'`);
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
  await page.set('#announce-landingHours', '1');
  await page.press('Announce merge', `${OPEN} form`);
  await dialogOpen();
  await page.press('Announce merge', 'dialog');
  await sleep(300); await prove();
  check('merge: announced', await page.has('Announced') && await page.has('Under way', 100) | await page.has('Still under way'), await page.text());
  await page.look('merge-announced');
  // Cancel, and both go on; then announce again and let the time pass.
  await act('cancel');
  await dialogOpen();
  await page.press('Cancel merge', 'dialog');
  await sleep(300); await prove();
  check('merge: cancelled', await page.has('Cancelled'), await page.text());
  check('merge: both universes are open again', await one(`SELECT COUNT(*) FROM universes WHERE id IN (1, ${source}) AND landing_until IS NULL`) === '2');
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
  await sql(`UPDATE universe_merges SET landing_until = now() - INTERVAL '1 minute' WHERE phase = 'announced'; UPDATE universes SET landing_until = now() - INTERVAL '1 minute' WHERE landing_until IS NOT NULL`);
  await soon('merge: the scheduler carries it out by itself', () => one('SELECT phase FROM universe_merges ORDER BY requested_at DESC LIMIT 1'), (phase) => phase === 'done', 90000, 1000);
  check('merge: the player has moved', await universeOf() === '1', await universeOf());
  await show('universes', 'merge');
  check('merge: the page says so', await page.has('Done') && await page.has('Finished'), await page.text());
  await page.look('merge-done');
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
  await page.look('payments-orders-one');
  await act('open', order.id);
  check('payments: with its Dark Matter', await page.has('Dark Matter of this order'));
  await page.look('payment-order');
  await act('refund', undefined);
  await dialogOpen();
  await page.look('payment-refund');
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
  await fill({ code, amount: '77' });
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
  await fill({ price: '500' });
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

  await show('shop', 'purchases');
  await page.look('shop-purchases');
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
  await fill({ name: 'Test ad', title: `Hello ${RUN}`, action: 'Look', linkUrl: 'https://example.com/x', imageId: image, imageText: 'A box', '#edit-placements-0': true });
  check('ads: campaign created', await save() === '', await page.text());
  await soon('ads: players see it without a restart', slot, ({ body }) => body.data?.title === `Hello ${RUN}`, 20000, 1500);
  check('ads: with its picture', (await fetch(`${API}/api/ads/images/${image}`, { headers: { authorization: `Bearer ${token}` } })).headers.get('content-type')?.startsWith('image/'));
  await page.look('ads-campaigns-one');
  await show('ads', 'counts');
  await page.look('ads-counts-one');
  await show('ads', 'campaigns');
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
  await page.press('Cancel', 'dialog');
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
  await page.press('New rule', OPEN);
  await dialogOpen();
  await page.look('assistants-rule-new');
  const form = { id: 'no-planets', description: 'Test', effect: 'deny', tools: 'list_planets' };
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

await part('anticheat', async () => {
  await show('anticheat-rules', 'rules');
  await act('edit', 'pushing');
  await dialogOpen();
  await page.look('anticheat-edit');
  await fill({ mode: 'observe', severity: '4' });
  check('anticheat: the rule observes', await save() === '', await page.text());
  await page.look('anticheat-rules-changed');
  check('anticheat: stored with a version', (await one("SELECT MAX(version) FROM antiabuse_rule_versions WHERE rule_key = 'pushing'").catch(String)) === '1');
  await act('history', 'pushing');
  await dialogOpen();
  await page.look('anticheat-history');
  await page.press('Close', 'dialog');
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
  await fill({ name: `shop_viewer_${RUN}`, description: 'Sees the shop' });
  check('staff: role created', await save() === '', await page.text());
  const helper = `Helper${RUN}`;
  const helperId = await register(helper);
  await show('staff', 'grants');
  await page.press('Give role', OPEN);
  await dialogOpen();
  await page.look('staff-give');
  const role = await one(`SELECT id FROM roles WHERE name = 'shop_viewer_${RUN}'`);
  await fill({ userId: String(helperId), roleId: role });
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
  await show('staff', 'providers');
  await page.look('staff-providers-some');
});

await part('retention', async () => {
  await show('retention');
  await page.js("([...document.querySelectorAll('main button')].find(b=>b.textContent.trim().startsWith('Change'))?.setAttribute('data-first',''),1)");
  await page.click('[data-first]');
  await dialogOpen();
  await page.look('retention-edit');
  await fill({ evidenceRetentionMonths: '3' });
  check('retention: saved', await save() === '', await page.text());
  check('retention: the page shows it', await page.has('3 months'), await page.text());
});

check('every change is in the audit log', Number(await one('SELECT COUNT(*) FROM staff_audit_log')) > 10);
await chrome.close();
console.log(`${counts.checks} checks, ${counts.failures} failures`);
process.exit(counts.failures ? 1 : 0);
