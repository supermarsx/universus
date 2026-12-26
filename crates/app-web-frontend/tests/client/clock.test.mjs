// The clock of src/client/core.js: countdowns follow the server, however wrong
// the clock of the device is (GEN-008, UIX-005, FLT-023).
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const folder = fileURLToPath(new URL('../../src/client/', import.meta.url));
const read = (name) => readFileSync(join(folder, name), 'utf8');
const part = (name, pattern) => read(name).match(pattern)?.[0] ?? assert.fail(`${name}: ${pattern}`);

const SERVER = Date.parse('2026-12-23T12:00:00Z');

/** A page that was made at `SERVER`, `age` milliseconds after it was opened. */
function page(start = SERVER) {
  const device = { age: 0 };
  const scope = {
    meta: (name) => (name === 'server-time' ? String(start) : ''),
    performance: { now: () => device.age },
    // A device that is a day and a half behind, or ahead.
    Date: class extends Date { static now() { return SERVER - 129_600_000; } }
  };
  const source = part('core.js', /const clock = \(\(\) => \{[\s\S]*?\n {2}\}\)\(\);/);
  const clock = new Function(...Object.keys(scope), `${source} return clock;`)(...Object.values(scope));
  return { device, clock };
}
const header = (at) => new Date(at).toUTCString();

test('the time of the server goes on without the clock of the device', () => {
  const { device, clock } = page();
  assert.equal(clock.now(), SERVER);
  device.age = 90_000;
  assert.equal(clock.now(), SERVER + 90_000);
});

test('answers correct the time to within the two seconds of GEN-008', () => {
  const { device, clock } = page();
  // The device slept for an hour, which its timer did not count.
  const slept = 3_600_000;
  for (const [age, trip] of [[5_000, 80], [9_400, 300], [12_900, 40], [30_000, 900]]) {
    device.age = age;
    const asked = age;
    const sent = header(SERVER + slept + age + trip / 2);
    device.age = age + trip;
    clock.heard(sent, asked);
    const off = clock.now() - (SERVER + slept + device.age);
    assert.ok(Math.abs(off) <= 2_000, `${off} ms off after ${age}`);
  }
});

test('a page without a time takes that of the first answer', () => {
  const { device, clock } = page('');
  device.age = 700;
  clock.heard(header(SERVER), 600);
  assert.equal(clock.now(), SERVER);
  clock.heard(null, 600);
  clock.heard('no date', 600);
  assert.equal(clock.now(), SERVER);
});

test('a countdown ends together with the event', () => {
  const { device, clock } = page();
  const node = { dataset: { ends: String(SERVER + 3_000), total: '3' }, textContent: '', closest: () => null };
  const root = { isConnected: true };
  let tick = null;
  let ended = 0;
  const source = part('components.js', /function startCountdowns\([\s\S]*?\n {2}\}/);
  const scope = {
    window: { clearInterval() {}, setInterval(run) { tick = run; return 1; } },
    $$: () => [node], $: () => null, signedOut: false, serverNow: clock.now,
    numeric: Number, formatDuration: (seconds) => `${seconds}s`, t: (key) => key
  };
  new Function(...Object.keys(scope), 'root', 'onEnd', `${source} startCountdowns(root, onEnd);`)(...Object.values(scope), root, () => { ended += 1; });
  assert.equal(node.textContent, '3s');
  device.age = 2_000;
  tick();
  assert.equal(node.textContent, '1s');
  assert.equal(ended, 0);
  device.age = 3_000;
  tick();
  tick();
  assert.equal(node.textContent, 'shell.queue.finishing');
  assert.equal(ended, 1);
});

test('no page compares a time of the server with the clock of the device', () => {
  // Distances between two moments of the device, a random part, and a new
  // address for a picture that changed, and local daylight mode.
  const allowed = { 'realtime.js': 4, 'auth.js': 2, 'account/look.js': 1, 'account/privacy.js': 1, 'social/alliance.js': 1, 'theme_clock.js': 1 };
  const files = readdirSync(folder, { recursive: true }).map((name) => name.replaceAll('\\', '/')).filter((name) => name.endsWith('.js'));
  assert.ok(files.length > 30);
  for (const name of files) {
    const uses = read(name).match(/Date\.now\(\)|new Date\(\)/g)?.length ?? 0;
    assert.ok(uses <= (allowed[name] ?? 0), `${name} reads the clock of the device ${uses} times`);
  }
});
