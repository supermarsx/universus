import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL(`../../crates/app-admin-web/${file}`, import.meta.url), 'utf8');
const source = read('src/client/configuration/commerce.js');
const create = new Function('registerView', 't', 'escapeHtml', 'formatDateTime', 'icon', `${source}\nreturn paymentGiftFacts;`);

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
  test(`${language} payment details distinguish direct, unclaimed and redeemed gifts`, () => {
    const texts = JSON.parse(read(`locales/${language}/configuration.json`));
    const t = (key, values) => {
      assert.ok(texts[key], key);
      return values ? String(values.count) : texts[key];
    };
    const facts = create(() => {}, t, value => String(value).replaceAll('<', '&lt;'), String, name => '[' + name + ']');
    assert.deepEqual(facts({ gift: null }), []);
    assert.deepEqual(facts({ gift: { mode: 'code' }, credited: 0 }), [
      [t('configuration.payments.delivery'), t('configuration.payments.gift_unclaimed')],
      [t('configuration.payments.credited'), '[darkMatter] 0']
    ]);
    const direct = facts({ gift: { mode: 'direct', userId: 7 }, credited: 500 });
    assert.equal(direct[0][1], t('configuration.payments.gift_direct'));
    assert.deepEqual(direct[1], [t('configuration.payments.recipient'), '#7']);
    const claimed = facts({ gift: { mode: 'code', userId: 7, username: '<player>', redeemedAt: 123 }, credited: 300 });
    assert.equal(claimed[0][1], t('configuration.payments.gift_redeemed'));
    assert.match(claimed[1][1], /&lt;player>.*#7/);
    assert.deepEqual(claimed[2], [t('configuration.payments.redeemed_at'), '123000']);
    assert.equal(claimed[3][1], '[darkMatter] 300');
    assert.doesNotMatch(JSON.stringify(claimed), /<button|<input/);
  });
}
