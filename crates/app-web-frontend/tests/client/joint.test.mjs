// Joint attacks and incoming fleets as src/client/gameplay shows them. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'social', 'refusals'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));

/** The functions of the fleet page, with the answers of the API as given. */
function page(answers) {
  const t = (key, values = {}) => {
    assert.ok(key in texts, key);
    const text = typeof texts[key] === 'string' ? texts[key] : texts[key].other;
    return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
  };
  const known = {
    document: { addEventListener: () => {} }, window: {}, t, texts,
    api: async (path) => { assert.ok(path in answers, path); return structuredClone(answers[path]); },
    icon: (name) => `<i ${name}></i>`, numeric: (value) => Number(value) || 0, escapeHtml: (value) => String(value).replaceAll('<', '&lt;'),
    pretty: String, formatNumber: String, formatDuration: (value) => `${Math.round(value)}s`,
    playerName: (name) => String(name).replaceAll('<', '&lt;'), markBots: (value) => String(value).replaceAll('<', '&lt;'),
    language: 'en-US', serverNow: () => 1000 * 1000, shortMoment: (value) => `at ${value}`, listFormat: new Intl.ListFormat('en-US')
  };
  const place = (at) => `[${at.galaxy}:${at.system}:${at.position}]`;
  const named = (key, value) => (texts[key] ? t(key) : value);
  const names = { ...known, place, named, placeKey: () => "3:77:7", missionName: (value) => named(`gameplay.mission.${value}`, value) };
  return new Function(...Object.keys(names), `${read('src/client/gameplay/fleet.js')}\n${read('src/client/gameplay/joint.js')}
    ${read('src/client/social/depot.js')}
    ${read('src/client/gameplay/galaxy.js')}
    return { flightTimes, incomingAttacks, incomingPanel, jointPanel, movementItem, jointRules, jointBlock, defenceProblem, supplyChoices, placeActions };`)(...Object.values(names));
}

const at = (position, kind = 'planet') => ({ kind, galaxy: 3, system: 77, position });
const missiles = (arrivesAt) => ({ metadata: { event: 'incoming_missiles', arrivesAt, origin: at(4), target: at(7) } });

test('the list of incoming fleets is that of the route, not of old notices', async () => {
  const stale = { metadata: { event: 'incoming_attack', arrivesAt: 5000, origin: at(5), target: at(7) } };
  const answers = {
    '/api/fleet/incoming': { now: 1000, attacks: [{ arrivesAt: 3000, target: at(7), ownTarget: true, fleets: [{ fleetId: '1', origin: at(5) }, { fleetId: '2', origin: at(6, 'moon') }] }] },
    '/api/notifications?limit=100': [stale, missiles(2000), missiles(900), { metadata: null }]
  };
  const { incomingAttacks, incomingPanel } = page(answers);
  const shown = await incomingAttacks();
  assert.deepEqual(shown.map((attack) => [attack.at, Boolean(attack.missiles)]), [[2000, true], [3000, false]]);
  const html = incomingPanel(shown);
  assert.match(html, /2 hostile fleets together/);
  assert.match(html, /\[3:77:5\]/);
  assert.match(html, /\[3:77:6\]/);
  // The attack was recalled: nothing of it is left, whatever the notices say.
  answers['/api/fleet/incoming'].attacks = [];
  answers['/api/notifications?limit=100'] = [stale];
  assert.equal(incomingPanel(await incomingAttacks()), '');
});

test('each role in a joint attack has its own buttons', () => {
  const { jointPanel } = page({});
  const group = (role) => ({
    groupId: '9', role, target: at(7), now: 1000, arrivesAt: 1500, latestArrivalAt: 1600, maxParticipants: 5,
    members: [{ username: '<b>Lead', leads: true, takingPart: true }, { username: 'Gone', leads: false, takingPart: false }],
    ...(role === 'leader' ? { invitations: [{ username: 'Asked', status: 'open' }, { username: 'No', status: 'declined' }] } : {})
  });
  const buttons = (role) => [...jointPanel([group(role)]).matchAll(/data-joint-(\w+)=/g)].map((found) => found[1]);
  assert.deepEqual(buttons('leader'), ['invite']);
  assert.deepEqual(buttons('member'), []);
  assert.deepEqual(buttons('invited'), ['join', 'decline']);
  const capped = jointPanel([group('leader')], { acsMaxInvitations: 2 });
  assert.doesNotMatch(capped, /data-joint-invite/);
  assert.ok(capped.includes(texts['refusals.joint_invitations_used']));
  const html = jointPanel([group('leader')]);
  assert.match(html, /&lt;b>Lead<\/span> <small>leads/);
  assert.match(html, /Gone<\/span> <small>turned back/);
  assert.match(html, /Invited: Asked</);
  assert.equal(jointPanel([]), '');
});

test('a single attack can become a joint one, and a holding defence be recalled', () => {
  const { movementItem } = page({});
  const fleet = (mission, status) => movementItem({ fleetId: '1', mission, status, origin: '[1:1:1]', destination: '[1:1:2]', departedAt: 1, arrivesAt: 2, phaseDueAt: 3, etaSeconds: 1, totalShips: 1 });
  const has = (html) => [html.includes('data-together'), html.includes('data-recall')];
  assert.deepEqual(has(fleet('attack', 'outbound')), [true, true]);
  assert.deepEqual(has(fleet('attack', 'returning')), [false, false]);
  assert.deepEqual(has(fleet('acs_attack', 'outbound')), [false, true]);
  assert.deepEqual(has(fleet('acs_defend', 'holding')), [false, true]);
  assert.deepEqual(has(fleet('expedition', 'holding')), [false, false]);
});

test('switches restrict new orders independently and never strand a fleet', async () => {
  const rules = { acsAttackEnabled: false, acsDefendEnabled: true, acsMaxHoldSeconds: 3599 };
  const { jointRules, jointPanel, movementItem, defenceProblem } = page({ '/api/acs/settings': rules });
  assert.deepEqual(await jointRules(), rules);
  const offline = await page({}).jointRules();
  assert.equal(offline.acsAttackEnabled, false);
  assert.equal(offline.acsDefendEnabled, false);
  const fleet = { fleetId: '4', mission: 'attack', status: 'outbound', origin: '[1:1:1]', destination: '[1:1:2]', departedAt: 1, arrivesAt: 2, phaseDueAt: 3, totalShips: 1 };
  assert.doesNotMatch(movementItem(fleet, rules), /data-together/);
  assert.match(movementItem(fleet, rules), /data-recall/);
  assert.doesNotMatch(movementItem({ ...fleet, groupId: 7 }), /data-together/);
  const invite = { groupId: '7', role: 'invited', target: at(7), now: 1000, arrivesAt: 1500, maxParticipants: 2, members: [{ takingPart: true, username: 'Lead' }] };
  assert.doesNotMatch(jointPanel([invite, { ...invite, role: 'leader' }], rules), /data-joint-(join|invite)/);
  assert.match(jointPanel([invite], rules), /data-joint-decline/);
  assert.doesNotMatch(jointPanel([{ ...invite, maxParticipants: 1 }]), /data-joint-join/);
  assert.doesNotMatch(jointPanel([{ ...invite, arrivesAt: 999 }]), /data-joint-join/);
  assert.equal(defenceProblem(59, rules), '');
  assert.equal(defenceProblem(1, { ...rules, acsMaxHoldSeconds: 60 }), '');
  for (const invalid of [-1, 0, 0.9, 1.5, 60]) assert.match(defenceProblem(invalid, rules), /1 to 59/);
  assert.match(defenceProblem(1, { ...rules, acsDefendEnabled: false }), /disabled/);
  assert.match(defenceProblem(1, offline), /could not be loaded/);
});

test('defence shortcuts target a planet or its moon and stay off vacation slots', () => {
  const { placeActions } = page({});
  const slot = { occupant: 'Friend', moon: {} };
  const paths = (item, allowed) => placeActions(item, at(7), allowed).map((action) => action.path);
  assert.deepEqual(paths(slot, true), ['/fleet?mission=transport&to=3:77:7&kind=planet', '/fleet?mission=acs_defend&to=3:77:7&kind=planet', '/fleet?mission=acs_defend&to=3:77:7&kind=moon']);
  assert.ok(!paths(slot, false).some((path) => path.includes('acs_defend')));
  assert.deepEqual(paths({ ...slot, isVacation: true }, true), []);
});

test('moon destruction has a distinct hostile fleet shortcut only on eligible moon slots', () => {
  const { placeActions } = page({});
  const enemy = { occupant: 'Rival', moon: {} };
  const path = '/fleet?mission=destroy&to=3:77:7&kind=moon';
  const actions = (slot, friendly = false) => placeActions(slot, at(7), friendly).map(action => action.path);
  assert.ok(actions(enemy).includes(path));
  assert.ok(actions(enemy).includes('/fleet?mission=attack&to=3:77:7&kind=moon'));
  assert.ok(!actions(enemy, true).includes(path));
  for (const change of [{ isOwn: true }, { isVacation: true }, { moon: null }]) {
    assert.ok(!actions({ ...enemy, ...change }).includes(path));
  }
});

test('depot extensions include short holds and respect the remaining seconds', () => {
  const { supplyChoices } = page({});
  const choices = (seconds) => supplyChoices({ longestExtensionSeconds: seconds, deuteriumPerHour: 31 });
  assert.deepEqual(choices(59), []);
  assert.deepEqual(choices(60), [[60, '60s · up to 1 deuterium']]);
  assert.deepEqual(choices(3600 + 61).map(([time]) => time), [60, 300, 900, 1800, 3600, 3660]);
});

test('a fleet that joins arrives with the group, any other one flight after it leaves', () => {
  const { flightTimes } = page({});
  const alone = { now: 1000, durationSeconds: 300, arrivesAt: 1300, returnsAt: 1600, latestDepartureAt: null };
  assert.deepEqual(flightTimes(alone, 1000), { arrival: 1300, back: 1600 });
  assert.deepEqual(flightTimes(alone, 1050), { arrival: 1350, back: 1650 });
  const joins = { now: 1000, durationSeconds: 300, arrivesAt: 5000, returnsAt: 5300, latestDepartureAt: 4800 };
  assert.deepEqual(flightTimes(joins, 1050), { arrival: 5000, back: 5300 });
  assert.deepEqual(flightTimes(joins, 4750), { arrival: 5050, back: 5350 });
});

test('the alliance depot links to its building and follows the planet light even before construction', async () => {
  const noop = () => {};
  const deps = {
    document: {querySelectorAll: () => []}, numeric: Number, escapeHtml: String, t: key => texts[key],
    loading: noop, chosenPlanet: async () => ({planet:{id:1,name:'Terra'}}), id: String,
    jointRules: async () => ({acsDefendEnabled:true,depotDeuteriumPerHour:10}),
    orderKeys: () => ({}), api: async () => ({level:0,fleets:[]}), levelChip: noop, place: noop,
    $$: () => [], startCountdowns: noop, soon: noop, reloadView: noop, finish: noop,
    failure: (_,error) => { throw error; }
  };
  const make = new Function(...Object.keys(deps),
    read('src/client/gameplay/art.js').replace('@objects@','00c0ffee|alliance_depot:n alliance_depot_night:p') +
    read('src/client/social/depot.js') + '\nreturn {art,loadDepot};');
  const {art,loadDepot} = make(...Object.values(deps));
  for (const night of [0,1]) {
    art.illuminate({part:night ? 'night' : 'day',night});
    const root = {};
    await loadDepot(root);
    assert.match(root.innerHTML, /href="\/buildings\?for=alliance_depot"/);
    assert.equal(root.innerHTML.match(/<img /g)?.length,1);
    assert.ok(root.innerHTML.includes('object-alliance_depot' + (night ? '_night' : '') + '-'));
  }
});
