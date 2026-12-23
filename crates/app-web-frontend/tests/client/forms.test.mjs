// Every form in the sources of both sites. A form names `post`, so that nothing
// of it ends up in an address, whatever goes wrong. A form of the server that
// has no address of its own waits for the script: its button is off.
// How they behave in a browser is in `tests/forms/browser.mjs`.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';

const CRATES = new URL('../../../', import.meta.url);

function forms(ending) {
  const found = [];
  for (const crate of ['app-web-frontend', 'app-admin-web']) {
    for (const entry of readdirSync(new URL(`${crate}/src`, CRATES), { recursive: true })) {
      const file = `${crate}/src/${entry.replaceAll('\\', '/')}`;
      if (!file.endsWith(ending)) continue;
      const text = readFileSync(new URL(file, CRATES), 'utf8');
      for (const { index } of text.matchAll(/<form\b/g)) {
        const line = text.slice(0, index).split('\n').length;
        const end = text.indexOf('</form>', index);
        // In the scripts a value in the tag may contain `>`.
        found.push({ at: `${file}:${line}`, tag: text.slice(index, text.indexOf('>', index) + 1), whole: end < 0 ? '' : text.slice(index, end) });
      }
    }
  }
  return found;
}

test('every form names post', () => {
  const all = [...forms('.rs'), ...forms('.js')];
  assert.ok(all.length > 60, `only ${all.length} forms found`);
  const others = all.filter(({ tag }) => !/ method="post"[ >]/.test(tag)).map(({ at }) => at);
  assert.deepEqual(others, []);
});

test('a form of the server without an address waits for the script', () => {
  const waiting = forms('.rs').filter(({ tag }) => !tag.includes(' action="'));
  assert.ok(waiting.length > 12, `only ${waiting.length} forms found`);
  const early = waiting.filter(({ whole }) => (whole.match(/<button type="submit"[^>]*>/g) || []).some((button) => !button.includes(' disabled data-held')));
  assert.deepEqual(early.map(({ at }) => at), []);
});
