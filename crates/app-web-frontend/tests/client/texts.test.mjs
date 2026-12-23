// Every text that a script asks for by its name gets the values it names. One
// that is missing leaves a gap, such as "points" without a number.
// Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';

const files = (folder, ending) => readdirSync(folder, { recursive: true, withFileTypes: true })
  .filter((entry) => entry.isFile() && entry.name.endsWith(ending))
  .map((entry) => `${entry.parentPath ?? entry.path}/${entry.name}`);
const folder = (site, part) => new URL(`../../../${site}/${part}`, import.meta.url).pathname.replace(/^\/(?=[A-Za-z]:)/, '');

/** The values a text names. All plural forms need the number, as they are chosen by it. */
function wanted(text) {
  const forms = typeof text === 'string' ? [text] : Object.values(text);
  const names = forms.flatMap((form) => [...form.matchAll(/\{(\w+)\}/g)].map((match) => match[1]));
  return new Set(typeof text === 'string' ? names : [...names, 'count']);
}

/** The source of the object after the name, `''` without one, `null` if it is built elsewhere. */
function valuesAfter(source, start) {
  const rest = source.slice(start);
  if (/^\s*\)/.test(rest)) return '';
  const open = /^\s*,\s*\{/.exec(rest);
  if (!open) return null;
  let depth = 0;
  for (let at = open[0].length - 1; at < rest.length; at += 1) {
    if ('{(['.includes(rest[at])) depth += 1;
    if ('})]'.includes(rest[at])) depth -= 1;
    if (depth === 0) return rest.slice(open[0].length, at);
  }
  return null;
}

for (const site of ['app-web-frontend', 'app-admin-web']) {
  test(`${site}: no text lacks a value it names`, () => {
    const texts = Object.assign({}, ...files(folder(site, 'locales/en-US'), '.json').map((file) => JSON.parse(readFileSync(file, 'utf8'))));
    const gaps = [];
    let checked = 0;
    for (const file of files(folder(site, 'src/client'), '.js')) {
      const source = readFileSync(file, 'utf8');
      for (const call of source.matchAll(/\bt\('([\w.]+)'/g)) {
        const values = call[1] in texts ? valuesAfter(source, call.index + call[0].length) : null;
        if (values === null || values.includes('...')) continue;
        checked += 1;
        for (const name of wanted(texts[call[1]])) {
          if (!new RegExp(`(^|[{,\\s])${name}\\s*(:|,|$)`).test(values)) gaps.push(`${file.split('/').pop()}: ${call[1]} lacks ${name}`);
        }
      }
    }
    assert.ok(checked > 100, `only ${checked} calls were found`);
    assert.deepEqual(gaps, []);
  });
}
