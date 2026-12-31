import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file + '.js', import.meta.url), 'utf8');
const parts = read('components');

test('forecast ticks keep focused resource badges and update both the spoken shortage and the visible amount', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(() => {
    const $ = (s, r=document) => r.querySelector(s), $$ = (s, r=document) => [...r.querySelectorAll(s)];
    const numeric = n => Number(n) || 0, formatNumber = new Intl.NumberFormat('en-US').format;
    const escapeHtml = x => String(x).replaceAll('"','&quot;'), language = 'en-US';
    const icon = () => '<i></i>', tipText = text => ' data-tip="' + text + '"', tipLive = () => '';
    const formatDuration = String, amountsText = JSON.stringify, serverNow = () => time;
    const t = (key, data) => data?.amount ? 'Missing ' + data.amount : key;
    ${parts.slice(parts.indexOf('  const RESOURCE_LABELS'), parts.indexOf('  /**\\n   * One order.'))}
    ${read('gameplay/forecast')}
    let time = 0;
    const stock = { planet: 1, metal: 0, crystal: 0, deuterium: 0 };
    const cost = { metal: 1235 };
    const energy = '<li class="energy-mark"><button>Energy</button></li>';
    outlooks.set('1', { stock, planet: { id: 1 }, at: 0, cap: {}, energy: 7, rate: { metal: 3600, crystal: 0, deuterium: 0 } });
    document.body.innerHTML = '<div class="order-card"><div class="order-pay">' + costList(cost, stock, energy) + priceLine(cost, stock) + '</div></div>';
    drawForecasts();
    const badge = $('.cost .is-short'), price = $('.cost'), deficit = $('[data-deficit] li'), energyNode = $('.energy-mark');
    badge.focus();
    window.advance = (seconds, next) => {
      time = seconds * 1000;
      if (next) $('[data-wait]').dataset.wait = JSON.stringify({ cost: next, stock });
      drawForecasts();
      const quote = next || cost;
      const canonical = document.createElement('div');
      canonical.innerHTML = costList(quote, { metal: seconds }, energy);
      return {
        stable: document.activeElement === badge && deficit.isConnected, energy: energyNode.isConnected,
        matches: price.innerHTML === canonical.firstChild.innerHTML,
        remaining: $('[data-deficit] li')?.lastChild.textContent || '', hidden: $('[data-deficit]').parentElement.hidden
      };
    };
  })()`);
  assert.deepEqual(await tab.js('advance(1)'), { stable: true, energy: true, matches: true, remaining: '1,234', hidden: false });
  assert.deepEqual(await tab.js('advance(1235)'), { stable: false, energy: true, matches: true, remaining: '', hidden: true });
  assert.deepEqual(await tab.js('advance(1236,{metal:1300})'), { stable: false, energy: true, matches: true, remaining: '64', hidden: false });
});
