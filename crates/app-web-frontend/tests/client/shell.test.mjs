import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/shell.js', import.meta.url), 'utf8');
const noop = () => {};
const projection = { energy: { net: 8, supply: 10 } };

async function refresh(planet, avatar, combatStyles, beforeIdentity) {
  const calls = [];
  let resource;
  const node = {
    dataset: {}, addEventListener: noop, setAttribute: noop,
    classList: { toggle: noop, remove: noop, contains: () => false, add: assert.fail }
  };
  const profile = {};
  const globals = {
    $: selector => selector === 'button[aria-controls="account-menu"]' ? profile : node, $$: () => [], window: { location: { search: '' }, setInterval: noop },
    document: { documentElement: { dataset: {} }, addEventListener: noop, dispatchEvent: noop }, CustomEvent: class {},
    registerTip: (_, tip) => { resource = tip; }, resourceCard: (_, data) => data,
    realtime: { on: noop, onState: noop, start: noop }, meta: noop, logOut: noop,
    wirePopover: noop, signedOutHandlers: new Set(), t: String, numeric: Number,
    formatCompact: String, formatNumber: String, escapeHtml: String, STOCKS: [],
    shopArt: code => 'picture:' + code, icon: String,
    shortageOf: noop, globe: noop, energyMark: noop, worldTip: noop,
    learnColonies: noop, learnColony: noop, outlooks: new Map(), drawForecasts: noop,
    api: async path => {
      calls.push(path);
      return path === '/api/planets' ? [planet] : projection;
    },
    captureApi: async path => {
      calls.push(path);
      if (path === '/api/users/me') return { ok: true, value: { avatar, combatStyles } };
      return { ok: true, value: { count: 0, darkMatter: 427 } };
    }
  };
  const shell = new Function(...Object.keys(globals), source + '\nreturn shell;')(...Object.values(globals));
  shell.start();
  beforeIdentity?.(shell);
  await shell.refresh();
  return { calls: calls.sort(), ...resource('darkMatter'), node: profile, shell, styles: globals.document.documentElement.dataset };
}

test('the bar reads every stock, including a zero balance, without settling colonies again', async () => {
  const data = await refresh({ id: 8, accountDarkMatter: 0, resources: projection });
  assert.deepEqual(data.calls, ['/api/notifications/unread-count', '/api/planets', '/api/users/me']);
  assert.equal(data.darkMatter, 0);
  assert.equal(data.projection, projection);
});

test('the profile is read once and an equipped picture survives resource refreshes', async () => {
  const { calls, node, shell } = await refresh({ id: 8, accountDarkMatter: 0, resources: projection }, 'uwu-avatar');
  assert.equal(node.innerHTML, 'picture:uwu-avatar');
  shell.setAvatar('fighter-avatar');
  await shell.refresh();
  assert.equal(calls.filter(path => path === '/api/users/me').length, 1);
  assert.equal(node.innerHTML, 'picture:fighter-avatar');
  shell.setAvatar(null);
  assert.equal(node.innerHTML, 'account');
});

test('combat colors follow identity and live slot changes without undoing newer selections', async () => {
  const { shell, styles } = await refresh({id: 8}, null, {
    fleet_beam: 'fleet-pink', defense_beam: 'defense-green', dome_shield: 'dome-pink',
    theme: 'ignored'
  }, shell => shell.setCombatStyle('fleet_beam', 'fleet-green'));
  assert.deepEqual(styles, { fleetBeam: 'green', defenseBeam: 'green', domeShield: 'pink' });
  shell.setCombatStyle('dome_shield', 'dome-green');
  shell.setCombatStyle('defense_beam', null);
  assert.deepEqual(styles, { fleetBeam: 'green', domeShield: 'green' });
  shell.setCombatStyle('fleet_beam', 'dome-pink');
  shell.setCombatStyle('unknown', 'fleet-pink');
  assert.deepEqual(styles, { domeShield: 'green' });
  const late = await refresh({ id: 8 }, null, { defense_beam: 'defense-pink' },
    shell => shell.setCombatStyle('defense_beam', null));
  assert.deepEqual(late.styles, {});
});

test('older gateways still supply production and the account balance separately', async () => {
  const data = await refresh({ id: 8 });
  assert.deepEqual(data.calls, ['/api/account/resources', '/api/notifications/unread-count', '/api/planets', '/api/planets/8/resources', '/api/users/me']);
  assert.equal(data.darkMatter, 427);
  assert.equal(data.projection, projection);
});
