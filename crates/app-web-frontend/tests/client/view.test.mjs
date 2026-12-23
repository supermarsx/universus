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

test('a field that saves at once is not changed a second time', async () => {
  const { root, tick, finish } = setUp(false);
  keepTyping(root);
  tick();
  await finish();
  assert.equal(root.shown[1].checked, false);
});
