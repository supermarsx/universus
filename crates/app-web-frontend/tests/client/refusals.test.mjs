// What src/client/core.js makes of the answers of the API. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const source = read('src/client/core.js');
const texts = JSON.parse(read('locales/en-US/shell.json'));

/** The text a page shows for this answer. */
async function told(status, answer) {
  const document = {
    querySelector: () => null, querySelectorAll: () => [], addEventListener: () => {},
    documentElement: { lang: 'en-US' }, body: { classList: { contains: () => false } }
  };
  const response = new Response(JSON.stringify(answer), { status, headers: { 'Content-Type': 'application/json' } });
  // The scripts of a page are one function, which this file only begins;
  // the table is from the part after it.
  const api = new Function('document', 'window', 'fetch', 'globalThis', `return ${source}\nconst UNIVERSE_SHUT = {};\nreturn api;\n})();`)(
    document, { setTimeout, clearTimeout, location: { pathname: '/login' } }, async () => response, { universusText: texts }
  );
  return api('/api/auth/login', { method: 'POST' }).then(() => assert.fail('refused'), (error) => error.message);
}

test('a banned player reads until when and why', async () => {
  const ban = { success: false, code: 'account_banned', error: 'Banned', reason: 'Two accounts' };
  const until = await told(403, { ...ban, startsAtUnix: 1, endsAtUnix: 1900000000 });
  assert.match(until, /^This account is banned until .*2030.*\. Reason: Two accounts$/);
  const forGood = await told(403, { ...ban, startsAtUnix: 1, endsAtUnix: null });
  assert.equal(forGood, 'This account is banned for good. Reason: Two accounts');
});
