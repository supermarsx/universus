import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = path => readFileSync(new URL('../../crates/app-web-frontend/' + path, import.meta.url), 'utf8');
const texts = JSON.parse(read('locales/en-US/gameplay.json'));
const css = ['tokens', 'base', 'components', 'gameplay', 'social'].map(file => read('src/styles/' + file + '.css')).join('\n');
const details = read('src/client/gameplay/details.js');
const research = read('src/client/gameplay/research.js');

test('Computer Technology has visible, aligned totals and changes beside each level', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  for (const width of [1280, 360]) {
    await page.size(width, 760, width < 600);
    const result = await page.js(`(() => {
      document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
      const style = document.createElement('style');
      style.textContent = ${JSON.stringify(css)};
      document.head.append(style);
      document.body.innerHTML = '<article data-card="computer_technology" data-level="3"><template data-levels></template><button data-research>Research</button></article><dialog></dialog>';
      const $ = (s, root=document) => root.querySelector(s), texts = ${JSON.stringify(texts)};
      const t = key => texts[key], numeric = Number, escapeHtml = String, formatNumber = String, formatDuration = () => '1h 25m', icon = () => '',
        costList = () => '<ul class="cost"><li>128,000</li><li>256,000</li></ul>';
      ${details.slice(details.indexOf('  function catalogueLevels'), details.indexOf('  function prerequisiteTable'))}
      ${research.slice(research.indexOf('  const researchGains'),research.indexOf('  function researchBenefits'))}
      const rows = Array.from({length: 9}, (_,level) => ({level, seconds:level*10, cost:{}, effects:{}}));
      const template = $('template'), dialog = $('dialog');
      template.dataset.levels = JSON.stringify(researchLevelRows(rows,'computer_technology',new Map()));
      dialog.showModal();
      catalogueLevels(dialog, $('article'), template, true);
      const cell = $('[data-step=next] td'), header = $('thead th:nth-child(2)');
      return [header.innerText,cell.innerText.includes('Fleet slots 5'),$('.research-gain',cell).innerText.includes('+1'),
        getComputedStyle(header).textAlign === getComputedStyle(cell).textAlign,
        cell.getBoundingClientRect().right <= $('.level-scroll').getBoundingClientRect().right + 1,
        dialog.scrollWidth <= dialog.clientWidth + 1, $('tbody tr').cells.length === $('thead tr').cells.length];
    })()`);
    assert.deepEqual(result, ['Effects', true, true, true, true, true, true], String(width));
  }
});
