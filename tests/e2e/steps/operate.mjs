// What staff and operators do: a ban and its appeal, every service restarted once,
// a universe on another server, the data of a person, and a restored backup.
import { signUp } from './accounts.mjs';
import { say, toCheckout } from './trade.mjs';
import { at, landed } from './war.mjs';
import { sleep } from '../world.mjs';

const number = async (world, name, query) => Number(Object.values((await world.ofPerson(name, query))[0])[0]);

/** Use the destination database clock. A move must preserve the launch schedule. */
export function returnWait(fleet, journey) {
  if (!journey || journey.remaining == null || !Number.isFinite(Number(journey.remaining))
      || Date.parse(journey.returns_at) !== Date.parse(fleet.returns_at)) {
    throw Error('the return schedule is missing or changed during the move');
  }
  return Math.max(0, Math.ceil(Number(journey.remaining) * 1000));
}

/** Money that is not booked, and orders that never end, on both servers. */
async function sound(world) {
  const wrong = await world.both(`SELECT count(*) FROM users u WHERE dark_matter <> (SELECT coalesce(sum(amount), 0) FROM dark_matter_ledger l WHERE l.user_id = u.id)`);
  world.check('every balance of Dark Matter is that of its ledger', Object.values(wrong).every((count) => Number(count) === 0), wrong);
  const negative = await world.both('SELECT count(*) FROM planets WHERE least(metal, crystal, deuterium, small_cargo, large_cargo, light_fighter, battleship, cruiser) < 0');
  world.check('no planet has less than nothing', Object.values(negative).every((count) => Number(count) === 0), negative);
  const failed = await world.both("SELECT (SELECT count(*) FROM fleets WHERE failed_attempts > 3) + (SELECT count(*) FROM construction_queue WHERE status = 'failed') + (SELECT count(*) FROM shipyard_queue WHERE status = 'failed') + (SELECT count(*) FROM research_queue WHERE status = 'failed')");
  world.check('no order has failed', Object.values(failed).every((count) => Number(count) === 0), failed);
}

export default [
  {
    id: 'restarts', name: 'Every service restarted once while things are in flight', requirements: ['REL-003'], needs: ['market', 'chat', 'pay', 'alliance'],
    async run(world) {
      const ada = await world.player('Ada');
      const dana = await world.player('Dana');
      const cleo = await world.player('Cleo');
      const vera = await world.staff('Vera');
      const me = world.people.Ada;
      const from = await world.planet('Ada');
      await vera.give('Ada', [['resources', from.id, 'planet', { metal: 3_000_000, crystal: 2_000_000, deuterium: 1_000_000 }]]);
      const goal = await world.planet('Dana');
      const start = await world.planet('Ada');
      const cruisers = () => number(world, 'Ada', `SELECT cruiser FROM planets WHERE id = ${from.id}`);

      // Orders that run through several restarts.
      await ada.open('/shipyard');
      await ada.set('#count-light_fighter', 40);
      await ada.js("(document.querySelector('#count-light_fighter').form.requestSubmit(),1)");
      await ada.expect("document.body.innerText.includes(' ordered.')", 'no ships are ordered');
      await ada.open('/buildings');
      await ada.click('[data-build="metalMine"]');
      await world.need('the building is ordered', () => number(world, 'Ada', `SELECT count(*) FROM construction_queue WHERE planet_id = ${from.id} AND building_type = 'metal_mine'`), (count) => count >= 2);
      await dana.open('/marketplace?tab=sell');
      await dana.fill({ '#sell-goods': 'metal', '#sell-amount': 30_000, '#want-goods': 'crystal', '#want-amount': 20_000, '#sell-large_cargo': 4 });
      await dana.submit('#sell-form');
      const [offer] = await world.need('an offer waits in the market', () => world.ofPerson('Dana', `SELECT id FROM market_listings WHERE seller_id = ${world.people.Dana.id} AND status = 'open'`), (rows) => rows.length === 1);
      const { page: buyer, order } = await toCheckout(world, 'Cleo', 'dm-500');
      const money = await number(world, 'Cleo', `SELECT dark_matter FROM users WHERE id = ${world.people.Cleo.id}`);

      const services = world.stack.services();
      const flights = [];
      const lines = [];
      const slow = [];
      let mailed;
      // Something happens in the middle of the restart it matters most for.
      const meanwhile = {
        'rust-email-worker': async () => {
          mailed = Date.now();
          const visitor = await world.visitor('Dana', 'forgetful');
          await visitor.open('/forgot-password');
          await visitor.set('#forgot-form [name=email]', world.people.Dana.email);
          await visitor.submit('#forgot-form');
        },
        'rust-scheduler-worker': () => buyer.click('#pay')
      };
      for (const service of services) {
        await world.need('a fleet slot is free', () => number(world, 'Ada', `SELECT count(*) FROM fleets WHERE user_id = ${me.id} AND terminal_at IS NULL`), (count) => count < 5, 240_000);
        // A page may miss its server now and then during this; the person tries again.
        for (let attempt = 1; ; attempt += 1) {
          try { flights.push((await ada.fly({ mission: 'transport', to: at(goal), ships: { cruiser: 1 }, cargo: { metal: 100 }, speed: 30 })).id); break; } catch (error) {
            if (attempt === 5) throw error;
            await sleep(2000);
          }
        }
        const since = Date.now();
        const again = world.stack.restart(service);
        await sleep(300);
        await meanwhile[service]?.();
        await again;
        slow.push([service, Math.round((Date.now() - since) / 1000)]);
        if (service === 'rust-chat-worker' || service === 'rust-realtime-gateway') {
          const text = `After ${service} ${Date.now().toString(36)}`;
          await dana.open('/chat');
          await chatLine(world, dana, text);
          lines.push(text);
        }
      }
      console.log(`         restarted: ${slow.map(([service, seconds]) => `${service} ${seconds} s`).join(', ')}`);
      world.check('all services of the game were restarted', services.length >= 20, services);
      const states = await world.stack.states();
      world.check('and are healthy', Object.values(states).every((state) => state === 'healthy' || state === 'running'), states);

      for (const page of [ada, dana]) { await page.open('/overview'); world.check(`${page.who} is still signed in`, await page.js("location.pathname==='/overview'"), await page.js('location.href')); }
      for (const flight of flights) await landed(world, 'Ada', flight, 240_000);
      const fleets = await world.ofPerson('Ada', `SELECT id::text, launched_cargo_metal, cargo_metal, ships FROM fleets WHERE id IN (${flights.join(',')})`);
      world.check('every flight brought its load once', fleets.length === services.length && fleets.every((fleet) => Number(fleet.launched_cargo_metal) === 100 && Number(fleet.cargo_metal) === 0), fleets.length);
      const sent = await number(world, 'Ada', `SELECT count(*) FROM fleets WHERE user_id = ${me.id} AND id >= ${flights[0]}`);
      world.check('no flight is there twice', sent === flights.length, { sent, flights: flights.length });
      world.check('all cruisers are home', await cruisers() === Number(start.cruiser), { before: start.cruiser, now: await cruisers() });
      const ships = await world.need('all 40 fighters are built', async () => Number((await world.planet('Ada')).light_fighter) - Number(start.light_fighter), (count) => count >= 40, 300_000);
      world.check('exactly 40', ships === 40, ships);
      const mine = await world.need('the mine is built', async () => (await world.planet('Ada')).metal_mine, (level) => level > start.metal_mine, 120_000);
      world.check('by one level', mine === start.metal_mine + 1, mine);

      await world.need('the payment is credited', () => number(world, 'Cleo', `SELECT count(*) FROM payment_orders WHERE id = ${order.id} AND status = 'paid'`), (count) => count === 1, 60_000);
      await sleep(1500);
      world.check('once', await number(world, 'Cleo', `SELECT dark_matter FROM users WHERE id = ${world.people.Cleo.id}`) === money + 500);
      await cleo.open('/marketplace');
      await cleo.click(`[data-accept="${offer.id}"]`);
      await cleo.set('#accept-large_cargo', 4);
      await cleo.submit('dialog[open] form');
      await world.need('the offer survived and is accepted once', () => number(world, 'Dana', `SELECT count(*) FROM market_listings WHERE id = ${offer.id} AND buyer_id = ${world.people.Cleo.id}`), (count) => count === 1);
      await world.mail(world.people.Dana.email, /reset-password/, mailed, 90_000);
      await sleep(3000);
      const mails = (await world.mails(world.people.Dana.email, mailed)).filter(({ text }) => /reset-password/.test(text));
      world.check('one mail for a new password, not two', mails.length === 1, mails.length);
      await world.forget('Dana', 'forgetful');
      for (const text of lines) world.check(`the line "${text}" is there once`, await number(world, 'Dana', `SELECT count(*) FROM chat_messages WHERE message = '${text}'`) === 1);
      await sound(world);
    }
  },
  {
    // Both transports must return inside the same 90-second limit as the other fast flights.
    id: 'ban', name: 'Banned by a rule, appeal, restored', requirements: ['ANT-006', 'ANT-010', 'ANT-012', 'ANT-020'], needs: ['staff', 'friends', 'speeds'],
    async run(world) {
      const vera = await world.staff('Vera');
      const olga = await world.staff('Olga');
      const tess = await world.staff('Tess');
      const gus = world.people.Gus?.id ? await world.player('Gus') : await signUp(world, 'Gus');
      const me = world.people.Gus;
      const planet = await world.planet('Gus');
      await vera.give('Gus', [
        ['resources', planet.id, 'planet', { metal: 9_000_000, crystal: 0, deuterium: 500_000 }],
        ['units', planet.id, 'planet', { unit: 'large_cargo', count: 400 }]
      ]);
      const rule = async (key, change) => {
        await vera.show('anticheat-rules', 'rules');
        await vera.change(change ? 'edit' : 'reset', key, change);
      };
      await rule('pushing', { severity: 3, param_weaker_receiver_severity: 3, param_min_points: 0 });
      await rule('repeated_violations', { param_violations: 2 });
      for (const name of ['Bram', 'Cleo']) {
        const fleet = await gus.fly({ mission: 'transport', to: at(await world.planet(name)), ships: { large_cargo: 180 }, cargo: { metal: 4_000_000 } });
        await landed(world, 'Gus', fleet.id);
      }
      const banned = () => world.ofPerson('Gus', `SELECT is_banned FROM users WHERE id = ${me.id}`).then(([row]) => row.is_banned);
      const findings = await world.need('the rule finds both gifts', () => world.ofPerson('Gus', `SELECT id::text, case_id, rule_key FROM antiabuse_findings WHERE user_id = ${me.id} AND rule_key = 'pushing' ORDER BY antiabuse_findings.id`), (rows) => rows.length >= 2 && rows.every((row) => row.case_id), 180_000, 2000);
      world.check('nobody is banned by a finding alone', !await banned());
      const box = findings[0].case_id;
      for (const { id } of findings) {
        await vera.show(`anticheat?case=${box}`);
        await vera.order('confirm', id);
      }
      await vera.show(`anticheat?case=${box}`);
      world.check('the ban waits until a person releases it', !await banned());
      await olga.show(`anticheat?case=${box}`);
      await olga.expect("!!document.querySelector('main [data-act=release-ban]')", 'Olga cannot release the ban', 30_000);
      await olga.order('release-ban');
      await world.need('Gus is banned', banned, Boolean, 60_000);
      const [ban] = await world.ofPerson('Gus', `SELECT rule_key FROM account_suspensions WHERE user_id = ${me.id} AND is_active`);
      world.check('by the rule', Boolean(ban?.rule_key), ban);
      world.check('the open session is over', (await gus.ask('GET', '/api/planets')).status !== 200);

      await world.forget('Gus');
      const again = await world.visitor('Gus');
      await again.open('/login');
      await again.fill({ '#login-form [name=email]': me.email, '#login-form [name=password]': me.password });
      await again.submit('#login-form');
      await again.expect("!!document.querySelector('#appeal-text')", 'no way to appeal');
      const said = await again.text();
      world.check('the page names no other player', !/Bram|Cleo/.test(said), said);
      await again.set('#appeal-text', 'These were presents for two friends.');
      await again.submit('form:has(#appeal-text)');
      const [appeal] = await world.need('the appeal is filed', () => world.ofPerson('Gus', `SELECT id::text FROM ban_appeals WHERE user_id = ${me.id}`), (rows) => rows.length === 1);
      await tess.show('appeals');
      await tess.expect("document.querySelector('main').innerText.includes('presents for two friends')", 'the appeal is not on the page');
      await tess.order('accept', appeal.id);
      await world.need('the ban is over', banned, (is) => is === false, 30_000);
      await again.signIn();
      world.check('Gus plays again', (await again.ask('GET', '/api/planets')).status === 200);
      await rule('pushing');
      await rule('repeated_violations');
    }
  },
  {
    id: 'universe', name: 'Staff create another universe', requirements: ['UNI-001', 'SHD-004'], needs: ['staff'],
    async run(world) {
      const vera = await world.staff('Vera');
      const known = (await world.rows('shard-1', 'SELECT universe_id AS id FROM directory_universes')).map(({ id }) => id);
      await vera.show('universes', 'list');
      await vera.act('create');
      await vera.dialog();
      const next = () => vera.click('dialog[open] [data-edit] button[type=submit]');
      await vera.set('#edit-name', 'Far Reach');
      await vera.expect("!!document.querySelector('#edit-shardId')?.value", 'no server selected for the new universe');
      await next();
      await vera.expect("!!document.querySelector('[data-wizard-step=\"2\"]')", 'the game settings step does not open');
      await vera.set('#edit-speed', '100');
      await next();
      await vera.expect("!!document.querySelector('[data-wizard-step=\"3\"]')", 'the access step does not open');
      await vera.change(null, undefined, { registrationOpen: true });
      const rows = await world.need('one more universe is in the directory', () => world.rows('shard-1', 'SELECT universe_id AS id, shard_id AS shard FROM directory_universes'), (all) => all.length === known.length + 1);
      const { id, shard } = rows.find((row) => !known.includes(row.id));
      const found = await world.both(`SELECT name FROM universes WHERE id = ${id}`);
      world.check('and in the database of its server alone', found[shard] === 'Far Reach' && Object.values(found).filter(Boolean).length === 1, found);
      await vera.show('universes', 'list');
      world.check('and on the page', await vera.says('Far Reach'));
    }
  },
  {
    id: 'settlers', name: 'Two players in the universe of the other server', requirements: ['SHD-004'], needs: ['sign-up'],
    async run(world) {
      const [row] = await world.rows('shard-1', `SELECT universe_id AS id FROM directory_universes WHERE shard_id <> (SELECT shard_id FROM directory_universes WHERE universe_id = ${Number(world.facts.universe)}) ORDER BY universe_id LIMIT 1`);
      world.facts.second = row.id;
      for (const name of ['Mira', 'Odin']) await signUp(world, name, String(row.id));
      world.check('both live there', ['Mira', 'Odin'].every((name) => String(world.people[name].universe) === String(row.id)));
      const users = await world.both(`SELECT count(*) FROM users WHERE username IN ('Mira', 'Odin')`);
      world.check('their accounts are on that server alone', Object.values(users).map(Number).sort().join() === '0,2', users);
    }
  },
  {
    id: 'move', name: 'Move a universe with an alliance to the other server', requirements: ['SHD-016', 'SHD-017'], needs: ['settlers', 'staff'],
    async run(world) {
      const vera = await world.staff('Vera');
      const mira = await world.player('Mira');
      await world.player('Odin');
      const universe = world.facts.second;
      const source = await world.shardOf(universe);
      const target = source === 'shard-1' ? 'shard-2' : 'shard-1';
      const home = await world.planet('Mira');
      await vera.openUniverse(universe);
      await vera.change('speed', universe, { speed: '100', fleetSpeedMultiplierMilli: '10' });
      const [pace] = await world.rows(source, `SELECT speed, fleet_speed_multiplier_milli AS fleets FROM universes WHERE id = ${universe}`);
      world.check('its speeds are in the database of its server', Number(pace.speed) === 100 && Number(pace.fleets) === 10_000, pace);
      await vera.give('Mira', [
        ['building', home.id, 'planet', { building: 'shipyard', level: 6 }],
        ['resources', home.id, 'planet', { metal: 500_000, crystal: 500_000, deuterium: 500_000 }],
        ['units', home.id, 'planet', { unit: 'large_cargo', count: 10 }]
      ]);
      await mira.open('/alliance');
      await mira.fill({ '#found-name': 'Far Lanterns', '#found-tag': 'FARL', '#found-text': 'Far away' });
      await mira.submit('#found-form');
      await mira.expect("!document.querySelector('#found-form')&&document.body.innerText.includes('Far Lanterns')", 'no alliance');
      const line = `Before the move ${Date.now().toString(36)}`;
      await mira.open('/chat');
      await chatLine(world, mira, line);
      const fleet = await mira.fly({ mission: 'transport', to: at(await world.planet('Odin')), ships: { large_cargo: 3 }, cargo: { metal: 5000 }, speed: 10 });
      const facts = `SELECT (SELECT count(*) FROM users WHERE universe_id = ${universe}) AS users, (SELECT count(*) FROM planets WHERE universe_id = ${universe}) AS planets, (SELECT count(*) FROM fleets WHERE universe_id = ${universe}) AS fleets, (SELECT count(*) FROM alliances WHERE name = 'Far Lanterns') AS alliances, (SELECT count(*) FROM chat_messages WHERE message = '${line}') AS lines, (SELECT coalesce(sum(large_cargo), 0) FROM planets WHERE universe_id = ${universe}) AS ships`;
      const [before] = await world.rows(source, facts);
      await vera.show('shards');
      await vera.act('move');
      await vera.dialog();
      await vera.fill({ '#ask-universeId': String(universe), '#ask-targetShardId': target });
      await vera.submit('dialog[open] form');
      const ready = await vera.until("document.querySelector('dialog[open] [data-review]')?.hidden===false", 20_000);
      if (!ready) throw Error(`the move is not possible: ${(await vera.text('dialog[open]')).replace(/\s+/g, ' ').slice(0, 500)}`);
      await vera.change();
      const move = await world.need('the move ends', async () => (await world.rows('shard-1', 'SELECT phase, last_error FROM shard_moves ORDER BY id DESC LIMIT 1'))[0], ({ phase }) => ['done', 'cancelled', 'failed'].includes(phase), 300_000, 1000);
      if (move.phase !== 'done') throw Error(`the universe is not moved: ${JSON.stringify(move)}`);
      world.check('the directory leads to the other server', await world.shardOf(universe) === target);
      const [after] = await world.rows(target, facts);
      const [left] = await world.rows(source, facts);
      world.check('everything is there', JSON.stringify(after) === JSON.stringify(before), { before, after });
      world.check('and nothing is left behind', Object.values(left).every((count) => Number(count) === 0), left);
      // An existing session now bypasses the login form. Use fresh browser
      // contexts to prove both accounts can authenticate on the new shard.
      for (const name of ['Mira', 'Odin']) await world.forget(name);
      const returned = await world.player('Mira');
      await world.player('Odin');
      // At 10% speed, a randomly placed destination can put the return
      // well beyond four minutes. Wait on the target server's clock and
      // check the fleet after its scheduled return, without polling during travel.
      const [journey] = await world.rows(target, `SELECT
          extract(epoch FROM returns_at - now()) AS remaining,
          returns_at
          FROM fleets WHERE id = ${fleet.id} AND user_id = ${world.people.Mira.id}`);
      await sleep(returnWait(fleet, journey));
      await landed(world, 'Mira', fleet.id, 30_000);
      const [cargo] = await world.ofPerson('Mira', `SELECT launched_cargo_metal, cargo_metal FROM fleets WHERE id = ${fleet.id}`);
      world.check('the flight went on and brought its load', Number(cargo.launched_cargo_metal) === 5000 && Number(cargo.cargo_metal) === 0, cargo);
      await returned.open('/alliance');
      world.check('the alliance is there', await returned.says('Far Lanterns'));
      await sound(world);
    }
  },
  {
    id: 'export', name: 'A copy of the data of a person', requirements: ['PRV-002', 'PRV-003'], needs: ['friends'],
    async run(world) {
      const dana = await world.player('Dana');
      await dana.open('/account/privacy');
      await dana.submit('form[data-kind=export]');
      await dana.until("!!document.querySelector('#proof-title')||!!document.querySelector('[data-request]')");
      await dana.prove();
      const [request] = await world.need('the request is recorded once', () => world.ofPerson('Dana', `SELECT id::text FROM gdpr_requests WHERE user_id = ${world.people.Dana.id} AND request_type = 'export'`), (rows) => rows.length === 1);
      await world.need('the copy is ready', async () => { await dana.open('/account/privacy'); return dana.has(`[data-download="${request.id}"]`); }, Boolean, 120_000, 2000);
      // The page saves the file; the test keeps what the page was given.
      await dana.js("(window.__files=[],URL.createObjectURL=(old=>blob=>(window.__files.push(blob),old.call(URL,blob)))(URL.createObjectURL),1)");
      await dana.click(`[data-download="${request.id}"]`);
      await dana.until("!!document.querySelector('#proof-title')||window.__files.length>0");
      await dana.prove();
      await dana.expect('window.__files.length>0', 'nothing is downloaded', 30_000);
      const file = await dana.js('window.__files[0].text()');
      const mail = world.people.Dana.email;
      world.check('the file holds the name and address of Dana', file.includes('Dana') && file.includes(mail), file.slice(0, 200));
      world.check('and no secret', !/password_hash|argon2|totp|secret_cipher/i.test(file));
      world.check('nobody else can see the request', (await (await world.player('Bram')).ask('GET', `/api/privacy/requests/${request.id}`)).status === 404);
    }
  },
  {
    id: 'erase', name: 'Ask for the erasure of an account', requirements: ['PRV-007'], needs: ['staff', 'export'],
    async run(world) {
      const dana = await world.player('Dana');
      const vera = await world.staff('Vera');
      const me = world.people.Dana;
      await dana.open('/account/privacy');
      await dana.set('form[data-kind=erasure] [name=current]', me.password);
      await dana.submit('form[data-kind=erasure]');
      await dana.agree();
      await dana.until("!!document.querySelector('#proof-title')", 3000);
      await dana.prove();
      const [request] = await world.need('the request is recorded once', () => world.ofPerson('Dana', `SELECT id::text, status, cooling_off_until FROM gdpr_requests WHERE user_id = ${me.id} AND request_type = 'erasure'`), (rows) => rows.length === 1);
      world.check('there are days to think again', new Date(request.cooling_off_until) > new Date(Date.now() + 13 * 86_400_000), request);
      await vera.show(`privacy?request=${request.id}`);
      world.check('staff cannot approve before that', !await vera.has('main [data-act=approve]') && await vera.says('change their mind'), await vera.text());
      world.check('nothing is erased yet', await number(world, 'Dana', `SELECT count(*) FROM users WHERE id = ${me.id} AND privacy_erased_at IS NULL`) === 1);
      world.note('PRV-008, PRV-011: the erasure itself, and that a restore repeats it, are not proved here. A request can be approved 14 days after it was made (crates/platform-db/src/privacy/requests.rs), no setting of the staff shortens that, and this journey does not change the database by hand.');
    }
  },
  {
    id: 'restore', name: 'Restore a backup to a chosen moment', requirements: ['BKP-002', 'PAY-013'], needs: ['staff', 'chat', 'market'],
    async run(world) {
      const cleo = await world.player('Cleo');
      const bram = await world.player('Bram');
      const stamp = Date.now().toString(36);
      await cleo.open('/chat');
      await chatLine(world, cleo, `Kept ${stamp}`);
      const planet = await world.planet('Ada');
      const users = await world.both('SELECT count(*) FROM users');
      await sleep(2000);
      const moment = `${new Date().toISOString().slice(0, 19)}Z`;
      await sleep(3000);
      // After that moment: a line that is lost, and a payment that must not be.
      await bram.open('/chat');
      await chatLine(world, bram, `Lost ${stamp}`);
      const { page, order } = await toCheckout(world, 'Cleo', 'dm-500');
      await page.click('#pay');
      await world.need('the order is paid', () => number(world, 'Cleo', `SELECT count(*) FROM payment_orders WHERE id = ${order.id} AND status = 'paid'`), (count) => count === 1, 60_000);
      const money = await number(world, 'Cleo', `SELECT dark_matter FROM users WHERE id = ${world.people.Cleo.id}`);
      await sleep(25_000);
      await world.stack.recover('restore', '--to', moment, '--identity', world.stack.identity);
      await world.stack.recover('settle');
      await world.stack.recover('release');
      await world.stack.startAgain();
      await world.stack.recover('clean');
      world.signedOut();
      const lines = await world.ofPerson('Cleo', `SELECT message FROM chat_messages WHERE message LIKE '% ${stamp}'`);
      world.check('the line before the moment is there, the later one is not', lines.length === 1 && lines[0].message === `Kept ${stamp}`, lines);
      world.check('all accounts are there', JSON.stringify(await world.both('SELECT count(*) FROM users')) === JSON.stringify(users));
      world.check('Ada has her ships', Number((await world.planet('Ada')).battleship) === Number(planet.battleship));
      const back = await world.player('Cleo');
      world.check('Cleo signs in and plays', (await back.ask('GET', '/api/planets')).status === 200);
      await world.staff('Vera');
      world.checks += 1;
      await world.soon('the payment after that moment is credited once', () => number(world, 'Cleo', `SELECT dark_matter FROM users WHERE id = ${world.people.Cleo.id}`), (now) => now === money, 90_000, 1500);
      await sleep(3000);
      world.check('and stays once', await number(world, 'Cleo', `SELECT dark_matter FROM users WHERE id = ${world.people.Cleo.id}`) === money);
      await sound(world);
    }
  }
];

/** Writes a line in the chat and waits until it is stored. */
async function chatLine(world, page, text) {
  await page.expect("!!document.querySelector('#chat-text')", 'the chat is not open', 20_000);
  await say(page, text);
  await world.need(`the line "${text}" is stored`, () => number(world, page.who, `SELECT count(*) FROM chat_messages WHERE message = '${text}'`), (count) => count === 1);
}
