// The main journeys with the keyboard alone, on a window of 320 pixels and on a
// laptop at 200 % zoom: sign up, build, research, send a fleet, attack, trade,
// buy, chat, and approve what an assistant asked for on the admin site.
// Nothing here clicks or focuses by script: what Tab does not reach fails.
import { randomUUID } from 'node:crypto';
import { RUN as PART, browser, call, check, emailOf, one, register, signIn, sleep, sql, totp, GAME, PASSWORD } from '../admin-configuration/driver.mjs';
import { SIZES, atFocus, startTour } from './checks.mjs';
import { FRIEND, RIVAL, STAFF, makeStaff } from './world.mjs';

const KEYS = { Tab: 9, Enter: 13, Escape: 27, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40 };
async function press(page, key, modifiers = 0) {
  const text = { Enter: '\r', ' ': ' ' }[key];
  const about = { key, code: key === ' ' ? 'Space' : key, windowsVirtualKeyCode: KEYS[key], modifiers };
  await page.cdp('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', ...about, ...(text ? { text } : {}) });
  await page.cdp('Input.dispatchKeyEvent', { type: 'keyUp', ...about });
}

/** Tab until the focus is on a match, which then has to be in sight and marked. */
async function reach(page, selector, limit = 220) {
  const matches = `!!document.activeElement?.matches(${JSON.stringify(selector)})`;
  for (let step = 0; step <= limit; step += 1) {
    if (await page.js(matches)) {
      await sleep(80);
      const at = await atFocus(page);
      if (!at.marked || !at.inside || !at.seen) throw Error(`the focus cannot be seen: ${JSON.stringify(at)}`);
      return;
    }
    await press(page, 'Tab');
  }
  throw Error(`Tab does not reach ${selector}; it is at ${JSON.stringify(await atFocus(page))}`);
}
async function type(page, selector, text) {
  await reach(page, selector);
  await page.type(String(text));
}
async function use(page, selector, key = 'Enter') {
  await reach(page, selector);
  await press(page, key);
}
async function expect(page, what, condition, ms = 15000) {
  if (!await page.until(condition, ms)) throw Error(`${what}: ${(await page.text()).slice(-900)}`);
}
const rows = async (query, ms = 8000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(200)) if (Number(await one(query)) > 0) return true;
  return false;
};
const inDialog = (rest) => `dialog[open] ${rest}`;

export async function keyboard(world) {
  const chrome = await browser();
  for (const size of ['narrow', 'zoom-200']) {
    const format = SIZES[size];
    const page = await chrome.tab();
    await page.cdp('Network.clearBrowserCookies');
    await page.size(...format);
    const name = `Keys${size.slice(0, 1)}${PART}`;
    let player;
    let home;
    const journey = async (what, run) => {
      let problem = '';
      page.errors.length = 0;
      try { await run(); } catch (error) { problem = error.stack; }
      if (!problem && page.errors.length) problem = page.errors.join('; ');
      check(`keyboard ${size}: ${what}`, !problem, problem);
      return !problem;
    };
    const open = async (address) => {
      await page.go(address.startsWith('http') ? address : `${GAME}${address}`);
      await startTour(page);
    };

    const isIn = await journey('sign up', async () => {
      await sql('DELETE FROM auth_login_throttles');
      await open('/register');
      await type(page, '[name=username]', name);
      await type(page, '[name=email]', emailOf(name));
      await type(page, '[name=password]', PASSWORD);
      await type(page, '[name=password_confirm]', PASSWORD);
      await use(page, '[name=accept_terms]', ' ');
      await use(page, '[name=confirm_age]', ' ');
      await use(page, '#register-form [type=submit]');
      await expect(page, 'the account is made', "location.pathname!=='/register'", 30000);
    });
    if (!isIn) await register(name);
    player = Number(await one(`SELECT id FROM users WHERE username = '${name}'`));
    home = Number(await one(`SELECT MIN(id) FROM planets WHERE user_id = ${player}`));
    // Somebody who has played for a while, or most orders would be refused.
    await sql(`UPDATE users SET email_verified = TRUE, created_at = now() - interval '90 days' WHERE id = ${player}`);
    await sql(`UPDATE planets SET metal = 900000, crystal = 900000, deuterium = 900000, last_resource_update = now(), metal_storage = 8, crystal_storage = 8, deuterium_tank = 8, solar_plant = 12, robotics_factory = 4, research_lab = 6, shipyard = 6,
      small_cargo = 300, large_cargo = 100, light_fighter = 500 WHERE id = ${home}`);
    await sql(`INSERT INTO research (user_id) VALUES (${player}) ON CONFLICT DO NOTHING`);
    await sql(`UPDATE research SET energy_technology = 3, combustion_drive = 6, impulse_drive = 3, computer_technology = 6 WHERE user_id = ${player}`);
    await sql(`INSERT INTO player_scores (user_id, total_score) SELECT id, 100000 FROM users WHERE id IN (${player}, ${world.ids[RIVAL]}) ON CONFLICT (user_id) DO UPDATE SET total_score = 100000`);
    await sql(`INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind) VALUES (1, ${player}, 50000, 0, 'staff_adjustment')`);
    // Not the friend: planets under attack cannot trade.
    const [galaxy, system, position] = world.target[0];

    if (!isIn) await open('/login');
    if (!isIn) {
      await type(page, '#email', emailOf(name));
      await type(page, '#password', PASSWORD);
      await press(page, 'Enter');
      await page.until("location.pathname!=='/login'");
    }

    await journey('read about a building', async () => {
      await open('/buildings');
      await use(page, '[data-thing=b-metal_mine]');
      await expect(page, 'the window opens', "!!document.querySelector('dialog.thing-window[open] h2')");
      await press(page, 'Escape');
      await expect(page, 'Escape closes it', "!document.querySelector('dialog.thing-window')");
      if (!await page.js("document.activeElement.matches('[data-thing=b-metal_mine]')")) throw Error('the focus does not go back to the name');
    });
    await journey('build', async () => {
      await open('/buildings');
      await use(page, '[data-card=metal_mine] [data-build]');
      if (!await rows(`SELECT COUNT(*) FROM construction_queue WHERE planet_id = ${home}`)) throw Error(await page.text());
      await expect(page, 'the page says so', "!!document.querySelector('#notices .notice.good')&&!!document.querySelector('.queue-item')");
      await sleep(600);
      if (await page.js('document.activeElement===document.body')) throw Error('the focus is lost after the order');
    });
    await journey('research', async () => {
      await open('/research');
      await use(page, '[data-research]:not([disabled], [aria-disabled="true"])');
      await expect(page, 'the page says so', "!!document.querySelector('#notices .notice.good')&&!!document.querySelector('.queue-item')");
    });
    const fly = async (mission) => {
      await type(page, '[data-ship=small_cargo], [data-ship=light_fighter]', 5);
      const chosen = () => page.js("document.querySelector('[name=mission]:checked').value");
      await reach(page, '[name=mission]');
      for (let step = 0; step < 12 && await chosen() !== mission; step += 1) await press(page, 'ArrowRight');
      if (await chosen() !== mission) throw Error('the arrows do not choose a mission');
      for (const [field, value] of Object.entries({ galaxy, system, position })) {
        await reach(page, `#fleet-${field}`);
        // Tab selects what a field holds, so typing replaces it.
        await page.type(String(value));
        if (Number(await page.js(`document.querySelector('#fleet-${field}').value`)) !== value) throw Error(`${field} is not what was typed`);
      }
      await use(page, '#fleet-form [type=submit]');
      if (!await rows(`SELECT COUNT(*) FROM fleets WHERE user_id = ${player} AND mission_type = '${mission}'`)) throw Error((await page.text()).slice(-1200));
      await expect(page, 'the page says so', "!!document.querySelector('#notices .notice.good')");
    };
    await journey('send a fleet', async () => { await open('/fleet'); await fly('transport'); });
    await journey('attack from the galaxy', async () => {
      await open(`/galaxy?at=${galaxy}:${system}:${position}`);
      await use(page, `a[href*="mission=attack&to=${galaxy}:${system}:${position}"]`);
      await expect(page, 'the fleet page opens', "location.pathname==='/fleet'&&!!document.querySelector('#fleet-form [data-ship]')");
      await startTour(page);
      await fly('attack');
    });
    await journey('trade', async () => {
      const token = await signIn(FRIEND);
      const from = Number(await one(`SELECT MIN(id) FROM planets WHERE user_id = ${world.ids[FRIEND]}`));
      const listed = await call('POST', '/api/marketplace/listings', { token, body: { commandId: randomUUID(), planetId: from, offered: { resource: 'metal', amount: 10000 }, wanted: { resource: 'crystal', amount: 5000 }, ships: { large_cargo: 2, small_cargo: 0 } } });
      if (listed.status >= 300) throw Error(listed.text);
      await open('/marketplace');
      await use(page, `[data-accept="${listed.body.data.id ?? listed.body.data.listing?.id}"]`);
      await expect(page, 'the question opens', "!!document.querySelector('dialog[open]')");
      await type(page, inDialog('[name=large_cargo]'), 5);
      await use(page, inDialog('[type=submit]'));
      await expect(page, 'the trade is made', "!document.querySelector('dialog[open]')&&!!document.querySelector('#notices .notice.good')");
    });
    await journey('buy, after Escape has closed the question once', async () => {
      await open('/shop');
      await use(page, '[data-item=booster-research]');
      await expect(page, 'the question opens', "!!document.querySelector('dialog[open]')");
      for (let step = 0; step < 14; step += 1) {
        await press(page, 'Tab');
        if (!await page.js("document.activeElement===document.body||!!document.activeElement.closest('dialog[open]')")) throw Error('Tab leaves the dialog');
      }
      // News can come in the meantime and write the page behind the question again.
      await page.js(`(()=>{const view=document.querySelector('[data-view]'),own=view.dataset.selectedPlanet||'1';globalThis.oldButton=document.querySelector('[data-item=booster-research]');
        for(const id of ['0',own])document.dispatchEvent(new CustomEvent('universus:colony',{detail:{id}}));return 1})()`);
      await expect(page, 'the page behind it is written again', "!oldButton.isConnected&&!!document.querySelector('[data-item=booster-research]')&&!document.querySelector('[data-view][aria-busy=true]')");
      await press(page, 'Escape');
      await expect(page, 'Escape closes it and the focus is back', "!document.querySelector('dialog[open]')&&document.activeElement?.dataset.item==='booster-research'", 4000);
      await press(page, 'Enter');
      await use(page, inDialog('[type=submit]'));
      if (!await rows(`SELECT COUNT(*) FROM premium_purchases WHERE user_id = ${player}`)) throw Error(await page.text());
    });
    await journey('chat', async () => {
      await open('/chat');
      const line = `Typed by hand ${PART}${size}`;
      await type(page, '#chat-text', line);
      await press(page, 'Enter');
      await expect(page, 'the line is there', `document.querySelector('.chat-lines, .chat-scroll').innerText.includes(${JSON.stringify(line)})&&!document.querySelector('#chat-text').value`);
      if (!await page.js("document.activeElement.id==='chat-text'")) throw Error('the focus leaves the field');
    });
    await page.close();
  }

  // Two people: nobody approves what they asked for themselves.
  const page = await chrome.tab();
  await page.cdp('Network.clearBrowserCookies');
  const asker = `Asks${PART}`;
  await makeStaff(page, asker);
  // The assistant itself is tested elsewhere; here it only has to have asked.
  await sql(`INSERT INTO mcp_policy_versions (document, reason) SELECT jsonb_set(jsonb_set(document, '{servers,staff}', 'true'), '{rules}', document->'rules' || '[{"id":"ban-${PART}","tools":["ban_player"],"effect":"allow","enabled":true,"servers":["staff"],"description":"Test"}]'), 'Test'
    FROM mcp_policy_versions ORDER BY version DESC LIMIT 1`);
  await sql(`INSERT INTO mcp_tokens (universe_id, user_id, server, name, secret_digest, scopes, auth_epoch_at_issue, factor_confirmed_at, expires_at)
    SELECT 1, id, 'staff', 'Test', decode(md5(username) || md5(email), 'hex'), ARRAY['players:write'], auth_epoch, (SELECT confirmed_at FROM auth_second_factors WHERE user_id = users.id), now() + interval '1 day' FROM users WHERE username = '${asker}'`);
  await page.cdp('Network.clearBrowserCookies');
  // The walk makes STAFF itself, and both run in one run of all parts.
  const { base, secret } = await makeStaff(page, `${STAFF}k`);
  for (const size of ['narrow', 'zoom-200']) {
    let problem = '';
    try {
      const target = await register(`Out${size.slice(0, 1)}${PART}`);
      const command = randomUUID();
      const asked = await one(`INSERT INTO mcp_approvals (universe_id, user_id, token_id, client, tool, permission, command_id, arguments)
        SELECT 1, id, (SELECT MAX(t.id) FROM mcp_tokens t WHERE t.user_id = users.id), 'Test', 'ban_player', 'user:ban', '${command}', '${JSON.stringify({ commandId: command, userId: target, endsAtUnix: null, reason: 'Test' })}' FROM users WHERE username = '${asker}' RETURNING id`);
      await page.size(...SIZES[size]);
      await page.go(`${base}/approvals`);
      await startTour(page);
      await use(page, `a[href$="request=${asked}"]`);
      await expect(page, 'the request opens', "!!document.querySelector('[data-act=approve]')");
      await expect(page, 'a ban without an end says so', "document.querySelector('main').innerText.includes('For good')", 3000);
      await startTour(page);
      await use(page, '[data-act=approve]');
      await expect(page, 'the question opens', "!!document.querySelector('dialog[open]')");
      await use(page, inDialog('[type=submit]'));
      await sleep(900);
      if (await page.js("!!document.querySelector('#step-up-password')")) {
        await type(page, '#step-up-password', PASSWORD);
        await type(page, '#step-up-code', await totp(secret));
        await press(page, 'Enter');
      }
      if (!await rows(`SELECT COUNT(*) FROM users WHERE id = ${target} AND is_banned`)) throw Error((await page.text()).slice(-1200));
    } catch (error) { problem = error.stack; }
    check(`keyboard ${size}: approve in admin`, !problem, problem);
  }
  await chrome.close();
}
