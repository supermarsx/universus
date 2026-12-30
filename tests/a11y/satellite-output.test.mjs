import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens','base','components','gameplay'].map(file => read('src/styles/' + file + '.css')).join('\n'));
const source = read('src/client/gameplay/shipyard.js');
test('satellite output fits a narrow card and follows the selected order', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(320, 740, true);
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $ = (s,r) => r.querySelector(s), icon = () => '', formatNumber = String, escapeHtml = String, tipText = () => '';
    const words = ${read('locales/en-US/gameplay.json')};
    const t = key => words[key];
    ${source.slice(source.indexOf('function unitProduction'), source.indexOf('async function loadUnits'))}
    document.body.innerHTML = '<dl class="unit-summary">' + unitProduction('solar_satellite',{satelliteOutput:37},0) + '</dl><form class="unit-form"><input type="number" max="10000000"></form>';
    wireSatelliteYield(document.body,37);
  })()`);
  assert.match(await page.js('document.querySelector("dt").innerText'), /Expected energy output/);
  await page.click('input');
  await page.type('10');
  assert.equal(await page.js('document.querySelector("strong").textContent'), '+370');
  assert.equal(await page.js('document.querySelector("small").textContent'), '10 × 37 =');
  await page.type('000000');
  assert.equal(await page.js('document.querySelector("strong").textContent'), '+370000000');
  assert.ok(await page.js('document.querySelector("dd").getBoundingClientRect().right <= innerWidth'));
  assert.deepEqual(page.errors, []);
});

test('Crawler progression keeps current and planned counts distinct at narrow widths', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(320, 740, true);
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const icon = () => '', formatNumber = String, escapeHtml = String, tipText = () => '';
    ${read('src/client/gameplay/buildings.js').match(/function forecastBadge[^]*?\n  }/)[0]}
    const words = ${read('locales/en-US/gameplay.json')};
    const t = key => words[key];
    ${source.slice(source.indexOf('function unitProduction'), source.indexOf('async function loadUnits'))}
    const steps = Array.from({length:26}, (_,active) => ({active, bonus:active, power:active * 10, netEnergy:50 - active * 10, metal:3000, crystal:1000, deuterium:500}));
    document.body.innerHTML = unitProduction('excavator', {crawlerProgression:steps}, 4, 3) + crawlerTable(steps,4,3);
  })()`);
  assert.equal(await page.js('document.querySelectorAll(".crawler-preview .forecast-badge").length'),7);
  assert.match(await page.js('document.querySelector(".crawler-preview .is-deficit").textContent'),/Net energy10 → -20/);
  assert.equal(await page.js('document.querySelectorAll(".crawler-steps tbody tr").length'),26);
  assert.match(await page.js('document.querySelector("tr.current").textContent'),/4 Current/);
  assert.match(await page.js('document.querySelector("tr.target").textContent'),/7 \+3/);
  assert.equal(await page.js('document.querySelector("tr.target .crawler-loss").textContent'),'-20');
  assert.equal(await page.js('document.documentElement.scrollWidth <= innerWidth'),true);
  assert.deepEqual(page.errors, []);
});
