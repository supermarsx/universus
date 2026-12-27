import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'gameplay', 'tooltip'].map(file => read('src/styles/' + file + '.css')).join('\n')
  .replaceAll('static:archivo.woff2', 'data:font/woff2;base64,' + readFileSync(new URL('../../crates/app-web-frontend/static/fonts/archivo.woff2', import.meta.url)).toString('base64'));
const shared = read('src/client/gameplay/shared.js');
const forecast = read('src/client/gameplay/forecast.js');
const buildings = read('src/client/gameplay/buildings.js');

test('requirements and storage badges open on tap and fit a narrow screen', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 760, true);
  await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: true });
  await page.js(`document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">'`);
  await page.js(`(() => {
    const texts = ${read('locales/en-US/gameplay.json')};
    const language = 'en-US', signedOutHandlers = new Set(), numeric = Number;
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;');
    const t = (key, vars={}) => texts[key].replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const icon = () => '<i class="icon"></i>', formatNumber = String, formatCompact = String, signed = n => '+' + n;
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    ${read('src/client/tooltip.js')}
    ${shared.slice(0, shared.indexOf('  const FLYING'))}
    ${shared.slice(shared.indexOf('  const requirementName'), shared.indexOf('  /** One thing that can be ordered'))}
    ${buildings.slice(buildings.indexOf('  function improvementBadge'), buildings.indexOf('  /** Works for planets and moons.', buildings.indexOf('  function improvementBadge')))}
    document.body.innerHTML = requirementList([{ id: 'researchLab', level: 4, currentLevel: 1, met: false }, { id: 'laser_technology', level: 2, currentLevel: 0, met: false }]) +
      improvementBadge({ currentLevel: 0, nextLevel: 1, levels: [{level:0,effects:{storage:10000}}, {level:1,effects:{storage:20000}}] }, 'metal_storage');
  })()`);
  for (const [selector, expected] of [['.need-badge', 'Build level 2'], ['.forecast-badge', '+10000']]) {
    const point = await page.js(`(() => {
      const box = document.querySelector('${selector}').getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    })()`);
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [point] });
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    const result = await page.js(`(() => {
      const button = document.querySelector('${selector}');
      const tip = document.querySelector('#tip');
      const box = tip.getBoundingClientRect();
      return [tip.innerText, box.left >= 0 && box.right <= innerWidth, button.getAttribute('aria-describedby')];
    })()`);
    assert.ok(result[0].includes(expected), result[0]);
    if (selector === '.need-badge') {
      assert.equal(await page.js("document.querySelectorAll('.need-badge').length"), 1);
      assert.match(result[0], /Laser technology/);
    }
    assert.deepEqual(result.slice(1), [true, 'tip']);
    await page.key('Escape');
    assert.equal(await page.js("document.querySelector('[aria-describedby]') === null"), true);
  }
});

test('the affordability countdown sits with costs and stays compact at phone widths', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 760, true);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const escapeHtml = s => String(s).replaceAll('"','&quot;'), thingLink = String, icon = () => '<i class="icon"></i>';
    const costList = () => '<ul class="cost"><li>1,100</li><li>750</li><li>150</li></ul>';
    const tipLive = () => '', $ = (s, root) => root.querySelector(s);
    ${shared.slice(shared.indexOf('  function orderCard'), shared.indexOf('  const levelChip'))}
    ${forecast.slice(forecast.indexOf('  const waitMark'), forecast.indexOf('  /** A moon has'))}
    document.body.innerHTML = '<ul>' + orderCard({symbol:'test',title:'Mine',cost:{},stock:{},forecasts:'Speed'}) + '</ul>';
    const mark = document.querySelector('[data-mark]');
    drawMark(mark, {icons:['wait'],text:'2h 16m',label:'Enough in 2h 16m'});
    window.clearMark = () => drawMark(mark, {});
  })()`);
  const result = await page.js(`(() => {
    const rect = selector => document.querySelector(selector).getBoundingClientRect();
    const cost = rect('.cost'), mark = rect('.cost + .order-wait .wait-mark');
    return [mark.left > cost.right, Math.abs(mark.top + mark.height / 2 - cost.top - cost.height / 2) < 2,
      mark.height < 30, mark.right <= innerWidth, rect('.order-line').top > mark.bottom];
  })()`);
  assert.deepEqual(result, [true, true, true, true, true]);
  assert.ok(await page.js("clearMark(),document.querySelector('.order-wait').offsetWidth === 0"));
  assert.deepEqual(page.errors, []);
});
