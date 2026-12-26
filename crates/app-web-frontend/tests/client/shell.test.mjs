import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/shell.js', import.meta.url), 'utf8');
const noop = () => {};
const projection = { energy: { net: 8, supply: 10 } };

async function refresh(planet) {
  const calls = [];
  let resource;
  const node = {
    dataset: {}, addEventListener: noop, setAttribute: noop,
    classList: { toggle: noop, remove: noop, contains: () => false, add: assert.fail }
  };
  const globals = {
    $: () => node, $$: () => [], window: { location: { search: '' }, setInterval: noop },
    document: { addEventListener: noop, dispatchEvent: noop }, CustomEvent: class {},
    registerTip: (_, tip) => { resource = tip; }, resourceCard: (_, data) => data,
    realtime: { on: noop, onState: noop, start: noop }, meta: noop, logOut: noop,
    wirePopover: noop, signedOutHandlers: new Set(), t: String, numeric: Number,
    formatCompact: String, formatNumber: String, escapeHtml: String, STOCKS: [],
    shortageOf: noop, globe: noop, energyMark: noop, worldTip: noop,
    learnColonies: noop, learnColony: noop, outlooks: new Map(), drawForecasts: noop,
    api: async path => {
      calls.push(path);
      return path === '/api/planets' ? [planet] : projection;
    },
    captureApi: async path => {
      calls.push(path);
      return { ok: true, value: { count: 0, darkMatter: 427 } };
    }
  };
  const shell = new Function(...Object.keys(globals), source + '\nreturn shell;')(...Object.values(globals));
  shell.start();
  await shell.refresh();
  return { calls: calls.sort(), ...resource('darkMatter') };
}

test('the bar reads every stock, including a zero balance, without settling colonies again', async () => {
  const data = await refresh({ id: 8, accountDarkMatter: 0, resources: projection });
  assert.deepEqual(data.calls, ['/api/notifications/unread-count', '/api/planets']);
  assert.equal(data.darkMatter, 0);
  assert.equal(data.projection, projection);
});

test('older gateways still supply production and the account balance separately', async () => {
  const data = await refresh({ id: 8 });
  assert.deepEqual(data.calls, ['/api/account/resources', '/api/notifications/unread-count', '/api/planets', '/api/planets/8/resources']);
  assert.equal(data.darkMatter, 427);
  assert.equal(data.projection, projection);
});
