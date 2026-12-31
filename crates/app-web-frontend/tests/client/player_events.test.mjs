import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const source = read('src/client/gameplay/overview.js');
const event = { id: 8, startsAt: 100, endsAt: 105, title: '<i>Solstice</i>', message: 'Hello\n<img onerror="x">', rewardDm: 45 };
const settle = () => new Promise(resolve => setImmediate(resolve));

function harness(rows = [], locale = 'en-US') {
  const words = JSON.parse(read('locales/' + locale + '/social.json'));
  let now = 99000, next, left, click, visibility, sent, requests = 0;
  let response = async () => ({ claimed: true, credited: true, rewardDm: 45 });
  const alerts = [];
  const target = { hidden: true, isConnected: true };
  const list = {
    contains: () => false,
    addEventListener(event, callback) { if (event === 'click') click = callback; }
  };
  const document = {
    hidden: false, addEventListener(_, callback) { visibility = callback; },
    removeEventListener() { visibility = null; }
  };
  const env = {
    $: selector => selector === '[data-player-events]' ? target : list,
    $$: () => Array.from(list.innerHTML.matchAll(/data-event-until="(\d+)"/g), match => ({ dataset: { eventUntil: match[1] } })),
    meta: () => '', document, serverNow: () => now,
    setTimeout(run, delay) { next = { run, at: now + delay }; }, clearTimeout() { next = null; },
    whenLeft(_, callback) { left = callback; },
    captureApi: async (path, options) => {
      assert.equal(path, '/api/achievements/events');
      assert.equal(options.fresh, true);
      requests++;
      return { ok: true, value: { events: structuredClone(rows) } };
    },
    send: (path, body) => { (sent ||= []).push([path,body]); return response(); },
    shell: { refresh() { alerts.push('balance'); } },
    withButtonLock: (_, task) => task(), notify: value => alerts.push(value),
    id: String, statusChip: String, darkMatter: n => n + ' DM', formatNumber: String,
    formatDuration: n => n + 's', momentOf: n => '@' + n,
    escapeHtml: text => String(text).replaceAll('<', '&lt;').replaceAll('"','&quot;'),
    t: (key, values) => words[key].replace('{amount}', values?.amount || '')
  };
  const { eventOverview, watchPlayerEvents } = new Function(...Object.keys(env), source + '\nreturn {eventOverview,watchPlayerEvents}')(...Object.values(env));
  return {
    render: eventOverview, start: () => watchPlayerEvents({}), target, list, alerts,
    get next() { return next?.at; }, get requests() { return requests; }, get sent() { return sent; },
    step(time) { now = time; next.run(); return settle(); },
    hide(state) { document.hidden = state; visibility(); return settle(); },
    claim() { click({ target: { closest: () => ({ dataset: { claimEvent: '8' } }) } }); },
    answer(run) { response = run; },
    leave() { left(); assert.equal(visibility, null); }
  };
}

test('event messages escape user text and show a claim only for eligible active rewards in each locale', () => {
  for (const locale of ['en-US','de-DE','es-ES','it-IT','fr-FR','pt-PT']) {
    const { render } = harness([], locale);
    const future = render([event], 99000, false);
    assert.match(future, /@100 – @105/);
    assert.match(future, /1s/);
    assert.match(future, /&lt;i>Solstice/);
    assert.doesNotMatch(future, /<img|data-claim-event/);
    const active = render([event], 100000, false);
    assert.match(active, /45 DM/);
    assert.match(active, /data-claim-event="8"/);
    assert.doesNotMatch(render([event], 100000, true), /data-claim-event/);
    assert.doesNotMatch(render([{ ...event, rewardDm: 0 }], 100000, false), /data-claim-event| DM/);
    assert.doesNotMatch(render([{ ...event, claimed: true }], 100000, false), /data-claim-event/);
    assert.equal(render([event], 105000, false), '');
  }
});

test('visible polling discovers announcements and refreshes at exact start and end boundaries', async () => {
  const rows = [], ui = harness(rows);
  ui.start();
  await settle();
  assert.equal(ui.next, 144000);
  rows.push({ ...event, startsAt: 145, endsAt: 150 });
  await ui.step(144000);
  assert.equal(ui.next, 145000);
  assert.doesNotMatch(ui.list.innerHTML, /data-claim-event/);
  await ui.step(145000);
  assert.match(ui.list.innerHTML, /data-claim-event/);
  await ui.step(150000);
  assert.equal(ui.target.hidden, true);
  assert.equal(ui.requests, 4);
  await ui.hide(true);
  assert.equal(ui.next, undefined);
  await ui.hide(false);
  assert.equal(ui.requests, 5);
  ui.leave();
  assert.equal(ui.next, undefined);
});

test('single request on double click, refreshes the balance, and handles expired claims', async () => {
  for (const expired of [false,true]) {
    const rows = [event], ui = harness(rows);
    ui.start();
    await settle();
    await ui.step(100000);
    ui.answer(async () => {
      if (expired) { rows.length = 0; throw { status: 409 }; }
      rows[0] = { ...event, claimed: true };
      return { claimed: true, credited: true, rewardDm: 45 };
    });
    ui.claim();
    ui.claim();
    await settle();
    assert.deepEqual(ui.sent, [['/api/achievements/events/8/claim', {}]]);
    assert.doesNotMatch(ui.list.innerHTML, /data-claim-event/);
    assert.equal(ui.alerts.includes('balance'), !expired);
    assert.equal(ui.alerts.at(-1).tone, expired ? 'danger' : 'good');
    ui.leave();
  }
});

test('open-ended milestones use the real start, pause polling while hidden, and never invent an end', async () => {
  const condition = { metric:'research', min:200, players:4, latch:true };
  const rows = [{ ...event, endsAt:null, condition, conditionMet:false }];
  for (const locale of ['en-US','de-DE','es-ES','it-IT','fr-FR','pt-PT']) {
    const {render} = harness(rows,locale);
    assert.match(render(rows,99000,false),/≥ 200.*≥ 4.*@100.*data-event-until="100000"/s);
    assert.equal(render(rows,100000,false),'');
    const active = render([{...rows[0],conditionMet:true}],100000,false);
    assert.match(active,/data-claim-event="8"/);
    assert.doesNotMatch(active,/data-event-until|Infinity|NaN|@null|undefined/);
  }
  const ui = harness(rows);
  ui.start();
  await settle();
  await ui.step(100000);
  assert.equal(ui.target.hidden,true);
  ui.claim();
  await settle();
  assert.equal(ui.sent,undefined);
  rows[0].conditionMet = true;
  await ui.hide(true);
  await ui.hide(false);
  assert.equal(ui.target.hidden,false);
  assert.equal(ui.next,145000);
  ui.claim();
  await settle();
  assert.deepEqual(ui.sent,[['/api/achievements/events/8/claim',{}]]);
  ui.leave();
});

test('grouped events explain every condition and latch once without computing eligibility locally', () => {
  for (const locale of ['en-US','de-DE','es-ES','it-IT','fr-FR','pt-PT']) {
    const { render } = harness([], locale);
    const labels = JSON.parse(read('locales/' + locale + '/social.json'));
    for (const mode of ['any', 'all']) {
      const conditions = [{ metric:'utcHour', min:2, max:8 }, { metric:'total', min:500, players:6 }];
      const row = { ...event, condition: { mode, conditions, latch:true }, conditionMet:false };
      const preview = render([row],99000,false);
      assert.ok(preview.includes(labels['social.events.require_' + mode]));
      assert.equal(preview.split(labels['social.events.latch']).length, 2);
      assert.match(preview, /<li>[^<]+02 – 08<\/li><li>[^<]+≥ 500[^<]+≥ 6<\/li>/);
      assert.equal(render([row],100000,false),'');
      assert.match(render([{ ...row, conditionMet:true }],100000,false),/data-claim-event="8"/);
      row.condition.latch = false;
      assert.ok(!render([row],99000,false).includes(labels['social.events.latch']));
    }
  }
});
