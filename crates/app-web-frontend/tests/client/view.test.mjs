// A page that loads itself again keeps what the player is typing. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const start = readFileSync(new URL('../../src/client/start.js', import.meta.url), 'utf8');
const source = /async function reloadAround\(root\) \{[\s\S]*?\n  \}\r?\n/.exec(start)[0];

/** A page with one amount field, which every load replaces by an empty one. */
function setUp() {
  const shown = {};
  const field = (id) => Object.assign(new EventTarget(), {
    id, name: id, type: 'number', value: '', focused: false,
    focus() { this.focused = true; }
  });
  const root = Object.assign(new EventTarget(), { contains: (node) => Object.values(shown).includes(node) });
  const draw = () => { shown.amount = field('amount'); };
  const type = (value) => {
    shown.amount.value = value;
    const event = new Event('input');
    Object.defineProperty(event, 'target', { value: shown.amount });
    root.dispatchEvent(event);
  };
  draw();
  let answer;
  const load = () => new Promise((resolve) => { answer = () => { draw(); resolve(); }; });
  const reloadAround = new Function('page', 'document', 'Event', `${source}\nreturn reloadAround;`)(
    { view: { load } }, { getElementById: (id) => shown[id] }, Event
  );
  return { root, shown, type, reload: () => reloadAround(root), answer: () => answer() };
}

test('what is typed while the page loads again is not lost', async () => {
  const { root, shown, type, reload, answer } = setUp();
  const loading = reload();
  const old = shown.amount;
  type('30000');
  answer();
  await loading;
  assert.notEqual(shown.amount, old);
  assert.equal(shown.amount.value, '30000');
  assert.ok(shown.amount.focused);
  assert.ok(root.contains(shown.amount));
});

test('a form that was sent comes back empty', async () => {
  const { root, shown, type, reload, answer } = setUp();
  const loading = reload();
  type('30000');
  root.dispatchEvent(new Event('submit'));
  answer();
  await loading;
  assert.equal(shown.amount.value, '');
  assert.ok(!shown.amount.focused);
});
