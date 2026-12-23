// The market, chat, money, ads, text messages, achievements and the ranking.
import { landed } from './war.mjs';
import { sleep } from '../world.mjs';

const count = async (world, name, query) => Number((await world.ofPerson(name, query))[0]?.count);
const balance = async (world, name) => {
  const { id } = world.people[name];
  const [row] = await world.ofPerson(name, `SELECT dark_matter, (SELECT coalesce(sum(amount), 0) FROM dark_matter_ledger WHERE user_id = ${id}) AS booked FROM users WHERE id = ${id}`);
  return { is: Number(row.dark_matter), booked: Number(row.booked) };
};

/** Writes a line in the open channel. */
export async function say(page, text) {
  await page.set('#chat-text', text);
  await page.submit('#chat-form');
}

/** Buys a pack up to the page of the payment provider. */
export async function toCheckout(world, name, pack) {
  const page = await world.player(name);
  await page.open('/shop?tab=buy');
  await page.click(`[data-pack="${pack}"]`);
  await page.expect("!!document.querySelector('#buy-provider')", 'no form to buy');
  await page.fill({ '#buy-provider': 'stripe', '#buy-country': 'PT', '#buy-terms': true, '#buy-now': true });
  if (await page.has('#buy-age')) await page.set('#buy-age', true);
  await page.submit('dialog[open] form');
  await page.expect("!!document.querySelector('#pay')", 'the page of the payment provider does not open', 30_000);
  const [order] = await world.ofPerson(name, `SELECT * FROM payment_orders WHERE user_id = ${world.people[name].id} ORDER BY id DESC LIMIT 1`);
  return { page, order };
}

export default [
  {
    id: 'market', name: 'Trade and watch the delivery', requirements: ['MKT-004', 'MKT-012'], needs: ['gifts'],
    async run(world) {
      const dana = await world.player('Dana');
      const cleo = await world.player('Cleo');
      const stock = async () => [await world.planet('Dana'), await world.planet('Cleo')];
      const before = await stock();
      await dana.open('/marketplace?tab=sell');
      await dana.fill({ '#sell-goods': 'metal', '#sell-amount': 60_000, '#want-goods': 'crystal', '#want-amount': 40_000, '#sell-large_cargo': 5 });
      await dana.submit('#sell-form');
      const [listing] = await world.need('one offer is in the market', () => world.ofPerson('Dana', `SELECT * FROM market_listings WHERE seller_id = ${world.people.Dana.id}`), (rows) => rows.length === 1);
      const reserved = await stock();
      world.check('the goods and ships are set aside', Number(before[0].large_cargo) - Number(reserved[0].large_cargo) === 5 && Number(before[0].metal) - Number(reserved[0].metal) > 50_000, reserved[0].large_cargo);
      await cleo.open('/marketplace');
      await cleo.click(`[data-accept="${listing.id}"]`);
      await cleo.set('#accept-large_cargo', 5);
      await cleo.submit('dialog[open] form');
      const again = async () => (await world.ofPerson('Dana', `SELECT * FROM market_listings WHERE id = ${listing.id}`))[0];
      const accepted = await world.need('the offer is accepted', again, (row) => row.status !== 'open' && row.goods_fleet_id && row.payment_fleet_id);
      world.check('Cleo is the buyer', String(accepted.buyer_id) === world.people.Cleo.id);
      await dana.open('/fleet');
      world.check('Dana watches the delivery', await dana.has('.movement'), await dana.text());
      await landed(world, 'Dana', accepted.goods_fleet_id, 180_000);
      await landed(world, 'Cleo', accepted.payment_fleet_id, 180_000);
      const done = await again();
      world.check('goods and payment have arrived', done.goods_delivered && done.payment_delivered, done);
      const after = await stock();
      world.check('the metal is with Cleo, the crystal with Dana', Number(after[1].metal) - Number(before[1].metal) >= 60_000 && Number(after[0].crystal) - Number(before[0].crystal) >= 40_000, after.map(({ metal, crystal }) => ({ metal, crystal })));
      world.check('all ships are home', after.every((planet, index) => Number(planet.large_cargo) === Number(before[index].large_cargo)), after.map((planet) => planet.large_cargo));
    }
  },
  {
    id: 'chat', name: 'Chat live', requirements: ['CHT-001', 'RTM-001', 'CHT-009'], needs: ['friends'],
    async run(world) {
      const dana = await world.player('Dana');
      const bram = await world.player('Bram');
      await dana.open('/chat');
      await bram.open('/chat');
      const line = `Good evening ${Date.now().toString(36)}`;
      await say(dana, line);
      world.check('Bram reads the line without loading the page', await bram.until(`[...document.querySelectorAll('.chat-line p')].some(n=>n.textContent===${JSON.stringify(line)})`, 8000), await bram.text());
      const answer = `And to you ${Date.now().toString(36)}`;
      await say(bram, answer);
      world.check('and Dana the answer', await dana.until(`[...document.querySelectorAll('.chat-line p')].some(n=>n.textContent===${JSON.stringify(answer)})`, 8000), await dana.text());
      world.check('each line is stored once', await count(world, 'Dana', `SELECT count(*) FROM chat_messages WHERE message IN ('${line}', '${answer}')`) === 2);
    }
  },
  {
    id: 'pay', name: 'Buy currency', requirements: ['PAY-006', 'PAY-007', 'PAY-008'], needs: ['friends'],
    async run(world) {
      const before = await balance(world, 'Bram');
      const since = Date.now();
      const { page, order } = await toCheckout(world, 'Bram', 'dm-500');
      world.check('nothing is credited before the payment', (await balance(world, 'Bram')).is === before.is && order.status !== 'paid', order.status);
      await page.click('#pay');
      await page.expect("location.pathname==='/shop'", 'no way back from the payment', 30_000);
      await world.need('the order is paid', async () => (await world.ofPerson('Bram', `SELECT status FROM payment_orders WHERE id = ${order.id}`))[0].status, (status) => status === 'paid');
      await world.soon('the notice came three times', async () => (await world.outside('stripe')).notices.at(-1)?.statuses, (statuses) => statuses?.length === 3 && statuses.every((status) => status === 200));
      await sleep(1500);
      const after = await balance(world, 'Bram');
      world.check('credited once, and booked', after.is === before.is + 500 && after.is === after.booked, { before, after });
      await page.open('/shop?tab=history');
      world.check('the order is in the history', await page.says(order.reference) || await page.says('500'), await page.text());
      await world.mail(world.people.Bram.email, new RegExp(order.reference), since);
      world.facts.order = order.id;
    }
  },
  {
    id: 'booster', name: 'Use a booster', requirements: ['PRM-003', 'PAY-008'], needs: ['pay'],
    async run(world) {
      const bram = await world.player('Bram');
      const before = await balance(world, 'Bram');
      await bram.open('/shop');
      await bram.click('[data-item="booster-production-bronze"]');
      await bram.expect("!!document.querySelector('dialog[open] [data-price]')", 'no question before the purchase');
      const price = Number((await bram.text('dialog[open] [data-price]')).replace(/\D/g, ''));
      await bram.submit('dialog[open] form');
      const [effect] = await world.need('the booster is running', () => world.ofPerson('Bram', `SELECT * FROM premium_effects WHERE user_id = ${world.people.Bram.id} AND ends_at > now()`), (rows) => rows.length === 1);
      const after = await balance(world, 'Bram');
      world.check('paid once', price > 0 && before.is - after.is === price && after.is === after.booked, { price, before, after });
      world.check('it is the one that was chosen', effect.item_code === 'booster-production-bronze', effect);
      await bram.open('/shop');
      world.check('the balance is on the page', (await bram.text()).replace(/\D/g, '').includes(String(after.is)));
    }
  },
  {
    id: 'refund', name: 'Get a refund', requirements: ['PAY-011'], needs: ['booster', 'staff'],
    async run(world) {
      const vera = await world.staff('Vera');
      const before = await balance(world, 'Bram');
      const order = async () => (await world.ofPerson('Bram', `SELECT * FROM payment_orders WHERE id = ${world.facts.order}`))[0];
      const { amount_minor: amount } = await order();
      await vera.show('payments', 'orders');
      await vera.act('open', world.facts.order);
      await vera.change('refund', world.facts.order, { amountMinor: (Number(amount) / 100).toFixed(2) });
      const [refund] = await world.need('the provider is asked for the money once', async () => (await world.outside('stripe')).refunds, (refunds) => refunds.length === 1, 60_000);
      world.check('the whole amount', Number(refund.amount) === Number(amount), refund);
      await world.outside('refunded', refund.id);
      await world.need('the order is refunded', async () => (await order()).status, (status) => status === 'refunded', 60_000);
      await sleep(1500);
      const after = await balance(world, 'Bram');
      // The booster is spent, so the balance goes below nothing (PAY-011).
      world.check('the 500 are taken back once, although some are spent', after.is === before.is - 500 && after.is === after.booked, { before, after });
      world.check('the provider made one refund', (await world.outside('stripe')).refunds.length === 1);
    }
  },
  {
    id: 'ads', name: 'Ads only with consent', requirements: ['ADS-004', 'ADS-005', 'ADS-006'], needs: ['staff', 'friends'],
    async run(world) {
      const vera = await world.staff('Vera');
      const dana = await world.player('Dana');
      const host = new URL(world.adAddress).host;
      await vera.show('ads', 'campaigns');
      await vera.change('settings', undefined, { enabled: true, thirdPartyEnabled: true });
      await vera.show('ads', 'campaigns');
      await vera.change('placement', 'overview');
      await vera.show('ads', 'networks');
      await vera.change('create', undefined, { name: 'Imitated Network', privacyUrl: `${world.adAddress}/privacy`, hosts: host, enabled: true });
      await vera.show('ads', 'campaigns');
      await vera.act('create-network');
      await vera.dialog();
      const network = await vera.js("[...document.querySelector('#edit-networkId').options].map(o=>o.value).filter(Boolean)[0]");
      const place = await vera.js("document.querySelector('dialog[open] [id^=edit-placements-][value=overview]').id");
      await vera.change(undefined, undefined, { name: 'Imitated frame', networkId: network, frameUrl: `${world.adAddress}/frame`, [`#${place}`]: true, enabled: true });
      await sleep(2000);
      const asked = async () => (await world.outside('ads')).length;
      const before = await asked();
      await dana.open('/overview');
      await sleep(2500);
      world.check('no request to the network without consent', await asked() === before && !await dana.has('[data-ad-slot] iframe'), await asked());
      world.check('the page asks for consent', await dana.until("!!document.querySelector('.ad-question [data-ad-allow]')", 5000) || (await dana.open('/account/privacy'), await dana.until("!!document.querySelector('.ad-question [data-ad-allow]')", 8000)));
      const allow = async (yes) => {
        await dana.open('/account/privacy');
        await dana.click(`#ads [data-ad-allow=${yes}]`);
        await world.need(`the answer ${yes} is stored`, async () => (await world.ofPerson('Dana', `SELECT status FROM privacy_consents WHERE user_id = ${world.people.Dana.id} AND purpose LIKE '%adverti%'`)).map(({ status }) => status), (all) => all.length > 0 && all.every((status) => (status === 'granted') === yes));
      };
      await allow(true);
      await dana.open('/overview');
      await dana.js("(document.querySelector('[data-ad-slot]')?.scrollIntoView({block:'center'}),1)");
      world.check('with consent the ad is there', await dana.until("!!document.querySelector('[data-ad-slot] iframe')", 10_000), await dana.text());
      await world.soon('the network was asked', asked, (now) => now > before);
      await allow(false);
      const last = await asked();
      await dana.open('/overview');
      await sleep(2500);
      world.check('gone again without consent', await asked() === last && !await dana.has('[data-ad-slot] iframe'));
      await vera.show('ads', 'campaigns');
      await vera.change('settings', undefined, { enabled: false });
    }
  },
  {
    id: 'phone', name: 'Prove a phone number by text message', requirements: ['DLV-006', 'DLV-007'], needs: ['staff', 'friends'],
    async run(world) {
      const vera = await world.staff('Vera');
      await vera.show('delivery', 'sms');
      await vera.press('Change', '[role=tabpanel]:not([hidden])');
      await vera.change(undefined, undefined, { enabled: true, partPriceMicros: '0.1', playerDailyMicros: '1', playerMonthlyMicros: '3', totalDailyMicros: '10', totalMonthlyMicros: '100', allowedPrefixes: '+351' });
      const cleo = await world.player('Cleo');
      await world.need('the page takes a number', async () => { await cleo.open('/account/phone'); return cleo.has('[data-number]'); }, Boolean, 30_000, 1500);
      const before = (await world.outside('texts')).length;
      await cleo.set('[data-number] [name=number]', '+351912345678');
      await cleo.submit('[data-number]');
      await cleo.prove();
      const texts = await world.need('one text message', async () => (await world.outside('texts')).slice(before), (all) => all.length > 0);
      const said = decodeURIComponent(JSON.stringify(texts[0]).replaceAll('+', ' '));
      world.check('it goes to the number', said.includes('351912345678'), said);
      await cleo.set('[data-code] [name=code]', said.match(/\b\d{6}\b/)[0]);
      await cleo.submit('[data-code]');
      await world.need('the number is proved', async () => (await world.ofPerson('Cleo', `SELECT phone_verified FROM users WHERE id = ${world.people.Cleo.id}`))[0].phone_verified);
      await cleo.open('/account/phone');
      world.check('and on the page', (await cleo.text()).replace(/\s/g, '').includes('+351912345678'), await cleo.text());
      world.check('no second message', (await world.outside('texts')).length === before + 1);
    }
  },
  {
    id: 'rank', name: 'Earn an achievement and rise in the ranking', requirements: ['ACH-003', 'RNK-003'], needs: ['attack'],
    async run(world) {
      const ada = await world.player('Ada');
      const { id } = world.people.Ada;
      const earned = await world.need('Ada has earned achievements', () => world.ofPerson('Ada', `SELECT a.code, a.name, u.unlocked_at FROM user_achievements u JOIN achievements a ON a.id = u.achievement_id WHERE u.user_id = ${id} AND u.unlocked_at IS NOT NULL`), (rows) => rows.length > 0, 60_000);
      world.check('each is there once', new Set(earned.map(({ code }) => code)).size === earned.length, earned);
      await ada.open('/achievements');
      world.check('they are on the page', await ada.until("document.querySelectorAll('.achievement.is-earned').length>0"), await ada.text());
      const score = async () => (await world.ofPerson('Ada', `SELECT total_score, (SELECT count(*) + 1 FROM player_scores o WHERE o.total_score > s.total_score) AS place FROM player_scores s WHERE user_id = ${id}`))[0];
      const before = await score();
      const planet = await world.planet('Ada');
      const vera = await world.staff('Vera');
      await vera.give('Ada', [['resources', planet.id, 'planet', { metal: 1_500_000, crystal: 1_500_000, deuterium: 0 }]]);
      await ada.open('/defences');
      await ada.set('#count-rocket_launcher', 5);
      await ada.js("(document.querySelector('#count-rocket_launcher').form.requestSubmit(),1)");
      await ada.expect("document.body.innerText.includes(' ordered.')", 'not ordered');
      const after = await world.need('the score of Ada rises', score, (now) => Number(now.total_score) > Number(before.total_score), 120_000);
      world.check('and the place is no worse', Number(after.place) <= Number(before.place), [before, after]);
      await ada.open('/leaderboard');
      world.check('Ada is in the ranking on the page', await ada.until("document.querySelector('main').innerText.includes('Ada')"), await ada.text());
    }
  }
];
