import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const texts = JSON.parse(read('locales/en-US/prizes.json'));
const choice = read('src/client/social/shared.js').match(/  function choiceHtml\([\s\S]*?\n  \}/)[0];

test('season prizes show the exact destination and never submit a cancelled transfer', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  await tab.js(`(() => {
    document.body.innerHTML = '<div data-season-transfer></div>';
    const $ = (s, root = document) => root.querySelector(s);
    const meta = () => '', escapeHtml = text => String(text).replaceAll('<', '&lt;');
    const words = ${JSON.stringify(texts)};
    const t = (key, vars = {}) => (words[key] || key).replace(/\\{(\\w+)\\}/g, (_, name) => vars[name]);
    const send = async (path, body) => { calls.push([path, body]); return {}; };
    const withButtonLock = (_, run) => run(), withIdentity = run => run(), shell = { refresh: () => {} };
    const finish = () => {}, loading = () => {}, failure = (_, error) => { throw error; };
    const darkMatterText = n => n + ' DM', cosmeticName = item => item.code;
    const api = async () => ({ destination: window.destination, prizes: window.prizes });
    const confirmAction = async question => { window.promptText = question.text; return window.agreed; };
    ${choice}
    ${read('src/client/social/prizes.js')}
    window.calls = [];
    window.prizes = [];
    window.openPanel = () => { showPrizeTransfer(document.body); $('summary').click(); };
    openPanel();
  })()`);
  assert.ok(await tab.until('!!document.querySelector("#prize-winner")', 2000));
  await tab.js('document.querySelector("#prize-winner").value = "Winner"');
  await tab.js('document.querySelector("button").click()');
  assert.deepEqual(await tab.js('calls'), [['/api/achievements/prizes/prepare', { winnerName: 'Winner' }]]);
  await tab.js('destination = { id: 8, name: "Pilot", universe: "Orion" }');
  await tab.js('prizes = [{seasonId: 7, season: "Final", darkMatter: 50, cosmetic: "veteran-avatar"}]');
  await tab.js('openPanel()');
  assert.ok(await tab.until('!!document.querySelector("#season-prize")', 2000));
  await tab.js('document.querySelector("button").click()');
  const prompt = await tab.js('promptText');
  for (const word of ['Pilot', 'Orion', '50 DM', 'veteran-avatar']) assert.ok(prompt.includes(word));
  assert.equal(await tab.js('calls.length'), 1);
  await tab.js('agreed = true');
  await tab.js('document.querySelector("button").click()');
  assert.deepEqual(await tab.js('calls[1]'), ['/api/achievements/prizes/transfer', { seasonId: 7, destinationId: 8 }]);
  assert.ok(await tab.until('!document.querySelector("form")', 2000));
});
