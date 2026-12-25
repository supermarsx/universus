// What src/client/core.js makes of the answers of the API. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const source = read('src/client/core.js');
const texts = Object.assign({}, ...['shell', 'gameplay', 'refusals'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));
// The names of things, which the pages of the game add to the same function.
const names = [...read('src/client/gameplay/shared.js').matchAll(/^  const (ruleKey|named|unitName|buildingName|techName|requirementName|requirementText|listFormat)\b[\s\S]*?;$/gm)].map(([part]) => part).join('\n');

const labels = read('src/client/components.js').match(/^  const RESOURCE_LABELS = \{[\s\S]*?^  \};$/m)[0];

/** The text a page shows for this answer. */
async function told(status, answer) {
  const document = {
    querySelector: () => null, querySelectorAll: () => [], addEventListener: () => {},
    documentElement: { lang: 'en-US' }, body: { classList: { contains: () => false } }
  };
  const response = new Response(JSON.stringify(answer), { status, headers: { 'Content-Type': 'application/json' } });
  // The scripts of a page are one function, which this file only begins;
  // the table is from the part after it.
  const api = new Function('document', 'window', 'fetch', 'globalThis', `return ${source}\nconst UNIVERSE_SHUT = {};\n${labels}\n${names}\nreturn api;\n})();`)(
    document, { setTimeout, clearTimeout, addEventListener() {}, location: { pathname: '/login' } }, async () => response, { universusText: texts }
  );
  return api('/api/auth/login', { method: 'POST' }).then(() => assert.fail('refused'), (error) => error.message);
}

test('a banned player reads until when and why', async () => {
  const ban = { success: false, code: 'account_banned', error: 'Banned', reason: 'Two accounts' };
  const until = await told(403, { ...ban, startsAtUnix: 1, endsAtUnix: 1900000000 });
  assert.match(until, /^This account is banned until .*2030.*\. Reason: Two accounts$/);
  const forGood = await told(403, { ...ban, startsAtUnix: 1, endsAtUnix: null });
  assert.equal(forGood, 'This account is banned for good. Reason: Two accounts');
});

test('a reason of the game itself comes from the texts, for every rule', async () => {
  const rules = readFileSync(new URL('../../../game-antiabuse/src/rules.rs', import.meta.url), 'utf8');
  const reasons = [...new Set([...rules.matchAll(/"(Automatic check: [^"]+)"/g)].map(([, reason]) => reason))];
  assert.ok(reasons.length >= 11, reasons.join());
  const key = (reason) => `shell.ban_reason.${reason.slice(17).toLowerCase().replace(/[^a-z]+/g, '_')}`;
  for (const reason of reasons) assert.equal(texts[key(reason)], reason);
  const own = key(reasons[0]);
  const before = texts[own];
  texts[own] = 'Automatische Prüfung';
  try {
    const ban = { success: false, code: 'account_banned', error: 'Banned', startsAtUnix: 1, endsAtUnix: null };
    assert.match(await told(403, { ...ban, reason: reasons[0] }), /Reason: Automatische Prüfung$/);
  } finally { texts[own] = before; }
});

test('a refusal is told in the language of the page, with its facts', async () => {
  const refused = (code, facts, error = 'Server text') => told(409, { success: false, code, error, ...facts });
  assert.equal(await refused('listing_gone'), texts['refusals.listing_gone']);
  const poor = await refused('not_enough_resources_missing', { missing: { metal: 1200, crystal: 5 } });
  assert.match(poor, /1,200 metal and 5 crystal/);
  const needs = await refused('missing_requirements', { missingRequirements: [{ id: 'roboticsFactory', level: 10, currentLevel: 2 }] });
  assert.match(needs, /Robotics Factory.*10.*2/i);
  const merging = await refused('universe_merging', { until: 1900000000, notice: {} });
  assert.match(merging, /Until .*2030/);
  for (const [text, facts] of [[poor], [needs], [merging]]) assert.doesNotMatch(text, /\{|undefined|Server text/, facts);
  assert.equal(await refused('code_of_tomorrow'), 'Server text');
});

/** Gives an order to a server with these answers, the last of them for good. `leave` is the event of leaving the page. */
function order(...answers) {
  const document = {
    querySelector: () => null, querySelectorAll: () => [], addEventListener: () => {}, cookie: '',
    documentElement: { lang: 'en-US' }, body: { classList: { contains: () => false } }
  };
  const asked = [];
  const fetch = async (url, { body }) => {
    asked.push({ url, body, at: performance.now() });
    const [status, answer] = answers[Math.min(asked.length, answers.length) - 1];
    return new Response(JSON.stringify(answer), { status, headers: { 'Content-Type': 'application/json', 'Retry-After': '1' } });
  };
  const window = new EventTarget();
  Object.assign(window, { setTimeout, clearTimeout, location: { pathname: '/fleet' } });
  const { api, leaveSession } = new Function('document', 'window', 'fetch', 'globalThis', `return ${source}\nconst UNIVERSE_SHUT = {};\n${labels}\n${names}\nreturn { api, leaveSession };\n})();`)(
    document, window, fetch, { universusText: { ...texts, 'refusals.attack_due': 'An attack is due.' } }
  );
  window.location.assign = () => {};
  const done = api('/api/fleet/send', { method: 'POST', body: JSON.stringify({ commandId: 'abc', ships: { cruiser: 3 } }) });
  return { asked, done, leave: () => window.dispatchEvent(new Event('pagehide')), signOut: () => leaveSession('/login') };
}
const DUE = [503, { success: false, code: 'attack_due', retryAfterSeconds: 1, error: 'Server text' }];
const GIVEN = [200, { success: true, data: { fleetId: 7 } }];
const later = (ms) => new Promise((resolve) => { setTimeout(resolve, ms); });

test('an order refused while an attack lands is given again with its id', async () => {
  const { asked, done } = order(DUE, DUE, GIVEN);
  assert.deepEqual(await done, { fleetId: 7 });
  assert.equal(asked.length, 3);
  assert.deepEqual([...new Set(asked.map(({ url, body }) => `${url} ${JSON.parse(body).commandId} ${body}`))].length, 1);
  assert.equal(JSON.parse(asked[2].body).commandId, 'abc');
  for (const step of [1, 2]) assert.ok(asked[step].at - asked[step - 1].at >= 990, 'a second between them');
});

test('after five seconds the player reads why', async () => {
  const { asked, done } = order(DUE);
  await assert.rejects(done, { message: 'An attack is due.', code: 'attack_due', status: 503 });
  const took = asked.at(-1).at - asked[0].at;
  assert.ok(took >= 4900 && asked.length >= 5 && asked.length <= 7, `${asked.length} in ${took} ms`);
  await later(1500);
  assert.ok(asked.length <= 7 && performance.now() - asked.at(-1).at >= 1400, 'nothing is sent after it');
});

test('no other refusal is given again, for none says that nothing happened', async () => {
  for (const answer of [[503, { success: false, code: 'unavailable', error: 'x' }], [503, { success: false, error: 'x' }], [409, { ...DUE[1] }], [504, { ...DUE[1] }]]) {
    const { asked, done } = order(answer, GIVEN);
    await assert.rejects(done);
    await later(1200);
    assert.equal(asked.length, 1, JSON.stringify(answer));
  }
});

test('nobody gives an order again after leaving the page or signing out', async () => {
  for (const way of ['leave', 'signOut']) {
    const given = order(DUE, GIVEN);
    await later(100);
    given[way]();
    await assert.rejects(given.done, { code: 'attack_due' });
    await later(1200);
    assert.equal(given.asked.length, 1, way);
  }
});

test('every fact in a text of a refusal is one the server or the page gives', () => {
  const table = read('../app-api-gateway/src/refusals.rs');
  const facts = new Map();
  for (const [, pattern, code] of table.matchAll(/^ {4}\(?\s*"((?:[^"\\]|\\[\s\S])*)",\s*"([a-z_]+)",?\s*\),?$/gm)) {
    const names = [...pattern.matchAll(/\{(\w+)\}/g)].map(([, name]) => name);
    facts.set(code, [...(facts.get(code) || []), names]);
  }
  assert.ok(facts.size > 150, String(facts.size));
  // Every route answers this one through the same function, which adds the time.
  assert.match(read('../app-api-gateway/src/routes/universe.rs'), /"code": "universe_merging"[^)]*"until": merge\.until_unix/);
  facts.set('universe_merging', [['until']]);
  const made = { wait: ['seconds', 'wait', 'retryAfterSeconds', 'retry_after_seconds'], missingRequirements: ['missing', 'missingRequirements', 'requirements'], blockers: null };
  for (const [key, text] of Object.entries(texts)) {
    if (!key.startsWith('refusals.')) continue;
    for (const [, name] of JSON.stringify(text).matchAll(/\{(\w+)\}/g)) {
      if (made[name] === null) continue;
      const wanted = made[name] || [name];
      const known = facts.get(key.slice(9)) || [];
      assert.ok(known.length && known.every((names) => wanted.some((one) => names.includes(one))), `${key}: {${name}} in ${JSON.stringify(known)}`);
    }
  }
});

test('gateway and service outages explain recovery, specific refusals stay specific', async () => {
  assert.match(await told(502, {}), /gateway.*502.*try again/i);
  assert.match(await told(503, { error: 'unknown' }), /unavailable.*503.*restarting/i);
  assert.doesNotMatch(await told(503, { code: 'attack_due' }), /restarting/);
});
