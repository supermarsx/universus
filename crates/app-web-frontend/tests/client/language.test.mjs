// The language of the site and that of the emails.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const source = readFileSync(new URL('../../src/client/language.js', import.meta.url), 'utf8');

/** A tab that shows `language`; `account` is what the API has saved. */
function tab({ language = 'en-US', account = null, storage = new Map(), blocked = false }) {
  const seen = { saved: [], switched: [] };
  const buttons = ['en-US', 'pt-PT', 'de-DE'].map((value) => {
    const button = {
      value,
      addEventListener: (_, listener) => { button.listener = listener; },
      click: () => { button.listener?.(); seen.switched.push(value); }
    };
    return button;
  });
  const helpers = {
    $$: () => buttons,
    language,
    jsonBody: (value) => value,
    window: {
      sessionStorage: {
        getItem: (key) => storage.get(key) ?? null,
        setItem: (key, value) => { if (blocked) throw new Error('private'); storage.set(key, value); }
      }
    },
    captureApi: async (_, { method, body } = {}) => {
      if (method !== 'PUT') return { ok: true, value: { language: account } };
      seen.saved.push(body.language);
      return { ok: true };
    }
  };
  const sync = new Function(...Object.keys(helpers), `${source}\nreturn languageSync;`)(...Object.values(helpers));
  sync.watch();
  return { sync, seen, buttons, storage };
}

test('an account without a language takes that of the page', async () => {
  const { sync, seen } = tab({ language: 'pt-PT' });
  await sync.start();
  await sync.start();
  assert.deepEqual(seen, { saved: ['pt-PT'], switched: [] }, 'and only once');
});

test('a new device follows the account, and does not turn in circles', async () => {
  const { sync, seen, storage } = tab({ account: 'de-DE' });
  await sync.start();
  assert.deepEqual(seen, { saved: [], switched: ['de-DE'] });
  const after = tab({ language: 'de-DE', account: 'de-DE', storage });
  await after.sync.start();
  assert.deepEqual(after.seen, { saved: [], switched: [] });
  const blocked = tab({ account: 'de-DE', blocked: true });
  await blocked.sync.start();
  assert.deepEqual(blocked.seen.switched, []);
});

test('a language chosen in the tab goes to the account', async () => {
  const { buttons, storage } = tab({ account: 'de-DE' });
  buttons[1].click();
  const after = tab({ language: 'pt-PT', account: 'de-DE', storage });
  await after.sync.start();
  assert.deepEqual(after.seen, { saved: ['pt-PT'], switched: [] });
});

test('a language the site does not offer is replaced', async () => {
  const { sync, seen } = tab({ account: 'xx' });
  await sync.start();
  assert.deepEqual(seen, { saved: ['en-US'], switched: [] });
});
