// Exercise the real fleet form with deterministic private API replies.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';
import { withFonts } from '../browser-fonts.mjs';

const file = path => new URL('../../crates/app-web-frontend/' + path, import.meta.url);
const read = path => readFileSync(file(path), 'utf8');
const css = ['tokens', 'base', 'components', 'gameplay', 'shell', 'account', 'social']
  .map(name => read('src/styles/' + name + '.css')).join('\n');
const objects = readdirSync(file('static/objects/')).filter(name => name.endsWith('-128.webp'));
const registry = objects.map(name => name.slice(0, -9) + ':p').join(' ');
const scripts = ['shared', 'art', 'simulator_images', 'simulator_own', 'simulator_spy', 'simulator_strategy', 'simulator']
  .map(name => read('src/client/gameplay/' + name + '.js')).join('\n').replace('@objects@', 'abc|' + registry);

test('combined fleet and report imports survive editing, filtering and changing sides', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(1220, 800);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(withFonts(css))};
    document.body.innerHTML = '<main id="root"></main>';
    const texts = ${read('locales/en-US/gameplay.json')};
    const t = (k, v = {}) => (texts[k]?.other || texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, n) => v[n]);
    const language = 'en-US', numeric = n => +n || 0, pretty = String, escapeHtml = String, formatNumber = String;
    const icon = () => '', learnColonies = () => {}, loading = () => {}, finish = () => {}, failure = (_, e) => { throw e; };
    const feedback = () => {}, placeKind = String, formatDateTime = String, REPORT_TABS = { spy: { path: '/spy' } }, REPORT_PAGE = 20;
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const RESOURCE_LABELS = { metal: () => 'Metal', crystal: () => 'Crystal', deuterium: () => 'Deuterium' };
    const isFlying = () => true;
    const dataTable = () => '';
    window.sent = [];
    const jsonBody=JSON.stringify;
    const simulate = async (path,battle) => {
      sent.push({path,battle});
      if(window.slow) await new Promise(done=>window.resume=done);
      return { winner:'attacker',rounds:2,moonChancePercent:3,loot:{},debris:{},
        attackers:[{units:{battleship:{lost:1}}}], defenders:[{units:{cruiser:{lost:3}}}] };
    };
    const api = async (path,options) => {
      if(options?.method==='POST') return simulate(path,JSON.parse(options.body));
      if (path === '/api/planets') return [
        { id: 1, name: 'Earth', ships: { cruiser: 3 }, defences: { heavyLaser: 6 } },
        { id: 2, name: 'Mars', ships: { cruiser: 5 } }
      ];
      if (path.startsWith('/spy')) return [{ reportId: 1, target: { username: 'Solar' }, ships: { battleship: 9 }, resources: { metal: 200 } }];
      return [];
    };
    ${scripts}
    await loadSimulator($('#root'));
    window.battle = () => readSimulation($('form'));
    window.clickItem = selector => $(selector).click();
  })()`);
  const click = selector => page.js('clickItem(' + JSON.stringify(selector) + ')');
  await click('[data-source="own"]');
  await click('[data-select-all]');
  await click('[data-portion="50"]');
  await click('[data-apply]');
  await click('[data-filter]');
  await click('[data-side="defenders"] [data-source="spy"]');
  await click('[data-apply]');
  await click('[data-add="attackers"]');
  await click('[data-index="1"] [data-remove]');
  const battle = await page.js('battle()');
  assert.deepEqual(battle.attackers[0].units, { cruiser: 4 });
  assert.deepEqual(battle.defenders[0].units, { battleship: 9 });
  assert.equal(battle.stock.metal, 200);
  assert.equal(await page.js(`document.querySelectorAll('[data-side="attackers"] li:not([hidden]) img').length`), 1);
  await click('[data-side="defenders"] [data-source="own"]');
  assert.ok(await page.js('!!document.querySelector("#simulator-form.panel > h2 .simulator-image")'));
  assert.ok(await page.js('!!document.querySelector("#simulator-form.panel > .field-hint")'));
  for (const width of [1220, 320]) {
    await page.size(width, 720);
    assert.ok(await page.js('document.documentElement.scrollWidth <= innerWidth'), 'width ' + width);
  }
  await click('[data-apply]');
  assert.equal(await page.js('battle().stock.metal'), 0);
  assert.deepEqual(await page.js('battle().defenders[0].units'), { cruiser: 3, heavy_laser: 6 });
  await click('[data-source="spy"]');
  await click('[data-apply]');
  assert.deepEqual(await page.js('battle().attackers[0].units'), { battleship: 9 });
  await page.js('document.querySelector("[data-side=attackers] [data-unit=small_cargo]").value=4');
  const original=await page.js('battle()');
  await click('.sim-strategy summary');
  await click('[data-compare]');
  assert.ok(await page.until('document.querySelectorAll(".strategy-grid article").length===4',2500),String(page.errors));
  assert.ok(await page.js('sent.every(x=>x.path==="/api/combat/simulate")'));
  assert.deepEqual(await page.js('sent.map(x=>x.battle.attackers[0].units)'),[
    {small_cargo:4,battleship:9},{small_cargo:3,battleship:6},{battleship:9},{small_cargo:4,battleship:9}
  ]);
  assert.deepEqual(await page.js('sent[3].battle.defenders'),original.defenders);
  assert.equal(await page.js('sent[3].battle.attackers[0].weapons'),original.attackers[0].weapons+1);
  assert.deepEqual(await page.js('battle()'),original);
  assert.ok(await page.js('document.documentElement.scrollWidth <= innerWidth'));
  await click('[data-run-report="2"]');
  assert.ok(await page.js('document.activeElement.matches("#simulation-result h2")'));
  await page.js('window.slow=true');
  await click('[data-compare]');
  await click('[data-side=attackers] [data-clear]');
  await page.js('resume()');
  assert.equal(await page.js('sent.length'),5);
  assert.equal(await page.js('document.querySelectorAll(".strategy-grid article").length'),0);
  assert.deepEqual(page.errors,[]);
});

