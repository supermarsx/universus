// What src/client/motion_setting.js makes of the choice of a player and the
// wish of the device (UIX-027). Run by tests/client.rs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/${name}`, import.meta.url), 'utf8');

/** A page. `sheet` is what the sheet of the account says, nothing without a session. */
function open({ sheet = {}, wantsLess = false, jar = {}, staff = false, protocol = 'https:' } = {}) {
  const document = new EventTarget();
  document.documentElement = { dataset: {} };
  Object.defineProperty(document, 'cookie', {
    get: () => Object.entries(jar).map(([name, value]) => `${name}=${value}`).join('; '),
    set(text) {
      writes += 1;
      const [, name, value, age] = /^([^=]+)=([^;]*).*Max-Age=(\d+)/.exec(text);
      if (age === '0') delete jar[name]; else jar[name] = value;
    }
  });
  const less = new EventTarget();
  less.matches = wantsLess;
  let changes = 0;
  let writes = 0;
  document.addEventListener('motionchange', () => { changes += 1; });
  const page = new Function('window', 'document', 'meta', 'getComputedStyle', `${read('motion_choice.js')}${read('motion_setting.js')}\nreturn { moves, applyMotion, asksMotion, motionChoice };`)(
    { location: { protocol }, matchMedia: () => less }, document,
    (name) => (staff && name === 'staff-view' ? '7' : ''),
    () => ({ getPropertyValue: (name) => (sheet[name] === undefined ? '' : ` ${sheet[name]}`) })
  );
  return {
    ...page, jar, document,
    said: () => document.documentElement.dataset.motion,
    changes: () => changes,
    writes: () => writes,
    device(matches) { less.matches = matches; less.dispatchEvent(new Event('change')); }
  };
}
const NAME = '__Host-universus_motion';

test('the choice of the account goes before the device, and the device before nothing', () => {
  for (const [choice, wantsLess, result] of [
    ['auto', false, 'full'], ['auto', true, 'reduced'],
    ['always', false, 'full'], ['always', true, 'full'],
    ['reduced', false, 'reduced'], ['reduced', true, 'reduced'],
    [undefined, false, 'full'], [undefined, true, 'reduced']
  ]) {
    const page = open({ sheet: { '--motion': choice }, wantsLess });
    assert.equal(page.said(), result, `${choice} ${wantsLess}`);
    assert.equal(page.moves(), result === 'full');
  }
});

test('without a session the device remembers the last choice', () => {
  assert.equal(open({ jar: { [NAME]: 'always' }, wantsLess: true }).said(), 'full');
  assert.equal(open({ jar: { [NAME]: 'still' } }).said(), 'reduced');
  assert.equal(open({ jar: { [NAME]: '<b>' } }).said(), 'full');
  const page = open({ wantsLess: true });
  assert.deepEqual(page.jar, {}, 'nothing is stored without a choice');
  page.motionChoice.set('always');
  page.applyMotion();
  assert.equal(page.said(), 'full');
});

test('with a session the account counts, and what the device remembers follows it', () => {
  const jar = { [NAME]: 'still' };
  assert.equal(open({ jar, sheet: { '--motion': 'always' } }).said(), 'full');
  assert.deepEqual(jar, { [NAME]: 'always' });
  assert.equal(open({ jar, sheet: { '--motion': 'always' } }).writes(), 0, 'not again on every page');
  open({ jar, sheet: { '--motion': 'reduced' } });
  assert.deepEqual(jar, { [NAME]: 'still' });
  assert.equal(open({ jar, sheet: { '--motion': 'auto' } }).said(), 'full');
  assert.deepEqual(jar, {});
});

test('staff keep to their own device, and it remembers nothing of the player', () => {
  const page = open({ sheet: { '--motion': 'always', '--motion-ask': '1' }, wantsLess: true, staff: true });
  assert.equal(page.said(), 'reduced');
  assert.equal(page.asksMotion(), false);
  assert.deepEqual(page.jar, {});
});

test('a change is told once, and only if there is one', () => {
  const sheet = { '--motion': 'auto' };
  const page = open({ sheet });
  const before = page.changes();
  page.applyMotion();
  assert.equal(page.changes(), before);
  page.device(true);
  assert.deepEqual([page.said(), page.changes()], ['reduced', before + 1]);
  // The sheet was loaded again after "always" was chosen.
  sheet['--motion'] = 'always';
  page.document.dispatchEvent(new Event('lookchange'));
  assert.deepEqual([page.said(), page.changes()], ['full', before + 2]);
});

test('a player is asked only where the device has animations switched off', () => {
  const unasked = { '--motion': 'auto', '--motion-ask': '1' };
  assert.equal(open({ sheet: unasked, wantsLess: true }).asksMotion(), true);
  assert.equal(open({ sheet: unasked }).asksMotion(), false);
  assert.equal(open({ sheet: { '--motion': 'auto' }, wantsLess: true }).asksMotion(), false);
  assert.equal(open({ wantsLess: true }).asksMotion(), false, 'nobody is signed in');
});

test('only the setting asks the device about movement', () => {
  for (const name of ['base.css', 'space.css', 'shell.css', 'components.css', 'gameplay.css', 'portrait_light.css', 'homeworld.css', 'tooltip.css', 'page_head.css']) {
    const css = readFileSync(new URL(`../../src/styles/${name}`, import.meta.url), 'utf8');
    assert.ok(!css.includes('prefers-reduced-motion'), name);
  }
});
