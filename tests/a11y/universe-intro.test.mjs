import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'shell', 'components'].map(name => read('src/styles/' + name + '.css')).join('\n');
const source = read('src/client/auth.js');
const world = {
  id: 21, state: 'online', registrationOpen: true, launchPending: true, name: 'Andromeda',
  launchAt: 1900000000, createdAt: 1230000000, playerCount: 12345, speed: 5, fleetFactor: 1.5,
  rules: { 'fleet.ship_speed_multiplier': 0.75, 'research.time_multiplier': 1.2,
    'buildings.time_multiplier': 0.35, 'resources.production_multiplier': 3,
    'fleet.fuel_consumption_multiplier': 4.5, 'combat.damage_multiplier': 7, private: 'SECRET' }
};

function intro(language, captureApi) {
  const texts = JSON.parse(read('locales/' + language + '/public.json'));
  return new Function('globalThis', 't', 'language', 'escapeHtml', 'formatDateTime', 'captureApi',
    source + '\nreturn {latestUniverse,universeSpotlight,showLatestUniverse};')({},
    key => { assert.ok(texts[key], language + key); return texts[key]; }, language,
    s => String(s).replaceAll('<', '&lt;'), ms => new Date(ms).toISOString(), captureApi);
}

test('latest launch or creation wins and closed worlds cannot hijack registration', () => {
  const { latestUniverse } = intro('en-US');
  const recent = { ...world, id: 22, launchAt: null, createdAt: 1800000000 };
  assert.equal(latestUniverse([recent, world, { ...world, id: 98, state: 'closed' }]), world);
  assert.equal(latestUniverse([recent, { ...world, launchAt: 1100000000 }]), recent);
  assert.equal(latestUniverse([{ ...world, state: 'creating' }]), undefined);
});

test('an unavailable universe list leaves sign-in and the generic signup link alone', async () => {
  for (const response of [{ ok: false }, { ok: true, value: [] }, { ok: true, value: null }]) {
    const card = { hidden: true };
    const screen = intro('en-US', async path => {
      assert.equal(path, '/api/universe');
      return response;
    });
    await screen.showLatestUniverse(card);
    assert.deepEqual(card, { hidden: true });
  }
});

test('each language shows published settings only, including invitation requirements and safe names', () => {
  for (const language of ['en-US', 'pt-PT', 'fr-FR', 'es-ES', 'it-IT', 'de-DE']) {
    const { universeSpotlight } = intro(language);
    const card = universeSpotlight({ ...world, name: '<img onerror=alert()>', invitationOnly: true, approvalRequired: true });
    assert.match(card, /&lt;img/);
    assert.match(card, /href="\/register\?universe=21"/);
    assert.match(card, /7×/);
    assert.match(card, /4[.,]5×/);
    assert.doesNotMatch(card, /SECRET|<img|NaN|undefined/);
    assert.doesNotMatch(universeSpotlight({ ...world, launchAt: null, registrationOpen: false }), /href=/);
  }
});

test('public card keeps login usable and rules readable on narrow and wide screens', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  const card = intro('de-DE').universeSpotlight({ ...world, name: 'Alpha'.repeat(10) });
  await page.js(`document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)}`);
  for (const width of [320, 390, 870, 1024, 1440]) {
    await page.size(width, 800);
    for (const layout of ['login-pair', 'landing']) {
      const result = await page.js(`(() => {
        document.body.innerHTML = '<div class="${layout}"><main class="public-page"><form id="login-form"><input type="email"></form></main><section class="newest-universe"></section></div>';
        const card = document.querySelector('.newest-universe');
        card.innerHTML = ${JSON.stringify(card)};
        const input = document.querySelector('input').getBoundingClientRect();
        const box = card.getBoundingClientRect();
        const fits = () => document.documentElement.scrollWidth <= innerWidth;
        const closed = fits();
        card.querySelectorAll('summary').forEach(node => node.click());
        return [closed, fits(), input.bottom <= box.top || input.right <= box.left, card.querySelectorAll('.intro-rates dd').length];
      })()`);
      assert.deepEqual(result, [true, true, true, 6], layout + width);
    }
  }
});
