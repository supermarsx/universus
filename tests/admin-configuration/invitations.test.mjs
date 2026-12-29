import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL(`../../crates/app-admin-web/${file}`, import.meta.url), 'utf8');
const source = 'const FIELD_TYPES = {};\n' + read('src/client/configuration/game.js');
const create = new Function('registerView', 't', `${source}
  return { accessFields, invitationLink, invitationStatus };`);

test('one-time invitation stays out of HTML and is cleared on close', async () => {
  const actions = {};
  const link = { value: '' };
  let copied, removed;
  const dialog = {
    setAttribute() {},
    addEventListener(event, callback) { actions[event] = callback; },
    close() { actions.close(); },
    remove() { removed = true; }
  };
  const document = { createElement: () => dialog, body: { append() {} } };
  const $ = selector => selector === 'textarea' ? link : {
    addEventListener(event, callback) { actions[selector] = callback; }
  };
  const reveal = new Function('registerView', 't', 'escapeHtml', 'meta', '$', 'document', 'openDialog', 'navigator', 'notify',
    `${source}\nreturn revealInvitation;`)(() => {}, String, String, () => 'https://play.example', $, document, () => {},
    { clipboard: { writeText(value) { copied = value; } } }, () => {});
  reveal({ name: 'Vega', id: 8 }, { token: 'secret-only', issuedInvitationId: 7 });
  assert.doesNotMatch(dialog.innerHTML, /secret-only/);
  assert.equal(link.value, 'https://play.example/register?universe=8#invite=secret-only');
  assert.equal(copied, undefined);
  await actions['[data-copy]']();
  assert.equal(copied, link.value);
  actions['[data-close]']();
  assert.equal(removed, true);
  assert.equal(link.value, '');
});

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
  test(`${language} universe access and invitation states`, () => {
    const texts = JSON.parse(read(`locales/${language}/configuration.json`));
    const t = key => {
      assert.ok(texts[key], key);
      return texts[key];
    };
    const { accessFields, invitationLink, invitationStatus } = create(() => {}, t);
    for (const [, key] of source.matchAll(/t\('(configuration\.universes\.[a-z_]+)'/g)) t(key);
    assert.deepEqual(accessFields().map(field => field.name),
      ['launchAt', 'preregistrationOpen', 'invitationOnly', 'showSelectorWhenSingle']);
    const link = new URL(invitationLink('https://game.example/', 3, 'a?b#c&d'));
    assert.equal(link.pathname, '/register');
    assert.equal(link.search, '?universe=3');
    assert.equal(new URLSearchParams(link.hash.slice(1)).get('invite'), 'a?b#c&d');
    const active = { expiresAt: Math.floor(Date.now() / 1000) + 3600, uses: 0, maxUses: 1 };
    assert.equal(invitationStatus(active), null);
    assert.equal(invitationStatus({ ...active, uses: 1 }), t('configuration.universes.exhausted'));
    assert.equal(invitationStatus({ ...active, expiresAt: 1 }), t('configuration.mcp.over'));
    assert.equal(invitationStatus({ ...active, revoked: true }), t('configuration.mcp.revoked'));
  });
}
