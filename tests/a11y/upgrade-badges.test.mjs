import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'gameplay', 'tooltip'].map(file => read('src/styles/' + file + '.css')).join('\n');
const shared = read('src/client/gameplay/shared.js');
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
