// What a player reads before they answer about ads of other companies
// (src/client/ads.js). Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = JSON.parse(read('locales/en-US/ads.json'));
const control = read('src/client/ads.js').match(/^  async function adConsentControl\(target\) \{[\s\S]*?^  \}$/m)[0];

/** The page part for these companies. */
async function shown(networks) {
  const helpers = {
    t: (key, values = {}) => texts[key].replace(/\{(\w+)\}/g, (_, name) => values[name]),
    escapeHtml: String, formatDateTime: String, $: () => ({}), $$: () => [],
    failure: (_, error) => { throw error; },
    api: async () => ({ thirdPartyEnabled: true, adFree: false, status: 'none', adultAge: 18, version: 1, networks })
  };
  const target = {};
  await new Function(...Object.keys(helpers), `${control}\nreturn adConsentControl;`)(...Object.values(helpers))(target);
  return target.innerHTML;
}

test('the companies are named, or the page says that there are none', async () => {
  const some = await shown([{ name: 'Adco', hosts: ['ads.example.test'], privacyUrl: 'https://example.test/privacy' }]);
  assert.ok(some.includes('<h3>Companies</h3>') && some.includes('Adco (ads.example.test)'));
  assert.ok(!some.includes(texts['ads.consent.no_companies']));

  const none = await shown([]);
  assert.ok(none.includes(texts['ads.consent.no_companies']));
  assert.ok(!none.includes('<h3>') && !none.includes('companies below'));
});
