// A page that loads itself again keeps what the player is typing. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const core = readFileSync(new URL('../../src/client/core.js', import.meta.url), 'utf8');
const source = core.slice(core.indexOf('  function describeFocus('), core.indexOf('  /**', core.indexOf('const formRefused')));
const { keepTyping, stopTyping, formRefused } = new Function('$', '$$', 'CSS', `${source}\nreturn { keepTyping, stopTyping, formRefused };`)(
  (_, form) => form.button,
  (selector, root) => root.shown.filter((field) => selector === `#${field.id}` || selector.startsWith(`input[name="${field.name}"]`)),
  { escape: String }
);

/** A view with a form of one amount and one tick, new and empty after every `draw`. */
function setUp(button = true) {
  const root = Object.assign(new EventTarget(), { shown: [], contains: (node) => root.shown.includes(node) });
  const field = (id, name, type) => Object.assign(new EventTarget(), { id, name, type, tagName: 'INPUT', dataset: {}, value: '', checked: false, form: { button } });
  const draw = () => { root.shown = [field('amount', 'amount', 'number'), field('', 'open', 'checkbox')]; };
  const say = (type, target) => {
    const event = new Event(type);
    Object.defineProperty(event, 'target', { value: target });
    root.dispatchEvent(event);
  };
  const type = (value) => { root.shown[0].value = value; say('input', root.shown[0]); };
  const tick = () => { root.shown[1].checked = true; say('input', root.shown[1]); };
  const finish = async () => { draw(); stopTyping(root); await null; };
  draw();
  return { root, type, tick, say, finish };
}

test('what is typed while the view loads again goes on in the new form', async () => {
  const { root, type, tick, finish } = setUp();
  keepTyping(root);
  const [old] = root.shown;
  type('30000');
  tick();
  await finish();
  assert.notEqual(root.shown[0], old);
  assert.equal(root.shown[0].value, '30000');
  assert.equal(root.shown[1].checked, true, 'also without an id');
  // Nothing is watched or kept after that.
  type('5');
  await finish();
  assert.equal(root.shown[0].value, '');
  assert.equal(root._typing, undefined);
});

test('an older load that ends last takes nothing away', async () => {
  const { root, type, finish } = setUp();
  keepTyping(root);
  keepTyping(root);
  await finish();
  type('30000');
  await finish();
  assert.equal(root.shown[0].value, '30000');
});

test('a form that was sent comes back empty, a refused one does not', async () => {
  for (const refused of [false, true]) {
    const { root, type, finish } = setUp();
    keepTyping(root);
    type('30000');
    root.dispatchEvent(new Event('submit'));
    if (refused) formRefused(root);
    await finish();
    assert.equal(root.shown[0].value, refused ? '30000' : '');
  }
});

const AGAIN = core.slice(core.indexOf('  const AGAIN_TRIES'), core.indexOf('  function failure('));

/** The parts of a page that were refused. The clock and the timers run by hand. */
function refusals() {
  const state = { now: 1000, timers: new Map(), left: 0, signedOut: false, views: [] };
  const loadAgain = new Function('state', `
    const performance = { now: () => state.now };
    const window = {
      setTimeout: (run, wait) => { state.timers.set(run, state.now + wait); return run; },
      clearTimeout: (run) => state.timers.delete(run)
    };
    const $ = (_, part) => part.isRefused;
    const restartView = (part, asked) => { state.views.push(asked); return false; };
    ${AGAIN.replaceAll('pagesLeft', 'state.left').replaceAll('signedOut', 'state.signedOut')}
    return loadAgain;`)(state);
  const part = () => ({ isConnected: true, isRefused: true, loads: 0 });
  const refuse = (one, retryAfter = 10, status = 429) => loadAgain(one, { status, retryAfter }, () => { one.loads += 1; });
  const wait = (seconds) => {
    state.now += seconds * 1000;
    for (const [run, at] of [...state.timers]) if (at <= state.now) { state.timers.delete(run); run(); }
  };
  return { state, part, refuse, wait };
}

test('what was too much at once loads by itself after the time of the server, all parts together', () => {
  const { state, part, refuse, wait } = refusals();
  const [one, two] = [part(), part()];
  const told = refuse(one);
  assert.ok(told >= 10 && told <= 14, String(told));
  wait(5);
  assert.ok(refuse(two) <= told - 5, 'the second waits with the first');
  assert.equal(state.timers.size, 1);
  wait(4.9);
  assert.equal(one.loads, 0, 'not before the server allows it');
  wait(4.2);
  assert.deepEqual([one.loads, two.loads], [1, 1]);
  assert.deepEqual(state.views, [false, false], 'nobody asked for it, so the focus stays');
});

test('other refusals, and those for a long time, only have the button', () => {
  const { state, part, refuse } = refusals();
  assert.equal(refuse(part(), 10, 503), 0);
  assert.equal(refuse(part(), 3600), 0);
  assert.equal(state.timers.size, 0);
});

test('after a few tries only the button is left, and some minutes later it begins anew', () => {
  const { part, refuse, wait } = refusals();
  const one = part();
  for (let turn = 1; turn <= 4; turn += 1) {
    assert.ok(refuse(one) > 0, `try ${turn}`);
    wait(15);
    assert.equal(one.loads, turn);
  }
  assert.equal(refuse(one), 0);
  wait(300);
  assert.equal(one.loads, 4);
  assert.ok(refuse(one) > 0);
});

test('nothing loads again after the page was left, was drawn anew, or the player signed out', () => {
  const { state, part, refuse, wait } = refusals();
  const parts = [part(), part(), part()];
  refuse(parts[0]);
  state.left += 1;
  wait(15);
  refuse(parts[1]);
  parts[1].isRefused = false;
  wait(15);
  refuse(parts[2]);
  state.signedOut = true;
  wait(15);
  assert.deepEqual(parts.map(({ loads }) => loads), [0, 0, 0]);
});

test('a field that saves at once is not changed a second time', async () => {
  const { root, tick, finish } = setUp(false);
  keepTyping(root);
  tick();
  await finish();
  assert.equal(root.shown[1].checked, false);
});
