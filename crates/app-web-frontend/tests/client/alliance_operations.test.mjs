import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL(path, import.meta.url), 'utf8');
const diplomacy = read('../../src/client/social/diplomacy.js');
const alliance = read('../../src/client/social/alliance.js');
const code = alliance.slice(alliance.indexOf('  function allianceWords'), alliance.indexOf('  /** The own alliance')) +
  diplomacy.slice(diplomacy.indexOf('  function warBrief'), diplomacy.indexOf('  const loadWars'));
const escapeHtml = text => String(text).replaceAll('<', '&lt;');
const env = { escapeHtml, playerLink: (_, name) => escapeHtml(name), allianceLink: (_, tag) => escapeHtml(tag),
  formatNumber: String, numeric: Number, id: String, t: String, emptyState: String, panelHead: String,
  momentOf: String, statusChip: String, unixOf: Number, serverNow: () => 60000,
  countdown: String, place: () => '[1:2:3]', placeKind: String };
const { warCard, sharedIntelligence, allianceWords } = new Function(...Object.keys(env), code +
  'return {warCard, sharedIntelligence, allianceWords};')(...Object.values(env));

test('orders are safe to display, editable by rank only and absent on completed wars', () => {
  const war = { startedAt: 70, endsAt: 180, tag: 'AAA', destroyedByUs: 0, destroyedByThem: 0 };
  const front = { warId: 7, orders: 'Hold\n<script>', enemies: [{ id: 8, username: 'Enemy' }] };
  const member = warCard(war, false, front);
  assert.match(member, /Hold<br>&lt;script>/);
  assert.match(member, /Enemy/);
  assert.match(member, /social.war.waiting/);
  assert.doesNotMatch(member, /data-war-orders/);
  assert.match(warCard(war, true, front), /data-war-orders="7"/);
  assert.doesNotMatch(warCard({ ...war, endedAt: 90 }, false, front), /Hold|Enemy/);
});

test('spy report links contain only IDs and public relations exclude private fields', () => {
  const html = sharedIntelligence([{ reportId: 9, username: 'Target', author: '<img>', kind: 'planet' }]);
  assert.match(html, /href="\/reports\?spy=9"/);
  assert.doesNotMatch(html, /<img>/);
  const publicRelations = [{ kind: 'war', tag: 'BBB', orders: 'Secret' }, { kind: 'pact', tag: 'CCC' }];
  const profile = allianceWords({ publicRelations });
  assert.match(profile, /BBB.*\s+social.war.have/);
  assert.match(profile, /CCC.*\s+social.pact.have/);
  assert.doesNotMatch(profile, /Secret/);
  assert.doesNotMatch(allianceWords({}), /BBB|CCC/);
});

test('the six social catalogues cover all operations keys', () => {
  const source = diplomacy + read('../../src/client/gameplay/reports.js');
  const keys = new Set(source.match(/social\.ops\.\w+/g));
  assert.equal(keys.size, 15);
  for (const lang of ['en-US','de-DE','es-ES','pt-PT','fr-FR','it-IT']) {
    const words = JSON.parse(read('../../locales/' + lang + '/social.json'));
    for (const key of keys) assert.ok(words[key], lang + ' ' + key);
  }
});
